//! 共享进程选择器。读取进程快照在后台运行，配置中只写入进程名称。

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{caption, icon, message_input::MessageInput, section_title, theme, Icon, Workspace};
use gpui::{
    div, img, prelude::*, px, AnyElement, App, Context, Entity, Focusable, KeyDownEvent,
    RenderImage, Window,
};

const RESULT_LIMIT: usize = 8;

pub(super) fn list_text(input: &Entity<MessageInput>, cx: &App) -> Vec<String> {
    split_names(input.read(cx).text_ref()).collect()
}

pub(super) fn split_names(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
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
    cx.observe(&input, |this, input, cx| {
        if this
            .process_picker
            .is_open_for(&ProcessTarget::Field(input))
        {
            this.load_visible_process_icons(cx);
        }
        cx.notify();
    })
    .detach();
    input
}

fn name_key(name: &str) -> String {
    if name.starts_with('@') {
        return name.to_owned();
    }
    omnitrigger_core::canonical_process_name(name).unwrap_or_else(|| name.to_owned())
}

enum ProcessEntryKind {
    Executable { window_title: Option<String> },
    AppSet,
    ShellSurface,
}

struct ProcessEntry {
    name: String,
    kind: ProcessEntryKind,
}

impl ProcessEntry {
    fn extra(name: String) -> Self {
        let kind = if name.starts_with('@') {
            ProcessEntryKind::AppSet
        } else {
            ProcessEntryKind::ShellSurface
        };
        Self { name, kind }
    }

    fn label(&self) -> &str {
        match (&self.kind, self.name.as_str()) {
            (ProcessEntryKind::ShellSurface, "desktop") => "桌面",
            (ProcessEntryKind::ShellSurface, "taskbar") => "任务栏",
            _ => &self.name,
        }
    }

    fn description(&self) -> Option<&str> {
        match &self.kind {
            ProcessEntryKind::Executable { window_title } => window_title.as_deref(),
            ProcessEntryKind::AppSet => Some("应用集合"),
            ProcessEntryKind::ShellSurface => Some(&self.name),
        }
    }

    fn match_rank(&self, query: &str) -> Option<u8> {
        let name = self.name.to_lowercase();
        let label = self.label().to_lowercase();
        if name.starts_with(query) || label.starts_with(query) {
            Some(0)
        } else if name.contains(query) || label.contains(query) {
            Some(1)
        } else if matches!(self.kind, ProcessEntryKind::Executable { .. })
            && self
                .description()
                .is_some_and(|title| title.to_lowercase().contains(query))
        {
            Some(2)
        } else {
            None
        }
    }

    fn fallback_icon(&self) -> Icon {
        match self.kind {
            ProcessEntryKind::Executable { .. } => Icon::Browser,
            ProcessEntryKind::AppSet => Icon::Layers,
            ProcessEntryKind::ShellSurface => Icon::Panel,
        }
    }
}

