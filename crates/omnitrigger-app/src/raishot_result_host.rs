//! 普通 Script/Node 的 RaiShot 文件结果入口；复用原包定位和 owned Job 采集。
use omnitrigger_actions::{ActionError, CancellationToken, NativeHost};
use serde::Deserialize;
#[cfg(windows)]
use serde_json::json;
use serde_json::Value;
use std::{path::PathBuf, sync::Arc, time::Instant};

#[path = "raishot_owned_png.rs"]
mod owned;
#[path = "raishot_result_protocol.rs"]
#[cfg_attr(not(windows), allow(dead_code))]
mod protocol;

const CAPTURE: &str = "raishot.capture_result";
const RELEASE: &str = "raishot.release_result";
fn fault(method: &str, code: &str, effect: &str) -> ActionError {
    let mut error = ActionError::new(code, "截图文件结果未获确认；请检查错误代码，不会自动重试。");
    error.method = Some(method.into());
    error.effect_state = Some(effect.into());
    error
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureRequest {
    timeout_ms: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseRequest {
    request_id: String,
}

pub struct Store {
    #[cfg(all(test, windows))]
    test_port: Option<Arc<dyn LaunchPort>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    config: PathBuf,
    #[cfg(windows)]
    sessions: std::sync::Mutex<Sessions>,
}
#[cfg(windows)]
struct Entry {
    session: Option<owned::Session>,
    quarantined: bool,
}
#[cfg(windows)]
const RECENT_EMPTY_LIMIT: usize = 32;

#[cfg(windows)]
#[derive(Default)]
struct Sessions {
    active: std::collections::BTreeMap<String, Entry>,
    // 兼容取消后仍显式释放的调用者。只记 ID，不保留目录、句柄或删除权限。
    recent_empty: std::collections::VecDeque<String>,
}

impl Store {
    /// 构造不读写文件；由应用显式共享同一实例，引用在本次应用进程内有效。
    pub fn new(config: PathBuf) -> Self {
        Self {
            config,
            #[cfg(all(test, windows))]
            test_port: None,
            #[cfg(windows)]
            sessions: std::sync::Mutex::new(Sessions::default()),
        }
    }
    fn execute(
        &self,
        method: &str,
        params: Value,
        cancellation: &CancellationToken,
        deadline: Option<Instant>,
    ) -> Result<Value, ActionError> {
        if method == CAPTURE {
            let request: CaptureRequest = serde_json::from_value(params)
                .map_err(|_| fault(method, "invalid_input", "not_started"))?;
            if !(1..=30_000).contains(&request.timeout_ms) {
                return Err(fault(method, "invalid_input", "not_started"));
            }
            #[cfg(windows)]
            {
                self.capture(request.timeout_ms, cancellation, deadline)
            }
            #[cfg(not(windows))]
            {
                let _ = (request, cancellation, deadline);
                Err(fault(method, "unsupported_platform", "not_started"))
            }
        } else {
            let request: ReleaseRequest = serde_json::from_value(params)
                .map_err(|_| fault(method, "invalid_input", "not_started"))?;
            if !protocol::hex(&request.request_id, 32) {
                return Err(fault(method, "invalid_input", "not_started"));
            }
            #[cfg(windows)]
            {
                self.release(&request.request_id, cancellation, deadline)
            }
            #[cfg(not(windows))]
            {
                let _ = (request, cancellation, deadline);
                Err(fault(method, "unsupported_platform", "not_started"))
            }
        }
    }
}

#[cfg(windows)]
fn check(cancellation: &CancellationToken, end: Instant) -> Result<(), &'static str> {
    if cancellation.is_cancelled() {
        Err("cancelled")
    } else if Instant::now() >= end {
        Err("timeout")
    } else {
        Ok(())
    }
}
#[cfg(windows)]
fn milliseconds(end: Instant) -> Result<u64, &'static str> {
    u64::try_from(end.saturating_duration_since(Instant::now()).as_millis())
        .ok()
        .filter(|n| *n > 0)
        .ok_or("timeout")
}

