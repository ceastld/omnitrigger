use super::{Operation, Prepared, Verb, ID};
use crate::{
    action_library::extension_card, button, caption, desktop_host, plugin_install,
    plugins::PluginActionRef, script_ui, settings, small, theme, ActionSpec, Icon, Tone, Workspace,
};
use gpui::{div, prelude::*, px, Context, Div};

impl Workspace {
    pub(crate) fn eaclip_verb(&self, reference: &PluginActionRef) -> Result<Verb, String> {
        if let Some(error) = &self.plugin_settings_error {
            return Err(error.clone());
        }
        if self.eaclip_changing {
            return Err("正在准备 EaClip，请稍候。".into());
        }
        self.plugins
            .eaclip_verb(reference, self.test_data)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn dispatch_eaclip(
        &mut self,
        id: u64,
        reference: &PluginActionRef,
        target: Option<omnitrigger_windows::ShortcutTarget>,
        cx: &mut Context<Self>,
    ) {
        let result = self.eaclip_verb(reference).and_then(|verb| {
            if self.test_data {
                match verb {
                    Verb::ClipToggle => {
                        let snapshot = target.and_then(|target| {
                            desktop_host::DesktopHost::capture(Some(target)).choice_target()
                        });
                        script_ui::toggle_workspace_history(id, snapshot, cx);
                    }
                    Verb::SearchToggle => self.open_test_history_search(id, cx),
                }
                return Ok(());
            }
            self.executor.submit_eaclip(id, verb, target)?;
            self.record_action_status(id, "正在请求 EaClip 切换窗口…".into());
            Ok(())
        });
        if let Err(error) = result {
            self.action_error = Some((id, error.clone()));
            self.record_action_status(id, error);
        }
        cx.notify();
    }

    pub(crate) fn run_eaclip(&mut self, reference: PluginActionRef, cx: &mut Context<Self>) {
        if self.recording {
            return;
        }
        if let Some(id) = self.draft_id(None) {
            self.dispatch_action(id, ActionSpec::Plugin(reference), cx);
        }
    }

    fn save_eaclip(
        &mut self,
        enabled: bool,
        version: Option<&semver::Version>,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .plugins
            .set_eaclip_enabled(&settings::path(), enabled, version)
            .map_err(|e| e.to_string());
        self.eaclip_update = None;
        self.eaclip_status = None;
        self.apply_plugin_settings(result, "EaClip", enabled, cx);
    }

    fn start_eaclip(&mut self, op: Operation, cx: &mut Context<Self>) {
        if self.install_events.is_some()
            || self.plugin_settings_error.is_some()
            || self.executor.is_plugin_running(ID)
            || self.legacy_close_requested
        {
            return;
        }
        if self.test_data {
            if matches!(op, Operation::Enable) {
                self.save_eaclip(true, None, cx);
            }
            return;
        }
        let changing = !matches!(op, Operation::Check);
        self.error = None;
        match plugin_install::start_eaclip(op) {
            Ok(events) => {
                self.install_events = Some(events);
                self.eaclip_busy = true;
                self.eaclip_changing = changing;
                self.eaclip_status = Some(
                    if changing {
                        "正在核对本机 EaClip…"
                    } else {
                        "正在检查更新…"
                    }
                    .into(),
                );
                if changing {
                    self.sync_bindings();
                    self.refresh_panel(cx);
                }
            }
            Err(error) => self.eaclip_status = Some(error),
        }
        cx.notify();
    }

    pub(crate) fn finish_eaclip(
        &mut self,
        result: Result<Prepared, String>,
        cx: &mut Context<Self>,
    ) {
        let changing = std::mem::take(&mut self.eaclip_changing);
        match result {
            Ok(Prepared::Ready(version)) => self.save_eaclip(true, Some(&version), cx),
            Ok(Prepared::Checked { current, latest }) => {
                self.eaclip_update = (latest > current).then_some(latest);
                self.eaclip_status = Some(match &self.eaclip_update {
                    Some(v) => format!("可更新至 {v}。更新时会正常退出并重新启动 EaClip。"),
                    None => format!("已是最新版本 {current}。"),
                });
            }
            Err(error) => self.eaclip_status = Some(error),
        }
        if changing {
            self.plugins.refresh_availability();
            self.sync_bindings();
            self.refresh_panel(cx);
        }
        cx.notify();
    }

    pub(crate) fn eaclip_card(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.plugins.eaclip_enabled();
        let ready = enabled && (self.test_data || self.plugins.eaclip_version().is_some());
        let active = !self.recording
            && self.plugin_settings_error.is_none()
            && !self.executor.is_plugin_running(ID);
        let editable = active && self.install_events.is_none();
        let update = self.eaclip_update.clone();
        let description = if self.test_data {
            "测试档只使用本档文本历史与筛选功能，不安装或连接日常 EaClip。".into()
        } else if let Some(version) = self.plugins.eaclip_version() {
            format!("已启用 {version} · 在动作库设置剪贴板历史和聚合搜索的触发方式。")
        } else if enabled {
            "运行文件缺失或不完整。修复将保留绑定，必要时重启 EaClip。".into()
        } else {
            "自动接入或安装并启动 EaClip。剪贴板采集和开机启动沿用 EaClip 设置。".into()
        };
        let label = if self.eaclip_busy {
            "正在处理…"
        } else if !enabled {
            "启用"
        } else if !ready {
            "修复"
        } else if update.is_some() {
            "更新并重启"
        } else {
            "打开历史"
        };
        let can_run = ready && update.is_none();
        extension_card(
            Icon::Clipboard,
            theme::ACCENT,
            "EaClip 剪贴板与聚合搜索",
            description,
            button(
                "eaclip-main",
                label,
                Tone::Primary,
                !self.eaclip_busy && if can_run { active } else { editable },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if can_run {
                    this.run_eaclip(PluginActionRef::eaclip(Verb::ClipToggle), cx);
                } else if let Some(v) = update.clone().filter(|_| ready) {
                    this.start_eaclip(Operation::Update(v), cx);
                } else {
                    this.start_eaclip(Operation::Enable, cx);
                }
            })),
        )
        .when_some(self.eaclip_status.clone(), |el, message| {
            el.child(caption(message))
        })
        .when(enabled, |el| {
            el.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .when(ready, |el| {
                        el.child(
                            small(button(
                                "eaclip-bind-history",
                                "绑定历史",
                                Tone::Ghost,
                                active,
                            ))
                            .on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.choose_plugin_action(
                                        PluginActionRef::eaclip(Verb::ClipToggle),
                                        "切换剪贴板历史".into(),
                                        cx,
                                    )
                                },
                            )),
                        )
                        .child(
                            small(button(
                                "eaclip-bind-search",
                                "绑定搜索",
                                Tone::Ghost,
                                active,
                            ))
                            .on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.choose_plugin_action(
                                        PluginActionRef::eaclip(Verb::SearchToggle),
                                        "切换聚合搜索".into(),
                                        cx,
                                    )
                                },
                            )),
                        )
                    })
                    .when(ready && !self.test_data, |el| {
                        el.child(
                            small(button("eaclip-check", "检查更新", Tone::Ghost, editable))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_eaclip(Operation::Check, cx)
                                })),
                        )
                    })
                    .child(
                        small(button("eaclip-disable", "停用", Tone::Ghost, editable)).on_click(
                            cx.listener(|this, _, _, cx| this.save_eaclip(false, None, cx)),
                        ),
                    ),
            )
        })
    }
}

