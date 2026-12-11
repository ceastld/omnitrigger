//! 触发器详情、录制预览与编辑表单。

use gpui::{div, prelude::*, px, AnyElement, App, Context, Div, FontWeight, Stateful};
use omnitrigger_core::{Activation, TriggerSpec};

use crate::{
    action_look, activation_label, caption, section_title,
    settings::{self, ActionSpec, Binding, Conflict},
    theme::{
        self, button, caps_for, caps_for_buttons, combo, combo_toned, dot, ghost_cap, glyph_button,
        hsla, icon, icon_button, icon_tile, keycap, plus, rgb, segment, small, status_pill, Cap,
        CapSize, CapTone, Tone,
    },
    thousands, Icon, Listener, Page, TriggerMode, Workspace,
};

struct BindingDraft {
    message: String,
    trigger: Result<TriggerSpec, String>,
    action: Result<ActionSpec, String>,
    scene: Option<String>,
}

impl BindingDraft {
    fn differs_from(&self, binding: &Binding) -> bool {
        self.message != binding.message
            || self.trigger.as_ref() != Ok(&binding.spec)
            || self.action.as_ref() != Ok(&binding.action)
            || self.scene.as_deref() != binding.context.authored(&binding.spec).0
    }
}

impl Workspace {
    fn read_binding_draft(&self, base: &TriggerSpec, cx: &App) -> BindingDraft {
        BindingDraft {
            message: self.message.read(cx).text(),
            trigger: self.scoped_draft_spec(base, cx),
            action: self.draft_action_spec(cx),
            scene: self
                .draft_scene(
                    self.edited_spec
                        .as_ref()
                        .filter(|spec| spec.id == base.id)
                        .unwrap_or(base),
                )
                .map(str::to_owned),
        }
    }

    pub(super) fn has_binding_edits(&self, binding: &Binding, cx: &App) -> bool {
        self.read_binding_draft(&binding.spec, cx)
            .differs_from(binding)
    }

    fn draft_feedback(
        &self,
        draft: &Result<TriggerSpec, String>,
        editing: Option<u64>,
    ) -> (bool, Option<Conflict>) {
        let awaiting = self.awaiting_gesture();
        let conflict = match draft {
            Ok(spec) => self.check_draft_trigger(spec, editing).err(),
            // 手势尚未绘制时禁用提交，保留表单供继续编辑。
            Err(_) if awaiting => None,
            Err(detail) => Some(Conflict {
                title: "触发参数无效",
                detail: detail.clone(),
                other: None,
            }),
        };
        (awaiting, conflict)
    }

    fn draft_fields(
        &self,
        spec: &TriggerSpec,
        show_action: bool,
        message_hint: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> impl IntoIterator<Item = AnyElement> {
        let trigger = Some(self.trigger_fields(spec, cx).into_any_element());
        let action = show_action.then(|| self.action_fields(message_hint, cx).into_any_element());
        let fields = if matches!(
            self.draft_action,
            ActionSpec::Browser(_) | ActionSpec::Invoke(_)
        ) {
            [action, trigger]
        } else {
            [trigger, action]
        };
        fields.into_iter().flatten()
    }

    fn draft_footer() -> Div {
        div().flex().gap(px(8.))
    }

    fn save_button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        icon_button(id, Icon::Check, label, Tone::Primary, enabled)
            .flex_1()
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
    }

