//! 动作包在应用层的组合根：目录、运行时、界面与无 Hook 命令行入口。
use crate::{
    button, caption, card, icon_button, icon_tile, settings, theme, ActionSpec, Context, Div, Icon,
    Page, Tone, Workspace,
};
use gpui::{div, prelude::*, px, FontWeight};
use omnitrigger_actions::action_hint::ActionHintPlacement;
use omnitrigger_actions::{
    ActionCall, ActionError, ActionOutcome, ActionRuntime, ActionService, NodeRuntime,
    PackageCatalog, RuntimeRegistry,
};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub fn root(config: &Path) -> PathBuf {
    config.with_file_name("actions")
}

pub(super) fn default_call(entry: &omnitrigger_actions::CatalogAction) -> ActionCall {
    ActionCall {
        package_id: entry.package_id.clone(),
        action_id: entry.definition.id.clone(),
        action_version: entry.definition.version,
        input: serde_json::json!({}),
    }
}

fn node_program() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os("OMNITRIGGER_NODE").filter(|path| !path.is_empty()) {
        let path = PathBuf::from(program);
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|path| path.join(name))
            .find(|path| path.is_file())
    })
}

pub fn service(config: &Path) -> ActionService {
    service_with(config, RuntimeSelection::current())
}

fn service_with(config: &Path, selected: RuntimeSelection) -> ActionService {
    let (catalog, runtimes) = components_with(config, selected);
    ActionService::new(catalog, runtimes)
}

/// Node 和显式脚本宿主由发起命令的环境决定，托管脚本宿主按所选配置档查找。
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RuntimeSelection {
    node: Option<PathBuf>,
    script: Option<Result<crate::script_runtime::Installed, String>>,
}

impl RuntimeSelection {
    pub(super) fn current() -> Self {
        Self {
            node: node_program(),
            script: crate::script_runtime::environment_host(),
        }
    }
}

/// 输入引擎所有者和显式启用状态的CLI复用；普通CLI的service仍无store。
pub fn owner_service(config: &Path) -> ActionService {
    let (mut catalog, runtimes) = components(config);
    let store = std::path::absolute(config)
        .map_err(|_| ())
        .and_then(|path| {
            crate::action_state_store::FileActionStateStorage::new(
                path.with_file_name("action-state"),
            )
            .map_err(|_| ())
        })
        .and_then(|storage| {
            omnitrigger_actions::state::ActionStateStore::new(Some(Arc::new(storage)))
                .map_err(|_| ())
        });
    match store {
        Ok(store) => ActionService::new(catalog, runtimes).with_state_store(Arc::new(store)),
        Err(()) => {
            catalog
                .diagnostics
                .push("动作状态宿主不可用；状态API将明确返回state_unavailable。".into());
            ActionService::new(catalog, runtimes)
        }
    }
}

/// 复制配置档会保留外部程序的绝对路径。只为项目提供的两个 N10 入口解释这些路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClipboardRoute {
    Package,
    WorkspaceHistory,
}

pub(super) fn clipboard_route(
    test_data: bool,
    call: &ActionCall,
    catalog: &PackageCatalog,
) -> Result<ClipboardRoute, omnitrigger_actions::ActionError> {
    const VERB: &str = "32c12786-9bb8-4b0c-8d55-7e6a4c8a5d10";
    if !test_data
        || call.package_id != "examples.n10-rust"
        || !matches!(call.action_id.as_str(), "toggle" | VERB)
    {
        return Ok(ClipboardRoute::Package);
    }
    let rejected = |message| {
        let mut error = omnitrigger_actions::ActionError::new("test_clipboard_profile", message);
        error.effect_state = Some("not_started".into());
        error
    };
    call.validate()?;
    if call.action_version != 1 {
        return Err(rejected("当前测试档尚不支持此剪贴板动作版本。"));
    }
    let profile = call.input.get("profile");
    let test_profile = profile.is_some_and(|value| value == "script-test");
    if test_profile {
        // 0.2.0 的 toggle 会忽略 profile，仍然向日常宿主发送命令。业务指令从第一版即支持测试端点。
        if call.action_id == "toggle"
            && catalog.actions.iter().any(|entry| {
                entry.package_id == call.package_id
                    && entry.definition.id == call.action_id
                    && !semver::Version::parse(&entry.package_version)
                        .is_ok_and(|version| version >= semver::Version::new(0, 3, 0))
            })
        {
            return Err(rejected(
                "请将本测试档的 N10 动作包更新到 0.3.0 或更高版本，再连接独立测试库。",
            ));
        }
        return Ok(ClipboardRoute::Package);
    }
    if call.action_id == "toggle" && profile.is_none_or(|value| value == "product") {
        return Ok(ClipboardRoute::WorkspaceHistory);
    }
    Err(rejected("如需在测试档中操作外部剪贴板，请将动作输入的 profile 设为 script-test，并将 dataRoot 设为独立测试库。"))
}

pub(super) fn components(config: &Path) -> (PackageCatalog, RuntimeRegistry) {
    components_with(config, RuntimeSelection::current())
}

