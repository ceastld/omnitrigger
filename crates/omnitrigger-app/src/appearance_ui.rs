//! 设置页提供日常应用和配置管理选项。
use crate::{
    appearance::Mode, caption, card, heading, icon, message_input::MessageInput, profiles,
    settings, theme, Page, Workspace,
};
use gpui::{div, prelude::*, px, Context, Div, Entity, FocusHandle, FontWeight, Window};
use omnitrigger_core::ExcludedApplications;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsSection {
    AccountSync,
    LoginStartup,
    ExcludedApplications,
    ApplicationRules,
    Theme,
    Backup,
    Profiles,
    Updates,
}

impl SettingsSection {
    pub(super) const ALL: [Self; 8] = [
        Self::AccountSync,
        Self::LoginStartup,
        Self::ExcludedApplications,
        Self::ApplicationRules,
        Self::Theme,
        Self::Backup,
        Self::Profiles,
        Self::Updates,
    ];

    pub(super) fn available(self, standard_config: bool, test_data: bool) -> bool {
        match self {
            Self::AccountSync => standard_config && !test_data,
            Self::Theme | Self::Backup | Self::ExcludedApplications | Self::ApplicationRules => {
                true
            }
            Self::Profiles => standard_config || !test_data,
            Self::LoginStartup | Self::Updates => !test_data,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::AccountSync => "账号与同步",
            Self::LoginStartup => "开机自启",
            Self::ExcludedApplications => "全局触发器黑名单",
            Self::ApplicationRules => "应用场景",
            Self::Theme => "颜色主题",
            Self::Backup => "配置备份",
            Self::Profiles => "测试配置",
            Self::Updates => "应用更新",
        }
    }
}

pub(super) struct LoginStartupUi {
    focus: FocusHandle,
    enabled: Option<bool>,
    busy: bool,
    error: Option<String>,
}

impl LoginStartupUi {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            enabled: None,
            busy: false,
            error: None,
        }
    }
}

pub(super) struct ExcludedApplicationsUi {
    saved: ExcludedApplications,
    input: Entity<MessageInput>,
    result: Option<Result<(), String>>,
}

impl ExcludedApplicationsUi {
    pub(super) fn new(saved: ExcludedApplications, cx: &mut Context<Workspace>) -> Self {
        let input =
            crate::process_picker::list_input("例如 game.exe", saved.names().join("; "), cx);
        Self {
            saved,
            input,
            result: None,
        }
    }

    pub(super) fn saved(&self) -> &ExcludedApplications {
        &self.saved
    }

    pub(super) fn has_edits(&self, cx: &gpui::App) -> bool {
        self.input.read(cx).text_ref() != self.saved.names().join("; ")
    }

    pub(super) fn load(&mut self, saved: ExcludedApplications, cx: &mut Context<Workspace>) {
        if self.saved != saved {
            self.set_saved(saved, cx);
        }
        self.result = None;
    }

    fn set_saved(&mut self, saved: ExcludedApplications, cx: &mut Context<Workspace>) {
        self.input
            .update(cx, |input, cx| input.set_text(saved.names().join("; "), cx));
        self.saved = saved;
    }
}

fn preview(dark: bool) -> Div {
    let radius = px(8.);
    // 缩略图显示选项本身的颜色，不随当前主题反转。
    let color = |token: u32| {
        gpui::rgb(if dark {
            token
        } else {
            theme::light_color(token)
        })
    };
    let row = || {
        div()
            .h(px(9.))
            .w_full()
            .rounded(px(3.))
            .bg(color(theme::ROW))
    };
    div()
        .h(px(80.))
        .w_full()
        .rounded(radius)
        .overflow_hidden()
        .border_1()
        .border_color(color(theme::BORDER))
        .bg(color(theme::BACKGROUND))
        .flex()
        .child(
            div()
                .w(px(30.))
                .h_full()
                .p(px(5.))
                .flex()
                .flex_col()
                .gap(px(4.))
                // GPUI 只按矩形裁剪子元素，侧栏圆角需贴合 1 像素边框的内沿。
                .rounded_l(radius - px(1.))
                .bg(color(theme::SIDEBAR))
                .child(div().h(px(6.)).rounded(px(2.)).bg(color(theme::SELECTED)))
                .child(div().h(px(6.)).rounded(px(2.)).bg(color(theme::SURFACE))),
        )
        .child(
            div()
                .flex_1()
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .h(px(5.))
                        .w(px(40.))
                        .rounded(px(2.))
                        .bg(color(theme::TEXT_FAINT)),
                )
                .child(row())
                .child(
                    div()
                        .h(px(9.))
                        .w_full()
                        .rounded(px(3.))
                        .bg(color(theme::SELECTED))
                        .border_1()
                        .border_color(color(theme::ACCENT_LINE)),
                )
                .child(row()),
        )
}