    fn inspector_header(title: &'static str, right: impl IntoElement) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(title),
            )
            .child(right)
    }

    /// 详情顶部的组合与状态摘要。
    fn trigger_stage(spec: &TriggerSpec, color: u32, tone: CapTone) -> Div {
        div()
            .rounded(px(6.))
            .px(px(12.))
            .py(px(14.))
            .bg(hsla(color, 0.035))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(combo_toned(&caps_for(spec), CapSize::Large, tone).justify_center())
    }

    /// 舞台底部的两项指标。
    fn stage_metrics(color: u32, metrics: [(&'static str, String); 2]) -> Div {
        let [left, right] = metrics;
        let metric = |(label, value): (&'static str, String)| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(theme::TEXT_DIM))
                        .child(label),
                )
        };
        div()
            .w_full()
            .pt(px(10.))
            .border_t_1()
            .border_color(hsla(color, 0.16))
            .flex()
            .items_center()
            .child(metric(left))
            .child(div().w(px(1.)).h(px(28.)).bg(hsla(color, 0.16)))
            .child(metric(right))
    }

    /// 舞台下方的触发组合工具：重新录制、预设和插件默认值。
    fn trigger_tools(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(6.))
            .child(
                small(icon_button(
                    "customize-trigger",
                    Icon::Record,
                    "重新录制",
                    Tone::Secondary,
                    self.listener() == Listener::Listening,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.record_trigger(cx))),
            )
            .child(
                small(icon_button(
                    "select-trigger-preset",
                    Icon::Layers,
                    "选择预设",
                    Tone::Secondary,
                    !self.recording,
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.preset_edit_id = if this.pending.is_none() {
                        this.selected
                    } else {
                        None
                    };
                    this.text_history.cancel_send();
                    this.preset_catalog_key = None;
                    this.page = Page::Presets;
                    cx.notify();
                })),
            )
            .when(matches!(self.draft_action, ActionSpec::Plugin(_)), |el| {
                el.child(
                    small(icon_button(
                        "restore-default-trigger",
                        Icon::Refresh,
                        "恢复默认",
                        Tone::Ghost,
                        !self.recording,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.restore_default_trigger(cx))),
                )
            })
    }

    fn trigger_fields(&self, spec: &TriggerSpec, cx: &mut Context<Self>) -> Div {
        let spec = self
            .edited_spec
            .as_ref()
            .filter(|draft| draft.id == spec.id)
            .unwrap_or(spec);
        let scoped = self.scope_draft(spec.clone());
        let scope_preview = scoped.as_ref().map_or(spec, |(spec, _)| spec);
        let sources = scoped.as_ref().ok().map(|(_, context)| &context.scopes);
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section_title("触发方式"))
            .child(self.render_scene_selector(spec, cx))
            .when(!scope_preview.pointer_scope.is_global(), |element| {
                element.child(caption(format!(
                    "指针窗口 {}",
                    settings::process_scope_detail(&scope_preview.pointer_scope, sources.and_then(|source| source.pointer.as_ref()))
                )))
            })
            .when(!scope_preview.process_scope.is_global(), |element| {
                element.child(caption(format!(
                    "前台应用 {}",
                    settings::process_scope_detail(&scope_preview.process_scope, sources.and_then(|source| source.process.as_ref()))
                )))
            })
            .when(spec.keyboard.matching.is_mouse_exact(), |element| {
                element.child(caption(if spec.held.is_empty() {
                    "鼠标精确观察：有任意按键或鼠标键按住时不触发。"
                } else {
                    "鼠标精确观察：修饰键照常交给应用；泛型 Ctrl/Shift/Alt 接受左右任一侧或双侧，其他按住键会排除匹配。"
                }))
            })
            .when(spec.keyboard.matching.is_mouse_unmodified(), |element| {
                element.child(caption("鼠标无控制键观察：已透传的普通键、Win 键或额外鼠标键可以继续按住；任一侧 Ctrl/Shift/Alt 或任何仍被规则持有的按压都会排除匹配。此规则不捕获额外键，不改变其按下、重复或释放。"))
            })
            .when(spec.keyboard.matching.is_mouse_sampled(), |element| {
                element.child(caption("逐事件修饰快照：仅按本次事件提供的修饰状态匹配；没有有效快照时不触发，额外按压须已透传。"))
            })
            .when_some(match spec.keyboard.matching {
                omnitrigger_core::KeyboardMatching::MouseExact { priority, pointer_scope_priority }
                | omnitrigger_core::KeyboardMatching::MouseUnmodified { priority, pointer_scope_priority }
                | omnitrigger_core::KeyboardMatching::MouseSampled { priority, pointer_scope_priority, .. }
                | omnitrigger_core::KeyboardMatching::MouseCapturedLeader { priority, pointer_scope_priority } => Some((priority, pointer_scope_priority)),
                _ => None,
            }, |element, (priority, pointer_scope_priority)| {
                element
                    .child(caption(format!("鼠标匹配顺序：{priority}（同应用优先级内，数值越小越先；配置文件中设置）。")))
                    .child(caption(if pointer_scope_priority {
                        "指针窗口范围参与匹配优先级。"
                    } else {
                        "指针窗口范围仅作过滤，不提升其匹配优先级。"
                    }))
            })
            .when(spec.keyboard.matching.is_mouse_captured_leader(), |element| {
                element.child(caption("仅引用已由键盘层捕获的引导会话；此鼠标规则不会自行捕获按键，透传或已取消的旧按压不能触发。"))
            })
            .when_some(spec.keyboard.dedicated_prefix, |element, button| {
                let name = theme::caps_for_buttons(&[button])[0].label.clone();
                element.child(caption(format!("{name} 专用层：未绑定的键盘输入不回放。")))
            })
            .when_some(spec.keyboard.retained_prefix.as_ref(), |element, policy| {
                let name = theme::caps_for_buttons(&[policy.key])[0].label.clone();
                element
                    .child(caption(format!(
                        "{name} 保留原功能层：前键间隔 {}ms，快速输入时窗 {}ms。",
                        policy.quiet_ms, policy.fast_ms
                    )))
                    .child(caption(format!(
                        "前缀捕获范围：{}。",
                        settings::process_scope_detail(
                            &policy.capture_scope,
                            sources.and_then(|source| source.capture.as_ref())
                        )
                    )))
            })
            .when(spec.keyboard.restore_on_tap, |element| {
                element.child(caption(spec.keyboard.tap_timeout_ms.map_or_else(
                    || "独立单按恢复原键（不限时）。".to_string(),
                    |ms| {
                        if spec.keyboard.retained_prefix.is_some() {
                            format!("独立单按恢复原键（不超过 {ms}ms）。")
                        } else {
                            format!("独立单按恢复原键（严格小于 {ms}ms）。")
                        }
                    },
                )))
            })
            .when(!spec.keyboard.tap_scope.is_global(), |element| {
                element.child(caption(format!(
                    "单按恢复范围：{}。",
                    settings::process_scope_detail(&spec.keyboard.tap_scope, sources.and_then(|source| source.tap.as_ref()))
                )))
            })
            .when(spec.keyboard.repeat, |element| {
                element.child(caption("按住重复执行（仅支持按下触发，配置文件中设置）。"))
            });
        if matches!(spec.activation, Activation::Wheel(_)) {
            let mut directions = theme::segments();
            for (key, label, direction) in [
                ("wheel-up", "上滚", omnitrigger_core::WheelDirection::Up),
                ("wheel-down", "下滚", omnitrigger_core::WheelDirection::Down),
                ("wheel-left", "左滚", omnitrigger_core::WheelDirection::Left),
                (
                    "wheel-right",
                    "右滚",
                    omnitrigger_core::WheelDirection::Right,
                ),
            ] {
                directions = directions.child(
                    segment(key, label, spec.activation == Activation::Wheel(direction))
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(base) = this.draft_base().cloned() {
                                this.edited_spec = Some(TriggerSpec {
                                    activation: Activation::Wheel(direction),
                                    ..base
                                });
                                cx.notify();
                            }
                        })),
                );
            }
            return fields
                .child(directions)
                .child(caption(match spec.wheel {
                    omnitrigger_core::WheelPolicy::Notch => {
                        "滚轮累计一格时触发；位置条件和按住组合独立配置。"
                    }
                    omnitrigger_core::WheelPolicy::Packet => {
                        "每个非零滚轮事件触发一次；位置条件和按住组合独立配置。"
                    }
                }))
                .child(self.condition_fields(cx));
        }
        let mut modes = theme::segments();
        for (id, label, mode) in [
            ("trigger-press", "按下即触发", TriggerMode::Press),
            ("trigger-hold", "长按触发", TriggerMode::Hold),
            ("trigger-drag", "快速拖拽", TriggerMode::Drag),
            ("trigger-gesture", "手势", TriggerMode::Gesture),
        ] {
            modes = modes.child(
                segment(id, label, self.trigger_mode == mode)
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_trigger_mode(mode, cx))),
            );
        }
        fields
            .child(modes)
            .when(self.trigger_mode == TriggerMode::Gesture, |el| {
                el.child(self.gesture_fields(cx))
            })
            .when(self.trigger_mode == TriggerMode::Drag, |el| {
                el.child(Self::input_field(
                    "启动距离（物理像素）",
                    &self.drag_distance,
                    Some("4–500；在时窗内达到位移阈值后认领本次按压。"),
                ))
                .child(Self::input_field(
                    "启动时窗（毫秒）",
                    &self.drag_window,
                    Some("20–2000；须早于同组合的长按阈值。默认 18px / 180ms。"),
                ))
                .child(caption(
                    "轮盘动作在认领后持续按住选择，松开执行；其他动作在认领时执行。",
                ))
            })
            .when(self.trigger_mode == TriggerMode::Hold, |el| {
                el.child(Self::input_field(
                    "长按时间（毫秒）",
                    &self.hold_duration,
                    Some("50–10000；达到时间触发一次，提前松开回放原按压。"),
                ))
                .child(caption(
                    "额外按键或滚轮取消等待；鼠标位移超过 8px 也会取消。",
                ))
            })
            .child(self.condition_fields(cx))
    }

    fn render_recording(&self) -> (Vec<AnyElement>, Option<AnyElement>) {
        let held = caps_for_buttons(&self.recording_held);
        let mut live = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(9.));
        for (index, cap) in held.iter().enumerate() {
            if index > 0 {
                live = live.child(plus(CapSize::Large, theme::RECORD_DIM));
            }
            live = live.child(keycap(cap, CapSize::Large, CapTone::Held));
        }
        if held.len() <= 1 {
            if !held.is_empty() {
                live = live.child(plus(CapSize::Large, theme::RECORD_DIM));
            }
            live = live.child(ghost_cap());
        }
        let hint = match held.len() {
            0 => "按住前缀，再按目标键或滚动滚轮",
            1 => "已按住前缀，再按目标键或滚动滚轮",
            _ => "全部松开后完成录制",
        };
        let bullet = |text: &'static str| {
            div()
                .flex()
                .gap(px(10.))
                .text_size(px(12.))
                .text_color(rgb(theme::TEXT_MUTED))
                .child(div().mt(px(6.)).child(dot(theme::RECORD_DIM, 5.)))
                .child(div().flex_1().child(text))
        };
        let body = vec![
            Self::inspector_header("新增触发器", status_pill("录制中", theme::RECORD))
                .into_any_element(),
            div()
                .h(px(250.))
                .rounded(px(16.))
                .border_1()
                .border_dashed()
                .border_color(hsla(theme::RECORD, 0.45))
                .bg(theme::tint_fill(theme::RECORD, 0.13, 0.02))
                .p(px(16.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(18.))
                .child(
                    div()
                        .size(px(56.))
                        .rounded(px(28.))
                        .border_2()
                        .border_color(hsla(theme::RECORD, 0.45))
                        .bg(hsla(theme::RECORD, 0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Record, 26., theme::RECORD)),
                )
                .child(live)
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(theme::RECORD_TEXT))
                        .child(hint),
                )
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(bullet("录制期间输入暂被拦截，不会传给其他应用。"))
                .child(bullet("其他软件注入的模拟输入不参与录制。"))
                .child(bullet(
                    "鼠标点击也会被录制；单独的左键、右键不能作为触发器。",
                ))
                .into_any_element(),
        ];
        let footer = div()
            .h(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(rgb(theme::TEXT_SOFT))
            .child("按")
            .child(keycap(
                &Cap {
                    label: "Esc".into(),
                    mouse: false,
                    arrow: None,
                    title: None,
                    gesture: None,
                },
                CapSize::Small,
                CapTone::Normal,
            ))
            .child("取消录制")
            .into_any_element();
        (body, Some(footer))
    }

    fn render_scene_selector(&self, spec: &TriggerSpec, cx: &mut Context<Self>) -> Div {
        let selected = self.draft_scene(spec);
        let id = spec.id;
        let mut result = div().flex().flex_col().gap(px(6.)).child(
            div()
                .flex()
                .gap(px(6.))
                .items_center()
                .child(caption("应用场景"))
                .child(
                    button(
                        "choose-trigger-scene",
                        selected.unwrap_or("选择场景").to_owned(),
                        Tone::Secondary,
                        true,
                    )
                    .flex_1()
                    .min_w_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scene_picker_open = !this.scene_picker_open;
                        cx.notify();
                    })),
                ),
        );
        if self.scene_picker_open {
            let names = self.wheel_scenes.iter().map(|(name, _)| name);
            let choices = std::iter::once(None)
                .chain(names.map(Some))
                .enumerate()
                .map(|(index, name)| {
                    let target = name.map(str::to_owned);
                    button(
                        ("trigger-scene-option", index as u64),
                        name.unwrap_or("不使用场景").to_owned(),
                        if selected == name {
                            Tone::Secondary
                        } else {
                            Tone::Ghost
                        },
                        true,
                    )
                    .justify_start()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scene_edit = Some((id, target.clone()));
                        this.scene_picker_open = false;
                        cx.notify();
                    }))
                })
                .collect::<Vec<_>>();
            result = result
                .child(
                    div()
                        .id("trigger-scene-list")
                        .max_h(px(196.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(choices),
                )
                .child(
                    button("manage-trigger-scenes", "管理场景", Tone::Ghost, true)
                        .on_click(cx.listener(|this, _, _, cx| this.open_application_rules(cx))),
                );
        }
        result
    }

    fn render_captured(
        &self,
        spec: &TriggerSpec,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Option<AnyElement>) {
        let draft = self.scoped_draft_spec(spec, cx);
        let (awaiting, conflict) = self.draft_feedback(&draft, None);
        let display_spec = draft.as_ref().unwrap_or(spec);
        let ok = conflict.is_none();
        let color = if ok { theme::ACCENT } else { theme::DANGER };
        let status = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.5))
            .text_color(rgb(color))
            .child(icon(if ok { Icon::Check } else { Icon::Alert }, 14., color))
            .child(match &conflict {
                None if awaiting => "绘制手势后即可添加",
                None => "没有冲突，可以添加",
                Some(conflict) => conflict.title,
            });
        let mut body = vec![
            Self::inspector_header(
                "新增触发器",
                status_pill(if ok { "待保存" } else { "存在冲突" }, color),
            )
            .into_any_element(),
            Self::trigger_stage(
                display_spec,
                color,
                if ok { CapTone::Lit } else { CapTone::Normal },
            )
            .child(status)
            .into_any_element(),
            self.trigger_tools(cx).into_any_element(),
        ];
        body.extend(self.draft_fields(spec, conflict.is_none(), None, cx));
        let footer = match conflict {
            None => Self::draft_footer()
                .child(Self::save_button("add", "添加触发器", !awaiting, cx))
                .child(if matches!(self.draft_action, ActionSpec::Invoke(_)) {
                    button(
                        "run-package-draft-footer",
                        "运行草稿",
                        Tone::Secondary,
                        !self.action_service.is_running(spec.id),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.test_action(cx)))
                } else {
                    button("preview-draft", "预览", Tone::Secondary, true)
                        .on_click(cx.listener(|this, _, _, cx| this.preview_draft(cx)))
                })
                .child(
                    button("discard", "放弃", Tone::Ghost, true)
                        .on_click(cx.listener(|this, _, _, cx| this.discard_pending(cx))),
                ),
            Some(conflict) => {
                let mut detail = div().flex().flex_col().gap(px(10.)).child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme::DANGER_TEXT))
                        .child(conflict.detail.clone()),
                );
                if let Some(other) = conflict.other.and_then(|id| self.binding(id)) {
                    let other_id = other.spec.id;
                    let (glyph, tint) = action_look(&other.action);
                    detail =
                        detail.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .p(px(12.))
                                .rounded(px(12.))
                                .bg(rgb(theme::ROW))
                                .border_1()
                                .border_color(rgb(theme::BORDER_MID))
                                .child(icon_tile(glyph, tint, 34.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(other.message.clone()),
                                        )
                                        .child(combo(&caps_for(&other.spec), CapSize::Small)),
                                )
                                .child(
                                    small(button("view-conflict", "查看", Tone::Secondary, true))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select(other_id, cx)
                                        })),
                                ),
                        );
                }
                body.push(detail.into_any_element());
                Self::draft_footer()
                    .child(
                        icon_button("rerecord", Icon::Record, "重新录制", Tone::Primary, true)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| this.record_trigger(cx))),
                    )
                    .child(
                        button("discard", "取消", Tone::Secondary, true)
                            .on_click(cx.listener(|this, _, _, cx| this.discard_pending(cx))),
                    )
            }
        };
        (body, Some(footer.into_any_element()))
    }

    fn render_edit(
        &self,
        binding: &Binding,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Option<AnyElement>) {
        let id = binding.spec.id;
        let draft = self.read_binding_draft(&binding.spec, cx);
        let (awaiting, conflict) = self.draft_feedback(&draft.trigger, Some(id));
        let available = self.action_available(&binding.action);
        let draft_available = draft
            .action
            .as_ref()
            .is_ok_and(|action| self.action_available(action));
        let changed = !draft.message.trim().is_empty() && draft.differs_from(binding);
        let confirming = self.confirm_delete == Some(id);
        let stats = self.triggers.stats(id);
        let display = draft.trigger.as_ref().unwrap_or(&binding.spec);
        let (state, state_color) = if binding.enabled && !available {
            ("动作不可用", theme::RECORD)
        } else if binding.enabled {
            ("已启用", theme::ACCENT)
        } else {
            ("已停用", theme::TEXT_DIM)
        };
        let action_status = self
            .action_status
            .get(&id)
            .cloned()
            .unwrap_or_else(|| "本次运行尚未执行动作".into());
        let mut body = vec![
            Self::inspector_header("触发器详情", status_pill(state, state_color))
                .into_any_element(),
            Self::trigger_stage(display, theme::ACCENT, CapTone::Lit)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(activation_label(display)),
                )
                .child(Self::stage_metrics(
                    theme::ACCENT,
                    [
                        ("真实触发", thousands(stats.hits)),
                        ("最近一次", stats.last.unwrap_or_else(|| "—".into())),
                    ],
                ))
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.trigger_tools(cx))
                .when_some(conflict.as_ref(), |el, conflict| {
                    el.child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .p(px(12.))
                            .rounded(px(12.))
                            .bg(theme::tint_fill(theme::DANGER, 0.14, 0.04))
                            .border_1()
                            .border_color(hsla(theme::DANGER, 0.32))
                            .child(icon(Icon::Alert, 15., theme::DANGER))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme::DANGER_TEXT))
                                    .child(format!(
                                        "{}：{}{}",
                                        conflict.title,
                                        conflict.detail,
                                        conflict
                                            .other
                                            .and_then(|other| self.binding(other))
                                            .map(|other| format!(
                                                "（{}，#{}）",
                                                other.message, other.spec.id
                                            ))
                                            .unwrap_or_default()
                                    )),
                            ),
                    )
                })
                .into_any_element(),
        ];
        body.extend(self.draft_fields(
            &binding.spec,
            true,
            Some("作为面板卡片名称；仅提示动作会显示 4 秒浮层。"),
            cx,
        ));
        body.extend([
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(10.))
                .bg(rgb(theme::BACKGROUND))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(icon(Icon::Pulse, 14., theme::TEXT_DIM))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(action_status),
                )
                .into_any_element(),
            caption("测试提示不计入触发次数。").into_any_element(),
        ]);
        let footer = Self::draft_footer()
            .child(Self::save_button(
                "save",
                "保存触发器",
                changed && conflict.is_none() && draft_available && !awaiting,
                cx,
            ))
            .child(
                icon_button("preview", Icon::Play, "测试提示", Tone::Secondary, true)
                    .on_click(cx.listener(|this, _, _, cx| this.preview_draft(cx))),
            )
            .child(
                if confirming {
                    button("delete", "确认删除", Tone::DangerSolid, true)
                } else {
                    glyph_button("delete", Icon::Trash, Tone::Danger, true)
                        .border_1()
                        .border_color(hsla(theme::DANGER, 0.3))
                }
                .on_click(cx.listener(move |this, _, _, cx| this.remove_rule(id, cx))),
            )
            .into_any_element();
        (body, Some(footer))
    }

    pub(super) fn render_inspector(
        &self,
        selected: Option<&Binding>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let package_result = self.package_result(cx);
        let (body, footer) = if self.recording {
            self.render_recording()
        } else if let Some(spec) = &self.pending {
            self.render_captured(spec, cx)
        } else if let Some(binding) = selected {
            self.render_edit(binding, cx)
        } else {
            (
                vec![
                    Self::inspector_header("触发器详情", div()).into_any_element(),
                    div()
                        .pt(px(120.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(14.))
                        .child(icon_tile(Icon::Keyboard, theme::ACCENT, 48.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("选择一个触发器查看详情，或录制新组合。"),
                        )
                        .child(
                            icon_button(
                                "record-empty",
                                Icon::Record,
                                "录制组合",
                                Tone::Primary,
                                self.listener() == Listener::Listening,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.start_recording(cx))),
                        )
                        .into_any_element(),
                ],
                None,
            )
        };
        div()
            .w(px(320.))
            .flex_none()
            .mt(px(2.))
            .mr(px(14.))
            .mb(px(14.))
            .rounded(px(8.))
            .bg(rgb(theme::INSPECTOR))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("inspector")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .children(body.into_iter().map(|part| div().flex_none().child(part)))
                    .map(|el| self.smooth_scroll.wrap("inspector", el)),
            )
            .when_some(footer, |el, footer| {
                el.child(
                    div()
                        .flex_none()
                        .px(px(16.))
                        .py(px(14.))
                        .rounded_b(px(7.))
                        .bg(rgb(theme::INSPECTOR))
                        .border_t_1()
                        .border_color(rgb(theme::DIVIDER))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .when_some(package_result, |element, result| element.child(result))
                        .child(footer),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_edited_fields_count_as_changes() {
        let binding = &settings::defaults()[0];
        let mut draft = BindingDraft {
            message: binding.message.clone(),
            trigger: Ok(binding.spec.clone()),
            action: Ok(binding.action.clone()),
            scene: None,
        };
        assert!(!draft.differs_from(binding));

        draft.trigger = Err("触发参数无效".into());
        assert!(draft.differs_from(binding));

        draft.trigger = Ok(binding.spec.clone());
        draft.action = Err("动作参数无效".into());
        assert!(draft.differs_from(binding));
    }
}
