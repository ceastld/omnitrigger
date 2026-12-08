//! 触发器浏览页的交互状态与 GPUI 视图。

use std::{cell::Cell, collections::HashSet, rc::Rc};

use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable as _, FontWeight,
    ScrollHandle, Stateful, Window,
};

use crate::{
    action_look, browse_row, caption, heading, prefix_caps, row_detail,
    theme::{
        self, caps_for, combo, hsla, icon, icon_button, icon_tile, rgb, segment, switch, CapSize,
        Tone,
    },
    thousands, trigger_browse, trigger_input_map, Binding, Icon, Listener, MessageInput, Workspace,
};

/// 触发器页工具栏中展开的下拉。
#[derive(Clone, Copy, PartialEq, Eq)]
enum TriggerMenu {
    Facet(trigger_browse::Facet),
    Group,
}

/// 触发器页的浏览方式。
#[derive(Clone, Copy, PartialEq, Eq)]
enum TriggerView {
    List,
    Keyboard,
    Mouse,
}

/// 下拉中的一个选项。
#[derive(Clone, Copy)]
enum TriggerChoice {
    Facet(trigger_browse::Facet, Option<trigger_browse::FacetValue>),
    Group(trigger_browse::GroupBy),
}

/// 搜索、筛选、分组和视图位置只在本次运行内保留。
pub(super) struct TriggerBrowseUi {
    search: Entity<MessageInput>,
    filter: trigger_browse::Filter,
    group: trigger_browse::GroupBy,
    collapsed: HashSet<String>,
    menu: Option<TriggerMenu>,
    view: TriggerView,
    /// 键盘视图选中的前缀层；`None` 为全部层。
    layer: Option<String>,
    /// 键盘视图选中的键位。
    key: Option<u16>,
    mouse: Option<trigger_input_map::MousePart>,
    /// 键盘视图可用宽度（逻辑像素），由上一帧布局测得，用于让键盘随窗口缩放。
    board_width: Rc<Cell<f32>>,
    /// 列表视图的滚动位置，分组导航据此跳转并标出当前分组。
    list_scroll: ScrollHandle,
    /// 刚在导航中点选的分组；靠近列表底部时滚不到顶，滚动前一直标为当前。
    nav_pick: Option<String>,
}

impl TriggerBrowseUi {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let search = cx.new(|cx| {
            let mut input = MessageInput::new(cx).embedded();
            input.set_placeholder("搜索名称、动作、组合或应用");
            input
        });
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            search,
            filter: Default::default(),
            group: Default::default(),
            collapsed: HashSet::new(),
            menu: None,
            view: TriggerView::List,
            layer: None,
            key: None,
            mouse: None,
            board_width: Default::default(),
            list_scroll: ScrollHandle::new(),
            nav_pick: None,
        }
    }
}

impl Workspace {
    pub(super) fn reveal_trigger_in_list(&mut self, id: u64, cx: &mut Context<Self>) {
        self.trigger_browser.view = TriggerView::List;
        self.trigger_browser.menu = None;
        let rows = self.trigger_rows();
        let group_by = self.trigger_browser.group;
        let find_group = |query: &str, filter: &trigger_browse::Filter| {
            trigger_browse::browse(&rows, query, filter, group_by)
                .into_iter()
                .find(|group| group.ids.contains(&id))
        };
        let query = trigger_browse::normalize_query(&self.trigger_browser.search.read(cx).text());
        let group = find_group(&query, &self.trigger_browser.filter).or_else(|| {
            self.clear_trigger_filters(cx);
            find_group("", &self.trigger_browser.filter)
        });
        if let Some(group) = group {
            self.trigger_browser
                .collapsed
                .remove(&group_key(group_by, &group));
        }
    }

    /// 触发器页参与搜索与筛选的摘要，与绑定同序。
    fn trigger_rows(&self) -> Vec<trigger_browse::Row> {
        self.triggers
            .bindings()
            .iter()
            .map(|binding| {
                let ready = self.action_unavailable_reason(&binding.action).is_none();
                browse_row(binding, ready)
            })
            .collect()
    }

    fn apply_trigger_choice(&mut self, choice: TriggerChoice, cx: &mut Context<Self>) {
        match choice {
            TriggerChoice::Facet(facet, value) => self.trigger_browser.filter.set(facet, value),
            TriggerChoice::Group(group) => self.trigger_browser.group = group,
        }
        self.trigger_browser.menu = None;
        cx.notify();
    }

    fn clear_trigger_filters(&mut self, cx: &mut Context<Self>) {
        self.trigger_browser.filter = Default::default();
        self.trigger_browser.menu = None;
        self.trigger_browser
            .search
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.notify();
    }

