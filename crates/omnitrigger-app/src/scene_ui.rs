//! 设置页的场景与应用集合编辑。使用配置层的统一验证和保存协议。

use crate::{
    app_sets::{ProcessIdentityDto, ProcessScopeDto},
    appearance_ui::SettingsSection,
    caption, card,
    message_input::MessageInput,
    process_picker::{list_input, list_text},
    scenes::SceneDto,
    section_title, settings, theme,
    trigger_panel::PanelApplication,
    Page, Workspace,
};
use gpui::{div, prelude::*, px, App, Context, Div, Entity, Focusable, Window};

#[derive(Clone, Copy)]
enum RuleKind {
    Scene,
    AppSet,
}

impl RuleKind {
    fn title(self) -> &'static str {
        match self {
            Self::Scene => "场景",
            Self::AppSet => "应用集合",
        }
    }
}

#[derive(Clone, Copy)]
enum ScopeSide {
    Foreground,
    Pointer,
}

impl ScopeSide {
    fn title(self) -> &'static str {
        match self {
            Self::Foreground => "前台应用",
            Self::Pointer => "鼠标指针所在应用",
        }
    }

    fn ids(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Foreground => (
                "scene-foreground-mode",
                "scene-foreground-allow",
                "scene-foreground-deny",
            ),
            Self::Pointer => (
                "scene-pointer-mode",
                "scene-pointer-allow",
                "scene-pointer-deny",
            ),
        }
    }
}

struct ScopeFields {
    identity: ProcessIdentityDto,
    allow: Entity<MessageInput>,
    deny: Entity<MessageInput>,
}

impl ScopeFields {
    fn new(scope: ProcessScopeDto, cx: &mut Context<Workspace>) -> Self {
        Self {
            identity: scope.identity,
            allow: list_input("留空适用于所有应用", scope.allow.join("; "), cx),
            deny: list_input("留空时无需排除", scope.deny.join("; "), cx),
        }
    }

    fn value(&self, cx: &App) -> ProcessScopeDto {
        ProcessScopeDto {
            identity: self.identity,
            allow: list_text(&self.allow, cx),
            deny: list_text(&self.deny, cx),
        }
    }
}

struct SceneFields {
    foreground: ScopeFields,
    pointer: ScopeFields,
    extends: Vec<String>,
    show_parents: bool,
}

impl SceneFields {
    fn new(scene: SceneDto, cx: &mut Context<Workspace>) -> Self {
        Self {
            foreground: ScopeFields::new(scene.process_scope, cx),
            pointer: ScopeFields::new(scene.pointer_scope, cx),
            extends: scene.extends,
            show_parents: false,
        }
    }

    fn scope(&mut self, side: ScopeSide) -> &mut ScopeFields {
        match side {
            ScopeSide::Foreground => &mut self.foreground,
            ScopeSide::Pointer => &mut self.pointer,
        }
    }

    fn value(&self, cx: &App) -> SceneDto {
        SceneDto {
            extends: self.extends.clone(),
            process_scope: self.foreground.value(cx),
            pointer_scope: self.pointer.value(cx),
        }
    }
}

enum RuleFields {
    Scene(Box<SceneFields>),
    AppSet(Entity<MessageInput>),
}

struct RuleDraft {
    id: Option<String>,
    new_id: Option<Entity<MessageInput>>,
    fields: RuleFields,
    confirm_delete: bool,
}

impl RuleDraft {
    fn kind(&self) -> RuleKind {
        match self.fields {
            RuleFields::Scene(_) => RuleKind::Scene,
            RuleFields::AppSet(_) => RuleKind::AppSet,
        }
    }
}

#[derive(Default)]
pub(super) struct ApplicationRulesUi {
    definitions: Option<settings::Definitions>,
    draft: Option<RuleDraft>,
    error: Option<String>,
    status: Option<String>,
}

fn vertical() -> Div {
    div().flex().flex_col().gap(px(10.)).min_w_0()
}