#[cfg(test)]
#[test]
#[ignore = "独立进程创建隐藏 GPUI 测试窗口，不安装 Hook 或连接日常宿主"]
fn isolated_extension_ui() {
    use gpui::{Application, WindowOptions};
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("bindings.json");
    settings::use_path(config.clone()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    Application::new()
        .with_assets(crate::Assets)
        .run(move |cx| {
            crate::message_input::init(cx);
            let window = cx
                .open_window(
                    WindowOptions {
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    |window, cx| {
                        let handle = gpui::Window::window_handle(&*window);
                        cx.new(|cx| {
                            let mut view = Workspace::new(
                                cx,
                                crate::StartupOptions {
                                    mouse_shortcuts: None,
                                    wheel_input_policy:
                                        omnitrigger_core::WheelInputPolicy::Unfiltered,
                                    ui_smoke: false,
                                    browser_connector_settings: false,
                                    appearance_settings: false,
                                    text_history_page: false,
                                    text_history_target: None,
                                    text_history_ui_window: None,
                                    panel: false,
                                    wheel: None,
                                    overlay_launch_target: None,
                                    wheel_editor: false,
                                    listen: false,
                                    test_profile: Some("EaClip 验证".into()),
                                    test_data: true,
                                },
                                handle,
                                Err("使用系统标题栏".into()),
                            );
                            view.page = crate::Page::Extensions;
                            view
                        })
                    },
                )
                .unwrap();
            window
                .update(cx, |v, w, cx| {
                    let action = PluginActionRef::eaclip(Verb::SearchToggle);
                    assert!(!v.plugins.eaclip_enabled());
                    v.start_eaclip(Operation::Enable, cx);
                    assert!(v.plugins.eaclip_enabled());
                    assert!(v.install_events.is_none());
                    drop(v.render_extensions(cx));
                    drop(v.render_actions(w, cx));
                    v.run_eaclip(action.clone(), cx);
                    assert!(v.page == crate::Page::TextHistory);
                    assert!(!v.executor.is_plugin_running(ID));
                    v.choose_plugin_action(action.clone(), "切换聚合搜索".to_string(), cx);
                    assert_eq!(v.draft_action, ActionSpec::Plugin(action.clone()));
                    assert!(v.pending.is_some());
                    v.save_eaclip(false, None, cx);
                    assert!(v.eaclip_verb(&action).is_err());
                    assert!(v.pending.is_some());
                })
                .unwrap();
            cx.spawn(async move |cx| {
                tx.send(()).unwrap();
                cx.update(|cx| cx.quit()).unwrap();
            })
            .detach();
        });
    rx.recv().unwrap();
    assert!(!crate::plugins::Plugins::load(&config)
        .unwrap()
        .eaclip_enabled());
}
