//! 共享进程选择器。读取进程快照在后台运行，配置中只写入进程名称。

use crate::{caption, message_input::MessageInput, section_title, theme, Workspace};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, Focusable, KeyDownEvent, Window,
};

const RESULT_LIMIT: usize = 8;

pub(super) fn list_text(input: &Entity<MessageInput>, cx: &App) -> Vec<String> {
    input
        .read(cx)
        .text_ref()
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn list_input(
    placeholder: &str,
    value: String,
    cx: &mut Context<Workspace>,
) -> Entity<MessageInput> {
    let input = cx.new(|cx| {
        let mut input = MessageInput::new(cx);
        input.set_placeholder(placeholder.to_owned());
        input.set_text(value, cx);
        input
    });
    cx.observe(&input, |_, _, cx| cx.notify()).detach();
    input
}

fn name_key(name: &str) -> String {
    if name.starts_with('@') {
        return name.to_owned();
    }
    omnitrigger_core::canonical_process_name(name).unwrap_or_else(|| name.to_owned())
}

pub(super) struct ProcessPicker {
    query: Entity<MessageInput>,
    target: Option<Entity<MessageInput>>,
    entries: Vec<String>,
    active: usize,
    loading: bool,
    error: Option<String>,
    generation: u64,
}

impl ProcessPicker {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let query = cx.new(|cx| {
            let mut input = MessageInput::new(cx);
            input.set_placeholder("搜索进程名或集合名");
            input
        });
        cx.observe(&query, |this, _, cx| {
            this.process_picker.active = 0;
            cx.notify();
        })
        .detach();
        Self {
            query,
            target: None,
            entries: Vec::new(),
            active: 0,
            loading: false,
            error: None,
            generation: 0,
        }
    }

    pub(super) fn close(&mut self) {
        self.target = None;
        self.generation = self.generation.wrapping_add(1);
    }

    fn for_field(&self, field: &Entity<MessageInput>) -> bool {
        self.target.as_ref() == Some(field)
    }

    fn matches(&self, target: &Entity<MessageInput>, cx: &App) -> (Vec<String>, usize) {
        let existing: std::collections::BTreeSet<_> = list_text(target, cx)
            .iter()
            .map(|entry| name_key(entry))
            .collect();
        let query = self.query.read(cx).text_ref().trim().to_lowercase();
        let mut matches: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| !existing.contains(&name_key(entry)))
            .filter(|entry| entry.to_lowercase().contains(&query))
            .collect();
        if !query.is_empty() {
            matches.sort_by_key(|entry| !entry.to_lowercase().starts_with(&query));
        }
        let count = matches.len();
        (
            matches.into_iter().take(RESULT_LIMIT).cloned().collect(),
            count,
        )
    }
}

impl Workspace {
    pub(super) fn open_process_picker(
        &mut self,
        field: Entity<MessageInput>,
        extras: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.process_picker.for_field(&field) {
            self.process_picker.close();
            cx.notify();
            return;
        }
        let picker = &mut self.process_picker;
        picker.close();
        let generation = picker.generation;
        picker.target = Some(field);
        let placeholder = if extras.is_empty() {
            "搜索进程名"
        } else {
            "搜索进程名、集合名或系统界面"
        };
        picker.entries = extras;
        picker.loading = true;
        picker.error = None;
        picker.active = 0;
        picker.query.update(cx, |input, cx| {
            input.set_placeholder(placeholder);
            input.set_text("", cx);
        });
        picker.query.read(cx).focus_handle(cx).focus(window);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { omnitrigger_windows::running_process_names() })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.process_picker;
                if state.generation != generation {
                    return;
                }
                state.loading = false;
                match result {
                    Ok(entries) => state.entries.extend(entries),
                    Err(error) => state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_process(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.process_picker.target.clone() {
            let mut entries = list_text(&field, cx);
            if !entries
                .iter()
                .any(|entry| name_key(entry) == name_key(value))
            {
                entries.push(value.to_owned());
                field.update(cx, |input, cx| input.set_text(entries.join("; "), cx));
            }
            self.process_picker.close();
            field.read(cx).focus_handle(cx).focus(window);
            cx.notify();
        }
    }

    pub(super) fn render_process_picker(
        &self,
        field: &Entity<MessageInput>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = &self.process_picker;
        if !picker.for_field(field) {
            return None;
        }
        let (entries, count) = picker.matches(field, cx);
        let status = if picker.loading {
            Some("正在读取运行中的进程…".into())
        } else if let Some(error) = &picker.error {
            Some(format!("{error} 可以手动填写进程名。"))
        } else if entries.is_empty() {
            Some("没有可添加的匹配项。可以手动填写进程名。".into())
        } else if count > RESULT_LIMIT {
            Some(format!("共 {count} 项，请缩小搜索范围。"))
        } else {
            None
        };
        let active = picker.active.min(entries.len().saturating_sub(1));
        let options = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let value = entry.clone();
                theme::button(
                    ("process-picker-option", index as u64),
                    entry.clone(),
                    if active == index {
                        theme::Tone::Secondary
                    } else {
                        theme::Tone::Ghost
                    },
                    true,
                )
                .justify_start()
                .on_click(
                    cx.listener(move |this, _, window, cx| this.pick_process(&value, window, cx)),
                )
            })
            .collect::<Vec<_>>();
        Some(
            div()
                .id("process-picker")
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::rgb(theme::BORDER))
                .child(section_title("选择进程"))
                .child(picker.query.clone())
                .when_some(status, |element, status| element.child(caption(status)))
                .children(options)
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            let field = this.process_picker.target.clone();
                            this.process_picker.close();
                            if let Some(field) = field {
                                field.read(cx).focus_handle(cx).focus(window);
                            }
                        }
                        "up" if !entries.is_empty() => {
                            this.process_picker.active = active.saturating_sub(1)
                        }
                        "down" if !entries.is_empty() => {
                            this.process_picker.active = (active + 1).min(entries.len() - 1)
                        }
                        "enter" if !event.is_held => {
                            if let Some(value) = entries.get(active) {
                                this.pick_process(value, window, cx);
                            }
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(super) fn process_list(
        &self,
        id: &'static str,
        field: &Entity<MessageInput>,
        extras: Vec<String>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let target = field.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(field.clone()))
                    .child(
                        theme::button(
                            id,
                            if self.process_picker.for_field(field) {
                                "收起进程"
                            } else {
                                "选择进程"
                            },
                            theme::Tone::Secondary,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_process_picker(target.clone(), extras.clone(), window, cx)
                            },
                        )),
                    ),
            )
            .children(self.render_process_picker(field, cx))
    }
}