fn components_with(config: &Path, selected: RuntimeSelection) -> (PackageCatalog, RuntimeRegistry) {
    let mut catalog = PackageCatalog::load(&root(config));
    let mut runtimes = RuntimeRegistry::new();
    let script = match selected.script.map_or_else(
        || crate::script_runtime::locate_in_profile(config),
        |host| host.map(Some),
    ) {
        Ok(Some(host)) => Ok(Arc::new(host.runtime()) as Arc<dyn ActionRuntime>),
        Ok(None) => Err(
            "此配置档缺少轻量脚本宿主。请在本档安装宿主包，或在复制来源档安装后重新加载动作目录。"
                .to_owned(),
        ),
        Err(reason) => Err(reason),
    };
    let node = selected
        .node
        .map(|program| {
            let runtime = NodeRuntime::new(program).with_browser_connector(
                crate::browser_connector::runtime_root(config)
                    .join(crate::browser_connector::CONNECTOR_VERSION),
            );
            Arc::new(runtime) as Arc<dyn ActionRuntime>
        })
        .ok_or_else(|| {
            "未找到 Node.js。请安装 Node.js，或检查 OMNITRIGGER_NODE 指定的程序路径，然后重启。"
                .to_owned()
        });
    for (id, runtime) in [("script", script), ("node", node)] {
        if let Err(reason) = &runtime {
            if !catalog
                .actions
                .iter()
                .any(|action| action.definition.runtime == id)
            {
                continue;
            }
            catalog.diagnostics.push(reason.clone());
        }
        let resolved = runtime.map_err(|reason| ActionError::new("runtime_unavailable", reason));
        if let Err(error) = runtimes.register_resolved(id, resolved) {
            catalog.diagnostics.push(error.to_string());
        }
    }
    (catalog, runtimes)
}

pub fn submit(
    service: &ActionService,
    id: u64,
    call: ActionCall,
    target: Option<omnitrigger_windows::ShortcutTarget>,
) -> Result<u64, omnitrigger_actions::ActionError> {
    let desktop = crate::desktop_host::DesktopHost::capture(target);
    let target = desktop.choice_target();
    service.submit_with_host(
        id,
        call,
        Some(Arc::new(with_clipboard_history(
            crate::script_ui::Host::new(
                crate::script_browser::ActionHost::new(settings::path(), desktop),
                target,
            ),
        ))),
    )
}

/// 只确定应用私有文件位置；构造不读写磁盘，首次显式历史调用才访问存储。
fn with_clipboard_history<H: omnitrigger_actions::NativeHost>(
    inner: H,
) -> impl omnitrigger_actions::NativeHost {
    let store = std::path::absolute(settings::path())
        .ok()
        .and_then(|path| {
            crate::clipboard_history_store::ClipboardHistoryStore::new(
                path.with_file_name(crate::clipboard_history_store::FILE_NAME),
            )
            .ok()
        })
        .map(Arc::new);
    static RESULTS: std::sync::OnceLock<Arc<crate::raishot_result_host::Store>> =
        std::sync::OnceLock::new();
    let results = RESULTS
        .get_or_init(|| {
            Arc::new(crate::raishot_result_host::Store::new(
                std::path::absolute(settings::path()).unwrap_or_else(|_| settings::path()),
            ))
        })
        .clone();
    with_native_stores(inner, store, results)
}

// 生产与纯回归共用相同包装顺序；只组合显式存储，不读设置或创建另一条输入通道。
fn with_native_stores<H: omnitrigger_actions::NativeHost>(
    inner: H,
    store: Option<Arc<crate::clipboard_history_store::ClipboardHistoryStore>>,
    results: Arc<crate::raishot_result_host::Store>,
) -> impl omnitrigger_actions::NativeHost {
    crate::raishot_result_host::WithRaiShotResult::new(
        crate::process_capture_host::WithProcessCapture::new(
            crate::clipboard_history_host::WithClipboardHistory::new(inner, store),
        ),
        results,
    )
}

/// 外部目录原样保留共享模型的可选策略字段，不读取绑定或执行动作入口。
fn catalog_json(
    service: &ActionService,
    test_data: bool,
) -> Result<String, omnitrigger_actions::ActionError> {
    let mut snapshot = service.describe_catalog();
    if test_data {
        for entry in &mut snapshot.actions {
            match clipboard_route(test_data, &entry.call, service.catalog()) {
                Ok(ClipboardRoute::Package) => {}
                Ok(ClipboardRoute::WorkspaceHistory) => entry.reference_error = None,
                Err(error) => entry.reference_error = Some(error),
            }
        }
    }
    let output = serde_json::to_string(&snapshot).map_err(|error| {
        omnitrigger_actions::ActionError::new("invalid_action_request", error.to_string())
    })?;
    if output.len() > 4 * 1024 * 1024 {
        return Err(omnitrigger_actions::ActionError::new(
            "catalog_too_large",
            "动作包目录输出超过 4 MiB，未返回部分目录。",
        ));
    }
    Ok(output)
}