fn running_entries() -> Result<Vec<ProcessEntry>, String> {
    let names = omnitrigger_windows::running_process_names()?;
    let mut titles = HashMap::new();
    for window in omnitrigger_windows::list_open_windows().unwrap_or_default() {
        if let Some(name) = window.process {
            titles.entry(name_key(&name)).or_insert(window.title);
        }
    }
    let mut entries = names
        .into_iter()
        .map(|name| {
            let window_title = titles
                .remove(&name_key(&name))
                .filter(|title| !title.eq_ignore_ascii_case(&name));
            ProcessEntry {
                name,
                kind: ProcessEntryKind::Executable { window_title },
            }
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.description().is_none());
    Ok(entries)
}

fn load_process_icons(names: Vec<String>) -> Vec<(String, Option<Arc<RenderImage>>)> {
    let references: Vec<_> = names.iter().map(String::as_str).collect();
    let mut icons = omnitrigger_windows::running_process_icons(&references);
    let size = omnitrigger_windows::PROCESS_ICON_SIZE;
    names
        .into_iter()
        .map(|name| {
            let key = name_key(&name);
            let image = icons
                .remove(&key)
                .and_then(|pixels| image::RgbaImage::from_raw(size, size, pixels))
                .map(|buffer| Arc::new(RenderImage::new([image::Frame::new(buffer)])));
            (key, image)
        })
        .collect()
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ProcessTarget {
    Field(Entity<MessageInput>),
    Exclusions,
}

impl ProcessTarget {
    fn selected(&self, workspace: &Workspace, cx: &App) -> HashSet<String> {
        match self {
            Self::Field(field) => list_text(field, cx)
                .iter()
                .map(|name| name_key(name))
                .collect(),
            Self::Exclusions => workspace
                .excluded_applications
                .names()
                .iter()
                .cloned()
                .collect(),
        }
    }
}

pub(super) struct ProcessPicker {
    query: Entity<MessageInput>,
    target: Option<ProcessTarget>,
    entries: Vec<ProcessEntry>,
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    loading_icons: bool,
    active: usize,
    loading: bool,
    error: Option<String>,
    input_error: Option<String>,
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
            this.process_picker.input_error = None;
            this.load_visible_process_icons(cx);
            cx.notify();
        })
        .detach();
        Self {
            query,
            target: None,
            entries: Vec::new(),
            icons: HashMap::new(),
            loading_icons: false,
            active: 0,
            loading: false,
            error: None,
            input_error: None,
            generation: 0,
        }
    }

    pub(super) fn close(&mut self, cx: &mut App) {
        self.target = None;
        self.entries.clear();
        self.generation = self.generation.wrapping_add(1);
        self.loading_icons = false;
        let icons = std::mem::take(&mut self.icons);
        if !icons.is_empty() {
            cx.defer(move |cx| {
                for image in icons.into_values().flatten() {
                    cx.drop_image(image, None);
                }
            });
        }
    }

    fn is_open_for(&self, target: &ProcessTarget) -> bool {
        self.target.as_ref() == Some(target)
    }

    fn matches(&self, mut seen: HashSet<String>, cx: &App) -> (Vec<&ProcessEntry>, usize) {
        let query = self.query.read(cx).text_ref().trim().to_lowercase();
        let mut matches: Vec<_> = self
            .entries
            .iter()
            .filter_map(|entry| entry.match_rank(&query).map(|rank| (rank, entry)))
            .filter(|(_, entry)| seen.insert(name_key(&entry.name)))
            .collect();
        matches.sort_by_key(|(rank, _)| *rank);
        let count = matches.len();
        matches.truncate(RESULT_LIMIT);
        (matches.into_iter().map(|(_, entry)| entry).collect(), count)
    }
}