// 仅定位与既有采集调用形成端口；生产仍使用同一定位器和 owned Job，无新执行器。
#[cfg(windows)]
trait LaunchPort: Send + Sync {
    fn locate(&self, config: &std::path::Path) -> Result<PathBuf, &'static str>;
    fn capture(
        &self,
        program: &str,
        args: &[String],
        options: &omnitrigger_windows::ProcessCaptureOptions,
        control: &mut dyn FnMut() -> omnitrigger_windows::ProcessCaptureControl,
    ) -> Result<omnitrigger_windows::ProcessCaptureResult, omnitrigger_windows::ProcessCaptureFailure>;
}
#[cfg(windows)]
struct OriginalLaunchPort;
#[cfg(windows)]
impl LaunchPort for OriginalLaunchPort {
    fn locate(&self, config: &std::path::Path) -> Result<PathBuf, &'static str> {
        crate::plugin_install::capture_result_program(config).map_err(|_| "raishot_unavailable")
    }
    fn capture(
        &self,
        program: &str,
        args: &[String],
        options: &omnitrigger_windows::ProcessCaptureOptions,
        control: &mut dyn FnMut() -> omnitrigger_windows::ProcessCaptureControl,
    ) -> Result<omnitrigger_windows::ProcessCaptureResult, omnitrigger_windows::ProcessCaptureFailure>
    {
        omnitrigger_windows::capture_process_if(program, args, options, control)
    }
}