/// 校验与运行共用服务；读清单不会导入 JS，也不安装 Hook。
pub fn cli(
    arguments: &[String],
    test_data: bool,
    inspected_runtimes: Option<RuntimeSelection>,
) -> Option<Result<String, String>> {
    let install = arguments
        .iter()
        .position(|arg| arg == "--install-script-runtime");
    let check = arguments.iter().position(|arg| arg == "--check-action");
    let run = arguments.iter().position(|arg| arg == "--run-action");
    let create = arguments
        .iter()
        .position(|arg| arg == "--create-script-action");
    let list = arguments
        .iter()
        .position(|arg| arg == "--list-package-actions");
    let stream = arguments.iter().any(|arg| arg == "--stream-action-events");
    let with_action_state = arguments
        .iter()
        .position(|arg| arg == "--with-action-state" || arg.starts_with("--with-action-state="));
    let explicit_target = arguments.iter().position(|arg| arg == "--target-context");
    let index = check
        .or(run)
        .or(create)
        .or(install)
        .or(list)
        .or(with_action_state)
        .or(explicit_target)
        .or_else(|| {
            arguments
                .iter()
                .position(|arg| arg == "--stream-action-events")
        })?;
    Some((|| {
        crate::action_target_context::validate_cli(arguments).map_err(|message| {
            serde_json::json!({
            "status":"rejected","error":{"code":"invalid_cli_arguments", "message":message,
                "effect_state":"not_started"}})
            .to_string()
        })?;
        if let Some(index) = install {
            let hash = arguments
                .iter()
                .position(|arg| arg == "--sha256")
                .expect("validated");
            return crate::script_runtime::install_archive(
                &settings::path(), Path::new(&arguments[index + 1]), &arguments[hash + 1],
            ).map(|value| value.to_string()).map_err(|message| {
                serde_json::json!({"status":"failed","error":{"code":"runtime_install_failed","message":message}}).to_string()
            });
        }
        if let Some(index) = create {
            let project = crate::script_projects::NewScript::Id(&arguments[index + 1])
                .create(&settings::path())
                .map_err(|mut error| {
                    error
                        .effect_state
                        .get_or_insert_with(|| "not_started".into());
                    serde_json::json!({"status":"failed","error":error}).to_string()
                })?;
            return Ok(
                serde_json::json!({"schema_version":1,"status":"created","project":project})
                    .to_string(),
            );
        }
        let rejected = |mut error: omnitrigger_actions::ActionError| {
            error.effect_state = Some("not_started".into());
            serde_json::json!({"status":"rejected","error":error}).to_string()
        };
        let request_error = |message| {
            rejected(omnitrigger_actions::ActionError::new(
                "invalid_action_request",
                message,
            ))
        };
        let inspected_runtimes = inspected_runtimes.filter(|_| check.is_some() || list.is_some());
        let cli_service = || match inspected_runtimes {
            Some(selected) => service_with(&settings::path(), selected),
            None => service(&settings::path()),
        };
        if list.is_some() {
            return catalog_json(&cli_service(), test_data).map_err(rejected);
        }
        let target_error = |message: String| {
            serde_json::json!({"status":"rejected","error":{
                "code":"invalid_target_context","message":message,"effect_state":"not_started"
            }})
            .to_string()
        };
        let target_path = crate::action_target_context::path(arguments).map_err(target_error)?;
        let path = arguments
            .get(index + 1)
            .filter(|path| !path.starts_with("--"))
            .ok_or_else(|| request_error("动作命令后需要 ActionCall JSON 文件路径。".into()))?;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|error| request_error(format!("读取动作调用失败：{error}")))?
            .take(128 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| request_error(error.to_string()))?;
        if bytes.len() > 128 * 1024 {
            return Err(request_error("动作调用文件不能超过 128 KiB。".into()));
        }
        let call: ActionCall = omnitrigger_actions::model::parse_action_file(&bytes)
            .map_err(|error| request_error(format!("动作调用格式有误：{error}")))?;
        let service = if with_action_state.is_some() {
            owner_service(&settings::path())
        } else {
            cli_service()
        };
        if clipboard_route(test_data, &call, service.catalog()).map_err(rejected)?
            == ClipboardRoute::WorkspaceHistory
        {
            if check.is_some() {
                return Ok(serde_json::json!({"valid":true,"call":call,"handler":"workspace_text_history"}).to_string());
            }
            return Err(rejected(omnitrigger_actions::ActionError::new(
                "ui_unavailable",
                "此测试档使用本档文本历史，请在 OmniTrigger 测试窗口运行动作或打开“文本历史”。",
            )));
        }
        if run.is_some() {
            crate::legacy_local_source::verify_cli_action(&settings::path(), &call)
                .map_err(rejected)?;
        }
        let explicit_host = target_path
            .map(|path| {
                let snapshot = crate::action_target_context::read(path)?;
                crate::desktop_host::DesktopHost::from_snapshot(snapshot)
                    .map_err(|error| error.to_string())
            })
            .transpose()
            .map_err(target_error)?;
        if check.is_some() {
            service.check_availability(&call).map_err(rejected)?;
            return Ok(serde_json::json!({"valid":true,"call":call}).to_string());
        }
        service.validate(&call).map_err(rejected)?;
        let invocation_id = match explicit_host {
            Some(host) => {
                let target = host.choice_target();
                service.submit_with_host(
                    0,
                    call,
                    Some(Arc::new(with_clipboard_history(
                        crate::script_ui::Host::new(
                            crate::script_browser::ActionHost::new(settings::path(), host),
                            target,
                        ),
                    ))),
                )
            }
            None => submit(&service, 0, call, None),
        }
        .map_err(rejected)?;
        loop {
            match service.try_recv() {
                Ok(event) => match event.outcome {
                    ActionOutcome::Started => {
                        if stream {
                            println!("{}", serde_json::json!({"schema_version":1,"invocation_id":invocation_id,"status":"started"}));
                            std::io::stdout().flush().map_err(|error| serde_json::json!({"status":"failed","error":{"code":"event_stream_closed","message":error.to_string(),"effect_state":"unknown"}}).to_string())?;
                        }
                    },
                    ActionOutcome::Succeeded { output } => return Ok(serde_json::json!({"invocation_id":invocation_id,"status":"succeeded","output":output}).to_string()),
                    ActionOutcome::Failed { error } => return Err(serde_json::json!({"invocation_id":invocation_id,"status":"failed","error":error}).to_string()),
                    ActionOutcome::Cancelled => return Err(serde_json::json!({"invocation_id":invocation_id,"status":"cancelled","error":{"code":"cancelled","message":"动作已取消。","effect_state":"unknown"}}).to_string()),
                },
                Err(std::sync::mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(20)),
                Err(error) => return Err(serde_json::json!({"invocation_id":invocation_id,"status":"failed","error":{"code":"action_channel_closed","message":format!("动作服务连接中断：{error}"),"effect_state":"unknown"}}).to_string()),
            }
        }
    })())
}

