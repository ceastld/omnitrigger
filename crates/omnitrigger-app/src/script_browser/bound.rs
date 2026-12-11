//! 连接器 v1 在线路上支持 session_id，旧客户端 API 尚未暴露这个参数。
use base64::{engine::general_purpose::STANDARD, Engine as _};
use omnitrigger_browser::{
    client::{CallError, RpcError},
    framing, invalid, platform, CHUNK_BYTES, MAX_RESULT,
};
use serde_json::{json, Value};
use std::io;

const ID: &str = "bound:1";

pub(super) async fn connect(endpoint: &str) -> io::Result<platform::Client> {
    let mut stream = platform::connect(endpoint).await?;
    framing::write(&mut stream, &json!({"v":1,"type":"hello","role":"client"})).await?;
    let hello = framing::read(&mut stream).await?;
    if hello["v"] != 1 || hello["type"] != "hello" || hello["ok"] != true {
        return Err(invalid("浏览器连接器握手失败"));
    }
    Ok(stream)
}

pub(super) async fn call(
    mut stream: platform::Client,
    method: &str,
    args: Value,
    timeout: u64,
    profile: Option<&str>,
    session: &str,
) -> Result<Option<Value>, CallError> {
    let mut frame = json!({
        "v":1,"type":"call","id":ID,"method":method,"args":args,
        "timeout_ms":timeout,"session_id":session
    });
    if let Some(profile) = profile {
        frame["browser_instance_id"] = profile.into();
    }
    let result = async {
        framing::write(&mut stream, &frame).await?;
        receive(&mut stream, session).await
    }
    .await;
    result.map_err(|error| {
        CallError::from(RpcError {
            code: "result_unknown".into(),
            message: error.to_string(),
            effect_state: Some("unknown".into()),
        })
    })?
}

async fn next(stream: &mut platform::Client) -> io::Result<Value> {
    let message = framing::read(stream).await?;
    if message["v"] != 1 || message["id"] != ID {
        return Err(invalid("浏览器响应身份不匹配"));
    }
    Ok(message)
}

async fn receive(
    stream: &mut platform::Client,
    session: &str,
) -> io::Result<Result<Option<Value>, CallError>> {
    let mut first = next(stream).await?;
    if first["type"] == "result" {
        if first["ok"] == false {
            // 连接器在转发前拒绝的请求没有扩展会话字段。
            return Ok(Err(serde_json::from_value(first["error"].take())?));
        }
        if first["ok"] != true || first["session_id"] != session {
            return Err(invalid("浏览器响应会话未确认"));
        }
        return match first["has_value"].as_bool() {
            Some(false) => Ok(Ok(None)),
            Some(true) => first
                .as_object_mut()
                .and_then(|object| object.remove("value"))
                .map(|value| Ok(Some(value)))
                .ok_or_else(|| invalid("浏览器响应缺少 value")),
            None => Err(invalid("浏览器响应缺少 has_value")),
        };
    }
    if first["type"] != "result.begin" || first["session_id"] != session {
        return Err(invalid("浏览器分块响应会话未确认"));
    }
    let total = first["total_bytes"]
        .as_u64()
        .filter(|total| (1..=MAX_RESULT as u64).contains(total))
        .ok_or_else(|| invalid("浏览器分块响应大小无效"))? as usize;
    let count = first["chunk_count"]
        .as_u64()
        .filter(|count| (1..=4096).contains(count))
        .ok_or_else(|| invalid("浏览器分块数量无效"))?;
    let mut bytes = Vec::with_capacity(total);
    for index in 0..count {
        let frame = next(stream).await?;
        if frame["type"] != "result.chunk"
            || frame["session_id"] != session
            || frame["index"].as_u64() != Some(index)
        {
            return Err(invalid("浏览器分块顺序或会话无效"));
        }
        let chunk = STANDARD
            .decode(frame["data"].as_str().unwrap_or_default())
            .map_err(|_| invalid("浏览器分块内容无效"))?;
        if chunk.is_empty() || chunk.len() > CHUNK_BYTES || bytes.len() + chunk.len() > total {
            return Err(invalid("浏览器分块大小无效"));
        }
        bytes.extend(chunk);
        framing::write(
            stream,
            &json!({"v":1,"type":"result.ack","id":ID,"index":index}),
        )
        .await?;
    }
    let end = next(stream).await?;
    if end["type"] != "result.end" || end["session_id"] != session || bytes.len() != total {
        return Err(invalid("浏览器分块结果不完整"));
    }
    Ok(Ok(Some(serde_json::from_slice(&bytes)?)))
}