#[cfg(windows)]
impl Store {
    fn capture(
        &self,
        timeout_ms: u64,
        cancellation: &CancellationToken,
        deadline: Option<Instant>,
    ) -> Result<Value, ActionError> {
        #[cfg(test)]
        if let Some(port) = self.test_port.as_deref() {
            return self.capture_with_port(timeout_ms, cancellation, deadline, port);
        }
        self.capture_with_port(timeout_ms, cancellation, deadline, &OriginalLaunchPort)
    }
    fn capture_with_port(
        &self,
        timeout_ms: u64,
        cancellation: &CancellationToken,
        deadline: Option<Instant>,
        port: &dyn LaunchPort,
    ) -> Result<Value, ActionError> {
        use omnitrigger_windows::{
            ProcessCaptureControl as Control, ProcessCaptureOptions as Options,
        };
        use std::{
            sync::atomic::{AtomicU32, Ordering},
            time::{Duration, SystemTime, UNIX_EPOCH},
        };
        let own_end = Instant::now() + Duration::from_millis(timeout_ms);
        let end = deadline.map_or(own_end, |outer| outer.min(own_end));
        let before = |code| fault(CAPTURE, code, "not_started");
        check(cancellation, end).map_err(before)?;
        let cli = port.locate(&self.config).map_err(before)?;
        // 原程序钉住方式和真实 PNG 验证器均不通过测试端口替换。
        let _program_guard = owned::pin_program(&cli).map_err(before)?;
        let program = cli.to_str().ok_or_else(|| before("raishot_unavailable"))?;
        let cwd = cli
            .parent()
            .and_then(|p| p.to_str())
            .ok_or_else(|| before("raishot_unavailable"))?;
        let mut control = || match check(cancellation, end) {
            Ok(()) => Control::Continue,
            Err("cancelled") => Control::Cancelled,
            Err(_) => Control::Deadline,
        };
        let probe = port.capture(
            program,
            &["--capture-result-capabilities".into()],
            &Options {
                timeout_ms: milliseconds(end).map_err(before)?.min(3000),
                allow_non_zero: true,
                cwd: Some(cwd.into()),
            },
            &mut control,
        );
        check(cancellation, end).map_err(before)?;
        let probe = probe.map_err(|_| before("capture_result_unsupported"))?;
        protocol::capabilities(probe.code, &probe.stdout).map_err(before)?;
        // 没有新能力就止步于此，不尝试 --capture-copy-json、resident.region 或第二执行器。
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let sequence = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| before("capture_session_limit"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| before("process_clock_error"))?;
        let millis = u64::try_from(now.as_millis()).map_err(|_| before("process_clock_error"))?;
        let id = format!("{millis:016x}{:08x}{sequence:08x}", std::process::id());
        let root = self
            .config
            .parent()
            .ok_or_else(|| before("capture_owned_file_unavailable"))?
            .join("raishot-results");
        {
            let mut entries = self
                .sessions
                .lock()
                .map_err(|_| before("capture_store_unavailable"))?;
            if entries.active.len() >= 16 {
                return Err(before("capture_session_limit"));
            }
            if entries
                .active
                .values()
                .any(|entry| entry.session.is_none() || entry.quarantined)
            {
                return Err(before("capture_result_busy"));
            }
            entries.active.insert(
                id.clone(),
                Entry {
                    session: None,
                    quarantined: false,
                },
            );
        }
        let mut session = match owned::Session::create(&root, &id) {
            Ok(session) => session,
            Err(code) => {
                if let Ok(mut entries) = self.sessions.lock() {
                    entries.active.remove(&id);
                }
                return Err(before(code));
            }
        };
        let mut quarantined = false;
        let mut capture_submitted = false;
        let mut reported_not_started = false;
        let outcome = (|| -> Result<Value, &'static str> {
            check(cancellation, end)?;
            let left = milliseconds(end)?;
            let unix_deadline = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|now| u64::try_from(now.as_millis()).ok())
                .and_then(|now| now.checked_add(left))
                .ok_or("process_clock_error")?;
            let directory = session
                .directory
                .to_str()
                .ok_or("capture_owned_file_unavailable")?;
            let args = vec![
                "--capture-result-json".into(),
                "--request-id".into(),
                id.clone(),
                "--session-dir".into(),
                directory.into(),
                "--deadline-ms".into(),
                unix_deadline.to_string(),
            ];
            capture_submitted = true;
            let captured = match port.capture(
                program,
                &args,
                &Options {
                    timeout_ms: left,
                    allow_non_zero: true,
                    cwd: Some(cwd.into()),
                },
                &mut control,
            ) {
                Ok(value) => value,
                Err(failure) => {
                    quarantined = failure.code == "process_cleanup_failed";
                    capture_submitted = failure.effect_state != "not_started";
                    return Err(failure.code);
                }
            };
            check(cancellation, end)?;
            let receipt = protocol::terminal(&id, captured.code, &captured.stdout)?;
            if receipt.status != "completed" {
                reported_not_started = receipt.image_effect_state == "not_started";
                return Ok(result(
                    &id,
                    &receipt.status,
                    receipt.error_code.as_deref(),
                    &receipt.image_effect_state,
                    None,
                    None,
                ));
            }
            let image = receipt.image.as_ref().ok_or("capture_result_unconfirmed")?;
            session.verify(image, &mut || check(cancellation, end))?;
            check(cancellation, end)?;
            Ok(result(
                &id,
                "completed",
                None,
                "confirmed",
                Some(json!({
                    "path":session.path(),"fileName":"image.png","format":"png","width":image.width,"height":image.height,
                    "byteLength":image.byte_length,"sha256":image.sha256
                })),
                receipt.warning_code.as_deref(),
            ))
        })();
        let value = match outcome {
            Ok(value) => value,
            Err(code) => result(
                &id,
                if code == "cancelled" {
                    "cancelled"
                } else {
                    "failed"
                },
                Some(code),
                if capture_submitted {
                    "unknown"
                } else {
                    "not_started"
                },
                None,
                None,
            ),
        };
        // 未能确认进程清理时仍隔离会话。取消和失败都不能仅凭没有图片回执归还名额。
        let mut entries = self
            .sessions
            .lock()
            .map_err(|_| fault(CAPTURE, "capture_store_unavailable", "unknown"))?;
        // 发布注册表可能等待另一次显式释放；返回前再次核对同一单调期限。
        let empty =
            !quarantined && (!capture_submitted || reported_not_started) && session.image_absent();
        let final_check = check(cancellation, end);
        if empty && (!capture_submitted || final_check.is_ok()) {
            entries.active.remove(&id);
            if entries.recent_empty.len() >= RECENT_EMPTY_LIMIT {
                entries.recent_empty.pop_front();
            }
            entries.recent_empty.push_back(id);
        } else {
            entries.active.insert(
                id,
                Entry {
                    session: Some(session),
                    quarantined,
                },
            );
        }
        if let Err(code) = final_check {
            let request_id = value["requestId"]
                .as_str()
                .ok_or_else(|| fault(CAPTURE, "capture_store_unavailable", "unknown"))?;
            return Ok(result(
                request_id,
                if code == "cancelled" {
                    "cancelled"
                } else {
                    "failed"
                },
                Some(code),
                if capture_submitted {
                    "unknown"
                } else {
                    "not_started"
                },
                None,
                None,
            ));
        }
        Ok(value)
    }
    fn release(
        &self,
        id: &str,
        cancellation: &CancellationToken,
        deadline: Option<Instant>,
    ) -> Result<Value, ActionError> {
        let end =
            deadline.unwrap_or_else(|| Instant::now() + std::time::Duration::from_millis(2000));
        check(cancellation, end).map_err(|code| fault(RELEASE, code, "not_started"))?;
        let mut entries = self
            .sessions
            .lock()
            .map_err(|_| fault(RELEASE, "capture_store_unavailable", "not_started"))?;
        check(cancellation, end).map_err(|code| fault(RELEASE, code, "not_started"))?;
        let released = || {
            Ok(
                json!({"released":true,"requestId":id,"scope":"owned_png_file","sessionDirectoryRetained":true}),
            )
        };
        if let Some(index) = entries.recent_empty.iter().position(|recent| recent == id) {
            entries.recent_empty.remove(index);
            return released();
        }
        let entry = entries
            .active
            .get_mut(id)
            .ok_or_else(|| fault(RELEASE, "capture_result_missing", "not_started"))?;
        if entry.quarantined || entry.session.is_none() {
            return Err(fault(RELEASE, "capture_result_busy", "not_started"));
        }
        entry
            .session
            .as_mut()
            .ok_or_else(|| fault(RELEASE, "capture_result_busy", "not_started"))?
            .release_image(&mut || check(cancellation, end))
            .map_err(|code| {
                fault(
                    RELEASE,
                    code,
                    if matches!(code, "cancelled" | "timeout") {
                        "not_started"
                    } else {
                        "unknown"
                    },
                )
            })?;
        entries.active.remove(id);
        released()
    }
}
#[cfg(windows)]
fn result(
    id: &str,
    status: &str,
    error: Option<&str>,
    effect: &str,
    image: Option<Value>,
    warning: Option<&str>,
) -> Value {
    json!({"status":status,"requestId":id,"completionScope":"png_file_only","image":image,
        "errorCode":error,"imageEffectState":effect,"artifactVerified":status=="completed",
        "automaticClipboardWritten":false,"automaticHistoryAdded":false,"sourceBusinessComplete":false,
        "sourceAutoAdsorbVerified":false,"retention":"caller_owned_until_explicit_release",
        "warningCode":warning,"retryAllowed":false})
}
pub struct WithRaiShotResult<H> {
    inner: H,
    store: Arc<Store>,
}
impl<H> WithRaiShotResult<H> {
    pub fn new(inner: H, store: Arc<Store>) -> Self {
        Self { inner, store }
    }
}
impl<H: NativeHost> NativeHost for WithRaiShotResult<H> {
    fn browser_session_binding_available(&self) -> bool {
        self.inner.browser_session_binding_available()
    }

