//! EaClip 只通过宿主的本机接口接收动作。启动宿主和提交动作是两件事。
mod package;
mod ui;
pub(crate) use package::{installed, prepare, Operation, Prepared};

use omnitrigger_windows::{local_listener_owner, ScriptTarget};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) const ID: &str = "eaclip";
pub(crate) const GROUP: &str = "eaclip/window";
const PORT: u16 = 28965;
const EXE: &str = "cliphost-app.exe";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Verb {
    ClipToggle,
    SearchToggle,
}

impl Verb {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::ClipToggle => "clip-toggle",
            Self::SearchToggle => "search-toggle",
        }
    }
    fn request(self, hwnd: usize) -> Value {
        let line = match self {
            Self::ClipToggle => "clip toggle",
            Self::SearchToggle => "search show_or_hide",
        };
        json!({"line":line,"context":{"targetWindowHandle":hwnd,"isAutomaticRun":false,"triggerType":0}})
    }
}

fn root() -> Result<PathBuf, String> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("未找到本机程序目录。")?)
        .join("Programs")
        .join("ClipHostRust");
    if !crate::plugin_install::local_install_path(&path) {
        return Err("EaClip 需要普通本机目录。".into());
    }
    crate::plugin_install::ensure_plain_ancestors(&path)?;
    Ok(path)
}

fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .new_agent()
}

fn local_url(route: &str) -> String {
    format!("http://127.0.0.1:{PORT}/api/{route}")
}

fn owner(dir: &Path) -> Result<Option<u32>, String> {
    let Some((pid, path)) = local_listener_owner(PORT).map_err(|e| {
        format!("无法核对 EaClip 进程，请确认两个程序在同一 Windows 会话中运行。{e}")
    })?
    else {
        return Ok(None);
    };
    let expected = dir.join(EXE);
    crate::plugin_install::ensure_plain_ancestors(&expected)?;
    if !same_program(&path, &expected) {
        return Err(
            "本机端口已被其他程序或另一份 EaClip 占用，未发送命令。请先退出冲突的实例。".into(),
        );
    }
    Ok(Some(pid))
}

fn same_program(actual: &Path, expected: &Path) -> bool {
    let folded = |component: std::path::Component<'_>| component.as_os_str().to_ascii_lowercase();
    actual
        .components()
        .map(folded)
        .eq(expected.components().map(folded))
}

fn validate_health(data: &Value, pid: u32) -> Result<bool, String> {
    if data["ok"] != true
        || data["service"] != "intellitools-cliphost-tauri"
        || data["apiPort"] != PORT
        || data["processId"] != pid
        || data["isDebugConfiguration"] != false
    {
        return Err("本机服务与已安装的 EaClip 不匹配，已取消连接。".into());
    }
    data["windowRuntimeReady"]
        .as_bool()
        .ok_or_else(|| "EaClip 未返回窗口状态，请更新。".into())
}

struct Host {
    client: ureq::Agent,
    pid: u32,
    dir: PathBuf,
}

impl Host {
    fn ready(&self) -> Result<bool, String> {
        let mut response = self
            .client
            .get(local_url("health"))
            .call()
            .map_err(|_| "无法连接 EaClip 本机接口，请检查其运行状态。")?;
        if response.status() != 200 {
            return Err("EaClip 本机接口未就绪。".into());
        }
        let data: Value = response
            .body_mut()
            .with_config()
            .limit(16 * 1024)
            .read_json()
            .map_err(|_| "EaClip 的状态回执无效。")?;
        validate_health(&data, self.pid)
    }

    fn send(&self, route: &str, body: Value) -> Result<(), String> {
        if owner(&self.dir)? != Some(self.pid) {
            return Err("EaClip 实例已切换，未发送命令。".into());
        }
        // 切换命令非幂等。提交后超时、断连或回执不明均不重发。
        let response = self.client.post(local_url(route)).send_json(body);
        receipt(response)
    }
}

fn receipt(result: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(), String> {
    let unknown = "EaClip 命令结果未知，未重复发送。";
    let mut response = result.map_err(|_| unknown)?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err("EaClip 拒绝本机访问，请检查用户和权限设置。".into()),
        400 => return Err("EaClip 未接受该动作，请检查版本。".into()),
        _ => return Err(unknown.into()),
    }
    let data: Value = response
        .body_mut()
        .with_config()
        .limit(16 * 1024)
        .read_json()
        .map_err(|_| unknown)?;
    if data["ok"] == true {
        Ok(())
    } else {
        Err(unknown.into())
    }
}

fn launch(dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(dir.join(EXE));
    cmd.current_dir(dir)
        .arg("--background")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000);
    cmd.spawn()
        .map(drop)
        .map_err(|e| format!("EaClip 后台启动失败，请检查运行权限。{e}"))
}

