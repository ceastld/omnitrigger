//! 触发器草稿的动作类型选择与表单。

use gpui::{div, prelude::*, px, App, Context, Div, FontWeight, Stateful};

use crate::{
    browser_actions, caption, section_title,
    settings::ActionSpec,
    system_action,
    theme::{self, button, hsla, icon, icon_button, rgb, small, Tone},
    CommandAction, Icon, Page, ShortcutAction, Workspace,
};

impl Workspace {
    fn message_field(&self, label: &'static str, hint: Option<&'static str>) -> Div {
        Self::input_field(label, &self.message, hint)
    }

    fn kind_tile(
        id: &'static str,
        glyph: Icon,
        tint: u32,
        label: &'static str,
        active: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .min_w_0()
            .h(px(64.))
            .rounded(px(12.))
            .border_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .text_size(px(12.))
            .whitespace_nowrap()
            .cursor_pointer()
            .when(active, |el| {
                el.bg(theme::tint_fill(tint, 0.18, 0.04))
                    .border_color(hsla(tint, 0.6))
                    .text_color(rgb(theme::TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!active, |el| {
                el.bg(rgb(theme::BACKGROUND))
                    .border_color(rgb(theme::BORDER))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .hover(|s| {
                        s.border_color(rgb(theme::BORDER_HI))
                            .text_color(rgb(theme::TEXT_SOFT))
                    })
            })
            .child(icon(
                glyph,
                18.,
                if active { tint } else { theme::TEXT_DIM },
            ))
            .child(label)
    }

    pub(super) fn action_fields(&self, hint: Option<&'static str>, cx: &mut Context<Self>) -> Div {
        match &self.draft_action {
            ActionSpec::Browser(_) => self.browser_fields(cx),
            ActionSpec::Invoke(call) => self.package_fields(call, hint, cx),
            _ => self.standard_action_fields(hint, cx),
        }
    }

    fn use_action_kind(&mut self, action: ActionSpec, cx: &mut Context<Self>) {
        self.draft_action = action;
        cx.notify();
    }

    fn change_action_button(&self, id: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        small(button(id, "更换动作", Tone::Ghost, !self.recording)).on_click(
            cx.listener(|this, _, _, cx| this.use_action_kind(ActionSpec::Notification, cx)),
        )
    }

    fn test_action_button(id: &'static str, enabled: bool, cx: &Context<Self>) -> Stateful<Div> {
        small(icon_button(
            id,
            Icon::Play,
            "测试动作",
            Tone::Secondary,
            enabled,
        ))
        .on_click(cx.listener(|this, _, _, cx| this.test_action(cx)))
    }

    fn browser_fields(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title("浏览器操作"))
                    .child(self.change_action_button("change-browser-action-kind", cx)),
            )
            .child(self.browser_action_fields(cx))
            .child(self.message_field("动作名称", None))
            .child(Self::test_action_button(
                "test-browser-action",
                !self.recording,
                cx,
            ))
    }

    fn package_fields(
        &self,
        call: &omnitrigger_actions::ActionCall,
        hint: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_script = self
            .action_service
            .catalog()
            .resolve(call)
            .is_ok_and(|entry| entry.definition.runtime == "script");
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().child(section_title("动作包")))
                    .when(is_script, |element| {
                        let call = call.clone();
                        element.child(
                            small(button(
                                "edit-current-script",
                                "编辑代码",
                                Tone::Secondary,
                                !self.recording,
                            ))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.edit_script_project(call.clone(), cx);
                                },
                            )),
                        )
                    })
                    .child(self.change_action_button("change-package-action-kind", cx)),
            )
            .child(self.package_action_fields(cx))
            .child(self.message_field("动作名称", hint))
    }

    /// 动作类型网格中的常用入口。
    fn action_kind_grid(&self, cx: &mut Context<Self>) -> Div {
        let active = &self.draft_action;
        div()
            .grid()
            .grid_cols(3)
            .gap(px(8.))
            .child(
                Self::kind_tile(
                    "notification-only",
                    Icon::Bell,
                    theme::VIOLET,
                    "仅提示",
                    matches!(active, ActionSpec::Notification),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.use_action_kind(ActionSpec::Notification, cx);
                })),
            )
            .child(
                Self::kind_tile(
                    "send-shortcut-action",
                    Icon::Keyboard,
                    theme::ACCENT_2,
                    "发送快捷键",
                    matches!(active, ActionSpec::SendShortcut(_)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.use_action_kind(
                        ActionSpec::SendShortcut(ShortcutAction::new(vec![0x08])),
                        cx,
                    );
                })),
            )
            .child(
                Self::kind_tile(
                    "command-action",
                    Icon::Terminal,
                    theme::RECORD,
                    "运行程序",
                    matches!(active, ActionSpec::Command(_)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.use_action_kind(
                        ActionSpec::Command(CommandAction {
                            program: String::new(),
                            args: Vec::new(),
                            working_directory: None,
                        }),
                        cx,
                    );
                })),
            )
            .child(
                Self::kind_tile(
                    "plugin-action",
                    Icon::Capture,
                    theme::PINK,
                    "插件动作",
                    matches!(active, ActionSpec::Plugin(_)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if matches!(this.draft_action, ActionSpec::Plugin(_)) {
                        return;
                    }
                    match this.plugins.catalogue() {
                        Ok(actions) => {
                            if let Some(action) = actions.into_iter().next() {
                                this.load_action(ActionSpec::Plugin(action.reference), cx);
                                if this.message.read(cx).text().trim().is_empty() {
                                    this.message
                                        .update(cx, |input, cx| input.set_text(action.title, cx));
                                }
                            }
                        }
                        Err(error) => this.error = Some(error.to_string()),
                    }
                    cx.notify();
                })),
            )
            .child(
                Self::kind_tile(
                    "show-panel-action",
                    Icon::Panel,
                    theme::ACCENT,
                    "触发面板",
                    matches!(active, ActionSpec::ShowPanel),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.use_action_kind(ActionSpec::ShowPanel, cx);
                })),
            )
            .child(
                Self::kind_tile(
                    "show-search-action",
                    Icon::Search,
                    theme::ACCENT,
                    "快速搜索",
                    matches!(active, ActionSpec::ShowSearch),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.use_action_kind(ActionSpec::ShowSearch, cx);
                })),
            )
            .child(
                Self::kind_tile(
                    "show-wheel-action",
                    Icon::Pulse,
                    theme::VIOLET,
                    "轨道轮盘",
                    matches!(active, ActionSpec::ShowWheel(_)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(wheel) = this.wheels.wheels.first() {
                        this.choose_draft_wheel(wheel.id.clone(), cx);
                    } else {
                        this.text_history.cancel_send();
                        this.page = Page::Wheels;
                        cx.notify();
                    }
                })),
            )
    }

    fn standard_action_fields(&self, hint: Option<&'static str>, cx: &mut Context<Self>) -> Div {
        let layout = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(section_title("触发后执行"))
            .child(self.action_kind_grid(cx))
            .when(
                matches!(self.draft_action, ActionSpec::ShowWheel(_)),
                |el| el.child(self.draft_wheel_fields(cx)),
            )
            .child(self.browser_kind(cx))
            .child(self.package_kind(cx))
            .child(self.system_kind(cx))
            .when(
                matches!(self.draft_action, ActionSpec::AdjustSystem(_)),
                |el| el.child(self.system_action_fields(cx)),
            )
            .child(self.local_kind(cx))
            .when(matches!(self.draft_action, ActionSpec::Local(_)), |el| {
                self.with_local_editor_fields(el, cx)
            })
            .child(self.message_field("动作名称 / 提示消息", hint));

        match &self.draft_action {
            ActionSpec::ShowPanel => layout.child(caption(
                "打开或收起触发面板。该组合用于控制面板，不作为面板中的动作卡片；右键长按每次在当前鼠标位置显示。",
            )),
            ActionSpec::Plugin(_) => layout.child(self.plugin_action_fields(cx)),
            ActionSpec::SendShortcut(shortcut) => self.with_shortcut_fields(layout, shortcut, cx),
            ActionSpec::Command(_) => self.with_command_fields(layout, cx),
            _ => layout,
        }
    }

    fn browser_kind(&self, cx: &Context<Self>) -> Stateful<Div> {
        Self::kind_tile(
            "browser-action",
            Icon::Browser,
            theme::ACCENT_2,
            "浏览器操作",
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.load_action(
                ActionSpec::Browser(browser_actions::BrowserAction {
                    command: browser_actions::BrowserCommand::ReloadTab,
                    profile: None,
                }),
                cx,
            );
            this.refresh_browser_profiles();
            cx.notify();
        }))
    }

    fn package_kind(&self, cx: &Context<Self>) -> Stateful<Div> {
        Self::kind_tile(
            "package-action",
            Icon::Terminal,
            theme::ACCENT_2,
            "动作包 / JavaScript",
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.package_picker_for_draft = true;
            this.text_history.cancel_send();
            this.page = Page::Actions;
            cx.notify();
        }))
    }

    fn system_kind(&self, cx: &Context<Self>) -> Stateful<Div> {
        Self::kind_tile(
            "system-adjustment",
            Icon::Pulse,
            theme::ACCENT_2,
            "音量 / 屏幕亮度",
            matches!(self.draft_action, ActionSpec::AdjustSystem(_)),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.draft_action = ActionSpec::AdjustSystem(system_action::SystemAdjustmentAction {
                target: system_action::AdjustmentTarget::Volume,
                delta_percent: 5,
            });
            this.adjustment_amount
                .update(cx, |input, cx| input.set_text("5", cx));
            cx.notify();
        }))
    }

    fn local_kind(&self, cx: &Context<Self>) -> Stateful<Div> {
        Self::kind_tile(
            "local-action",
            Icon::Layers,
            theme::ACCENT_2,
            "本地步骤动作",
            matches!(self.draft_action, ActionSpec::Local(_)),
        )
        .on_click(cx.listener(|this, _, _, cx| this.choose_local_action(cx)))
    }

    fn with_local_editor_fields(&self, layout: Div, cx: &mut Context<Self>) -> Div {
        layout
            .child(self.local_action_fields(false, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(
                        small(button(
                            "test-local-action",
                            "运行当前草稿",
                            Tone::Secondary,
                            !self.recording,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.test_action(cx))),
                    )
                    .child(
                        small(button(
                            "cancel-local-action",
                            "停止此动作",
                            Tone::Danger,
                            true,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.stop_local_action(false, cx))),
                    ),
            )
            .child(caption(
                "输入步骤作用于运行时的前台窗口。正式试用请保存并切换到目标软件，再用组合触发。",
            ))
    }

    fn with_shortcut_fields(&self, layout: Div, shortcut: &ShortcutAction, cx: &App) -> Div {
        let result = shortcut.edit_keys(&self.shortcut_keys.read(cx).text());
        let (preview, ok) = match result {
            Ok(shortcut) => (format!("将发送：{}", shortcut.display()), true),
            Err(error) => (error, false),
        };
        layout.child(Self::input_field(
            "要发送的按键 / 快捷键",
            &self.shortcut_keys,
            Some("单键如 Backspace、Left；组合如 Ctrl+C、Ctrl+Shift+Left。"),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(rgb(if ok { theme::ACCENT } else { theme::DANGER }))
                .child(icon(
                    if ok { Icon::Check } else { Icon::Alert },
                    13.,
                    if ok { theme::ACCENT } else { theme::DANGER },
                ))
                .child(preview),
        )
        .child(caption("保存后用触发组合测试。普通按键发送完整按下与释放；独立音量键使用 Windows 原生调节与浮层，不叠加本软件提示。"))
    }

    fn with_command_fields(&self, layout: Div, cx: &Context<Self>) -> Div {
        layout
            .child(Self::input_field(
                "程序",
                &self.program,
                Some("路径不加引号；脚本请填写解释器程序。"),
            ))
            .child(Self::input_field(
                "参数",
                &self.arguments,
                Some(r#"每项单独传递，例如 ["--capture"]。无参数填 []。"#),
            ))
            .child(Self::input_field(
                "工作目录（可选）",
                &self.working_directory,
                None,
            ))
            .child(Self::test_action_button("test-action", true, cx))
            .child(caption(
                "测试会立即运行当前草稿。仅报告进程状态，实际结果由程序确认。",
            ))
    }
}