impl Workspace {
    pub(super) fn package_unavailable_reason(&self, call: &ActionCall) -> Option<String> {
        match clipboard_route(self.test_data, call, self.action_service.catalog()) {
            Ok(ClipboardRoute::WorkspaceHistory) => None,
            Ok(ClipboardRoute::Package) => self.legacy_unavailable_reason(call).or_else(|| {
                self.action_service
                    .check_availability(call)
                    .err()
                    .map(|error| error.to_string())
            }),
            Err(error) => Some(error.message),
        }
    }

    /// 动作库中的动作包卡片；没有匹配项时返回 `None`，由调用方省略整个分组。
    pub(super) fn package_catalog(&self, query: &str, cx: &mut Context<Self>) -> Option<Div> {
        let mut list = div().flex().flex_col().gap(px(10.));
        let mut any = false;
        for (index, entry) in self.action_service.catalog().actions.iter().enumerate() {
            let title = format!("{} / {}", entry.package_name, entry.definition.title);
            if !query.is_empty()
                && !format!("{title} {} {}", entry.package_id, entry.definition.id)
                    .to_lowercase()
                    .contains(query)
            {
                continue;
            }
            any = true;
            let call = default_call(entry);
            let hint = self.package_feedback.action_hint_for_call(&call);
            let hint_placement = self.package_feedback.action_hint_placement_for_call(&call);
            let reason = self.package_unavailable_reason(&call);
            let name = title.clone();
            let edit_call = call.clone();
            let is_script = entry.definition.runtime == "script";
            list = list.child(
                card()
                    .relative()
                    .when_some(
                        hint_for_placement(hint, hint_placement, ActionHintPlacement::TopRight),
                        |element, text| {
                            element.child(action_version_hint(text, ActionHintPlacement::TopRight))
                        },
                    )
                    .p(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(icon_tile(Icon::Layers, theme::ACCENT_2, 40.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(caption(format!(
                                "v{} · {}",
                                call.action_version, entry.definition.runtime
                            )))
                            .when_some(
                                hint_for_placement(
                                    hint,
                                    hint_placement,
                                    ActionHintPlacement::Inline,
                                ),
                                |element, text| {
                                    element.child(action_version_hint(
                                        text,
                                        ActionHintPlacement::Inline,
                                    ))
                                },
                            )
                            .when_some(reason, |element, reason| element.child(caption(reason))),
                    )
                    .when(is_script, |element| {
                        element.child(
                            icon_button(
                                ("edit-script", index as u64),
                                Icon::Terminal,
                                "编辑代码",
                                Tone::Secondary,
                                !self.recording,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.edit_script_project(edit_call.clone(), cx)
                                },
                            )),
                        )
                    })
                    .child(
                        icon_button(
                            ("bind-package", index as u64),
                            Icon::Bolt,
                            "设置触发",
                            Tone::Primary,
                            !self.recording,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.choose_package(call.clone(), &name, cx)
                        })),
                    ),
            );
        }
        any.then_some(list)
    }

    fn choose_package(&mut self, call: ActionCall, title: &str, cx: &mut Context<Self>) {
        if self.recording {
            return;
        }
        if self.pending.is_none() && !(self.package_picker_for_draft && self.selected.is_some()) {
            let Some(id) = self.draft_id(None) else {
                cx.notify();
                return;
            };
            let spec = omnitrigger_core::TriggerSpec {
                pointer_scope: Default::default(),
                wheel: Default::default(),
                keyboard: Default::default(),
                process_scope: Default::default(),
                id,
                held: vec![],
                conditions: vec![],
                activation: omnitrigger_core::Activation::Press(omnitrigger_core::Button::Key(
                    0x77,
                )),
            };
            self.load_trigger_fields(&spec, cx);
            self.conflict = self.check_draft_trigger(&spec, None).err();
            self.pending = Some(spec);
            self.edited_spec = None;
        }
        self.load_action(ActionSpec::Invoke(call), cx);
        self.package_picker_for_draft = false;
        self.message
            .update(cx, |input, cx| input.set_text(title.to_string(), cx));
        self.page = Page::Triggers;
        self.status = "动作包草稿已就绪；编辑参数和触发组合，保存后生效。".into();
        self.error = None;
        self.confirm_delete = None;
        cx.notify();
    }

    pub(super) fn package_action_fields(&self, cx: &mut Context<Self>) -> Div {
        let id = self
            .pending
            .as_ref()
            .map(|spec| spec.id)
            .or(self.selected)
            .unwrap_or(0);
        let draft = self.draft_action_spec(cx);
        let local_history = matches!(&draft, Ok(ActionSpec::Invoke(call))
            if matches!(clipboard_route(self.test_data, call, self.action_service.catalog()), Ok(ClipboardRoute::WorkspaceHistory)));
        let title = if local_history {
            "切换本测试档的文本历史".into()
        } else if let ActionSpec::Invoke(call) = &self.draft_action {
            self.action_service
                .catalog()
                .actions
                .iter()
                .find(|entry| {
                    entry.package_id == call.package_id && entry.definition.id == call.action_id
                })
                .map(|entry| format!("{} / {}", entry.package_name, entry.definition.title))
                .unwrap_or_else(|| "动作包尚未加载".into())
        } else {
            crate::action_detail(&self.draft_action)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(caption(title))
            .child(Self::input_field(
                "动作参数（JSON 对象）",
                &self.package_input,
                Some(if local_history {
                    "本档文本历史保存在测试目录。要连接外部测试库，请填写 script-test 和测试库路径。"
                } else {
                    "参数原样传入 ctx.input；代码在动作包的入口文件中编辑。"
                }),
            ))
            .when_some(draft.err(), |element, error| {
                element.child(caption(error))
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button(
                            "test-package",
                            "运行当前草稿",
                            Tone::Secondary,
                            !self.recording && !self.action_service.is_running(id),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.test_action(cx))),
                    )
                    .child(
                        button(
                            "cancel-package",
                            "停止此动作",
                            Tone::Danger,
                            self.action_service.is_running(id),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_service.cancel_id(id);
                            cx.notify();
                        })),
                    ),
            )
            .child(caption(
                "运行会真实执行脚本。停止不撤销已完成操作；请只使用可信动作包。",
            ))
    }

    pub(super) fn package_result(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.recording {
            return None;
        }
        let id = self
            .pending
            .as_ref()
            .map(|spec| spec.id)
            .or(self.selected)?;
        let ActionSpec::Invoke(call) = self.draft_action_spec(cx).ok()? else {
            return None;
        };
        let feedback = self.package_feedback.for_call(id, &call)?;
        Some(match feedback {
            crate::package_feedback::Feedback::Running(invocation) => div()
                .relative()
                .when_some(
                    hint_for_placement(
                        self.package_feedback.action_hint(invocation),
                        self.package_feedback.action_hint_placement(invocation),
                        ActionHintPlacement::TopRight,
                    ),
                    |element, text| {
                        element.child(action_version_hint(text, ActionHintPlacement::TopRight))
                    },
                )
                .child(caption(format!("运行 #{invocation} · 正在处理")))
                .when_some(
                    hint_for_placement(
                        self.package_feedback.action_hint(invocation),
                        self.package_feedback.action_hint_placement(invocation),
                        ActionHintPlacement::Inline,
                    ),
                    |element, text| {
                        element.child(action_version_hint(text, ActionHintPlacement::Inline))
                    },
                ),
            crate::package_feedback::Feedback::Completed(preview) => {
                let invocation = preview.invocation;
                let expanded = self.package_feedback.details_visible(invocation);
                div()
                    .relative()
                    .when_some(
                        hint_for_placement(
                            self.package_feedback.action_hint(invocation),
                            self.package_feedback.action_hint_placement(invocation),
                            ActionHintPlacement::TopRight,
                        ),
                        |element, text| {
                            element.child(action_version_hint(text, ActionHintPlacement::TopRight))
                        },
                    )
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when_some(
                        hint_for_placement(
                            self.package_feedback.action_hint(invocation),
                            self.package_feedback.action_hint_placement(invocation),
                            ActionHintPlacement::Inline,
                        ),
                        |element, text| {
                            element.child(action_version_hint(text, ActionHintPlacement::Inline))
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().child(caption(format!(
                                "上次运行 #{} · {}",
                                invocation, preview.label
                            ))))
                            .child(
                                crate::small(button(
                                    "toggle-package-result",
                                    if expanded {
                                        "收起结果"
                                    } else {
                                        "查看结果"
                                    },
                                    Tone::Ghost,
                                    true,
                                ))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.package_feedback.toggle_details(invocation);
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .when(expanded, |element| {
                        element.child(
                            div()
                                .id("package-result")
                                .max_h(px(160.))
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .p(px(10.))
                                .bg(crate::rgb(theme::ROW))
                                .rounded(px(6.))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.))
                                .children(
                                    preview
                                        .text
                                        .lines()
                                        .map(|line| div().flex_none().child(line.to_string())),
                                )
                                .map(|element| self.smooth_scroll.wrap("package-result", element)),
                        )
                    })
                    .when(expanded && preview.truncated, |element| {
                        element.child(caption("结果过长，预览已截断。"))
                    })
            }
        })
    }

    pub(super) fn poll_packages(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        for _ in 0..8 {
            let Ok(event) = self.action_service.try_recv() else {
                break;
            };
            changed = true;
            self.package_feedback.apply(&event);
            let from_search = event.outcome.is_terminal() && self.search_packages.remove(&event.id);
            let (message, failed) = match event.outcome {
                ActionOutcome::Started => ("已开始".to_string(), false),
                ActionOutcome::Succeeded { output: _ } => ("已完成，动作已返回结果".into(), false),
                ActionOutcome::Failed { error } => (error.to_string(), true),
                ActionOutcome::Cancelled => ("已停止；已完成的操作不会撤销".into(), false),
            };
            let message = format!("动作包运行 {} · {message}", event.invocation_id);
            if failed {
                self.action_error = Some((event.id, message.clone()));
                if from_search {
                    self.show_toast(Vec::new(), message.clone(), crate::HitSource::Search, cx);
                }
            } else if self
                .action_error
                .as_ref()
                .is_some_and(|(id, _)| *id == event.id)
            {
                self.action_error = None;
            }
            self.record_action_status(event.id, message);
        }
        changed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActionHintRenderPlan {
    placement: ActionHintPlacement,
    foreground: u32,
    background: Option<u32>,
}
fn action_hint_render_plan(placement: ActionHintPlacement) -> ActionHintRenderPlan {
    ActionHintRenderPlan {
        placement,
        foreground: 0x008000,
        background: (placement == ActionHintPlacement::TopRight).then_some(0x00000000),
    }
}
fn hint_for_placement(
    text: Option<&str>,
    placement: ActionHintPlacement,
    slot: ActionHintPlacement,
) -> Option<&str> {
    text.filter(|_| placement == slot)
}
fn action_version_hint(text: &str, placement: ActionHintPlacement) -> gpui::Div {
    let plan = action_hint_render_plan(placement);
    gpui::div()
        .text_size(gpui::px(11.))
        .text_color(crate::rgb(plan.foreground))
        .when_some(plan.background, |element, color| {
            element.bg(gpui::rgba(color))
        })
        .when(plan.placement == ActionHintPlacement::TopRight, |element| {
            element.absolute().top(px(4.)).right(px(6.))
        })
        .child(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/owned_left_wrapper_tests.rs"
    ));
    use omnitrigger_actions::{
        ActionError, ActionRuntime, CancellationToken, InvocationContext, ResolvedAction,
    };
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct NeverExecute;

    #[test]
    fn copied_clipboard_calls_respect_the_selected_data_and_installed_package_version() {
        let fixture = Fixture::new();
        let mut call = fixture.package(None);
        let mut catalog = PackageCatalog::load(&root(&fixture.config));
        call.package_id = "examples.n10-rust".into();
        call.action_id = "toggle".into();
        let entry = &mut catalog.actions[0];
        entry.package_id = call.package_id.clone();
        entry.definition.id = call.action_id.clone();
        entry.package_version = "0.2.0".into();
        let copied = json!({"cliExecutable":"R:/qa/cli.exe", "hostExecutable":"R:/qa/host.exe", "dataRoot":"R:/qa/daily"});
        call.input = copied;
        assert_eq!(
            clipboard_route(false, &call, &catalog),
            Ok(ClipboardRoute::Package)
        );
        assert_eq!(
            clipboard_route(true, &call, &catalog),
            Ok(ClipboardRoute::WorkspaceHistory)
        );
        call.input["profile"] = json!("product");
        assert_eq!(
            clipboard_route(true, &call, &catalog),
            Ok(ClipboardRoute::WorkspaceHistory)
        );
        call.input["profile"] = json!("script-test");
        for version in ["0.2.0", "0.3.0-rc.1", "unknown"] {
            catalog.actions[0].package_version = version.into();
            let error = clipboard_route(true, &call, &catalog).unwrap_err();
            assert_eq!(error.effect_state.as_deref(), Some("not_started"));
            assert!(error.message.contains("0.3.0"));
        }
        for version in ["0.3.0", "0.10.0"] {
            catalog.actions[0].package_version = version.into();
            assert_eq!(
                clipboard_route(true, &call, &catalog),
                Ok(ClipboardRoute::Package)
            );
        }
        call.action_id = "32c12786-9bb8-4b0c-8d55-7e6a4c8a5d10".into();
        assert_eq!(
            clipboard_route(true, &call, &catalog),
            Ok(ClipboardRoute::Package)
        );
        call.input["profile"] = json!("product");
        assert_eq!(
            clipboard_route(true, &call, &catalog).unwrap_err().code,
            "test_clipboard_profile"
        );
        assert_eq!(
            clipboard_route(false, &call, &catalog),
            Ok(ClipboardRoute::Package)
        );
        call.package_id = "other".into();
        assert_eq!(
            clipboard_route(true, &call, &catalog),
            Ok(ClipboardRoute::Package)
        );
    }

    impl ActionRuntime for NeverExecute {
        fn execute(
            &self,
            _: &ResolvedAction,
            _: &InvocationContext,
            _: &CancellationToken,
        ) -> Result<Value, ActionError> {
            panic!("动作目录和引用校验不能执行入口")
        }
    }

    struct Fixture {
        directory: PathBuf,
        config: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let directory = loop {
                let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
                    ".single-instance-app-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::create_dir(&directory) {
                    Ok(()) => break directory,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("无法创建本测试临时目录：{error}"),
                }
            };
            let fixture = Self {
                config: directory.join("bindings.json"),
                directory,
            };
            std::fs::create_dir(root(&fixture.config)).unwrap();
            fixture
        }

        fn package(&self, policy: Option<Value>) -> ActionCall {
            let directory = root(&self.config).join("app-policy-test");
            std::fs::create_dir(&directory).unwrap();
            std::fs::write(
                directory.join("main.js"),
                b"throw new Error('must not execute');",
            )
            .unwrap();
            let mut manifest = json!({"schema_version":1,"id":"app-policy-test","name":"目录策略测试","version":"1.0.0","actions":[{"id":"run","title":"只读校验","version":1,"runtime":"app-test","entry":"main.js"}]});
            if let Some(policy) = policy {
                manifest["actions"][0]
                    .as_object_mut()
                    .unwrap()
                    .insert("single_instance".into(), policy);
            }
            std::fs::write(
                directory.join("action.json"),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            ActionCall {
                package_id: "app-policy-test".into(),
                action_id: "run".into(),
                action_version: 1,
                input: json!({}),
            }
        }

        fn service(&self, runtime: &str) -> ActionService {
            let catalog = PackageCatalog::load(&root(&self.config));
            let mut runtimes = RuntimeRegistry::new();
            runtimes.register(runtime, Arc::new(NeverExecute)).unwrap();
            ActionService::new(catalog, runtimes)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            // 仅清理本测试已知文件与空目录，不递归清理或跟随链接。
            let actions = root(&self.config);
            for file in [
                "app-policy-test/main.js",
                "app-policy-test/action.json",
                "generated-script/action.json",
                "generated-script/main.mjs",
                "generated-script/lib/text.js",
                "generated-script/call.json",
                "generated-script/jsconfig.json",
                "generated-script/README.md",
                "generated-script/sdk/api.d.ts",
            ] {
                let _ = std::fs::remove_file(actions.join(file));
            }
            for directory in [
                "app-policy-test",
                "generated-script/lib",
                "generated-script/sdk",
                "generated-script",
            ] {
                let _ = std::fs::remove_dir(actions.join(directory));
            }
            let _ = std::fs::remove_dir(actions);
            let _ = std::fs::remove_file(self.directory.join(crate::legacy_upgrade::INDEX_LOCK));
            let _ = std::fs::remove_dir(&self.directory);
        }
    }

    #[cfg(windows)]
    #[test]
    fn script_creation_respects_profile_readers_and_retries_after_release() {
        use crate::script_projects::NewScript;
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = Fixture::new();
        let original = fixture.package(None);
        let lock = fixture.directory.join(crate::legacy_upgrade::INDEX_LOCK);
        std::fs::File::create_new(&lock).unwrap();
        // 复制测试档时，来源索引允许其他读取者，同时排斥写入。
        let copying = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(lock)
            .unwrap();
        for request in [
            NewScript::DisplayName("整理选区"),
            NewScript::Id("generated-script"),
        ] {
            assert_eq!(
                request.create(&fixture.config).unwrap_err().code,
                "project_index_busy"
            );
        }
        let actions = root(&fixture.config);
        assert_eq!(std::fs::read_dir(&actions).unwrap().count(), 1);
        PackageCatalog::load(&actions).resolve(&original).unwrap();

        let other = Fixture::new();
        NewScript::Id("generated-script")
            .create(&other.config)
            .unwrap();
        drop(copying);
        let created = NewScript::Id("generated-script")
            .create(&fixture.config)
            .unwrap();
        let catalog = PackageCatalog::load(&actions);
        catalog.resolve(&original).unwrap();
        catalog.resolve(&created.call).unwrap();
    }

    #[test]
    fn catalog_default_clipboard_calls_follow_the_selected_profile() {
        let fixture = Fixture::new();
        fixture.package(None);
        let manifest = root(&fixture.config).join("app-policy-test/action.json");
        let verb = "32c12786-9bb8-4b0c-8d55-7e6a4c8a5d10";
        let actions: Vec<_> = ["toggle", verb, "other"].iter().map(|id| {
            json!({"id":id, "title":id, "version":1, "runtime":"app-test", "entry":"main.js"})
        }).collect();
        std::fs::write(manifest, json!({
            "schema_version":1, "id":"examples.n10-rust", "name":"目录测试", "version":"0.3.0", "actions":actions
        }).to_string()).unwrap();
        for installed in [false, true] {
            let service = fixture.service(if installed { "app-test" } else { "unused" });
            for test_data in [false, true] {
                let snapshot: omnitrigger_actions::ActionCatalogSnapshot =
                    serde_json::from_str(&catalog_json(&service, test_data).unwrap()).unwrap();
                assert_eq!(snapshot.actions.len(), 3);
                for row in snapshot.actions {
                    let expected = match (test_data, row.call.action_id.as_str()) {
                        (true, "toggle") => None,
                        (true, id) if id == verb => Some("test_clipboard_profile"),
                        _ if !installed => Some("runtime_unavailable"),
                        _ => None,
                    };
                    assert_eq!(
                        row.reference_error.as_ref().map(|e| e.code.as_str()),
                        expected
                    );
                    assert_eq!(row.runtime, "app-test");
                }
            }
        }
    }

    #[test]
    fn action_catalog_and_validation_preserve_optional_single_instance_without_execution() {
        for policy in [None, Some(json!(false)), Some(json!(true))] {
            let expected = policy == Some(json!(true));
            let fixture = Fixture::new();
            let call = fixture.package(policy);
            let service = fixture.service("app-test");
            assert!(service.catalog().diagnostics.is_empty());
            assert_eq!(
                service
                    .catalog()
                    .resolve(&call)
                    .unwrap()
                    .definition
                    .single_instance,
                expected
            );
            service.validate(&call).unwrap();
            let output: Value =
                serde_json::from_str(&catalog_json(&service, false).unwrap()).unwrap();
            assert_eq!(output["schema_version"], 1);
            assert_eq!(output["actions"].as_array().unwrap().len(), 1);
            let action = &output["actions"][0];
            assert_eq!(action["runtime"], "app-test");
            assert!(action["reference_error"].is_null());
            if expected {
                assert_eq!(action["single_instance"], true);
            } else {
                assert!(action.get("single_instance").is_none());
            }
            let serialized_call = serde_json::to_value(&call).unwrap();
            assert_eq!(action["call"], serialized_call);
            assert_eq!(serialized_call.as_object().unwrap().len(), 4);
            assert!(serialized_call.get("single_instance").is_none());
        }
        for policy in [None, Some(json!(false)), Some(json!(true))] {
            let expected = policy == Some(json!(true));
            let fixture = Fixture::new();
            let call = fixture.package(None);
            let path = root(&fixture.config).join("app-policy-test/action.json");
            let mut manifest: Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            if let Some(policy) = policy {
                manifest["actions"][0]["allow_binding_reentry"] = policy;
            }
            std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
            let service = fixture.service("app-test");
            assert!(service.catalog().diagnostics.is_empty());
            service.validate(&call).unwrap();
            let output: Value =
                serde_json::from_str(&catalog_json(&service, false).unwrap()).unwrap();
            let action = &output["actions"][0];
            if expected {
                assert_eq!(action["allow_binding_reentry"], true);
            } else {
                assert!(action.get("allow_binding_reentry").is_none());
            }
            assert_eq!(action["call"], serde_json::to_value(&call).unwrap());
            assert!(serde_json::to_value(call)
                .unwrap()
                .get("allow_binding_reentry")
                .is_none());
        }
    }

    #[test]
    fn invalid_single_instance_types_do_not_enter_the_app_catalog_or_validate() {
        for policy in [
            json!(null),
            json!("true"),
            json!("false"),
            json!(0),
            json!(1),
            json!([]),
            json!({}),
        ] {
            let fixture = Fixture::new();
            let call = fixture.package(Some(policy));
            let service = fixture.service("app-test");
            assert!(service.catalog().actions.is_empty());
            assert!(!service.catalog().diagnostics.is_empty());
            assert!(service.validate(&call).is_err());
            let output: Value =
                serde_json::from_str(&catalog_json(&service, false).unwrap()).unwrap();
            assert!(output["actions"].as_array().unwrap().is_empty());
            assert!(!output["diagnostics"].as_array().unwrap().is_empty());
        }
    }

    #[test]
    fn generated_script_keeps_legacy_default_and_accepts_author_enabled_single_instance() {
        let fixture = Fixture::new();
        fixture.package(Some(json!(true)));
        let actions = root(&fixture.config);
        let project =
            omnitrigger_actions::project::create_script_project(&actions, "generated-script")
                .unwrap();
        let manifest_path = project.package_root.join("action.json");
        let mut manifest: Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        assert_eq!(manifest["schema_version"], 1);
        assert!(manifest["actions"][0].get("single_instance").is_none());
        let service = fixture.service("script");
        assert!(
            !service
                .catalog()
                .resolve(&project.call)
                .unwrap()
                .definition
                .single_instance
        );
        service.validate(&project.call).unwrap();
        manifest["actions"][0]["single_instance"] = json!(true);
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let service = fixture.service("script");
        assert!(
            service
                .catalog()
                .resolve(&project.call)
                .unwrap()
                .definition
                .single_instance
        );
        service.validate(&project.call).unwrap();
        let (_, entry) =
            omnitrigger_actions::project::editable_script(&actions, &project.call).unwrap();
        assert_eq!(entry.file_name().unwrap(), "main.mjs");
        assert!(serde_json::to_value(project.call)
            .unwrap()
            .get("single_instance")
            .is_none());
    }
}