    fn create_owned_left_input(
        &self,
        owner: omnitrigger_actions::owned_mouse::OwnedInputOwner,
    ) -> Result<std::sync::Arc<omnitrigger_actions::owned_mouse::OwnedLeftSession>, ActionError>
    {
        self.inner.create_owned_left_input(owner)
    }

    fn native_context_available(&self) -> bool {
        self.inner.native_context_available()
    }

    fn call(
        &self,
        method: &str,
        params: Value,
        cancellation: &CancellationToken,
    ) -> Result<Value, ActionError> {
        if matches!(method, CAPTURE | RELEASE) {
            self.store.execute(method, params, cancellation, None)
        } else {
            self.inner.call(method, params, cancellation)
        }
    }
    fn call_with_deadline(
        &self,
        method: &str,
        params: Value,
        cancellation: &CancellationToken,
        deadline: Instant,
    ) -> Result<Value, ActionError> {
        if matches!(method, CAPTURE | RELEASE) {
            self.store
                .execute(method, params, cancellation, Some(deadline))
        } else {
            self.inner
                .call_with_deadline(method, params, cancellation, deadline)
        }
    }
}

#[cfg(all(test, windows))]
#[path = "raishot_result_service_tests.rs"]
mod service_tests;

#[cfg(all(test, windows))]
mod empty_session_tests {
    use super::*;
    use omnitrigger_windows::{
        ProcessCaptureControl as Control, ProcessCaptureFailure as Failure,
        ProcessCaptureOptions as Options, ProcessCaptureResult as Captured,
    };
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write, path::Path};

    // 仅模拟启动端口。请求 ID、会话目录、文件句柄、校验与释放均由实际 Store 处理。
    enum Port<'a> {
        Cancel,
        Failed,
        Uncertain,
        Occupied,
        Invalid,
        Complete,
        Late(&'a CancellationToken),
        Quarantined,
    }

    impl LaunchPort for Port<'_> {
        fn locate(&self, config: &Path) -> Result<PathBuf, &'static str> {
            Ok(config.to_owned())
        }

        fn capture(
            &self,
            _: &str,
            args: &[String],
            _: &Options,
            _: &mut dyn FnMut() -> Control,
        ) -> Result<Captured, Failure> {
            let reply = |code, value: Value| {
                Ok(Captured {
                    code,
                    stdout: value.to_string(),
                    stderr: String::new(),
                })
            };
            if args[0] == "--capture-result-capabilities" {
                return reply(
                    0,
                    json!({
                        "protocol":"raishot.capture-result-json","version":1,
                        "command":"--capture-result-json","in_process":true,"max_lifetime_ms":30000,
                        "max_png_bytes":67108864,"max_pixels":32000000,"image_transport":"owned_png_file"
                    }),
                );
            }
            assert_eq!(args[0], "--capture-result-json");
            let mut receipt = json!({
                "protocol":"raishot.capture-result-json","version":1,"request_id":args[2],
                "completion_scope":"png_file_only","status":"cancelled","image":null,
                "error_code":"user_cancelled","image_effect_state":"not_started",
                "automatic_clipboard_written":false,"automatic_history_added":false,
                "source_auto_adsorb_verified":false,"retention":"caller_owned_until_explicit_release",
                "warning_code":null
            });
            let path = Path::new(&args[4]).join("image.png");
            match self {
                Self::Cancel => {}
                Self::Failed => {
                    receipt["status"] = json!("failed");
                    receipt["error_code"] = json!("capture_failed");
                }
                Self::Uncertain => receipt["image_effect_state"] = json!("unknown"),
                Self::Invalid => receipt["request_id"] = json!("bad"),
                Self::Occupied => create_file(&path, b"unverified"),
                Self::Complete | Self::Late(_) => {
                    let png: &[u8] = &[
                        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1,
                        0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84,
                        120, 156, 99, 16, 84, 50, 254, 15, 0, 2, 20, 1, 102, 4, 224, 222, 127, 0,
                        0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
                    ];
                    create_file(&path, png);
                    receipt["status"] = json!("completed");
                    receipt["error_code"] = Value::Null;
                    receipt["image_effect_state"] = json!("confirmed");
                    receipt["image"] = json!({
                        "file_name":"image.png","format":"png","width":1,"height":1,
                        "byte_length":png.len().to_string(),"sha256":format!("{:x}", Sha256::digest(png))
                    });
                    if let Self::Late(token) = self {
                        token.cancel();
                    }
                    return reply(0, receipt);
                }
                Self::Quarantined => {
                    return Err(Failure {
                        code: "process_cleanup_failed",
                        message: "未能确认清理",
                        effect_state: "not_started",
                    });
                }
            }
            reply(1, receipt)
        }
    }

    fn create_file(path: &Path, bytes: &[u8]) {
        fs::File::create_new(path)
            .unwrap()
            .write_all(bytes)
            .unwrap();
    }

    fn fixture() -> (tempfile::TempDir, Store) {
        let parent = std::env::temp_dir();
        crate::plugin_install::ensure_plain_ancestors(&parent).unwrap();
        let root = tempfile::tempdir_in(parent).unwrap();
        let program = root.path().join("fake.exe");
        create_file(&program, b"not an executable");
        (root, Store::new(program))
    }

    fn png(root: &tempfile::TempDir, id: &str) -> PathBuf {
        root.path()
            .join("raishot-results")
            .join(format!("capture-{id}"))
            .join("image.png")
    }

    #[test]
    fn cancelled_sessions_return_capacity_and_legacy_release_never_reopens_png() {
        let (root, store) = fixture();
        let token = CancellationToken::new();
        let mut ids = Vec::new();
        for _ in 0..=RECENT_EMPTY_LIMIT {
            let r = store
                .capture_with_port(30_000, &token, None, &Port::Cancel)
                .unwrap();
            assert_eq!(r["status"], "cancelled");
            ids.push(r["requestId"].as_str().unwrap().to_owned());
        }
        let r = store
            .capture_with_port(30_000, &token, None, &Port::Failed)
            .unwrap();
        assert_eq!(r["status"], "failed");
        let entries = store.sessions.lock().unwrap();
        assert!(entries.active.is_empty());
        assert_eq!(entries.recent_empty.len(), RECENT_EMPTY_LIMIT);
        drop(entries);
        assert_eq!(
            store.release(&ids[0], &token, None).unwrap_err().code,
            "capture_result_missing"
        );
        let id = &ids[16];
        let path = png(&root, id);
        create_file(&path, b"late file");
        assert_eq!(
            store.release(id, &token, None).unwrap(),
            json!({"released":true,"requestId":id,"scope":"owned_png_file","sessionDirectoryRetained":true})
        );
        assert_eq!(fs::read(path).unwrap(), b"late file");
        assert_eq!(
            store.release(id, &token, None).unwrap_err().code,
            "capture_result_missing"
        );
    }

    #[test]
    fn uncertain_verified_quarantined_and_late_files_stay_registered() {
        let (root, store) = fixture();
        let token = CancellationToken::new();
        let late = CancellationToken::new();
        for (port, control, effect) in [
            (Port::Uncertain, &token, "unknown"),
            (Port::Invalid, &token, "unknown"),
            (Port::Occupied, &token, "not_started"),
            (Port::Complete, &token, "confirmed"),
            (Port::Late(&late), &late, "unknown"),
            (Port::Quarantined, &token, "not_started"),
        ] {
            let r = store
                .capture_with_port(30_000, control, None, &port)
                .unwrap();
            let id = r["requestId"].as_str().unwrap();
            assert_eq!(r["imageEffectState"], effect);
            let entries = store.sessions.lock().unwrap();
            assert!(entries.recent_empty.is_empty());
            let entry = entries.active.get(id).unwrap();
            assert_eq!(entry.quarantined, matches!(port, Port::Quarantined));
            assert!(entry.session.is_some());
            drop(entries);
            if matches!(port, Port::Occupied | Port::Late(_) | Port::Complete) {
                assert!(png(&root, id).is_file());
            }
        }
        assert_eq!(
            store
                .capture_with_port(30_000, &token, None, &Port::Cancel)
                .unwrap_err()
                .code,
            "capture_result_busy"
        );
    }

    #[test]
    fn unknown_results_still_exhaust_the_active_limit() {
        let (_root, store) = fixture();
        let token = CancellationToken::new();
        for _ in 0..16 {
            store
                .capture_with_port(30_000, &token, None, &Port::Uncertain)
                .unwrap();
        }
        assert_eq!(
            store
                .capture_with_port(30_000, &token, None, &Port::Cancel)
                .unwrap_err()
                .code,
            "capture_session_limit"
        );
    }
}