enum TestProfileAction {
    List,
    DailyCopy,
    Open(profiles::SavedTestProfile),
}

impl Workspace {
    pub(super) fn open_edit_history(&mut self, cx: &mut Context<Self>) {
        let config = crate::settings::path();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let folder = crate::settings::edit_history_folder_to_open(&config)?;
                    omnitrigger_windows::open_target(&folder)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.backup_notice = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    fn select_test_profile(&mut self, action: TestProfileAction, cx: &mut Context<Self>) {
        if self.test_profiles_busy
            || (self.test_data && matches!(action, TestProfileAction::DailyCopy))
        {
            return;
        }
        self.test_profiles_error = None;
        if matches!(action, TestProfileAction::List) && self.saved_test_profiles.take().is_some() {
            cx.notify();
            return;
        }
        let config = crate::settings::path();
        let Some(root) = config.parent() else { return };
        let root = if root.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            root
        }
        .to_owned();
        let list_visible = self.saved_test_profiles.is_some();
        self.test_profiles_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match action {
                        TestProfileAction::List => profiles::saved_test_profiles(&root).map(Some),
                        TestProfileAction::DailyCopy => {
                            profiles::open_daily_test_copy(&root)?;
                            if list_visible {
                                profiles::saved_test_profiles(&root).map(Some)
                            } else {
                                Ok(None)
                            }
                        }
                        TestProfileAction::Open(selected) => selected.open().map(|()| None),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.test_profiles_busy = false;
                match result {
                    Ok(Some(items)) => this.saved_test_profiles = Some(items),
                    Ok(None) => {}
                    Err(error) => this.test_profiles_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_test_profiles(&self, can_copy: bool, cx: &mut Context<Self>) -> Div {
        let enabled = !self.test_profiles_busy;
        let list_label = if self.saved_test_profiles.is_some() {
            "收起测试档"
        } else {
            "查看已有测试档"
        };
        card()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("测试配置"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                theme::button(
                                    "list-test-profiles",
                                    list_label,
                                    theme::Tone::Secondary,
                                    enabled,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.select_test_profile(TestProfileAction::List, cx)
                                    },
                                )),
                            )
                            .when(can_copy, |el| {
                                el.child(
                                    theme::button(
                                        "open-test-copy",
                                        "打开测试副本",
                                        theme::Tone::Primary,
                                        enabled,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.select_test_profile(
                                                TestProfileAction::DailyCopy,
                                                cx,
                                            )
                                        },
                                    )),
                                )
                            }),
                    ),
            )
            .when(can_copy, |el| {
                el.child(caption(
                    "首次复制已保存的热键、轮盘和动作。之后打开同一副本，保留测试修改。",
                ))
            })
            .when_some(self.saved_test_profiles.as_ref(), |el, items| {
                el.when(items.is_empty(), |el| {
                    el.child(caption("当前数据目录还没有测试档。"))
                })
                .children(items.iter().enumerate().map(|(i, profile)| {
                    let selected = profile.clone();
                    let (name, alias) = profile.labels();
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(name.to_owned()))
                                .when(name != alias, |el| el.child(caption(alias.to_owned()))),
                        )
                        .child(
                            theme::button(
                                ("open-test-profile", i),
                                "打开",
                                theme::Tone::Secondary,
                                enabled,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.select_test_profile(
                                        TestProfileAction::Open(selected.clone()),
                                        cx,
                                    )
                                },
                            )),
                        )
                }))
            })
            .when(self.test_profiles_busy, |el| {
                el.child(caption("正在读取配置档…"))
            })
            .when_some(self.test_profiles_error.clone(), |el, error| {
                el.child(caption(error).text_color(theme::rgb(theme::DANGER)))
            })
    }

    pub(super) fn request_login_startup(&mut self, desired: Option<bool>, cx: &mut Context<Self>) {
        if self.test_data || self.login_startup.busy {
            return;
        }
        self.login_startup.busy = true;
        self.login_startup.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if let Some(enabled) = desired {
                        omnitrigger_windows::set_login_startup(enabled)?;
                    }
                    omnitrigger_windows::login_startup_enabled()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.login_startup.busy = false;
                match result {
                    Ok(enabled) => this.login_startup.enabled = Some(enabled),
                    Err(error) => this.login_startup.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_login_startup(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let state = &self.login_startup;
        let status = match (state.busy, state.enabled) {
            (true, _) => "处理中…",
            (false, Some(true)) => "已开启",
            (false, Some(false)) => "已关闭",
            (false, None) => "读取失败",
        };
        let row = card()
            .id("login-startup")
            .track_focus(&state.focus)
            .tab_stop(true)
            .min_h(px(56.))
            .px(px(16.))
            .py(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .when(state.focus.is_focused(window), |el| {
                el.border_color(theme::rgb(theme::ACCENT))
            })
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SettingsSection::LoginStartup.title()),
                    )
                    .child(caption("登录 Windows 时自动在系统托盘运行。")),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .child(caption(status))
                    .when_some(state.enabled, |el, enabled| {
                        el.child(theme::switch("login-startup-switch", enabled))
                    }),
            )
            .when(!state.busy, |el| {
                let desired = state.enabled.map(|enabled| !enabled);
                el.cursor_pointer()
                    .hover(|style| style.border_color(theme::rgb(theme::BORDER_HI)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.login_startup.focus);
                        this.request_login_startup(desired, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if !event.is_held
                            && matches!(event.keystroke.key.as_str(), "enter" | "space")
                        {
                            cx.stop_propagation();
                            this.request_login_startup(desired, cx);
                        }
                    }))
            });
        div().flex().flex_col().gap(px(8.)).child(row).when_some(
            state.error.clone(),
            |el, error| {
                el.child(
                    caption(format!("{error}。点击开机自启可重试。"))
                        .text_color(theme::rgb(theme::DANGER)),
                )
            },
        )
    }

    fn save_excluded_applications(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.excluded_applications;
        let names = crate::process_picker::list_text(&state.input, cx);
        let result = ExcludedApplications::new(names)
            .map_err(|error| error.to_string())
            .and_then(|excluded| {
                if excluded != state.saved {
                    settings::save_excluded_applications(
                        &settings::path(),
                        &state.saved,
                        &excluded,
                    )?;
                }
                Ok(excluded)
            });
        match result {
            Ok(excluded) => {
                let changed = excluded != state.saved;
                state.set_saved(excluded, cx);
                state.result = Some(Ok(()));
                if changed {
                    self.sync_bindings();
                }
            }
            Err(error) => state.result = Some(Err(error)),
        }
        cx.notify();
    }

    fn render_excluded_applications(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.excluded_applications;
        card()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SettingsSection::ExcludedApplications.title()),
            )
            .child(caption(
                "这些程序位于前台时，暂停当前配置档的键盘和鼠标触发器。填写进程文件名，用英文分号分隔。留空则清除名单。",
            ))
            .child(div().id("global-exclusion-input").child(
                self.process_list("select-global-exclusion", &state.input, Vec::new(), cx)
            ).on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if !event.is_held && event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    this.save_excluded_applications(cx);
                }
            })))
            .child(div().flex().justify_end().child(
                theme::button(
                    "save-excluded-applications",
                    "保存黑名单",
                    theme::Tone::Secondary,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.save_excluded_applications(cx))),
            ))
            .when_some(state.result.as_ref(), |el, result| match result {
                Ok(()) if state.input.read(cx).text_ref() == state.saved.names().join("; ") => {
                    el.child(caption("已保存"))
                }
                Ok(()) => el,
                Err(error) => el.child(caption(error.clone()).text_color(theme::rgb(theme::DANGER))),
            })
    }

    fn choose_theme(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        match crate::appearance::save(&crate::settings::path(), mode) {
            Ok(()) => {
                self.theme_mode = mode;
                self.theme_error = None;
                self.smooth_scroll.cancel_all();
                theme::apply(mode, window.appearance());
                cx.refresh_windows();
            }
            Err(error) => self.theme_error = Some(error),
        }
        cx.notify();
    }

    pub(super) fn settings_standard_config() -> bool {
        crate::settings::path()
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("bindings.json"))
    }

    pub(super) fn render_appearance(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let standard = Self::settings_standard_config();
        let show_section = |section: SettingsSection| {
            self.settings_section
                .is_none_or(|selected| selected == section)
                && section.available(standard, self.test_data)
        };
        let test_profiles = show_section(SettingsSection::Profiles)
            .then(|| self.render_test_profiles(standard && !self.test_data, cx));
        let choices = Mode::ALL.into_iter().enumerate().map(|(index, mode)| {
            let selected = self.theme_mode == mode;
            card()
                .id(("appearance-theme", index as u64))
                .flex_1()
                .min_w(px(140.))
                .max_w(px(220.))
                .p(px(12.))
                .cursor_pointer()
                .border_color(if selected {
                    theme::hsla(theme::ACCENT, 0.85)
                } else {
                    theme::rgb(theme::BORDER).into()
                })
                .hover(|style| style.border_color(theme::rgb(theme::BORDER_HI)))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(preview(mode.is_dark(window.appearance())))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(mode.label()),
                        )
                        .when(selected, |el| {
                            el.child(icon(crate::Icon::Check, 15., theme::ACCENT))
                        }),
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.choose_theme(mode, window, cx)),
                )
        });
        let quit = theme::button(
            "quit-omnitrigger",
            "退出 OmniTrigger",
            theme::Tone::Secondary,
            !self.legacy_close_requested,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_legacy_close(cx);
        }));
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(heading(
                "设置",
                format!("{} · Windows x64 预览版", crate::BUILD_LABEL),
            ))
            .when(self.settings_section.is_some(), |el| {
                el.child(
                    theme::button(
                        "show-all-settings",
                        "查看全部设置",
                        theme::Tone::Secondary,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_page(Page::Settings, cx))),
                )
            });
        let theme_controls = show_section(SettingsSection::Theme).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SettingsSection::Theme.title()),
                )
                .child(caption(
                    "选择后立即生效，自动保存。跟随系统会与 Windows 的浅色或深色模式保持一致。",
                ))
                .child(div().flex().flex_wrap().gap(px(12.)).children(choices))
        });
        let content = div()
            .pt(px(6.))
            .pb(px(24.))
            .pl(px(20.))
            .pr(px(24.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(header)
            .when(show_section(SettingsSection::AccountSync), |el| {
                el.children(self.render_account_sync(cx))
            })
            .when(show_section(SettingsSection::LoginStartup), |el| {
                el.child(self.render_login_startup(window, cx))
            })
            .when(show_section(SettingsSection::ExcludedApplications), |el| {
                el.child(self.render_excluded_applications(cx))
            })
            .when(show_section(SettingsSection::ApplicationRules), |el| {
                el.child(
                    if self.settings_section == Some(SettingsSection::ApplicationRules) {
                        self.render_application_rules(cx)
                    } else {
                        self.render_application_rules_entry(cx)
                    },
                )
            })
            .children(test_profiles)
            .when(show_section(SettingsSection::Backup), |el| {
                el.child(self.render_backup_settings(cx))
            })
            .children(theme_controls)
            .when(show_section(SettingsSection::Theme), |el| {
                el.when_some(self.theme_error.clone(), |el, error| {
                    el.child(caption(error).text_color(theme::rgb(theme::DANGER)))
                })
            })
            .when(show_section(SettingsSection::Updates), |el| {
                el.child(self.render_update(cx))
            })
            .when(self.settings_section.is_none() && !self.test_data, |el| {
                el.child(div().flex().child(quit))
            });
        let scroll = div()
            .id("appearance-settings")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(content);
        self.smooth_scroll.wrap("appearance-settings", scroll)
    }
}