fn connect(dir: &Path) -> Result<Host, String> {
    let mut pid = owner(dir)?;
    // 已有宿主可能还在初始化或使用了其它端口。只允许在确实没有实例时冷启动。
    if pid.is_none() && !running()? {
        package::verify_installed(dir)?;
        if owner(dir)?.is_none() && !running()? {
            launch(dir)?;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(pid) = pid {
            let host = Host {
                client: client(),
                pid,
                dir: dir.to_owned(),
            };
            if host.ready()? {
                return Ok(host);
            }
        }
        if Instant::now() >= deadline {
            return Err("EaClip 未及时就绪，请确认本机接口可用，或检查启动授权。".into());
        }
        std::thread::sleep(Duration::from_millis(150));
        pid = owner(dir)?;
    }
}

fn running() -> Result<bool, String> {
    omnitrigger_windows::running_process_names().map(|names| {
        names.iter().any(|name| {
            name.eq_ignore_ascii_case(EXE) || name.eq_ignore_ascii_case("cliphost-gpui.exe")
        })
    })
}

/// 仅用户明确选择更新时请求正常退出。不能确认进程退出就保留旧安装。
fn stop_for_update(dir: &Path) -> Result<bool, String> {
    let Some(pid) = owner(dir)? else {
        return if running()? {
            Err("请等 EaClip 就绪或从托盘退出后再更新。".into())
        } else {
            Ok(false)
        };
    };
    let host = Host {
        client: client(),
        pid,
        dir: dir.to_owned(),
    };
    if !host.ready()? {
        return Err("请等待 EaClip 就绪后再更新。".into());
    }
    host.send(
        "clip/chrome",
        json!({"kind":"mainHostCommand","command":"exit"}),
    )?;
    let deadline = Instant::now() + Duration::from_secs(12);
    while running()? {
        if Instant::now() >= deadline {
            return Err("未确认 EaClip 退出，已保留原安装。".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(true)
}

pub(crate) fn invoke(verb: Verb, target: ScriptTarget) -> Result<(), String> {
    let dir = root()?;
    let host = connect(&dir)?;
    let snapshot = target.snapshot()?;
    let hwnd = if snapshot.process_id == host.pid || snapshot.process_id == std::process::id() {
        0
    } else {
        snapshot.window_handle
    };
    omnitrigger_windows::allow_host_foreground(host.pid);
    host.send("host/verb", verb.request(hwnd))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_program_accepts_windows_separators_but_not_another_install() {
        let expected = Path::new("C:/Programs/ClipHostRust/cliphost-app.exe");
        assert!(same_program(
            Path::new(r"c:\Programs\ClipHostRust\ClipHost-app.exe"),
            expected
        ));
        assert!(!same_program(
            Path::new(r"c:\Other\ClipHostRust\cliphost-app.exe"),
            expected
        ));
    }
    #[test]
    fn health_requires_matching_release_listener_and_window_state() {
        let mut msg = json!({"ok":true,"service":"intellitools-cliphost-tauri","apiPort":PORT,"processId":42,"isDebugConfiguration":false,"processElevated":true,"windowRuntimeReady":true});
        assert!(validate_health(&msg, 42).unwrap());
        assert!(validate_health(&msg, 43).is_err());
        msg["windowRuntimeReady"] = false.into();
        assert!(!validate_health(&msg, 42).unwrap());
        msg["service"] = "other".into();
        assert!(validate_health(&msg, 42).is_err());
    }
    #[test]
    fn sends_only_known_verbs_and_original_handle() {
        assert_eq!(
            Verb::ClipToggle.request(77),
            json!({"line":"clip toggle","context":{"targetWindowHandle":77,"isAutomaticRun":false,"triggerType":0}})
        );
        assert_eq!(
            Verb::SearchToggle.request(88)["line"],
            "search show_or_hide"
        );
    }

    #[test]
    fn receipt_requires_acceptance_and_never_follows_redirects() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        for (status, body, ok) in [
            (200, r#"{"ok":true}"#, true),
            (200, r#"{"ok":false}"#, false),
            (403, "{}", false),
            (307, "{}", false),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let url = format!("http://{}/api/host/verb", listener.local_addr().unwrap());
            let pending = url.clone();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut request = Vec::new();
                let mut buf = [0; 2048];
                while !request.ends_with(b"}") {
                    let n = stream.read(&mut buf).unwrap();
                    assert!(n > 0 && request.len() < 8192);
                    request.extend_from_slice(&buf[..n]);
                }
                let text = std::str::from_utf8(&request).unwrap();
                assert!(text.starts_with("POST /api/host/verb "));
                let sent: Value =
                    serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap();
                assert_eq!(sent, Verb::ClipToggle.request(56));
                write!(stream,"HTTP/1.1 {status} Test\r\nLocation: {pending}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
                drop(stream);
                listener
            });
            let response = client().post(url).send_json(Verb::ClipToggle.request(56));
            assert_eq!(receipt(response).is_ok(), ok);
            let listener = server.join().unwrap();
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }

    #[test]
    #[ignore = "只读探测正在运行的 EaClip，不启动程序或发送动作"]
    fn real_local_health() {
        let dir = root().unwrap();
        let (_, image) = local_listener_owner(PORT).unwrap().unwrap();
        assert!(
            same_program(&image, &dir.join(EXE)),
            "安装路径不匹配：{}",
            image.display()
        );
        assert!(running().unwrap());
        package::verify_installed(&dir).unwrap();
        let pid = owner(&dir).unwrap().unwrap();
        let host = Host {
            pid,
            dir,
            client: client(),
        };
        assert!(host.ready().unwrap());
        // 发送空请求，验证普通权限客户端可到达命令路由。缺失 line 在宿主派发前被拒绝。
        let response = host
            .client
            .post(local_url("host/verb"))
            .send_json(json!({}))
            .unwrap();
        assert_eq!(response.status(), 400);
        assert!(receipt(Ok(response)).unwrap_err().contains("未接受"));
    }
}