fn panel_scene(
    application: PanelApplication,
    scenes: &crate::scenes::SceneDefinitions,
) -> Option<(String, SceneDto)> {
    use omnitrigger_core::WindowRole;
    let (name, identity) = match application.role {
        WindowRole::Desktop | WindowRole::Taskbar => (
            application.role.as_str().to_owned(),
            ProcessIdentityDto::ShellContext,
        ),
        _ => (application.process?, ProcessIdentityDto::Executable),
    };
    // @ 在配置中表示集合，不能将这样的进程名解释成已有集合。
    if name.starts_with('@') {
        return None;
    }
    let canonical = omnitrigger_core::canonical_process_name(&name)?;
    let stem = canonical
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(28)
        .collect::<String>();
    let stem = stem.trim_matches('-');
    let stem = if stem.is_empty() { "app" } else { stem };
    let mut id = stem.to_owned();
    let mut suffix = 2;
    while scenes.contains_key(&id) {
        id = format!("{stem}-{suffix}");
        suffix += 1;
    }
    Some((
        id,
        SceneDto {
            process_scope: ProcessScopeDto {
                identity,
                allow: vec![name],
                deny: Vec::new(),
            },
            ..Default::default()
        },
    ))
}

impl Workspace {
    pub(super) fn new_panel_scene(
        &mut self,
        application: PanelApplication,
        cx: &mut Context<Self>,
    ) {
        if self.recording {
            return;
        }
        self.open_application_rules(cx);
        if self.application_rules.draft.is_some() {
            self.application_rules.error =
                Some("已保留正在编辑的规则，请先保存或取消，再从面板新建场景。".into());
            return;
        }
        let Some(definitions) = &self.application_rules.definitions else {
            return;
        };
        let Some((id, scene)) = panel_scene(application, &definitions.scenes) else {
            self.application_rules.error =
                Some("当前进程名无法直接用于场景，请手动选择应用。".into());
            return;
        };
        self.application_rules.draft = Some(RuleDraft {
            id: None,
            new_id: Some(list_input("场景 ID", id, cx)),
            fields: RuleFields::Scene(Box::new(SceneFields::new(scene, cx))),
            confirm_delete: false,
        });
        self.application_rules.status = None;
        cx.notify();
    }

    pub(super) fn open_application_rules(&mut self, cx: &mut Context<Self>) {
        if self.recording {
            return;
        }
        self.open_page(Page::Settings, cx);
        self.settings_section = Some(SettingsSection::ApplicationRules);
        if self.application_rules.draft.is_none() {
            self.read_application_rules();
        }
        cx.notify();
    }

    fn read_application_rules(&mut self) {
        let state = &mut self.application_rules;
        match settings::load_rule_definitions(&settings::path()) {
            Ok(definitions) => {
                state.definitions = Some(definitions);
                state.error = None;
            }
            Err(error) => {
                state.definitions = None;
                state.error = Some(error);
            }
        }
    }

    fn reload_application_rules(&mut self, cx: &mut Context<Self>) {
        match self.reload_wheel_and_binding_snapshot(cx) {
            Ok(()) => {
                self.read_application_rules();
                self.application_rules.status = Some("已重新载入。".into());
            }
            Err(error) => self.application_rules.error = Some(error),
        }
        cx.notify();
    }

    fn begin_rule(
        &mut self,
        kind: RuleKind,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(definitions) = self.application_rules.definitions.as_ref() else {
            return;
        };
        let fields = match kind {
            RuleKind::Scene => {
                let definition = id.as_ref().and_then(|name| definitions.scenes.get(name));
                RuleFields::Scene(Box::new(SceneFields::new(
                    definition.cloned().unwrap_or_default(),
                    cx,
                )))
            }
            RuleKind::AppSet => {
                let value = id
                    .as_ref()
                    .and_then(|name| definitions.app_sets.get(name))
                    .map(|entries| entries.join("; "))
                    .unwrap_or_default();
                RuleFields::AppSet(list_input("多个进程名或集合用英文分号分隔", value, cx))
            }
        };
        let new_id = id
            .is_none()
            .then(|| list_input("例如 editing, browser", String::new(), cx));
        if let Some(input) = &new_id {
            input.read(cx).focus_handle(cx).focus(window);
        }
        self.application_rules.draft = Some(RuleDraft {
            id,
            new_id,
            fields,
            confirm_delete: false,
        });
        self.application_rules.error = None;
        self.application_rules.status = None;
        self.process_picker.close(cx);
        cx.notify();
    }

    fn close_rule(&mut self, cx: &mut Context<Self>) {
        self.application_rules.draft = None;
        self.application_rules.error = None;
        self.process_picker.close(cx);
        cx.notify();
    }

    fn edit_scene_fields(&mut self, apply: impl FnOnce(&mut SceneFields), cx: &mut Context<Self>) {
        if let Some(RuleDraft {
            fields: RuleFields::Scene(fields),
            ..
        }) = &mut self.application_rules.draft
        {
            apply(fields);
            self.process_picker.close(cx);
            cx.notify();
        }
    }