    /// 工具栏中的一个下拉：按钮展开选项，点击选项后收起。
    fn trigger_dropdown(
        &self,
        menu: TriggerMenu,
        text: String,
        active: bool,
        align_right: bool,
        options: Vec<(String, Option<usize>, bool, TriggerChoice)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.trigger_browser.menu == Some(menu);
        let element = match menu {
            TriggerMenu::Facet(facet) => facet as u64,
            TriggerMenu::Group => 99,
        };
        let mut list = div()
            .absolute()
            .top(px(32.))
            .when(align_right, |el| el.right(px(0.)))
            .when(!align_right, |el| el.left(px(0.)))
            .min_w(px(176.))
            .p(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme::BORDER_MID))
            .bg(rgb(theme::SURFACE))
            .shadow(theme::lift(0.45))
            .occlude()
            .flex()
            .flex_col()
            .gap(px(2.));
        for (index, (label, count, selected, choice)) in options.into_iter().enumerate() {
            list = list.child(
                div()
                    .id(("trigger-option", element * 100 + index as u64))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(selected, |el| {
                        el.bg(rgb(theme::SURFACE_HI)).text_color(rgb(theme::ACCENT))
                    })
                    .hover(|style| style.bg(rgb(theme::SURFACE_HI)))
                    .child(div().flex_1().whitespace_nowrap().child(label))
                    .when_some(count, |el, count| {
                        el.child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(11.))
                                .text_color(rgb(theme::TEXT_FAINT))
                                .child(count.to_string()),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.apply_trigger_choice(choice, cx)),
                    ),
            );
        }
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id(("trigger-menu", element))
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(if active || open {
                        rgb(theme::ACCENT_LINE)
                    } else {
                        rgb(theme::BORDER_MID)
                    })
                    .when(active, |el| el.bg(rgb(theme::ACCENT_BG)))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(if active {
                        theme::ACCENT
                    } else {
                        theme::TEXT_MUTED
                    }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(|style| style.border_color(rgb(theme::BORDER_HI)))
                    .child(text)
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(theme::TEXT_FAINT))
                            .child(if open { "▲" } else { "▼" }),
                    )
                    // 按下即切换并阻止冒泡，避免页面的“点击空白处收起”立刻把它关掉。
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.trigger_browser.menu = if this.trigger_browser.menu == Some(menu) {
                                None
                            } else {
                                Some(menu)
                            };
                            cx.notify();
                        }),
                    ),
            )
            .when(open, |el| el.child(gpui::deferred(list).with_priority(1)))
    }

    fn render_trigger_toolbar(
        &self,
        rows: &[trigger_browse::Row],
        query: &str,
        shown: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let focused = self
            .trigger_browser
            .search
            .focus_handle(cx)
            .is_focused(window);
        let search = div()
            .h(px(34.))
            .px(px(12.))
            .rounded(px(6.))
            .bg(rgb(theme::BACKGROUND))
            .border_1()
            .border_color(if focused {
                theme::hsla(theme::ACCENT, 0.7)
            } else {
                rgb(theme::BORDER_MID).into()
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.trigger_browser.search.focus_handle(cx));
                }),
            )
            .child(icon(
                Icon::Search,
                14.,
                if focused {
                    theme::ACCENT
                } else {
                    theme::TEXT_FAINT
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.trigger_browser.search.clone()),
            );
        let mut facets = div().flex().flex_wrap().items_center().gap(px(6.));
        for facet in trigger_browse::Facet::ALL {
            let current = self.trigger_browser.filter.get(facet);
            let mut options = vec![(
                "全部".to_string(),
                None,
                current.is_none(),
                TriggerChoice::Facet(facet, None),
            )];
            for value in facet.options() {
                let count =
                    trigger_browse::facet_count(rows, query, &self.trigger_browser.filter, value);
                // 没有命中的选项不列出，避免点出空列表；已选中的始终保留以便取消。
                if count > 0 || current == Some(value) {
                    options.push((
                        value.label().to_string(),
                        Some(count),
                        current == Some(value),
                        TriggerChoice::Facet(facet, Some(value)),
                    ));
                }
            }
            facets = facets.child(self.trigger_dropdown(
                TriggerMenu::Facet(facet),
                format!(
                    "{}：{}",
                    facet.label(),
                    current.map_or("全部", |value| value.label())
                ),
                current.is_some(),
                false,
                options,
                cx,
            ));
        }
        if !query.is_empty() || !self.trigger_browser.filter.is_empty() {
            facets = facets.child(
                div()
                    .id("trigger-clear-filters")
                    .px(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(theme::TEXT_DIM))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::TEXT)))
                    .child("清除筛选")
                    .on_click(cx.listener(|this, _, _, cx| this.clear_trigger_filters(cx))),
            );
        }
        let enabled = rows
            .iter()
            .filter(|row| row.status != trigger_browse::StatusKind::Disabled)
            .count();
        let group_options = trigger_browse::GroupBy::ALL
            .into_iter()
            .map(|group| {
                (
                    group.label().to_string(),
                    None,
                    group == self.trigger_browser.group,
                    TriggerChoice::Group(group),
                )
            })
            .collect();
        facets = facets.child(div().flex_1()).child(
            div()
                .flex_none()
                .font_family(theme::MONO_FONT)
                .text_size(px(11.5))
                .text_color(rgb(theme::TEXT_FAINT))
                .child(format!(
                    "{shown} / {} 条 · {enabled} 启用 · 本次 {}",
                    rows.len(),
                    thousands(self.trigger_count)
                )),
        );
        if self.trigger_browser.view == TriggerView::List {
            facets = facets.child(self.trigger_dropdown(
                TriggerMenu::Group,
                self.trigger_browser.group.label().to_string(),
                false,
                true,
                group_options,
                cx,
            ));
        }
        let view = self.trigger_browser.view;
        let tab = |id: &'static str, label: &'static str, value: TriggerView| {
            segment(id, label, view == value).on_click(cx.listener(move |this, _, _, cx| {
                this.trigger_browser.view = value;
                this.trigger_browser.menu = None;
                cx.notify();
            }))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(search.flex_1().min_w_0())
                    .child(
                        theme::segments()
                            .flex_none()
                            .child(tab("trigger-view-list", "列表", TriggerView::List))
                            .child(tab("trigger-view-keyboard", "键盘", TriggerView::Keyboard))
                            .child(tab("trigger-view-mouse", "鼠标", TriggerView::Mouse)),
                    ),
            )
            .child(facets)
    }

    fn render_trigger_row(&self, binding: &Binding, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = binding.spec.id;
        let selected = self.pending.is_none() && !self.recording && self.selected == Some(id);
        let stats = self.triggers.stats(id);
        let (glyph, tint) = action_look(&binding.action);
        let (detail, detail_color) =
            row_detail(binding, self.action_unavailable_reason(&binding.action));
        // 标题行右侧：停用标记，或本次运行的命中次数与最近时间。
        let badge = if !binding.enabled {
            Some(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child("已停用"),
            )
        } else {
            (stats.hits > 0).then(|| {
                div()
                    .h(px(20.))
                    .px(px(7.))
                    .rounded(px(10.))
                    .bg(hsla(theme::VIOLET, 0.12))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .text_color(rgb(theme::VIOLET))
                    .child(icon(Icon::Bolt, 10., theme::VIOLET))
                    .child(match &stats.last {
                        Some(last) => format!("{} · {}", thousands(stats.hits), &last[..5]),
                        None => thousands(stats.hits),
                    })
            })
        };
        div()
            .id(("row-card", id))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(12.))
            .pr(px(12.))
            .py(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(hsla(theme::BORDER, 0.))
            .when(selected, |el| {
                el.bg(rgb(theme::SELECTED)).child(
                    div()
                        .absolute()
                        .left(px(-1.))
                        .top(px(18.))
                        .bottom(px(18.))
                        .w(px(2.))
                        .rounded(px(2.))
                        .bg(rgb(theme::ACCENT)),
                )
            })
            .when(!selected, |el| el.hover(|s| s.bg(rgb(theme::ROW))))
            .child(
                div()
                    .id(("row", id))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .when(!binding.enabled, |el| el.opacity(0.45))
                    .child(icon_tile(glyph, tint, 28.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(binding.message.clone()),
                                    )
                                    .when_some(badge, |el, badge| el.child(badge.flex_none())),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        combo(&caps_for(&binding.spec), CapSize::Small)
                                            .flex_none()
                                            .flex_nowrap(),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(rgb(detail_color))
                                            .child(detail),
                                    ),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx))),
            )
            .child(
                switch(("switch", id), binding.enabled)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_rule(id, cx))),
            )
    }

    fn render_group_header(
        &self,
        index: usize,
        group: &trigger_browse::Group,
        collapse_key: String,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let prefix = (self.trigger_browser.group == trigger_browse::GroupBy::Prefix
            && !group.key.is_empty())
        .then(|| {
            group
                .ids
                .first()
                .and_then(|id| self.triggers.bindings().iter().find(|b| b.spec.id == *id))
                .map(|binding| prefix_caps(&binding.spec))
        })
        .flatten();
        let count = if group.disabled > 0 {
            format!("{} · {} 停用", group.ids.len(), group.disabled)
        } else {
            group.ids.len().to_string()
        };
        div()
            .id(("trigger-group", index as u64))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(4.))
            .pt(px(if index == 0 { 2. } else { 12. }))
            .pb(px(4.))
            .cursor_pointer()
            .child(icon(
                if collapsed {
                    Icon::ArrowRight
                } else {
                    Icon::ArrowDown
                },
                10.,
                theme::TEXT_FAINT,
            ))
            .child(match prefix {
                Some(caps) => combo(&caps, CapSize::Small).flex_none().flex_nowrap(),
                None => div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(group.label.clone()),
            })
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child(count),
            )
            .child(div().flex_1().h(px(1.)).bg(rgb(theme::DIVIDER)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.trigger_browser.collapsed.remove(&collapse_key) {
                    this.trigger_browser.collapsed.insert(collapse_key.clone());
                }
                cx.notify();
            }))
    }

    /// 列表左侧的分组导航，顺序与列表一致。
    fn render_group_nav(
        &self,
        groups: &[trigger_browse::Group],
        headers: &[usize],
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let keys: Vec<String> = groups
            .iter()
            .map(|group| group_key(self.trigger_browser.group, group))
            .collect();
        let current = self
            .trigger_browser
            .nav_pick
            .as_ref()
            .and_then(|pick| keys.iter().position(|key| key == pick))
            .unwrap_or_else(|| {
                let top = self.trigger_browser.list_scroll.top_item();
                headers
                    .iter()
                    .rposition(|&header| header <= top)
                    .unwrap_or(0)
            });
        let mut nav = div()
            .id("trigger-nav")
            .flex_none()
            .w(px(168.))
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pr(px(10.))
            .border_r_1()
            .border_color(rgb(theme::DIVIDER))
            .child(
                div()
                    .px(px(10.))
                    .pt(px(2.))
                    .pb(px(6.))
                    .text_size(px(11.))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child("分组"),
            );
        for (index, group) in groups.iter().enumerate() {
            // 紧跟上层前缀组时，共有的键淡色显示，突出新增的键。
            let (lead, rest) = if group.inherited > 0 {
                let mut keys = group.label.splitn(group.inherited + 1, " + ");
                let lead: String = keys
                    .by_ref()
                    .take(group.inherited)
                    .map(|key| format!("{key} + "))
                    .collect();
                (lead, keys.next().unwrap_or_default().to_string())
            } else {
                (String::new(), group.label.clone())
            };
            let active = index == current;
            let all_disabled = group.disabled == group.ids.len();
            let key = keys[index].clone();
            let header = headers.get(index).copied().unwrap_or(0);
            nav = nav.child(
                div()
                    .id(("trigger-nav-item", index))
                    .flex_none()
                    .relative()
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .text_color(rgb(if active {
                        theme::TEXT
                    } else if all_disabled {
                        theme::TEXT_FAINT
                    } else {
                        theme::TEXT_DIM
                    }))
                    .when(active, |el| {
                        el.bg(rgb(theme::SURFACE_HI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.))
                                    .top(px(8.))
                                    .bottom(px(8.))
                                    .w(px(2.))
                                    .rounded(px(2.))
                                    .bg(rgb(theme::ACCENT)),
                            )
                    })
                    .when(!active, |el| el.hover(|s| s.bg(rgb(theme::ROW))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .when(!lead.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex_none()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(rgb(theme::TEXT_FAINT))
                                        .whitespace_nowrap()
                                        .child(lead),
                                )
                            })
                            .child(div().flex_1().min_w_0().truncate().child(rest)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.))
                            .text_color(rgb(theme::TEXT_FAINT))
                            .child(group.ids.len().to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.trigger_browser.collapsed.remove(&key);
                        this.smooth_scroll.cancel("trigger-rows");
                        this.trigger_browser
                            .list_scroll
                            .scroll_to_top_of_item(header);
                        this.trigger_browser.nav_pick = Some(key.clone());
                        cx.notify();
                    })),
            );
        }
        nav
    }

    /// 按 id 取绑定并画成列表行。
    fn trigger_rows_for(&self, ids: &[u64], cx: &mut Context<Self>) -> Vec<AnyElement> {
        ids.iter()
            .filter_map(|&id| self.binding(id))
            .map(|binding| self.render_trigger_row(binding, cx).into_any_element())
            .collect()
    }

    fn input_view_heading(title: String, count: usize) -> Div {
        div()
            .flex_none()
            .pt(px(14.))
            .pb(px(4.))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(title),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child(count.to_string()),
            )
            .child(div().flex_1().h(px(1.)).bg(rgb(theme::DIVIDER)))
    }

    fn input_view_panel() -> Div {
        div()
            .flex_none()
            .p(px(14.))
            .rounded(px(10.))
            .bg(rgb(theme::SIDEBAR))
            .border_1()
            .border_color(rgb(theme::DIVIDER))
    }

    /// 键盘视图：选择前缀层，键盘只标出按键，点击按键后在下方列出触发器。
    fn render_keyboard_view(
        &self,
        visible: &[&trigger_browse::Row],
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<u64>) {
        // 键宽按面板可用宽度计算；首帧尚未测得时用默认值。
        let measured = self.trigger_browser.board_width.get();
        let unit = if measured > 0. {
            (measured / trigger_input_map::KEYBOARD_WIDTH).clamp(22., 40.)
        } else {
            30.
        };
        let width = self.trigger_browser.board_width.clone();
        let probe = gpui::canvas(
            move |bounds, window, _| {
                let available = f32::from(bounds.size.width);
                if (available - width.get()).abs() > 1. {
                    width.set(available);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h(px(0.));
        let layers = trigger_input_map::key_layers(visible);
        let layer = self
            .trigger_browser
            .layer
            .as_deref()
            .filter(|layer| layers.iter().any(|(name, _)| name == layer));
        let view = trigger_input_map::keyboard_view(visible, layer, self.trigger_browser.key);
        let total: usize = layers.iter().map(|(_, count)| count).sum();

        let chip = |id: u64, text: String, count: usize, active: bool| {
            div()
                .id(("trigger-layer", id))
                .h(px(28.))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .whitespace_nowrap()
                .cursor_pointer()
                .when(active, |el| {
                    el.bg(rgb(theme::RECORD_CAP))
                        .border_color(rgb(theme::RECORD_LINE))
                        .text_color(rgb(theme::RECORD))
                })
                .when(!active, |el| {
                    el.bg(rgb(theme::SURFACE))
                        .border_color(rgb(theme::BORDER))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .hover(|style| style.border_color(rgb(theme::BORDER_HI)))
                })
                .child(text)
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(11.))
                        .opacity(0.75)
                        .child(count.to_string()),
                )
        };
        let mut bar = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .pb(px(10.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child("按住"),
            )
            .child(
                chip(0, "全部层".into(), total, layer.is_none()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.trigger_browser.layer = None;
                        this.trigger_browser.key = None;
                        cx.notify();
                    },
                )),
            );
        for (index, (name, count)) in layers.iter().enumerate() {
            let name = name.to_string();
            let text = if name.is_empty() {
                "无前缀".to_string()
            } else {
                name.clone()
            };
            bar = bar.child(
                chip(index as u64 + 1, text, *count, layer == Some(name.as_str())).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.trigger_browser.layer = Some(name.clone());
                        this.trigger_browser.key = None;
                        cx.notify();
                    }),
                ),
            );
        }

        let mut board = div()
            .relative()
            .flex_none()
            .w(px(unit * trigger_input_map::KEYBOARD_WIDTH))
            .h(px(unit * trigger_input_map::KEYBOARD_HEIGHT));
        for slot in trigger_input_map::KEYBOARD {
            let vk = slot.vk;
            let held = view.held.contains(&vk);
            let bound = view.bound.contains(&vk);
            let disabled_only = view.bound_disabled.contains(&vk);
            let picked = self.trigger_browser.key == Some(vk);
            let (bg, border, text) = if held {
                (
                    rgb(theme::RECORD_CAP).into(),
                    rgb(theme::RECORD_LINE).into(),
                    theme::RECORD,
                )
            } else if bound && !disabled_only {
                (
                    hsla(theme::ACCENT, 0.3),
                    hsla(theme::ACCENT, 0.6),
                    theme::TEXT,
                )
            } else if bound {
                (
                    rgb(theme::SURFACE_HI).into(),
                    rgb(theme::BORDER_HI).into(),
                    theme::TEXT_MUTED,
                )
            } else {
                (
                    rgb(theme::KEYCAP).into(),
                    rgb(theme::KEYCAP_EDGE).into(),
                    theme::TEXT_FAINT,
                )
            };
            board = board.child(
                div()
                    .id(("trigger-key", vk as u64))
                    .absolute()
                    .left(px(slot.x * unit))
                    .top(px(slot.y * unit))
                    .w(px(slot.w * unit - 3.))
                    .h(px(unit - 3.))
                    .rounded(px(5.))
                    .bg(bg)
                    .border_1()
                    .border_b_2()
                    .border_color(if picked {
                        rgb(theme::ACCENT).into()
                    } else {
                        border
                    })
                    .when(picked, |el| el.border_2())
                    .when(layer.is_some() && !held && !bound, |el| el.opacity(0.45))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(if slot.label.len() > 3 {
                        (unit * 0.3).min(11.)
                    } else {
                        (unit * 0.36).min(13.)
                    }))
                    .text_color(rgb(text))
                    .when(held, |el| el.font_weight(FontWeight::SEMIBOLD))
                    .child(slot.label)
                    .when(bound, |el| {
                        el.cursor_pointer()
                            .hover(|style| style.border_color(rgb(theme::ACCENT)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_browser.key = if this.trigger_browser.key == Some(vk) {
                                    None
                                } else {
                                    Some(vk)
                                };
                                cx.notify();
                            }))
                    }),
            );
        }
        let legend = |color: gpui::Hsla, border: gpui::Hsla, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(
                    div()
                        .size(px(11.))
                        .rounded(px(3.))
                        .bg(color)
                        .border_1()
                        .border_color(border),
                )
                .child(text)
        };
        let panel = Self::input_view_panel()
            .id("trigger-keyboard")
            .overflow_x_scroll()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(probe)
            .child(board)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(14.))
                    .text_size(px(11.))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child(legend(
                        rgb(theme::RECORD_CAP).into(),
                        rgb(theme::RECORD_LINE).into(),
                        "按住的前缀",
                    ))
                    .child(legend(
                        hsla(theme::ACCENT, 0.3),
                        hsla(theme::ACCENT, 0.6),
                        "已绑定",
                    ))
                    .child(legend(
                        rgb(theme::SURFACE_HI).into(),
                        rgb(theme::BORDER_HI).into(),
                        "仅有停用绑定",
                    ))
                    .child("点击已绑定的键查看触发器"),
            );

        let picked_label = self.trigger_browser.key.and_then(|vk| {
            trigger_input_map::KEYBOARD
                .iter()
                .find(|slot| slot.vk == vk)
                .map(|slot| slot.label)
        });
        let title = match (picked_label, layer) {
            (Some(key), _) => format!("目标键 {key}"),
            (None, None) => "所有以键盘按键结尾的触发器".into(),
            (None, Some("")) => "无前缀".into(),
            (None, Some(layer)) => format!("按住 {layer} 时"),
        };
        let mut elements = vec![
            bar.into_any_element(),
            panel.into_any_element(),
            Self::input_view_heading(title, view.ids.len()).into_any_element(),
        ];
        if view.off_layout > 0 && self.trigger_browser.key.is_none() {
            elements.push(
                caption(format!(
                    "其中 {} 条的目标键不在上方布局中，例如小键盘或媒体键。",
                    view.off_layout
                ))
                .px(px(4.))
                .pb(px(4.))
                .into_any_element(),
            );
        }
        (elements, view.ids)
    }

    /// 鼠标视图：标出各部位用作目标或前缀的条数，点击部位后在下方列出触发器。
    fn render_mouse_view(
        &self,
        visible: &[&trigger_browse::Row],
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<u64>) {
        use trigger_input_map::MousePart;
        // 机身左上角与尺寸；其余坐标都相对整幅图。
        const MX: f32 = 115.;
        const MW: f32 = 170.;
        let picked = self.trigger_browser.mouse;
        let count = |part| trigger_input_map::part_count(visible, part);
        let select = |part: MousePart| {
            cx.listener(move |this, _, _, cx| {
                this.trigger_browser.mouse = if this.trigger_browser.mouse == Some(part) {
                    None
                } else {
                    Some(part)
                };
                cx.notify();
            })
        };
        let fill = |part: MousePart| -> gpui::Hsla {
            match count(part).total() {
                0 => rgb(theme::SURFACE_HI).into(),
                n => hsla(theme::ACCENT, (0.16 + n as f32 * 0.06).min(0.5)),
            }
        };
        let zone = |part: MousePart, id: u64| {
            div()
                .id(("mouse-part", id))
                .absolute()
                .bg(fill(part))
                .border_1()
                .border_color(if picked == Some(part) {
                    rgb(theme::ACCENT).into()
                } else {
                    hsla(0xffffff, 0.06)
                })
                .when(picked == Some(part), |el| el.border_2())
                .occlude()
                .cursor_pointer()
                .hover(|style| style.border_color(hsla(theme::ACCENT, 0.7)))
                .on_click(select(part))
        };
        let wheel_fill = |part: MousePart| -> gpui::Hsla {
            if count(part).total() > 0 {
                hsla(theme::ACCENT, 0.55)
            } else {
                rgb(theme::BORDER_MID).into()
            }
        };
        let mut drawing = div()
            .relative()
            .flex_none()
            .w(px(410.))
            .h(px(266.))
            // 机身
            .child(
                div()
                    .absolute()
                    .left(px(MX))
                    .top(px(0.))
                    .w(px(MW))
                    .h(px(262.))
                    .bg(rgb(theme::KEYCAP_BASE))
                    .border_1()
                    .border_color(rgb(theme::BORDER_MID))
                    .rounded_tl(px(84.))
                    .rounded_tr(px(84.))
                    .rounded_bl(px(76.))
                    .rounded_br(px(76.))
                    .shadow(theme::lift(0.35)),
            )
            .child(
                zone(MousePart::Left, 0)
                    .left(px(MX + 2.))
                    .top(px(2.))
                    .w(px(MW / 2. - 4.))
                    .h(px(110.))
                    .rounded_tl(px(82.))
                    .rounded_tr(px(3.))
                    .rounded_bl(px(3.))
                    .rounded_br(px(3.)),
            )
            .child(
                zone(MousePart::Right, 1)
                    .left(px(MX + MW / 2. + 2.))
                    .top(px(2.))
                    .w(px(MW / 2. - 4.))
                    .h(px(110.))
                    .rounded_tr(px(82.))
                    .rounded_tl(px(3.))
                    .rounded_bl(px(3.))
                    .rounded_br(px(3.)),
            )
            .child(
                zone(MousePart::Middle, 2)
                    .left(px(MX + MW / 2. - 14.))
                    .top(px(22.))
                    .w(px(28.))
                    .h(px(66.))
                    .rounded(px(14.))
                    .when(count(MousePart::Middle).total() == 0, |el| {
                        el.bg(rgb(theme::SIDEBAR))
                    }),
            )
            .child(
                zone(MousePart::WheelUp, 3)
                    .left(px(MX + MW / 2. - 9.))
                    .top(px(27.))
                    .w(px(18.))
                    .h(px(27.))
                    .rounded_t(px(9.))
                    .bg(wheel_fill(MousePart::WheelUp)),
            )
            .child(
                zone(MousePart::WheelDown, 4)
                    .left(px(MX + MW / 2. - 9.))
                    .top(px(56.))
                    .w(px(18.))
                    .h(px(27.))
                    .rounded_b(px(9.))
                    .bg(wheel_fill(MousePart::WheelDown)),
            )
            .child(
                zone(MousePart::X2, 5)
                    .left(px(MX - 6.))
                    .top(px(128.))
                    .w(px(10.))
                    .h(px(34.))
                    .rounded(px(4.)),
            )
            .child(
                zone(MousePart::X1, 6)
                    .left(px(MX - 6.))
                    .top(px(168.))
                    .w(px(10.))
                    .h(px(34.))
                    .rounded(px(4.)),
            );
        // 引线标注：部位、标注所在 y、锚点 (x, y)、是否在左侧。
        let callouts = [
            (MousePart::Left, 56., (MX + 40., 56.), true),
            (MousePart::X2, 145., (MX - 6., 145.), true),
            (MousePart::X1, 185., (MX - 6., 185.), true),
            (MousePart::Middle, 12., (MX + MW / 2., 22.), false),
            (MousePart::WheelUp, 40., (MX + MW / 2. + 9., 40.), false),
            (MousePart::WheelDown, 70., (MX + MW / 2. + 9., 70.), false),
            (MousePart::Right, 100., (MX + 130., 100.), false),
        ];
        for (index, (part, y, (ax, ay), left)) in callouts.into_iter().enumerate() {
            let n = count(part).total();
            let active = picked == Some(part);
            let line = if active {
                rgb(theme::ACCENT).into()
            } else if n > 0 {
                hsla(theme::ACCENT, 0.45)
            } else {
                rgb(theme::BORDER_MID).into()
            };
            let (from, to) = if left { (96., ax) } else { (ax, 312.) };
            drawing = drawing
                .child(
                    div()
                        .absolute()
                        .left(px(from))
                        .top(px(y))
                        .w(px(to - from))
                        .h(px(1.))
                        .bg(line),
                )
                .when(ay != y, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(ax))
                            .top(px(y.min(ay)))
                            .w(px(1.))
                            .h(px((ay - y).abs()))
                            .bg(line),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .left(px(ax - 2.5))
                        .top(px(ay - 2.5))
                        .size(px(5.))
                        .rounded(px(3.))
                        .bg(line),
                )
                .child(
                    div()
                        .id(("mouse-callout", index as u64))
                        .absolute()
                        .top(px(y - 10.))
                        .h(px(20.))
                        .when(left, |el| el.left(px(0.)).w(px(92.)).justify_end())
                        .when(!left, |el| el.left(px(316.)).w(px(94.)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .text_color(rgb(if active {
                            theme::ACCENT
                        } else if n > 0 {
                            theme::TEXT_SOFT
                        } else {
                            theme::TEXT_FAINT
                        }))
                        .child(part.label())
                        .when(n > 0, |el| {
                            el.child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::ACCENT))
                                    .child(n.to_string()),
                            )
                        })
                        .on_click(select(part)),
                );
        }
        // 图上没有位置的部位，有绑定时以按钮列出。
        let mut extras = div().flex().flex_wrap().gap(px(6.));
        for (index, part) in [MousePart::WheelSide, MousePart::Region]
            .into_iter()
            .enumerate()
        {
            let n = count(part).total();
            if n == 0 && picked != Some(part) {
                continue;
            }
            extras = extras.child(
                segment(
                    ("mouse-extra", index as u64),
                    format!("{} {n}", part.label()),
                    picked == Some(part),
                )
                .on_click(select(part)),
            );
        }
        let panel = Self::input_view_panel()
            .id("trigger-mouse")
            .overflow_x_scroll()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(drawing)
            .child(extras);
        let ids = trigger_input_map::mouse_ids(visible, picked);
        let title = match picked {
            Some(part) => {
                let count = count(part);
                format!(
                    "{}：作目标 {} · 作前缀 {}",
                    part.label(),
                    count.terminal,
                    count.prefix
                )
            }
            None => "所有用到鼠标、滚轮或屏幕区域的触发器".into(),
        };
        let elements = vec![
            panel.into_any_element(),
            Self::input_view_heading(title, ids.len()).into_any_element(),
        ];
        (elements, ids)
    }

    pub(super) fn render_triggers(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let listening = self.listener() == Listener::Listening;
        let dim = matches!(self.listener(), Listener::Paused | Listener::Offline);
        let summary = self.trigger_rows();
        let query = trigger_browse::normalize_query(&self.trigger_browser.search.read(cx).text());
        let groups = trigger_browse::browse(
            &summary,
            &query,
            &self.trigger_browser.filter,
            self.trigger_browser.group,
        );
        let shown: usize = groups.iter().map(|group| group.ids.len()).sum();
        let grouped = self.trigger_browser.group != trigger_browse::GroupBy::None;
        let mut rows = div()
            .id("trigger-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .when(dim, |el| el.opacity(0.6));
        let mut nav = None;
        let mut selection_visible = false;
        match self.trigger_browser.view {
            TriggerView::List => {
                // 各组标题在滚动容器中的子元素下标，供导航跳转。
                let mut headers = Vec::with_capacity(groups.len());
                let mut child = 0;
                for (index, group) in groups.iter().enumerate() {
                    let collapse_key = group_key(self.trigger_browser.group, group);
                    let collapsed =
                        grouped && self.trigger_browser.collapsed.contains(&collapse_key);
                    if grouped {
                        headers.push(child);
                        child += 1;
                        rows = rows.child(self.render_group_header(
                            index,
                            group,
                            collapse_key,
                            collapsed,
                            cx,
                        ));
                    }
                    if collapsed {
                        continue;
                    }
                    for id in &group.ids {
                        if let Some(binding) = self.binding(*id) {
                            child += 1;
                            selection_visible |= self.selected == Some(*id);
                            rows = rows.child(self.render_trigger_row(binding, cx));
                        }
                    }
                }
                if grouped && groups.len() > 1 {
                    nav = Some(self.render_group_nav(&groups, &headers, cx));
                }
            }
            TriggerView::Keyboard | TriggerView::Mouse if shown > 0 => {
                let visible =
                    trigger_browse::visible(&summary, &query, &self.trigger_browser.filter);
                let (controls, ids) = if self.trigger_browser.view == TriggerView::Keyboard {
                    self.render_keyboard_view(&visible, cx)
                } else {
                    self.render_mouse_view(&visible, cx)
                };
                selection_visible = self.selected.is_some_and(|id| ids.contains(&id));
                rows = rows
                    .children(controls)
                    .children(self.trigger_rows_for(&ids, cx));
            }
            _ => {}
        }
        if self.triggers.bindings().is_empty() {
            rows = rows.child(empty_state(
                Icon::Keyboard,
                theme::ACCENT,
                "还没有触发器",
                caption("点击右上角“录制组合”，按下一个组合即可添加。"),
            ));
        } else if shown == 0 {
            rows = rows.child(empty_state(
                Icon::Search,
                theme::ACCENT_2,
                "没有符合条件的触发器",
                icon_button("clear-filters", Icon::Close, "清除筛选", Tone::Ghost, true)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_trigger_filters(cx))),
            ));
        }
        let list = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pt(px(6.))
            .pb(px(16.))
            .pl(px(20.))
            .pr(px(18.))
            .flex()
            .flex_col()
            .gap(px(14.))
            // 点击页面其他位置收起展开的下拉；下拉本身遮挡下层，不会触发这里。
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.trigger_browser.menu.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(px(12.))
                    .child(heading(
                        "触发器",
                        "按住前缀再按目标键或滚轮，支持应用范围",
                    ))
                    .child(
                        icon_button("record", Icon::Record, "录制组合", Tone::Primary, listening)
                            .on_click(cx.listener(|this, _, _, cx| this.start_recording(cx))),
                    ),
            )
            .child(self.render_trigger_toolbar(&summary, &query, shown, window, cx))
            .children(self.render_banner(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(14.))
                    .children(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                                if this.trigger_browser.nav_pick.take().is_some() {
                                    cx.notify();
                                }
                            }))
                            .child(self.smooth_scroll.wrap_with_handle(
                                "trigger-rows",
                                rows,
                                &self.trigger_browser.list_scroll,
                            )),
                    ),
            )
            .child(caption(format!(
                "最多 {} 条触发器，每条最多 8 个前缀。单独按下未用于组合的前缀时，原输入会补发给应用。",
                omnitrigger_core::MAX_BINDINGS,
            )));
        // 保留原选择及编辑草稿。隐藏行的删除确认在其重新出现后须重新开始。
        if !selection_visible {
            self.confirm_delete = None;
        }
        let selected = self
            .selected
            .filter(|_| selection_visible)
            .and_then(|id| self.binding(id));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .child(list)
            .child(self.render_inspector(selected, cx))
    }
}

fn group_key(group_by: trigger_browse::GroupBy, group: &trigger_browse::Group) -> String {
    format!("{group_by:?}:{}", group.key)
}

fn empty_state(glyph: Icon, color: u32, title: &'static str, detail: impl IntoElement) -> Div {
    div()
        .py(px(56.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.))
        .child(icon_tile(glyph, color, 48.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_SOFT))
                .child(title),
        )
        .child(detail)
}
