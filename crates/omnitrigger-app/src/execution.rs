//! 外部命令与快捷键的应用层执行边界，不参与 Hook 或核心匹配。
use crate::external_action::ExternalAction;
use crate::shortcut::ShortcutAction;
use crate::window_action::WindowAction;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const CAPACITY: usize = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandAction {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
}

impl CommandAction {
    /// 只识别安装版的无数据目录参数组合。显式指定端点、测试库或其他子命令时沿用原命令。
    pub fn is_default_eaclip_search(&self) -> bool {
        use std::{ffi::OsStr, path::Path};

        let exe = Path::new(&self.program);
        if !exe.is_absolute()
            || !exe
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(OsStr::new("eaclip-cli.exe")))
            || self.validate().is_err()
        {
            return false;
        }
        let expected_host = exe.with_file_name("cliphost-gpui.exe");
        let mut args = self.args.iter();
        let (mut search, mut host, mut json) = (false, false, false);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "search-toggle" if !search => search = true,
                "--json" if !json => json = true,
                "--host" if !host => {
                    let Some(path) = args.next() else {
                        return false;
                    };
                    let folded =
                        |part: std::path::Component<'_>| part.as_os_str().to_ascii_lowercase();
                    if !expected_host
                        .components()
                        .map(folded)
                        .eq(Path::new(path).components().map(folded))
                    {
                        return false;
                    }
                    host = true;
                }
                _ => return false,
            }
        }
        search && host
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.program.trim().is_empty() {
            return Err("请填写要执行的程序。".into());
        }
        if self.args.len() > 128 {
            return Err("命令参数不能超过 128 项。".into());
        }
        if self
            .working_directory
            .as_ref()
            .is_some_and(|path| path.trim().is_empty())
        {
            return Err("工作目录不能为空；无需指定时请省略该项。".into());
        }
        let fields = std::iter::once(self.program.as_str())
            .chain(self.args.iter().map(String::as_str))
            .chain(self.working_directory.as_deref());
        let mut size = 0usize;
        for field in fields {
            if field.contains('\0') {
                return Err("程序、参数和工作目录不能包含空字符。".into());
            }
            size = size.saturating_add(field.len());
        }
        if size > 64 * 1024 {
            return Err("命令配置不能超过 64 KiB。".into());
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ExecutionEvent {
    /// 产生调用的绑定；一次绑定可以在先前终态被读取后再次调用。
    pub id: u64,
    pub invocation_id: u64,
    pub outcome: ExecutionOutcome,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExecutionOutcome {
    HostReply(Result<&'static str, String>),
    ShortcutSent,
    WindowApplied,
    /// 独立 GUI 的终态只确认已创建进程，窗口是否已就绪由外部程序管理。
    Launched {
        pid: u32,
    },
    Started {
        pid: u32,
    },
    /// 只描述进程退出状态，不代表插件的业务操作已完成。
    Finished {
        code: Option<i32>,
        success: bool,
    },
    Failed {
        message: String,
    },
    /// 进程仍可能运行；这不是终态，不能释放绑定或插件组配额。
    Unknown {
        message: String,
    },
}

/// 值快照只在Hook外构造，保留原目标身份与完整按键/进程时序；无Clone重发接口。
pub struct PreparedShortcut {
    shortcut: ShortcutAction,
    target: omnitrigger_windows::ScriptTarget,
}
impl PreparedShortcut {
    pub fn capture(
        shortcut: ShortcutAction,
        target: omnitrigger_windows::ShortcutTarget,
    ) -> Result<Self, String> {
        shortcut.validate()?;
        Ok(Self {
            shortcut,
            target: omnitrigger_windows::ScriptTarget::capture(target)?,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutCancelState {
    Requested,
    AlreadyRequested,
    NotFound,
    Unsupported,
}

fn shortcut_guard(stopping: &AtomicBool, cancellation: &AtomicBool) -> Result<(), String> {
    if stopping.load(Ordering::Acquire) {
        Err("程序正在退出，已停止后续输入。".into())
    } else if cancellation.load(Ordering::Acquire) {
        Err("该次快捷键已请求取消；已发送输入不会撤销。".into())
    } else {
        Ok(())
    }
}

struct Request {
    shortcut_cancellation: Option<Arc<AtomicBool>>,
    id: u64,
    invocation_id: u64,
    action: ExecutableAction,
}

enum ExecutableAction {
    Host(
        &'static str,
        Box<dyn FnOnce() -> Result<&'static str, String> + Send>,
    ),
    Command(CommandAction),
    Launch(CommandAction),
    GuardedCommand(CommandAction, omnitrigger_windows::ShortcutTarget),
    Shortcut(Box<dyn FnOnce() -> Result<(), String> + Send>),
    Window(Box<dyn FnOnce() -> Result<(), String> + Send>),
}

struct Running {
    id: u64,
    invocation_id: u64,
    child: Child,
    unknown_notified: bool,
}

struct Reservation {
    shortcut_cancellation: Option<Arc<AtomicBool>>,
    binding_id: u64,
    group: Option<String>,
    shortcut: bool,
}

struct Reservations {
    next_id: u64,
    entries: HashMap<u64, Reservation>,
}

/// 无论工作线程正常结束还是 panic，都停止后续接纳；已有配额保留其未知状态。
struct StopOnExit(Arc<AtomicBool>);

impl Drop for StopOnExit {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub struct CommandExecutor {
    requests: SyncSender<Request>,
    events: Receiver<ExecutionEvent>,
    /// 终态被 UI 读取后才释放配额，保证结果积压同样有界。
    reserved: Mutex<Reservations>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    startup_error: Option<String>,
}

impl CommandExecutor {
    pub fn new() -> Self {
        Self::with_worker_name("omnitrigger-commands")
    }

    pub fn shortcuts() -> Self {
        Self::with_worker_name("omnitrigger-shortcuts")
    }

    fn with_worker_name(name: &'static str) -> Self {
        let (requests_tx, requests_rx) = mpsc::sync_channel(CAPACITY);
        // 每个配额最多产生 Started + 一次 Unknown + 终态，不因 UI 未轮询而阻塞。
        let (events_tx, events_rx) = mpsc::sync_channel(CAPACITY * 3);
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stop = stopping.clone();
        let (worker, startup_error) =
            match thread::Builder::new().name(name.into()).spawn(move || {
                let _exit = StopOnExit(worker_stop.clone());
                run(requests_rx, events_tx, worker_stop);
            }) {
                Ok(worker) => (Some(worker), None),
                Err(error) => (None, Some(format!("无法启动命令执行线程：{error}"))),
            };
        Self {
            requests: requests_tx,
            events: events_rx,
            reserved: Mutex::new(Reservations {
                next_id: 1,
                entries: HashMap::new(),
            }),
            stopping,
            worker,
            startup_error,
        }
    }

    /// 非阻塞提交；同一绑定及全部绑定的待启动、运行和未读终态共用四个配额。
    pub fn submit(&self, id: u64, command: CommandAction) -> Result<(), String> {
        self.submit_group(id, command, None)
    }

    /// 插件组在所有绑定、面板与测试入口间共享单并发；终态未读取前仍占用配额。
    pub fn submit_group(
        &self,
        id: u64,
        command: CommandAction,
        group: Option<String>,
    ) -> Result<(), String> {
        command.validate()?;
        self.submit_request(id, ExecutableAction::Command(command), group)
    }

    pub fn submit_eaclip(
        &self,
        id: u64,
        verb: crate::eaclip::Verb,
        target: Option<omnitrigger_windows::ShortcutTarget>,
    ) -> Result<(), String> {
        let target = target
            .map(Ok)
            .unwrap_or_else(omnitrigger_windows::capture_shortcut_target)?;
        let original = omnitrigger_windows::ScriptTarget::capture(target)?;
        self.submit_request(
            id,
            ExecutableAction::Host(
                "EaClip",
                Box::new(move || {
                    crate::eaclip::invoke(verb, original).map(|()| "EaClip 已接受窗口命令。")
                }),
            ),
            Some(crate::eaclip::GROUP.into()),
        )
    }

    pub fn submit_plugin(
        &self,
        id: u64,
        plugin: crate::plugins::ResolvedPluginAction,
    ) -> Result<(), String> {
        use crate::plugins::{ProcessCompletion, ResolvedRunner};
        match plugin.runner {
            ResolvedRunner::Skydive => self.submit_request(
                id,
                ExecutableAction::Host(
                    "Skydive",
                    Box::new(|| {
                        crate::skydive::activate().map(|()| "Windows 已接受 Skydive 唤起请求。")
                    }),
                ),
                Some(plugin.group),
            ),
            ResolvedRunner::Process(command, ProcessCompletion::ProcessExit) => {
                self.submit_group(id, command, Some(plugin.group))
            }
            ResolvedRunner::Process(command, ProcessCompletion::ProcessStarted) => {
                command.validate()?;
                self.submit_request(id, ExecutableAction::Launch(command), Some(plugin.group))
            }
        }
    }

    /// 旧API保留；调用方不需要跟踪时丢弃准确回执，不改变发送路径。
    pub fn submit_shortcut(&self, id: u64, shortcut: ShortcutAction) -> Result<(), String> {
        self.submit_shortcut_tracked(id, shortcut).map(|_| ())
    }
    pub fn submit_shortcut_tracked(
        &self,
        id: u64,
        shortcut: ShortcutAction,
    ) -> Result<u64, String> {
        let target = omnitrigger_windows::capture_shortcut_target()?;
        self.submit_shortcut_to_tracked(id, shortcut, target)
    }
    pub fn submit_shortcut_to(
        &self,
        id: u64,
        shortcut: ShortcutAction,
        target: omnitrigger_windows::ShortcutTarget,
    ) -> Result<(), String> {
        self.submit_shortcut_to_tracked(id, shortcut, target)
            .map(|_| ())
    }
    pub fn submit_shortcut_to_tracked(
        &self,
        id: u64,
        shortcut: ShortcutAction,
        target: omnitrigger_windows::ShortcutTarget,
    ) -> Result<u64, String> {
        self.submit_prepared_shortcut_tracked(id, PreparedShortcut::capture(shortcut, target)?)
    }
    /// Prepared在匹配交接点冻结；未来外层显式等待也不能改抓前台或丢失timing。
    pub fn submit_prepared_shortcut_tracked(
        &self,
        id: u64,
        prepared: PreparedShortcut,
    ) -> Result<u64, String> {
        let PreparedShortcut { shortcut, target } = prepared;
        let stopping = self.stopping.clone();
        let cancellation = Arc::new(AtomicBool::new(false));
        let observed = cancellation.clone();
        self.submit_request_tracked(
            id,
            ExecutableAction::Shortcut(Box::new(move || {
                let delay = if shortcut.timing.process_overrides.is_empty() {
                    shortcut.timing.key_down_delay_ms
                } else {
                    shortcut.timing.resolve(&target.info()?.process_name)?
                };
                // 继续使用原平台有序发送与拥有按键释放；取消不是输入撤销。
                target.send_shortcut_timed_if(&shortcut.keys, delay, || {
                    shortcut_guard(&stopping, &observed)
                })
            })),
            None,
            Some(cancellation),
        )
    }
    /// 只设置该调用的取消标记；不删除reservation，不杀PID，不按binding扩大取消。
    pub fn cancel_shortcut(&self, invocation_id: u64) -> Result<ShortcutCancelState, String> {
        let reserved = self
            .reserved
            .lock()
            .map_err(|_| "快捷键取消状态未知，仍保留调用占用。")?;
        let Some(entry) = reserved.entries.get(&invocation_id) else {
            return Ok(ShortcutCancelState::NotFound);
        };
        let Some(flag) = &entry.shortcut_cancellation else {
            return Ok(ShortcutCancelState::Unsupported);
        };
        Ok(if flag.swap(true, Ordering::AcqRel) {
            ShortcutCancelState::AlreadyRequested
        } else {
            ShortcutCancelState::Requested
        })
    }

    pub fn submit_window(&self, id: u64, action: WindowAction) -> Result<(), String> {
        let target = omnitrigger_windows::capture_shortcut_target()?;
        self.submit_window_to(id, action, target)
    }

    pub fn submit_window_to(
        &self,
        id: u64,
        action: WindowAction,
        target: omnitrigger_windows::ShortcutTarget,
    ) -> Result<(), String> {
        self.submit_request(
            id,
            ExecutableAction::Window(Box::new(move || {
                omnitrigger_windows::perform_window_action(target, action.platform_operation())
            })),
            None,
        )
    }

    pub fn submit_external(&self, id: u64, action: ExternalAction) -> Result<(), String> {
        let target = omnitrigger_windows::capture_shortcut_target()?;
        self.submit_external_to(id, action, target)
    }

    pub fn submit_external_to(
        &self,
        id: u64,
        action: ExternalAction,
        target: omnitrigger_windows::ShortcutTarget,
    ) -> Result<(), String> {
        action.validate()?;
        if let Some(reason) = action.unavailable_reason() {
            return Err(reason);
        }
        self.submit_request(
            id,
            ExecutableAction::GuardedCommand(action.command, target),
            Some(format!("external:{}", action.provider.to_lowercase())),
        )
    }

    fn submit_request(
        &self,
        id: u64,
        action: ExecutableAction,
        group: Option<String>,
    ) -> Result<(), String> {
        self.submit_request_tracked(id, action, group, None)
            .map(|_| ())
    }

    fn submit_request_tracked(
        &self,
        id: u64,
        action: ExecutableAction,
        group: Option<String>,
        shortcut_cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<u64, String> {
        if shortcut_cancellation.is_some() && !matches!(&action, ExecutableAction::Shortcut(_)) {
            return Err("按调用取消仅支持快捷键发送。".into());
        }
        if group.as_ref().is_some_and(|group| {
            group.trim().is_empty() || group.len() > 256 || group.contains('\0')
        }) {
            return Err("插件并发组名称无效。".into());
        }
        if let Some(error) = &self.startup_error {
            return Err(error.clone());
        }
        if self.stopping.load(Ordering::Acquire)
            || self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
        {
            return Err("命令执行线程已结束，无法接纳新的调用。".into());
        }
        let shortcut = matches!(
            &action,
            ExecutableAction::Shortcut(_) | ExecutableAction::Window(_)
        );
        let mut reserved = self.reserved.lock().map_err(|_| "命令执行状态不可用。")?;
        if reserved
            .entries
            .values()
            .any(|entry| entry.binding_id == id && (!shortcut || !entry.shortcut))
        {
            return Err("此触发器的上次命令仍在执行或等待处理结果。".into());
        }
        if group.as_ref().is_some_and(|group| {
            reserved
                .entries
                .values()
                .any(|entry| entry.group.as_ref() == Some(group))
        }) {
            return Err("此插件动作仍在执行或等待处理结果，请稍后重试。".into());
        }
        if reserved.entries.len() >= CAPACITY {
            return Err("命令执行队列已满，最多同时处理 4 项。".into());
        }
        let invocation_id = reserved.next_id;
        reserved.next_id = invocation_id.checked_add(1).ok_or("命令调用标识已耗尽。")?;
        reserved.entries.insert(
            invocation_id,
            Reservation {
                shortcut_cancellation: shortcut_cancellation.clone(),
                binding_id: id,
                group,
                shortcut,
            },
        );
        if let Err(error) = self.requests.try_send(Request {
            shortcut_cancellation,
            id,
            invocation_id,
            action,
        }) {
            reserved.entries.remove(&invocation_id);
            return Err(match error {
                mpsc::TrySendError::Full(_) => "命令执行队列已满。".into(),
                mpsc::TrySendError::Disconnected(_) => "命令执行线程已结束。".into(),
            });
        }
        Ok(invocation_id)
    }

    /// 待启动、运行中或终态尚未读取时均返回 true，供界面禁用重复执行入口。
    pub fn is_running(&self, id: u64) -> bool {
        self.reserved.lock().map_or(true, |reserved| {
            reserved
                .entries
                .values()
                .any(|entry| entry.binding_id == id)
        })
    }

    pub fn is_group_running(&self, group: &str) -> bool {
        self.reserved.lock().map_or(true, |reserved| {
            reserved
                .entries
                .values()
                .any(|entry| entry.group.as_deref() == Some(group))
        })
    }

    /// 清单或共享路径只能在整个插件的调用都结束后切换。
    pub fn is_plugin_running(&self, plugin_id: &str) -> bool {
        self.reserved.lock().map_or(true, |reserved| {
            reserved.entries.values().any(|entry| {
                entry
                    .group
                    .as_deref()
                    .and_then(|group| group.split_once('/'))
                    .is_some_and(|(id, _)| id == plugin_id)
            })
        })
    }

    pub fn try_recv(&self) -> Result<ExecutionEvent, TryRecvError> {
        let event = self.events.try_recv().inspect_err(|error| {
            if *error == TryRecvError::Disconnected {
                self.stopping.store(true, Ordering::Release);
            }
        })?;
        if matches!(
            event.outcome,
            ExecutionOutcome::Finished { .. }
                | ExecutionOutcome::HostReply(_)
                | ExecutionOutcome::Launched { .. }
                | ExecutionOutcome::Failed { .. }
                | ExecutionOutcome::ShortcutSent
                | ExecutionOutcome::WindowApplied
        ) {
            if let Ok(mut reserved) = self.reserved.lock() {
                if reserved
                    .entries
                    .get(&event.invocation_id)
                    .is_some_and(|entry| entry.binding_id == event.id)
                {
                    reserved.entries.remove(&event.invocation_id);
                }
            }
        }
        Ok(event)
    }
}

impl Drop for CommandExecutor {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            // CreateProcess 可能正在访问不可用的网络路径；退出 UI 不等待该系统调用。
            // 未结束的 worker 在调用返回后检查 stopping，自行释放其进程句柄。
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

fn spawn_request(action: ExecutableAction) -> std::io::Result<Child> {
    let command = match action {
        ExecutableAction::Command(command) => command,
        ExecutableAction::GuardedCommand(command, target) => {
            if omnitrigger_windows::capture_shortcut_target().ok() != Some(target) {
                return Err(std::io::Error::other("前台窗口已改变，已取消外部动作。"));
            }
            command
        }
        _ => return Err(std::io::Error::other("此操作不是外部进程动作。")),
    };
    spawn(command)
}

fn spawn(command: CommandAction) -> std::io::Result<Child> {
    let mut process = Command::new(command.program);
    process
        .args(command.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(directory) = command.working_directory {
        process.current_dir(directory);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(0x0800_0000); // CREATE_NO_WINDOW，仅隐藏控制台窗口。
    }
    process.spawn()
}

fn run(requests: Receiver<Request>, events: SyncSender<ExecutionEvent>, stopping: Arc<AtomicBool>) {
    let mut running: Vec<Running> = Vec::with_capacity(CAPACITY);
    while !stopping.load(Ordering::Acquire) {
        let first = match requests.recv_timeout(POLL_INTERVAL) {
            Ok(request) => Some(request),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        for request in first.into_iter().chain(requests.try_iter()) {
            if stopping.load(Ordering::Acquire) {
                break;
            }
            let id = request.id;
            let invocation_id = request.invocation_id;
            let outcome = if request
                .shortcut_cancellation
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                ExecutionOutcome::Failed {
                    message: "该次快捷键在执行前已取消。".into(),
                }
            } else {
                match request.action {
                    ExecutableAction::Host(name, invoke) => {
                        // 冷启动可能等待宿主就绪；原有绑定和组配额一直保留至回执被读取。
                        let tx = events.clone();
                        match thread::Builder::new()
                            .name(format!("omnitrigger-{name}"))
                            .spawn(move || {
                                let outcome = ExecutionOutcome::HostReply(invoke());
                                let _ = tx.send(ExecutionEvent {
                                    id,
                                    invocation_id,
                                    outcome,
                                });
                            }) {
                            Ok(_) => continue,
                            Err(error) => ExecutionOutcome::Failed {
                                message: format!("无法启动 {name} 调用线程：{error}"),
                            },
                        }
                    }
                    ExecutableAction::Shortcut(send_shortcut) => match send_shortcut() {
                        Ok(()) => ExecutionOutcome::ShortcutSent,
                        Err(message) => ExecutionOutcome::Failed { message },
                    },
                    ExecutableAction::Window(apply) => match apply() {
                        Ok(()) => ExecutionOutcome::WindowApplied,
                        Err(message) => ExecutionOutcome::Failed { message },
                    },
                    ExecutableAction::Launch(command) => match spawn(command) {
                        Ok(child) => ExecutionOutcome::Launched { pid: child.id() },
                        Err(error) => ExecutionOutcome::Failed {
                            message: format!("启动程序失败：{error}"),
                        },
                    },
                    command @ (ExecutableAction::Command(_)
                    | ExecutableAction::GuardedCommand(_, _)) => match spawn_request(command) {
                        Ok(child) => {
                            if stopping.load(Ordering::Acquire) {
                                return;
                            }
                            let pid = child.id();
                            running.push(Running {
                                id,
                                invocation_id,
                                child,
                                unknown_notified: false,
                            });
                            ExecutionOutcome::Started { pid }
                        }
                        Err(error) => ExecutionOutcome::Failed {
                            message: format!("启动程序失败：{error}"),
                        },
                    },
                }
            };
            if events
                .send(ExecutionEvent {
                    id,
                    invocation_id,
                    outcome,
                })
                .is_err()
            {
                return;
            }
        }
        let mut index = 0;
        while index < running.len() {
            let outcome = match running[index].child.try_wait() {
                Ok(Some(status)) => ExecutionOutcome::Finished {
                    code: status.code(),
                    success: status.success(),
                },
                Ok(None) => {
                    index += 1;
                    continue;
                }
                Err(error) => {
                    let task = &mut running[index];
                    if !task.unknown_notified {
                        task.unknown_notified = true;
                        if events
                            .send(ExecutionEvent {
                                id: task.id,
                                invocation_id: task.invocation_id,
                                outcome: ExecutionOutcome::Unknown {
                                    message: format!(
                                        "进程状态未知，仍保留执行占用并继续检查：{error}"
                                    ),
                                },
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    index += 1;
                    continue;
                }
            };
            let task = running.swap_remove(index);
            if events
                .send(ExecutionEvent {
                    id: task.id,
                    invocation_id: task.invocation_id,
                    outcome,
                })
                .is_err()
            {
                return;
            }
        }
    }
    // Child 的析构只关闭进程句柄。外部程序继续运行，不杀进程、不等待 GUI 退出。
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashSet, path::PathBuf, sync::atomic::AtomicU64, time::Instant};

    #[cfg(windows)]
    #[test]
    fn default_eaclip_search_requires_the_paired_host_and_unscoped_verb() {
        let program = r"C:\Apps\Clip\EaClip-CLI.exe";
        let host = "c:/apps/CLIP/cliphost-gpui.EXE";
        let is_search = |exe: &str, args: &[&str]| {
            CommandAction {
                program: exe.into(),
                args: args.iter().map(|arg| (*arg).into()).collect(),
                working_directory: Some(r"C:\Apps\Clip".into()),
            }
            .is_default_eaclip_search()
        };
        assert!(is_search(
            program,
            &["search-toggle", "--host", host, "--json"]
        ));
        assert!(is_search(program, &["--host", host, "search-toggle"]));
        for args in [
            vec!["search-toggle"],
            vec!["search-toggle", "--host"],
            vec!["toggle", "--host", host],
            vec!["search-toggle", "--host", "cliphost-gpui.exe"],
            vec!["search-toggle", "--host", r"C:\Other\cliphost-gpui.exe"],
            vec![
                "search-toggle",
                "--host",
                host,
                "--test-data-root",
                r"C:\Test",
            ],
            vec!["search-toggle", "--host", host, "--no-start"],
            vec!["search-toggle", "--host", host, "--host", host],
        ] {
            assert!(!is_search(program, &args), "{args:?}");
        }
        for exe in ["eaclip-cli.exe", r"C:\Apps\Clip\another.exe"] {
            assert!(!is_search(exe, &["--host", host, "search-toggle"]));
        }
    }

    fn scratch() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "omnitrigger-execution-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn fixture(mode: &str, values: &[String]) -> CommandAction {
        let mut args = vec![
            "--ignored".into(),
            "--exact".into(),
            "execution::tests::process_fixture".into(),
            "--nocapture".into(),
            "--skip".into(),
            mode.into(),
        ];
        for value in values {
            args.extend(["--skip".into(), value.clone()]);
        }
        CommandAction {
            program: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            args,
            working_directory: None,
        }
    }

    fn terminal(executor: &CommandExecutor, id: u64) -> ExecutionOutcome {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match executor.try_recv() {
                Ok(event) => {
                    assert_eq!(event.id, id);
                    if matches!(
                        event.outcome,
                        ExecutionOutcome::Finished { .. }
                            | ExecutionOutcome::HostReply(_)
                            | ExecutionOutcome::Launched { .. }
                            | ExecutionOutcome::Failed { .. }
                            | ExecutionOutcome::ShortcutSent
                            | ExecutionOutcome::WindowApplied
                    ) {
                        assert!(!executor.is_running(id));
                        return event.outcome;
                    }
                    assert!(executor.is_running(id));
                }
                Err(TryRecvError::Empty) => {}
                Err(error) => panic!("执行线程意外退出：{error}"),
            }
            assert!(Instant::now() < deadline, "等待命令退出超时");
            thread::sleep(POLL_INTERVAL);
        }
    }

    #[test]
    #[ignore = "由执行器测试作为子进程调用"]
    fn process_fixture() {
        let args: Vec<String> = std::env::args().collect();
        let values: Vec<&str> = args
            .windows(2)
            .filter(|pair| pair[0] == "--skip")
            .map(|pair| pair[1].as_str())
            .collect();
        match values[0] {
            "write" => std::fs::write(values[1], values[2]).unwrap(),
            "exit" => std::process::exit(7),
            "wait" | "wait_write" => {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !std::path::Path::new(values[1]).exists() {
                    assert!(Instant::now() < deadline, "子进程等待释放超时");
                    thread::sleep(POLL_INTERVAL);
                }
                if values[0] == "wait_write" {
                    std::fs::write(values[2], "外部程序继续运行").unwrap();
                }
            }
            other => panic!("未知测试模式：{other}"),
        }
    }

    #[test]
    fn host_reserves_plugin_group_until_the_success_or_failure_is_read() {
        let executor = CommandExecutor::new();
        let submit = |id, reply| {
            executor.submit_request(
                id,
                ExecutableAction::Host("Skydive", Box::new(move || reply)),
                Some("skydive/open".into()),
            )
        };
        for reply in [Ok("已接受"), Err("入口不可用".to_owned())] {
            submit(1, reply.clone()).unwrap();
            assert!(submit(2, Ok("重复")).is_err());
            assert!(executor.is_plugin_running("skydive"));
            assert_eq!(terminal(&executor, 1), ExecutionOutcome::HostReply(reply));
            assert!(!executor.is_plugin_running("skydive"));
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "需要已安装 Skydive 的交互桌面，实际唤起窗口"]
    fn skydive_activation_smoke() {
        use crate::plugins::{PluginActionRef, Plugins};
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bindings.json");
        let plugins = Plugins::load(&config)
            .unwrap()
            .set_skydive_enabled(&config, true)
            .unwrap();
        let action = plugins.resolve(&PluginActionRef::skydive()).unwrap();
        let executor = CommandExecutor::new();
        executor.submit_plugin(1, action).unwrap();
        assert_eq!(
            terminal(&executor, 1),
            ExecutionOutcome::HostReply(Ok("Windows 已接受 Skydive 唤起请求。"))
        );
        assert!(!executor.is_plugin_running("skydive"));
        assert!(!config.exists());
    }

    #[test]
    fn inspector_launch_releases_group_before_gui_exit_and_reports_spawn_failure() {
        let executor = CommandExecutor::new();
        let dir = tempfile::tempdir().unwrap();
        let gate = dir.path().join("release");
        let output = dir.path().join("done");
        let group = "clipboard-inspector/open";
        let submit = |command: CommandAction| {
            executor.submit_plugin(
                7,
                crate::plugins::ResolvedPluginAction {
                    runner: crate::plugins::ResolvedRunner::Process(
                        command,
                        crate::plugins::ProcessCompletion::ProcessStarted,
                    ),
                    group: group.into(),
                    plugin_version: "1.0.0".into(),
                },
            )
        };
        submit(fixture(
            "wait_write",
            &[gate.display().to_string(), output.display().to_string()],
        ))
        .unwrap();
        assert!(executor.is_group_running(group));
        assert!(matches!(
            terminal(&executor, 7),
            ExecutionOutcome::Launched { .. }
        ));
        assert!(!executor.is_group_running(group));
        submit(CommandAction {
            program: scratch().display().to_string(),
            args: vec![],
            working_directory: None,
        })
        .unwrap();
        assert!(matches!(
            terminal(&executor, 7),
            ExecutionOutcome::Failed { .. }
        ));
        assert!(!executor.is_group_running(group));
        std::fs::write(&gate, "release").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !output.exists() {
            assert!(
                Instant::now() < deadline,
                "未确认子进程在释放配额后继续运行"
            );
            thread::sleep(POLL_INTERVAL);
        }
    }

    #[test]
    fn preserves_unicode_spaces_and_shell_metacharacters_in_arguments() {
        let output = scratch();
        let payload = "中文 空格 \"quote\" ` $ & | ; < > ( ) % ! \\尾\\";
        let executor = CommandExecutor::new();
        executor
            .submit(
                1,
                fixture(
                    "write",
                    &[output.to_string_lossy().into_owned(), payload.into()],
                ),
            )
            .unwrap();
        assert_eq!(
            terminal(&executor, 1),
            ExecutionOutcome::Finished {
                code: Some(0),
                success: true
            }
        );
        assert_eq!(std::fs::read_to_string(&output).unwrap(), payload);
        std::fs::remove_file(output).unwrap();
    }

    #[test]
    fn reports_missing_program_and_nonzero_exit_and_releases_reservations() {
        let executor = CommandExecutor::new();
        executor
            .submit(
                1,
                CommandAction {
                    program: scratch().to_string_lossy().into_owned(),
                    args: vec![],
                    working_directory: None,
                },
            )
            .unwrap();
        assert!(matches!(
            terminal(&executor, 1),
            ExecutionOutcome::Failed { .. }
        ));
        executor.submit(1, fixture("exit", &[])).unwrap();
        assert_eq!(
            terminal(&executor, 1),
            ExecutionOutcome::Finished {
                code: Some(7),
                success: false
            }
        );
    }

    #[test]
    fn rejects_duplicate_ids_and_caps_all_outstanding_work_at_four() {
        let release = scratch();
        let command = fixture("wait", &[release.to_string_lossy().into_owned()]);
        let executor = CommandExecutor::new();
        for id in 1..=4 {
            assert!(!executor.is_running(id));
            executor.submit(id, command.clone()).unwrap();
            assert!(executor.is_running(id));
        }
        assert!(executor.submit(1, command.clone()).is_err());
        assert!(executor.submit(5, command).is_err());
        assert_eq!(executor.reserved.lock().unwrap().entries.len(), 4);
        std::fs::write(&release, "释放测试进程").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut completed = HashSet::new();
        let mut started = HashSet::new();
        while completed.len() < 4 {
            match executor.try_recv() {
                Ok(event) => match event.outcome {
                    ExecutionOutcome::Started { .. } => {
                        assert!(executor.is_running(event.id));
                        started.insert(event.id);
                    }
                    ExecutionOutcome::Finished { success: true, .. } => {
                        assert!(!executor.is_running(event.id));
                        completed.insert(event.id);
                    }
                    other => panic!("意外进程结果：{other:?}"),
                },
                Err(TryRecvError::Empty) => {}
                Err(error) => panic!("执行线程意外退出：{error}"),
            }
            assert!(Instant::now() < deadline, "等待容量测试完成超时");
            thread::sleep(POLL_INTERVAL);
        }
        assert_eq!(started.len(), 4);
        assert!(executor.reserved.lock().unwrap().entries.is_empty());
        std::fs::remove_file(release).unwrap();
    }

    #[test]
    fn rejects_invalid_commands_before_reserving_capacity() {
        let executor = CommandExecutor::new();
        let mut command = fixture("exit", &[]);
        command.args.push("含\0空字符".into());
        assert!(executor.submit(1, command).is_err());
        assert!(executor.reserved.lock().unwrap().entries.is_empty());
    }

    #[test]
    fn window_operations_run_on_worker_and_report_their_own_completion() {
        let executor = CommandExecutor::shortcuts();
        executor
            .submit_request(
                5,
                ExecutableAction::Window(Box::new(|| {
                    assert_eq!(thread::current().name(), Some("omnitrigger-shortcuts"));
                    Ok(())
                })),
                None,
            )
            .unwrap();
        assert_eq!(terminal(&executor, 5), ExecutionOutcome::WindowApplied);
        executor
            .submit_request(
                5,
                ExecutableAction::Window(Box::new(|| Err("前台已切换".into()))),
                None,
            )
            .unwrap();
        assert_eq!(
            terminal(&executor, 5),
            ExecutionOutcome::Failed {
                message: "前台已切换".into()
            }
        );
    }

    #[test]
    fn sends_shortcuts_off_thread_and_releases_success_and_failure_reservations() {
        let executor = CommandExecutor::new();
        let success = || {
            ExecutableAction::Shortcut(Box::new(|| {
                assert_eq!(thread::current().name(), Some("omnitrigger-commands"));
                Ok(())
            }))
        };
        executor.submit_request(1, success(), None).unwrap();
        assert_eq!(terminal(&executor, 1), ExecutionOutcome::ShortcutSent);
        executor
            .submit_request(
                1,
                ExecutableAction::Shortcut(Box::new(|| Err("模拟输入被目标窗口拒绝".into()))),
                None,
            )
            .unwrap();
        assert_eq!(
            terminal(&executor, 1),
            ExecutionOutcome::Failed {
                message: "模拟输入被目标窗口拒绝".into(),
            }
        );
        assert!(executor
            .submit_shortcut(2, ShortcutAction::new(vec![]))
            .is_err());
        assert!(executor.reserved.lock().unwrap().entries.is_empty());
        executor.submit_request(1, success(), None).unwrap();
        assert_eq!(terminal(&executor, 1), ExecutionOutcome::ShortcutSent);
    }

    #[test]
    fn queues_same_binding_shortcuts_in_order_and_releases_each_invocation_independently() {
        let executor = CommandExecutor::new();
        let sent = Arc::new(Mutex::new(Vec::new()));
        for index in 0..CAPACITY {
            let sent = sent.clone();
            executor
                .submit_request(
                    7,
                    ExecutableAction::Shortcut(Box::new(move || {
                        sent.lock().unwrap().push(index);
                        Ok(())
                    })),
                    None,
                )
                .unwrap();
        }
        // 已发送但结果未读的调用也占用配额；命令仍不能与同绑定调用重叠。
        assert!(executor
            .submit_request(7, ExecutableAction::Shortcut(Box::new(|| Ok(()))), None)
            .is_err());
        assert!(executor.submit(7, fixture("exit", &[])).is_err());
        assert_eq!(executor.reserved.lock().unwrap().entries.len(), CAPACITY);
        let deadline = Instant::now() + Duration::from_secs(10);
        for index in 0..CAPACITY {
            let event = loop {
                match executor.try_recv() {
                    Ok(event) => break event,
                    Err(TryRecvError::Empty) => {}
                    Err(error) => panic!("快捷键执行线程意外退出：{error}"),
                }
                assert!(Instant::now() < deadline, "等待快捷键发送结果超时");
                thread::sleep(POLL_INTERVAL);
            };
            assert_eq!(event.id, 7);
            assert_eq!(event.invocation_id, index as u64 + 1);
            assert_eq!(event.outcome, ExecutionOutcome::ShortcutSent);
            let reserved = executor.reserved.lock().unwrap();
            assert_eq!(reserved.entries.len(), CAPACITY - index - 1);
            assert!(!reserved.entries.contains_key(&event.invocation_id));
            drop(reserved);
            assert_eq!(executor.is_running(7), index + 1 < CAPACITY);
        }
        assert_eq!(*sent.lock().unwrap(), (0..CAPACITY).collect::<Vec<_>>());
        executor
            .submit_request(7, ExecutableAction::Shortcut(Box::new(|| Ok(()))), None)
            .unwrap();
        assert_eq!(terminal(&executor, 7), ExecutionOutcome::ShortcutSent);
    }

    #[test]
    fn shares_plugin_group_across_bindings_and_caps_mixed_work_at_four() {
        let release = scratch();
        let command = fixture("wait", &[release.to_string_lossy().into_owned()]);
        let executor = CommandExecutor::new();
        executor
            .submit_group(1, command.clone(), Some("raishot/capture".into()))
            .unwrap();
        assert!(executor.is_group_running("raishot/capture"));
        assert!(executor.is_plugin_running("raishot"));
        assert!(!executor.is_plugin_running("rai"));
        assert!(executor
            .submit_group(2, command.clone(), Some("raishot/capture".into()))
            .is_err());
        assert!(executor
            .submit_group(1, command.clone(), Some("other/action".into()))
            .is_err());
        executor
            .submit_group(2, command.clone(), Some("other/action".into()))
            .unwrap();
        executor.submit(3, command.clone()).unwrap();
        executor.submit(4, command.clone()).unwrap();
        assert!(executor.submit(5, command).is_err());
        assert_eq!(executor.reserved.lock().unwrap().entries.len(), 4);
        std::fs::write(&release, "释放测试进程").unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut completed = HashSet::new();
        let mut invocations = HashSet::new();
        while completed.len() < 4 {
            match executor.try_recv() {
                Ok(event) => {
                    invocations.insert(event.invocation_id);
                    match event.outcome {
                        ExecutionOutcome::Started { .. } => {
                            assert!(executor.is_running(event.id));
                        }
                        ExecutionOutcome::Finished { success: true, .. } => {
                            assert!(!executor.is_running(event.id));
                            completed.insert(event.id);
                        }
                        other => panic!("意外进程结果：{other:?}"),
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(error) => panic!("执行线程意外退出：{error}"),
            }
            assert!(Instant::now() < deadline, "等待插件组测试完成超时");
            thread::sleep(POLL_INTERVAL);
        }
        assert_eq!(invocations.len(), 4);
        assert!(!executor.is_group_running("raishot/capture"));
        assert!(!executor.is_group_running("other/action"));
        assert!(executor.reserved.lock().unwrap().entries.is_empty());
        std::fs::remove_file(release).unwrap();
    }

    #[test]
    fn releases_plugin_group_after_start_failure_and_nonzero_exit() {
        let executor = CommandExecutor::new();
        let group = "raishot/capture";
        executor
            .submit_group(
                1,
                CommandAction {
                    program: scratch().to_string_lossy().into_owned(),
                    args: vec![],
                    working_directory: None,
                },
                Some(group.into()),
            )
            .unwrap();
        assert!(executor.is_group_running(group));
        assert!(matches!(
            terminal(&executor, 1),
            ExecutionOutcome::Failed { .. }
        ));
        assert!(!executor.is_group_running(group));
        executor
            .submit_group(2, fixture("exit", &[]), Some(group.into()))
            .unwrap();
        assert_eq!(
            terminal(&executor, 2),
            ExecutionOutcome::Finished {
                code: Some(7),
                success: false
            }
        );
        assert!(!executor.is_group_running(group));
    }

    #[test]
    fn unknown_status_retains_group_and_disconnection_stops_new_admission() {
        let (requests, _requests_rx) = mpsc::sync_channel(CAPACITY);
        let (events_tx, events) = mpsc::sync_channel(CAPACITY);
        let executor = CommandExecutor {
            requests,
            events,
            reserved: Mutex::new(Reservations {
                next_id: 43,
                entries: HashMap::from([(
                    42,
                    Reservation {
                        binding_id: 1,
                        group: Some("raishot/capture".into()),
                        shortcut: false,
                        shortcut_cancellation: None,
                    },
                )]),
            }),
            stopping: Arc::new(AtomicBool::new(false)),
            worker: None,
            startup_error: None,
        };
        events_tx
            .send(ExecutionEvent {
                id: 1,
                invocation_id: 42,
                outcome: ExecutionOutcome::Unknown {
                    message: "模拟系统状态读取错误".into(),
                },
            })
            .unwrap();
        assert!(matches!(
            executor.try_recv().unwrap().outcome,
            ExecutionOutcome::Unknown { .. }
        ));
        assert!(executor.is_running(1));
        assert!(executor.is_group_running("raishot/capture"));
        assert!(executor
            .submit_group(2, fixture("exit", &[]), Some("raishot/capture".into()))
            .is_err());

        drop(events_tx);
        assert_eq!(executor.try_recv(), Err(TryRecvError::Disconnected));
        assert!(executor.submit(3, fixture("exit", &[])).is_err());
        assert!(executor.is_group_running("raishot/capture"));
    }

    #[test]
    fn dropping_executor_stops_monitoring_without_killing_external_program() {
        let release = scratch();
        let output = scratch();
        let executor = CommandExecutor::new();
        executor
            .submit(
                1,
                fixture(
                    "wait_write",
                    &[
                        release.to_string_lossy().into_owned(),
                        output.to_string_lossy().into_owned(),
                    ],
                ),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match executor.try_recv() {
                Ok(ExecutionEvent {
                    outcome: ExecutionOutcome::Started { .. },
                    ..
                }) => break,
                Ok(other) => panic!("意外进程结果：{other:?}"),
                Err(TryRecvError::Empty) => {}
                Err(error) => panic!("执行线程意外退出：{error}"),
            }
            assert!(Instant::now() < deadline, "等待进程启动超时");
            thread::sleep(POLL_INTERVAL);
        }
        let closing = Instant::now();
        drop(executor);
        assert!(closing.elapsed() < Duration::from_secs(1));
        std::fs::write(&release, "释放测试进程").unwrap();
        while !output.exists() {
            assert!(Instant::now() < deadline, "外部程序未继续运行");
            thread::sleep(POLL_INTERVAL);
        }
        assert_eq!(
            std::fs::read_to_string(&output).unwrap(),
            "外部程序继续运行"
        );
        std::fs::remove_file(release).unwrap();
        std::fs::remove_file(output).unwrap();
    }
    // 直接驱动原run与原reservation/事件消费；无新线程、进程、窗口或真实输入。
    fn tracked_fixture(
        capacity: usize,
    ) -> (
        CommandExecutor,
        Receiver<Request>,
        SyncSender<ExecutionEvent>,
    ) {
        let (requests, receive) = mpsc::sync_channel(capacity);
        let (send, events) = mpsc::sync_channel(CAPACITY * 3);
        (
            CommandExecutor {
                requests,
                events,
                reserved: Mutex::new(Reservations {
                    next_id: 1,
                    entries: HashMap::new(),
                }),
                stopping: Arc::new(AtomicBool::new(false)),
                worker: None,
                startup_error: None,
            },
            receive,
            send,
        )
    }
    #[test]
    fn tracked_receipts_and_cancel_are_per_invocation_even_for_same_binding() {
        let (executor, receive, events) = tracked_fixture(CAPACITY);
        let first_flag = Arc::new(AtomicBool::new(false));
        let second_flag = Arc::new(AtomicBool::new(false));
        let first = executor
            .submit_request_tracked(
                7,
                ExecutableAction::Shortcut(Box::new(|| panic!("执行前取消不得调用sender"))),
                None,
                Some(first_flag.clone()),
            )
            .unwrap();
        let stop = executor.stopping.clone();
        let ran = Arc::new(AtomicU64::new(0));
        let observed = ran.clone();
        let second = executor
            .submit_request_tracked(
                7,
                ExecutableAction::Shortcut(Box::new(move || {
                    observed.fetch_add(1, Ordering::Relaxed);
                    stop.store(true, Ordering::Release);
                    Ok(())
                })),
                None,
                Some(second_flag.clone()),
            )
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            executor.cancel_shortcut(first).unwrap(),
            ShortcutCancelState::Requested
        );
        assert_eq!(
            executor.cancel_shortcut(first).unwrap(),
            ShortcutCancelState::AlreadyRequested
        );
        assert!(first_flag.load(Ordering::Acquire));
        assert!(!second_flag.load(Ordering::Acquire));
        run(receive, events, executor.stopping.clone());
        assert_eq!(ran.load(Ordering::Relaxed), 1);
        assert_eq!(executor.reserved.lock().unwrap().entries.len(), 2);
        let first_event = executor.try_recv().unwrap();
        assert_eq!((first_event.id, first_event.invocation_id), (7, first));
        assert!(matches!(
            first_event.outcome,
            ExecutionOutcome::Failed { .. }
        ));
        assert!(executor.is_running(7));
        let second_event = executor.try_recv().unwrap();
        assert_eq!((second_event.id, second_event.invocation_id), (7, second));
        assert_eq!(second_event.outcome, ExecutionOutcome::ShortcutSent);
        assert!(!executor.is_running(7));
    }
    #[test]
    fn tracked_cancel_after_send_does_not_relabel_success_or_release_before_event_consumption() {
        let (executor, receive, events) = tracked_fixture(CAPACITY);
        let stop = executor.stopping.clone();
        let receipt = executor
            .submit_request_tracked(
                9,
                ExecutableAction::Shortcut(Box::new(move || {
                    stop.store(true, Ordering::Release);
                    Ok(())
                })),
                None,
                Some(Arc::new(AtomicBool::new(false))),
            )
            .unwrap();
        run(receive, events, executor.stopping.clone());
        assert!(executor.is_running(9));
        assert_eq!(
            executor.cancel_shortcut(receipt).unwrap(),
            ShortcutCancelState::Requested
        );
        assert!(executor.is_running(9));
        let event = executor.try_recv().unwrap();
        assert_eq!(event.invocation_id, receipt);
        assert_eq!(event.outcome, ExecutionOutcome::ShortcutSent);
        assert_eq!(
            executor.cancel_shortcut(receipt).unwrap(),
            ShortcutCancelState::NotFound
        );
    }
    #[test]
    fn tracked_backpressure_rolls_back_only_failed_receipt_and_does_not_cancel_unsupported_work() {
        let (executor, receive, _events) = tracked_fixture(1);
        let first = executor
            .submit_request_tracked(
                7,
                ExecutableAction::Shortcut(Box::new(|| Ok(()))),
                None,
                Some(Arc::new(AtomicBool::new(false))),
            )
            .unwrap();
        assert!(executor
            .submit_request_tracked(
                7,
                ExecutableAction::Shortcut(Box::new(|| Ok(()))),
                None,
                Some(Arc::new(AtomicBool::new(false)))
            )
            .is_err());
        assert_eq!(executor.reserved.lock().unwrap().entries.len(), 1);
        assert_eq!(
            executor.cancel_shortcut(first + 1).unwrap(),
            ShortcutCancelState::NotFound
        );
        let request = receive.try_recv().unwrap();
        assert_eq!(request.invocation_id, first);
        drop(request);
        executor
            .submit_request(8, ExecutableAction::Window(Box::new(|| Ok(()))), None)
            .unwrap();
        let unsupported = receive.try_recv().unwrap().invocation_id;
        assert_eq!(
            executor.cancel_shortcut(unsupported).unwrap(),
            ShortcutCancelState::Unsupported
        );
        assert!(executor.is_running(7));
        assert!(executor.is_running(8));
    }
    #[test]
    fn tracked_stale_or_wrong_binding_terminal_cannot_release_a_different_reservation() {
        let (executor, _receive, events) = tracked_fixture(CAPACITY);
        let first = executor
            .submit_request_tracked(
                7,
                ExecutableAction::Shortcut(Box::new(|| Ok(()))),
                None,
                Some(Arc::new(AtomicBool::new(false))),
            )
            .unwrap();
        events
            .send(ExecutionEvent {
                id: 8,
                invocation_id: first,
                outcome: ExecutionOutcome::ShortcutSent,
            })
            .unwrap();
        executor.try_recv().unwrap();
        assert!(executor.is_running(7));
        events
            .send(ExecutionEvent {
                id: 7,
                invocation_id: first,
                outcome: ExecutionOutcome::ShortcutSent,
            })
            .unwrap();
        executor.try_recv().unwrap();
        let second = executor
            .submit_request_tracked(
                7,
                ExecutableAction::Shortcut(Box::new(|| Ok(()))),
                None,
                Some(Arc::new(AtomicBool::new(false))),
            )
            .unwrap();
        events
            .send(ExecutionEvent {
                id: 7,
                invocation_id: first,
                outcome: ExecutionOutcome::ShortcutSent,
            })
            .unwrap();
        executor.try_recv().unwrap();
        assert!(executor.is_running(7));
        assert_ne!(first, second);
        assert!(executor
            .reserved
            .lock()
            .unwrap()
            .entries
            .contains_key(&second));
    }
    #[test]
    fn tracked_guard_combines_global_and_call_cancel_without_changing_prepared_api_types() {
        let stopping = AtomicBool::new(false);
        let cancel = AtomicBool::new(false);
        shortcut_guard(&stopping, &cancel).unwrap();
        cancel.store(true, Ordering::Release);
        assert!(shortcut_guard(&stopping, &cancel).is_err());
        cancel.store(false, Ordering::Release);
        stopping.store(true, Ordering::Release);
        assert!(shortcut_guard(&stopping, &cancel).is_err());
        let _capture: fn(
            ShortcutAction,
            omnitrigger_windows::ShortcutTarget,
        ) -> Result<PreparedShortcut, String> = PreparedShortcut::capture;
        let _submit: fn(&CommandExecutor, u64, PreparedShortcut) -> Result<u64, String> =
            CommandExecutor::submit_prepared_shortcut_tracked;
    }
}