    fn save_application_rule(&mut self, cx: &mut Context<Self>) {
        let ui = &self.application_rules;
        let (Some(draft), Some(baseline)) = (&ui.draft, &ui.definitions) else {
            return;
        };
        let id = draft
            .id
            .clone()
            .or_else(|| {
                draft
                    .new_id
                    .as_ref()
                    .map(|input| input.read(cx).text().trim().to_owned())
            })
            .unwrap_or_default();
        let exists = match draft.kind() {
            RuleKind::Scene => baseline.scenes.contains_key(&id),
            RuleKind::AppSet => baseline.app_sets.contains_key(&id),
        };
        if !crate::definitions::valid_name(&id) {
            self.application_rules.error =
                Some("ID 请用 1–32 个小写英文字母、数字、连字符或下划线。".into());
            cx.notify();
            return;
        }
        if draft.id.is_none() && exists {
            self.application_rules.error = Some(format!("ID“{id}”已存在，请选择另一个。"));
            cx.notify();
            return;
        }
        let mut next = baseline.clone();
        match &draft.fields {
            RuleFields::Scene(fields) => {
                next.scenes.insert(id, fields.value(cx));
            }
            RuleFields::AppSet(input) => {
                next.app_sets.insert(id, list_text(input, cx));
            }
        }
        self.commit_rule_catalog(next, "已保存，引用该规则的触发器已更新。", cx);
    }

    fn delete_application_rule(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.application_rules;
        let (Some(draft), Some(baseline)) = (&mut ui.draft, &ui.definitions) else {
            return;
        };
        let Some(id) = draft.id.as_ref() else { return };
        if !draft.confirm_delete {
            draft.confirm_delete = true;
            cx.notify();
            return;
        }
        let mut next = baseline.clone();
        match draft.kind() {
            RuleKind::Scene => {
                next.scenes.remove(id);
            }
            RuleKind::AppSet => {
                next.app_sets.remove(id);
            }
        }
        self.commit_rule_catalog(next, "已删除。", cx);
    }

