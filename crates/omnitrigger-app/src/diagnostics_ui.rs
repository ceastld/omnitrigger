//! 输入诊断只展示当前监听的快照，按需构造各组排障明细。
use crate::{
    card,
    theme::{
        self, caps_for_buttons, combo, icon, icon_button, icon_tile, rgb, status_pill,
        text_tooltip, CapSize, Tone,
    },
    thousands, Icon, Listener, Workspace,
};
use gpui::{div, prelude::*, px, Context, Div, FontWeight, SharedString, Stateful};
use omnitrigger_windows::{HoldOutcome, HoldStartRejection, ListenerDiagnostics};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Input,
    Hold,
    Panel,
}

impl Section {
    fn header(self) -> (&'static str, Icon, &'static str) {
        match self {
            Self::Input => ("diag-input", Icon::Pulse, "监听与补发"),
            Self::Hold => ("diag-hold", Icon::Clock, "长按判定"),
            Self::Panel => ("diag-panel", Icon::Panel, "面板显示与收起"),
        }
    }
}

fn age(ms: Option<u64>) -> String {
    match ms {
        None => "等待输入".into(),
        Some(0..1000) => "刚刚".into(),
        Some(ms) if ms < 60_000 => format!("{} 秒前", ms / 1000),
        Some(ms) if ms < 3_600_000 => format!("{} 分钟前", ms / 60_000),
        Some(ms) => format!("{} 小时前", ms / 3_600_000),
    }
}

fn device(glyph: Icon, tint: u32, name: &'static str, count: u64, last: Option<u64>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon_tile(glyph, tint, 32.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(26.))
                        .child(thousands(count)),
                )
                .child(muted(age(last))),
        )
}

fn overview(d: &ListenerDiagnostics) -> Div {
    let held = caps_for_buttons(&d.held);
    card()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .child(device(
                    Icon::Keyboard,
                    theme::ACCENT,
                    "键盘事件",
                    d.keyboard_events,
                    d.last_keyboard_ms,
                ))
                .child(div().my(px(20.)).w(px(1.)).bg(rgb(theme::BORDER)))
                .child(device(
                    Icon::Mouse,
                    theme::VIOLET,
                    "鼠标事件",
                    d.mouse_events,
                    d.last_mouse_ms,
                )),
        )
        .child(
            div()
                .border_t_1()
                .border_color(rgb(theme::BORDER))
                .min_h(px(58.))
                .px(px(20.))
                .py(px(12.))
                .flex()
                .items_center()
                .gap(px(16.))
                .child(div().flex_none().child("当前按住"))
                .child(if held.is_empty() {
                    muted("无")
                } else {
                    combo(&held, CapSize::Medium).min_w_0()
                }),
        )
}

fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(theme::TEXT_MUTED))
        .child(text.into())
}

fn row(label: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(muted(label))
        .child(div().text_size(px(12.)).child(value.into()))
}

fn pair(left: Div, right: Div) -> Div {
    div()
        .flex()
        .gap(px(36.))
        .child(left.flex_1())
        .child(right.flex_1())
}

fn details() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(18.))
        .pt(px(6.))
        .pb(px(18.))
}

fn timing_row(label: &'static str, maximum_us: u64, slow: u64) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .text_size(px(12.))
        .child(muted(label).flex_1())
        .child(format!("{:.2} ms", maximum_us as f64 / 1000.))
        .child(div().w(px(104.)).text_right().child(thousands(slow)))
}

fn input_details(d: &ListenerDiagnostics, generation: u64) -> Div {
    details()
        .child(pair(
            row("监听编号", format!("#{generation}")),
            row("清理残留按键", thousands(d.recovered_buttons)),
        ))
        .child(pair(
            row("外部模拟输入", thousands(d.external_injected)),
            row("自身补发", thousands(d.self_replayed)),
        ))
        .child(pair(
            row("切窗取消", thousands(d.foreground_cancellations)),
            row("补发失败", thousands(d.replay_failures)),
        ))
        .child(
            div()
                .mt(px(4.))
                .pt(px(12.))
                .border_t_1()
                .border_color(rgb(theme::BORDER))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(muted("处理阶段").flex_1())
                .child(muted("最大耗时"))
                .child(muted("超过 50 ms").w(px(104.)).text_right()),
        )
        .child(timing_row(
            "监听处理",
            d.max_hook_work_us,
            d.slow_hook_work_count,
        ))
        .child(timing_row(
            "下游链",
            d.max_hook_chain_us,
            d.slow_hook_chain_count,
        ))
        .child(timing_row("后台补发", d.max_replay_us, d.slow_replay_count))
}

fn outcome_label(outcome: HoldOutcome) -> &'static str {
    match outcome {
        HoldOutcome::Matched => "已命中",
        HoldOutcome::ShortRelease => "提前松开",
        HoldOutcome::Movement => "移动取消",
        HoldOutcome::FocusChanged => "切窗取消",
        HoldOutcome::OtherButton => "其他按键打断",
        HoldOutcome::Wheel => "滚轮打断",
        HoldOutcome::Configuration => "配置变更取消",
        HoldOutcome::Paused => "暂停取消",
        HoldOutcome::Recording => "录制取消",
        HoldOutcome::Recovery => "恢复或错误取消",
    }
}