#[cfg(test)]
mod corner_hint_render_tests {
    use super::*;
    #[test]
    fn default_hint_plan_keeps_inline_text_and_no_background_override() {
        assert_eq!(
            action_hint_render_plan(ActionHintPlacement::Inline),
            ActionHintRenderPlan {
                placement: ActionHintPlacement::Inline,
                foreground: 0x008000,
                background: None
            }
        );
    }
    #[test]
    fn corner_hint_plan_is_top_right_green_and_fully_transparent() {
        assert_eq!(
            action_hint_render_plan(ActionHintPlacement::TopRight),
            ActionHintRenderPlan {
                placement: ActionHintPlacement::TopRight,
                foreground: 0x008000,
                background: Some(0)
            }
        );
    }
    #[test]
    fn library_and_result_slots_choose_one_mode_without_duplicate_text() {
        for placement in [ActionHintPlacement::Inline, ActionHintPlacement::TopRight] {
            let inline = hint_for_placement(Some("n10"), placement, ActionHintPlacement::Inline);
            let corner = hint_for_placement(Some("n10"), placement, ActionHintPlacement::TopRight);
            assert_eq!(
                usize::from(inline.is_some()) + usize::from(corner.is_some()),
                1
            );
            assert_eq!(inline.is_some(), placement == ActionHintPlacement::Inline);
        }
        assert_eq!(
            hint_for_placement(
                None,
                ActionHintPlacement::TopRight,
                ActionHintPlacement::TopRight
            ),
            None
        );
    }
}
