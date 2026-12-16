//! 仅在本机登录期间持有随机回环端口。由账号后台任务接收，不创建常驻线程。
use super::api::Error;
use omnitrigger_sync::{desktop_callback_path, valid_login_code, DesktopGrant};
use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) struct Loopback {
    listener: TcpListener,
    pair: Uuid,
    host: String,
}

impl Loopback {
    pub(super) fn new(listener: TcpListener, pair: Uuid, port: u16) -> Self {
        Self {
            listener,
            pair,
            host: format!("127.0.0.1:{port}"),
        }
    }

    pub(super) fn receive(&self) -> Result<Option<(TcpStream, DesktopGrant)>, Error> {
        let mut stream = match self.listener.accept() {
            Ok((stream, address)) if address.ip().is_loopback() => stream,
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(_) => return Err(Error::LocalCallback),
        };
        // 浏览器预连接、网站图标和无关请求都不消耗当前授权。
        let Ok(Some(code)) = self.read_code(&mut stream) else {
            return Ok(None);
        };
        Ok(Some((
            stream,
            DesktopGrant {
                pair: self.pair,
                code,
            },
        )))
    }

    fn read_code(&self, stream: &mut TcpStream) -> io::Result<Option<String>> {
        stream.set_nonblocking(false)?;
        let mut bytes = [0; 16384];
        let mut size = 0;
        let deadline = Instant::now() + Duration::from_millis(800);
        while size < bytes.len() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            stream.set_read_timeout(Some(remaining))?;
            let count = stream.read(&mut bytes[size..])?;
            if count == 0 {
                break;
            }
            size += count;
            let mut headers = [httparse::EMPTY_HEADER; 64];
            let mut request = httparse::Request::new(&mut headers);
            match request.parse(&bytes[..size]) {
                Ok(httparse::Status::Partial) => continue,
                Ok(httparse::Status::Complete(_)) => return Ok(self.code(&request)),
                Err(_) => break,
            }
        }
        Ok(None)
    }

    fn code(&self, request: &httparse::Request<'_, '_>) -> Option<String> {
        let mut hosts = request
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case("host"));
        if request.method != Some("GET")
            || hosts.next()?.value != self.host.as_bytes()
            || hosts.next().is_some()
        {
            return None;
        }
        let (path, code) = request.path?.split_once("?code=")?;
        (path == desktop_callback_path(self.pair) && valid_login_code(code))
            .then(|| code.to_owned())
    }
}

/// 只在凭据和本机记录都保存后报告成功。页面不回显任何请求内容。
pub(super) fn respond(mut stream: TcpStream, success: bool) {
    let (status, title, message) = if success {
        (
            "200 OK",
            "登录成功",
            "已连接 OmniTrigger。可以关闭此页，返回应用。",
        )
    } else {
        (
            "400 Bad Request",
            "登录未完成",
            "请回到 OmniTrigger 重新登录。",
        )
    };
    let body = format!(
        r#"<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title} · OmniTrigger</title>
<style>html{{color-scheme:light dark}}body{{margin:16vh auto;max-width:24rem;padding:0 2rem;font:16px/1.6 system-ui}}h1{{font-size:26px}}p{{opacity:.8}}</style>
<main><strong>OmniTrigger</strong><h1>{title}</h1><p>{message}</p></main></html>"#
    );
    if stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .is_ok()
    {
        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\nConnection: close\r\n\r\n{body}", body.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_registered_callback_and_one_code_are_accepted() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let pair = Uuid::new_v4();
        let callback = Loopback::new(listener, pair, addr.port());
        let code = "a".repeat(43);
        let path = format!("/omnitrigger/login/{pair}?code={code}");
        let send = |req: &str, host: &str| {
            let mut client = TcpStream::connect(addr).unwrap();
            write!(client, "{req} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
            client
        };
        assert!(callback.receive().unwrap().is_none());
        let host = addr.to_string();
        let host = host.as_str();
        for (req, authority) in [
            (format!("POST {path}"), host),
            (format!("GET {path}"), "untrusted.example"),
            (format!("GET {path}&code={code}"), host),
            (
                format!("GET /omnitrigger/login/{}?code={code}", Uuid::new_v4()),
                host,
            ),
            ("GET /favicon.ico".to_owned(), host),
        ] {
            let _client = send(&req, authority);
            assert!(callback.receive().unwrap().is_none());
        }
        let mut client = send(&format!("GET {path}"), host);
        let (stream, grant) = callback.receive().unwrap().unwrap();
        assert_eq!(grant.pair, pair);
        assert_eq!(grant.code, code);
        respond(stream, true);
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.contains("登录成功"));
        assert!(!response.contains(&code));
        assert!(!response.contains("<form"));
    }
}