fn hold_details(d: &ListenerDiagnostics, max_late: u64) -> Div {
    let timer = if d.hold_timer_backend.is_empty() {
        "等待就绪"
    } else {
        d.hold_timer_backend
    };
    let mut body = details().child(row("计时方式", timer));
    if d.hold_terminal_downs == 0
        && d.hold_terminal_ups == 0
        && d.recent_hold_attempts.is_empty()
        && d.hold_not_started == 0
    {
        return body.child(muted("暂无长按记录"));
    }
    body = body
        .child(pair(
            row("按下", thousands(d.hold_terminal_downs)),
            row("释放", thousands(d.hold_terminal_ups)),
        ))
        .child(pair(
            row("开始计时", thousands(d.hold_started)),
            row("未开始", thousands(d.hold_not_started)),
        ))
        .when(d.hold_terminal_duplicate_downs > 0, |el| {
            el.child(row(
                "重复鼠标按下",
                thousands(d.hold_terminal_duplicate_downs),
            ))
        })
        .when_some(d.last_hold_start_rejection, |el, rejection| {
            el.child(row(
                "最近未开始原因",
                match rejection {
                    HoldStartRejection::Paused => "监听暂停",
                    HoldStartRejection::Recording => "正在录制",
                    HoldStartRejection::ExtraHeld => "其他按键仍按住",
                    HoldStartRejection::ExistingPress => "尚未收到该键释放",
                    HoldStartRejection::Unmatched => "组合未匹配",
                },
            ))
        });
    if d.recent_hold_attempts.is_empty() {
        return body;
    }
    body.child(pair(
        row("长按命中", thousands(d.hold_triggered)),
        row("移动取消", thousands(d.hold_cancelled_movement)),
    ))
    .child(pair(
        row("切窗取消", thousands(d.hold_cancelled_focus)),
        row("短按及其他取消", thousands(d.hold_cancelled_other)),
    ))
    .when_some(d.last_hold_lateness_ms, |el, late| {
        el.child(pair(
            row("最近超出阈值", format!("{late} ms")),
            row("最多超出", format!("{max_late} ms")),
        ))
    })
    .child(
        row("最近 8 次长按结果", "耗时 / 阈值")
            .mt(px(4.))
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(theme::BORDER)),
    )
    .children(d.recent_hold_attempts.iter().rev().map(|attempt| {
        row(
            outcome_label(attempt.outcome),
            format!("{} / {} ms", attempt.elapsed_ms, attempt.threshold_ms),
        )
    }))
}

fn control(element: Stateful<Div>) -> Stateful<Div> {
    element
        .focusable()
        .tab_stop(true)
        .focus(|s| s.bg(rgb(theme::SELECTED)).text_color(rgb(theme::TEXT)))
}