impl Workspace {
    pub(super) fn open_process_picker(
        &mut self,
        target: ProcessTarget,
        extras: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.process_picker.is_open_for(&target) {
            self.dismiss_process_picker(window, cx);
            return;
        }
        let picker = &mut self.process_picker;
        picker.close(cx);
        let generation = picker.generation;
        let placeholder = if target == ProcessTarget::Exclusions {
            "搜索或输入进程名，可用英文分号批量添加"
        } else if extras.is_empty() {
            "搜索进程名或窗口标题"
        } else {
            "搜索进程、窗口标题或集合"
        };
        picker.target = Some(target);
        picker.entries = extras.into_iter().map(ProcessEntry::extra).collect();
        picker.loading = true;
        picker.error = None;
        picker.input_error = None;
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
                .spawn(async { running_entries() })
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
                this.load_visible_process_icons(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn load_visible_process_icons(&mut self, cx: &mut Context<Self>) {
        let picker = &self.process_picker;
        let Some(target) = picker.target.as_ref().filter(|_| !picker.loading_icons) else {
            return;
        };
        let names: Vec<_> = picker
            .matches(target.selected(self, cx), cx)
            .0
            .into_iter()
            .filter(|entry| matches!(entry.kind, ProcessEntryKind::Executable { .. }))
            .filter(|entry| !picker.icons.contains_key(&name_key(&entry.name)))
            .map(|entry| entry.name.clone())
            .collect();
        if names.is_empty() {
            return;
        }
        self.process_picker.loading_icons = true;
        let generation = self.process_picker.generation;
        cx.spawn(async move |this, cx| {
            let icons = cx
                .background_executor()
                .spawn(async move { load_process_icons(names) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let picker = &mut this.process_picker;
                if generation != picker.generation {
                    return;
                }
                picker.loading_icons = false;
                picker.icons.extend(icons);
                // 搜索可能在上一批图标加载期间再次变化。
                this.load_visible_process_icons(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn dismiss_process_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.process_picker.target.as_ref() {
            Some(ProcessTarget::Field(field)) => field.read(cx).focus_handle(cx).focus(window),
            Some(ProcessTarget::Exclusions) => self.excluded_applications.add_focus.focus(window),
            None => return,
        }
        self.process_picker.close(cx);
        cx.notify();
    }

    fn pick_process(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.process_picker.target.as_ref() {
            Some(ProcessTarget::Exclusions) => {
                if let Err(error) = self.excluded_applications.add(value) {
                    self.process_picker.input_error = Some(error);
                    cx.notify();
                    return;
                }
            }
            Some(ProcessTarget::Field(field)) => {
                let mut entries = list_text(field, cx);
                if !entries
                    .iter()
                    .any(|entry| name_key(entry) == name_key(value))
                {
                    entries.push(value.to_owned());
                    field.update(cx, |input, cx| input.set_text(entries.join("; "), cx));
                }
            }
            None => return,
        }
        self.dismiss_process_picker(window, cx);
    }

    pub(super) fn render_process_picker(
        &self,
        target: &ProcessTarget,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = &self.process_picker;
        if !picker.is_open_for(target) {
            return None;
        }
        let exclusions = *target == ProcessTarget::Exclusions;
        let (entries, count) = picker.matches(target.selected(self, cx), cx);
        let query = picker.query.read(cx).text_ref().trim().to_owned();
        let status = if picker.loading {
            Some("正在读取运行中的进程…".into())
        } else if let Some(error) = &picker.error {
            Some(format!("{error} 可以手动填写进程名。"))
        } else if entries.is_empty() && !exclusions {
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
                let value = entry.name.clone();
                let graphic = picker
                    .icons
                    .get(&name_key(&value))
                    .and_then(Option::as_ref)
                    .cloned()
                    .map(|image| img(image).size(px(22.)).into_any_element())
                    .unwrap_or_else(|| {
                        icon(entry.fallback_icon(), 17., theme::TEXT_MUTED).into_any_element()
                    });
                theme::button(
                    ("process-picker-option", index as u64),
                    "",
                    if active == index {
                        theme::Tone::Secondary
                    } else {
                        theme::Tone::Ghost
                    },
                    true,
                )
                .h(px(40.))
                .px(px(9.))
                .gap(px(8.))
                .justify_start()
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(graphic),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_color(theme::rgb(theme::TEXT))
                                .truncate()
                                .child(entry.label().to_owned()),
                        )
                        .when_some(entry.description(), |el, description| {
                            el.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme::rgb(theme::TEXT_MUTED))
                                    .truncate()
                                    .child(description.to_owned()),
                            )
                        }),
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.pick_process(&value, window, cx)),
                )
            })
            .collect::<Vec<_>>();
        let entries: Vec<_> = entries
            .into_iter()
            .map(|entry| entry.name.clone())
            .collect();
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(picker.query.clone()))
                        .when(exclusions, |row| {
                            let value = query.clone();
                            row.child(
                                theme::button(
                                    "add-process-name",
                                    "按名称添加",
                                    theme::Tone::Secondary,
                                    !value.is_empty(),
                                )
                                .when(
                                    !value.is_empty(),
                                    |button| {
                                        button.on_click(cx.listener(move |this, _, window, cx| {
                                            this.pick_process(&value, window, cx);
                                        }))
                                    },
                                ),
                            )
                        }),
                )
                .when_some(picker.input_error.clone(), |el, error| {
                    el.child(caption(error).text_color(theme::rgb(theme::DANGER)))
                })
                .when_some(status, |element, status| element.child(caption(status)))
                .children(options)
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => this.dismiss_process_picker(window, cx),
                        "up" if !entries.is_empty() => {
                            this.process_picker.active = active.saturating_sub(1)
                        }
                        "down" if !entries.is_empty() => {
                            this.process_picker.active = (active + 1).min(entries.len() - 1)
                        }
                        "enter" if !event.is_held => {
                            if this.process_picker.query.read(cx).is_composing() {
                                return;
                            }
                            if let Some(value) = entries.get(active) {
                                this.pick_process(value, window, cx);
                            } else if exclusions
                                && !query.is_empty()
                                && !this.process_picker.loading
                            {
                                this.pick_process(&query, window, cx);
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
        let target = ProcessTarget::Field(field.clone());
        let picker = self.render_process_picker(&target, cx);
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
                            if picker.is_some() {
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
            .children(picker)
    }
}