    fn commit_rule_catalog(
        &mut self,
        next: settings::Definitions,
        status: &str,
        cx: &mut Context<Self>,
    ) {
        if self.recording {
            self.application_rules.error = Some("请先结束录制。".into());
            cx.notify();
            return;
        }
        let Some(baseline) = self.application_rules.definitions.as_ref() else {
            return;
        };
        let mut plan = None;
        let saved = settings::save_rule_definitions(
            &settings::path(),
            baseline,
            self.triggers.bindings(),
            next.clone(),
            |config| {
                plan = Some(self.prepare_binding_reload(
                    &config.bindings,
                    &config.scenes,
                    None,
                    true,
                    cx,
                )?);
                Ok(())
            },
        );
        match saved {
            Ok(config) => {
                self.finish_binding_reload(
                    config.bindings,
                    config.scenes,
                    config.excluded_applications,
                    None,
                    plan.expect("保存前已生成运行快照"),
                    cx,
                );
                self.application_rules.definitions = Some(next);
                self.application_rules.status = Some(status.to_owned());
                self.close_rule(cx);
            }
            Err(error) => {
                self.application_rules.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn render_application_rules_entry(&self, cx: &mut Context<Self>) -> Div {
        card()
            .p(px(18.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                vertical()
                    .child(section_title("应用场景"))
                    .child(caption("集中管理触发器、触发面板和轮盘使用的应用规则。")),
            )
            .child(
                theme::button(
                    "open-application-rules",
                    "管理场景与集合",
                    theme::Tone::Secondary,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_application_rules(cx))),
            )
    }

    pub(super) fn render_application_rules(&self, cx: &mut Context<Self>) -> Div {
        let ui = &self.application_rules;
        let mut view = vertical().gap(px(16.));
        if let Some(draft) = &ui.draft {
            view = view.child(self.render_rule_form(draft, cx));
        } else {
            view = view.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap(px(8.))
                    .child(caption(
                        "在触发器详情中选择场景并保存，组合触发和面板卡片都会按场景匹配。",
                    ))
                    .child(
                        theme::button(
                            "reload-rule-definitions",
                            "重新载入",
                            theme::Tone::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.reload_application_rules(cx))),
                    ),
            );
            if let Some(definitions) = &ui.definitions {
                view = view
                    .child(self.rule_catalog_section(
                        RuleKind::Scene,
                        definitions.scenes.keys(),
                        cx,
                    ))
                    .child(self.rule_catalog_section(
                        RuleKind::AppSet,
                        definitions.app_sets.keys(),
                        cx,
                    ));
            }
        }
        view.when_some(ui.status.as_ref(), |el, text| {
            el.child(caption(text.clone()))
        })
        .when_some(
            ui.error.as_ref().filter(|_| ui.draft.is_none()),
            |el, error| el.child(caption(error.clone()).text_color(theme::rgb(theme::DANGER_TEXT))),
        )
    }

    fn rule_catalog_section<'a>(
        &self,
        kind: RuleKind,
        items: impl Iterator<Item = &'a String>,
        cx: &mut Context<Self>,
    ) -> Div {
        let item_buttons = items
            .enumerate()
            .map(|(index, item)| {
                let name = item.clone();
                theme::button(
                    (kind.title(), index as u64),
                    item.clone(),
                    theme::Tone::Secondary,
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_rule(kind, Some(name.clone()), window, cx)
                }))
            })
            .collect::<Vec<_>>();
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
                    .child(section_title(kind.title()))
                    .child(
                        theme::button(
                            (kind.title(), u64::MAX),
                            format!("新建{}", kind.title()),
                            theme::Tone::Primary,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.begin_rule(kind, None, window, cx),
                        )),
                    ),
            )
            .when(item_buttons.is_empty(), |el| {
                el.child(caption(format!("暂无{}", kind.title())))
            })
            .child(div().flex().flex_wrap().gap(px(8.)).children(item_buttons))
    }

    fn render_rule_form(&self, draft: &RuleDraft, cx: &mut Context<Self>) -> Div {
        let kind = draft.kind();
        let title = match (kind, draft.id.is_some()) {
            (RuleKind::Scene, true) => "编辑场景",
            (RuleKind::Scene, false) => "新建场景",
            (RuleKind::AppSet, true) => "编辑应用集合",
            (RuleKind::AppSet, false) => "新建应用集合",
        };
        let mut form = vertical()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(section_title(title))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        theme::button(
                                            "cancel-application-rule",
                                            "取消",
                                            theme::Tone::Secondary,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.close_rule(cx)),
                                        ),
                                    )
                                    .when(draft.id.is_some(), |el| {
                                        el.child(
                                            theme::button(
                                                "delete-application-rule",
                                                if draft.confirm_delete {
                                                    "确认删除"
                                                } else {
                                                    "删除"
                                                },
                                                theme::Tone::Danger,
                                                true,
                                            )
                                            .on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.delete_application_rule(cx)
                                                }),
                                            ),
                                        )
                                    }),
                            )
                            .child(
                                theme::button(
                                    "save-application-rule",
                                    format!("保存{}", kind.title()),
                                    theme::Tone::Primary,
                                    true,
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.save_application_rule(cx)),
                                ),
                            ),
                    ),
            )
            .when_some(self.application_rules.error.as_ref(), |el, error| {
                el.child(caption(error.clone()).text_color(theme::rgb(theme::DANGER_TEXT)))
            });
        if let Some(id) = draft.id.as_ref() {
            form = form.child(caption(format!("ID  {id}")));
        } else if let Some(input) = &draft.new_id {
            form = form.child(vertical().child(caption("ID")).child(input.clone()));
        }

        let extra_sets = self
            .application_rules
            .definitions
            .iter()
            .flat_map(|definitions| definitions.app_sets.keys())
            .filter(|name| draft.id.as_ref() != Some(*name) || matches!(kind, RuleKind::Scene))
            .map(|name| format!("@{name}"))
            .collect::<Vec<_>>();
        match &draft.fields {
            RuleFields::Scene(fields) => {
                form = form
                    .child(self.render_scene_parents(draft.id.as_deref(), fields, cx))
                    .child(self.render_scene_scope(
                        ScopeSide::Foreground,
                        &fields.foreground,
                        &extra_sets,
                        cx,
                    ))
                    .child(self.render_scene_scope(
                        ScopeSide::Pointer,
                        &fields.pointer,
                        &extra_sets,
                        cx,
                    ));
            }
            RuleFields::AppSet(input) => {
                form = form.child(
                    vertical()
                        .child(section_title("进程和引用的集合"))
                        .child(self.process_list("rule-set-members", input, extra_sets, cx)),
                );
            }
        }

        form
    }

    fn render_scene_parents(
        &self,
        id: Option<&str>,
        fields: &SceneFields,
        cx: &mut Context<Self>,
    ) -> Div {
        let choices = self
            .application_rules
            .definitions
            .iter()
            .flat_map(|definitions| definitions.scenes.keys())
            .filter(|name| Some(name.as_str()) != id)
            .enumerate()
            .map(|(index, name)| {
                let name = name.clone();
                let selected = fields.extends.contains(&name);
                theme::button(
                    ("scene-parent", index as u64),
                    name.clone(),
                    if selected {
                        theme::Tone::Primary
                    } else {
                        theme::Tone::Secondary
                    },
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_scene_fields(
                        |fields| {
                            if selected {
                                fields.extends.retain(|existing| existing != &name);
                            } else {
                                fields.extends.push(name.clone());
                            }
                        },
                        cx,
                    );
                }))
            })
            .collect::<Vec<_>>();
        vertical()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        vertical()
                            .gap(px(4.))
                            .child(section_title("继承场景"))
                            .child(caption(if fields.extends.is_empty() {
                                "无".into()
                            } else {
                                fields.extends.join("、")
                            })),
                    )
                    .child(
                        theme::button(
                            "choose-parent-scenes",
                            if fields.show_parents {
                                "完成选择"
                            } else {
                                "选择场景"
                            },
                            theme::Tone::Secondary,
                            !choices.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit_scene_fields(
                                |fields| fields.show_parents = !fields.show_parents,
                                cx,
                            )
                        })),
                    ),
            )
            .when(fields.show_parents, |el| {
                el.child(
                    div()
                        .id("scene-parent-list")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(choices),
                )
            })
    }

    fn render_scene_scope(
        &self,
        side: ScopeSide,
        fields: &ScopeFields,
        extra_sets: &[String],
        cx: &mut Context<Self>,
    ) -> Div {
        let (mode_id, allow_id, deny_id) = side.ids();
        let mut extras = extra_sets.to_vec();
        let shell = fields.identity == ProcessIdentityDto::ShellContext;
        if shell {
            extras.extend(["desktop".to_owned(), "taskbar".to_owned()]);
        }
        card()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(section_title(side.title()))
                    .child(
                        theme::button(
                            mode_id,
                            if shell {
                                "按窗口上下文"
                            } else {
                                "按进程名"
                            },
                            theme::Tone::Secondary,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_scene_fields(
                                |fields| {
                                    fields.scope(side).identity = if shell {
                                        ProcessIdentityDto::Executable
                                    } else {
                                        ProcessIdentityDto::ShellContext
                                    };
                                },
                                cx,
                            )
                        })),
                    ),
            )
            .when(shell, |el| {
                el.child(caption("窗口上下文可区分桌面、任务栏和资源管理器窗口。"))
            })
            .child(
                vertical()
                    .gap(px(4.))
                    .child(caption("只在这些应用中生效"))
                    .child(self.process_list(allow_id, &fields.allow, extras.clone(), cx)),
            )
            .child(
                vertical()
                    .gap(px(4.))
                    .child(caption("排除这些应用"))
                    .child(self.process_list(deny_id, &fields.deny, extras, cx)),
            )
    }
}

#[cfg(test)]
mod panel_scene_tests {
    use super::*;
    use omnitrigger_core::WindowRole;

    #[test]
    fn panel_scene_preserves_executable_and_suggests_an_unused_id() {
        let scenes = [("my-tool".to_owned(), SceneDto::default())].into();
        let app = PanelApplication {
            process: Some("My Tool.EXE".into()),
            role: WindowRole::Application,
        };
        let (id, scene) = panel_scene(app, &scenes).unwrap();
        assert_eq!(id, "my-tool-2");
        assert_eq!(scene.process_scope.allow, ["My Tool.EXE"]);
        assert_eq!(scene.process_scope.identity, ProcessIdentityDto::Executable);
        assert!(panel_scene(PanelApplication::default(), &scenes).is_none());
    }

    #[test]
    fn panel_scene_uses_shell_role_instead_of_all_explorer_windows() {
        let app = PanelApplication {
            process: Some("explorer.exe".into()),
            role: WindowRole::Desktop,
        };
        let (_, scene) = panel_scene(app, &Default::default()).unwrap();
        assert_eq!(
            scene.process_scope.identity,
            ProcessIdentityDto::ShellContext
        );
        assert_eq!(scene.process_scope.allow, ["desktop"]);
    }
}