impl Workspace {
    fn panel_details(&self) -> Div {
        let show = &self.panel_show_stats;
        let panel = &self.panel_diagnostics;
        if show.requested == 0 && panel.present_count == 0 && self.last_panel_latency.is_none() {
            return details().child(muted("尚未呼出面板"));
        }
        details()
            .when(!show.last.is_empty(), |el| {
                el.child(row("最近显示", show.last))
            })
            .child(row("最近面板事件", panel.last_event))
            .child(pair(
                row("呼出请求", thousands(show.requested)),
                row("原生提交", thousands(show.submitted)),
            ))
            .child(pair(
                row("跳过", thousands(show.skipped)),
                row("失败", thousands(show.failed)),
            ))
            .child(row("呈现请求", thousands(panel.present_count)))
            .child(pair(
                row("收起", thousands(panel.hide_count)),
                row("失焦收起", thousands(panel.focus_dismiss_count)),
            ))
            .when_some(self.last_panel_latency.as_ref(), |el, latency| {
                el.child(
                    pair(
                        row("上次长按至面板提交", format!("{} ms", latency.total_ms)),
                        row("最长", format!("{} ms", self.max_panel_total_ms)),
                    )
                    .mt(px(4.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(rgb(theme::BORDER)),
                )
                .child(pair(
                    row("判定", format!("{} ms", latency.held_ms)),
                    row("阈值", format!("{} ms", latency.threshold_ms)),
                ))
                .child(row(
                    "判定后的界面耗时",
                    format!("{} ms", latency.queue_ms.saturating_add(latency.display_ms)),
                ))
                .child(pair(
                    row("通知", format!("{} ms", latency.queue_ms)),
                    row("显示", format!("{} ms", latency.display_ms)),
                ))
            })
    }

    fn rebuild_button(&self, tone: Tone, cx: &mut Context<Self>) -> Stateful<Div> {
        control(icon_button(
            "diag-rebuild",
            Icon::Refresh,
            "重建监听",
            tone,
            true,
        ))
        .tooltip(text_tooltip(
            "请先松开按键和鼠标按钮。重建会保留触发器和暂停状态。".into(),
        ))
        .on_click(cx.listener(|this, _, _, cx| this.rebuild_backend(cx)))
    }

    fn diagnostic_group(&self, section: Section, cx: &mut Context<Self>) -> Div {
        let (id, glyph, title) = section.header();
        let open = self.diagnostic_section == Some(section);
        let header = control(div().id(id))
            .h(px(52.))
            .px(px(18.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(theme::SURFACE_HI)))
            .child(icon(
                glyph,
                16.,
                if open { theme::ACCENT } else { theme::ICON },
            ))
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
            .child(icon(
                if open { Icon::ArrowUp } else { Icon::ArrowDown },
                14.,
                theme::ICON,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.diagnostic_section = (!open).then_some(section);
                cx.notify();
            }));
        div().flex().flex_col().child(header).when(open, |el| {
            el.child(match section {
                Section::Input => input_details(&self.diagnostics, self.listener_generation).when(
                    self.listener() == Listener::Paused,
                    |el| {
                        el.child(
                            div()
                                .flex()
                                .justify_end()
                                .child(self.rebuild_button(Tone::Secondary, cx)),
                        )
                    },
                ),
                Section::Hold => hold_details(&self.diagnostics, self.max_hold_lateness_ms),
                Section::Panel => self.panel_details(),
            })
        })
    }

    pub(super) fn render_diagnostics(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let listener = self.listener();
        let title = div()
            .text_size(px(19.))
            .font_weight(FontWeight::BOLD)
            .child("输入诊断");
        let header = div()
            .min_h(px(34.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(title);
        let page = div()
            .pt(px(6.))
            .pb(px(18.))
            .pl(px(20.))
            .pr(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.));
        let page = if let Some((label, tint)) = live_status(listener) {
            page.child(
                header
                    .child(status_pill(label, tint))
                    .child(div().flex_1())
                    .when(listener == Listener::Listening, |el| {
                        el.child(self.rebuild_button(Tone::Secondary, cx))
                    })
                    .when(listener == Listener::Paused, |el| {
                        el.child(
                            control(icon_button(
                                "diag-resume",
                                Icon::Play,
                                "恢复监听",
                                Tone::Primary,
                                true,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.set_paused(false, cx))),
                        )
                    }),
            )
            .child(overview(&self.diagnostics))
            .child(
                card()
                    .flex()
                    .flex_col()
                    .child(self.diagnostic_group(Section::Input, cx))
                    .child(
                        self.diagnostic_group(Section::Hold, cx)
                            .border_t_1()
                            .border_color(rgb(theme::BORDER)),
                    )
                    .child(
                        self.diagnostic_group(Section::Panel, cx)
                            .border_t_1()
                            .border_color(rgb(theme::BORDER)),
                    ),
            )
        } else {
            let (glyph, tint, message) = match listener {
                Listener::Suspended => (Icon::Pulse, theme::TEXT_MUTED, "测试配置未开启监听"),
                Listener::Offline => (Icon::Alert, theme::DANGER, "监听已断开"),
                Listener::Rebuilding => (Icon::Refresh, theme::ACCENT, "正在重建监听…"),
                _ => (Icon::Pulse, theme::ACCENT, "正在连接键盘和鼠标…"),
            };
            page.child(header)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(14.))
                        .py(px(88.))
                        .child(icon_tile(glyph, tint, 52.))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(message),
                        )
                        .when(listener == Listener::Offline, |el| {
                            el.child(muted("请先松开按键和鼠标按钮"))
                                .child(self.rebuild_button(Tone::Primary, cx))
                        }),
                )
                .when(
                    self.panel_show_stats.requested > 0 || self.panel_diagnostics.present_count > 0,
                    |el| el.child(card().child(self.diagnostic_group(Section::Panel, cx))),
                )
        };
        let scroll = div()
            .id("diagnostics")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(page);
        self.smooth_scroll
            .wrap("diagnostics", scroll)
            .with_scrollbar()
    }
}

fn live_status(listener: Listener) -> Option<(&'static str, u32)> {
    match listener {
        Listener::Listening => Some(("监听中", theme::ACCENT)),
        Listener::Paused => Some(("已暂停", theme::TEXT_MUTED)),
        Listener::Recording => Some(("录制中", theme::RECORD)),
        Listener::Starting | Listener::Rebuilding | Listener::Offline | Listener::Suspended => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_listener_never_presents_stale_input_as_live() {
        for state in [
            Listener::Suspended,
            Listener::Starting,
            Listener::Offline,
            Listener::Rebuilding,
        ] {
            assert!(live_status(state).is_none());
        }
        for state in [Listener::Listening, Listener::Paused, Listener::Recording] {
            assert!(live_status(state).is_some());
        }
    }

    #[test]
    fn event_age_distinguishes_no_input_from_recent_activity() {
        assert_eq!(age(None), "等待输入");
        assert_eq!(age(Some(999)), "刚刚");
        assert_eq!(age(Some(1000)), "1 秒前");
        assert_eq!(age(Some(59_999)), "59 秒前");
        assert_eq!(age(Some(60_000)), "1 分钟前");
        assert_eq!(age(Some(3_600_000)), "1 小时前");
    }
}
