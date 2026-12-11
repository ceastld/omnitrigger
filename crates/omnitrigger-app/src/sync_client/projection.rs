use crate::{
    appearance::{self, Mode},
    settings::{self, ActionSpec, Binding, TriggerConfiguration},
};
use omnitrigger_core::ExcludedApplications;
use omnitrigger_sync::{
    Activation, BuiltInAction, Theme, Trigger, WorkspaceData, MAX_MESSAGE_BYTES,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use uuid::Uuid;

fn portable(binding: &Binding) -> Option<Trigger> {
    let spec = &binding.spec;
    if spec.pointer_scope != Default::default()
        || spec.process_scope != Default::default()
        || spec.keyboard != Default::default()
        || spec.wheel != Default::default()
        || !spec.conditions.is_empty()
        || binding.context != Default::default()
        || binding.message.len() > MAX_MESSAGE_BYTES
        || binding.message.contains('\0')
    {
        return None;
    }
    Some(Trigger {
        held: spec.held.iter().copied().map(Into::into).collect(),
        activation: Activation::try_from(spec.activation).ok()?,
        message: binding.message.clone(),
        enabled: binding.enabled,
        action: match binding.action {
            ActionSpec::Notification => BuiltInAction::Notification,
            ActionSpec::ShowPanel => BuiltInAction::ShowPanel,
            ActionSpec::ShowSearch => BuiltInAction::ShowSearch,
            _ => return None,
        },
    })
}

fn binding(id: u64, trigger: &Trigger) -> Binding {
    Binding {
        spec: trigger.spec(id),
        message: trigger.message.clone(),
        enabled: trigger.enabled,
        action: match trigger.action {
            BuiltInAction::Notification => ActionSpec::Notification,
            BuiltInAction::ShowPanel => ActionSpec::ShowPanel,
            BuiltInAction::ShowSearch => ActionSpec::ShowSearch,
        },
        context: Default::default(),
    }
}

pub(super) fn describe(trigger: Option<&Trigger>) -> String {
    let Some(trigger) = trigger else {
        return "已删除".into();
    };
    let binding = binding(0, trigger);
    let combo = crate::theme::caps_for(&binding.spec)
        .into_iter()
        .map(|cap| cap.label.to_string())
        .collect::<Vec<_>>()
        .join(" + ");
    let message: String = trigger
        .message
        .chars()
        .filter(|ch| !ch.is_control())
        .take(40)
        .collect();
    let action = match trigger.action {
        BuiltInAction::Notification => "通知",
        BuiltInAction::ShowPanel => "触发面板",
        BuiltInAction::ShowSearch => "快速搜索",
    };
    let enabled = if trigger.enabled { "开启" } else { "停用" };
    format!("{combo} {action} {enabled} {message}")
        .trim_end()
        .to_owned()
}

pub(super) fn extract(
    theme: Mode,
    configuration: &TriggerConfiguration,
    ids: &mut BTreeMap<u64, Uuid>,
    remote: &WorkspaceData,
) -> WorkspaceData {
    let mut reserved: BTreeSet<_> = ids.values().copied().collect();
    let triggers = configuration
        .bindings
        .iter()
        .filter_map(|binding| {
            let payload = portable(binding)?;
            let id = *ids.entry(binding.spec.id).or_insert_with(|| {
                // 第一次关联时把同一输入组合归为同一条记录，即使名称或启用偏好不同。
                let id = remote
                    .triggers
                    .iter()
                    .find(|(id, candidate)| {
                        !reserved.contains(id)
                            && candidate.held == payload.held
                            && candidate.activation == payload.activation
                    })
                    .map_or_else(Uuid::new_v4, |(id, _)| *id);
                reserved.insert(id);
                id
            });
            Some((id, payload))
        })
        .collect();
    WorkspaceData {
        theme: Some(match theme {
            Mode::System => Theme::System,
            Mode::Light => Theme::Light,
            Mode::Dark => Theme::Dark,
        }),
        excluded_applications: Some(configuration.excluded_applications.names().to_vec()),
        triggers,
    }
}

pub(super) struct Plan {
    pub ids: BTreeMap<u64, Uuid>,
    bindings: Vec<Binding>,
    excluded: ExcludedApplications,
    theme: Mode,
}

pub(super) fn plan(
    current: &TriggerConfiguration,
    theme: Mode,
    ids: &BTreeMap<u64, Uuid>,
    data: &WorkspaceData,
) -> Result<Plan, String> {
    let mut next_ids = BTreeMap::new();
    let mut imported = BTreeSet::new();
    let mut bindings = Vec::with_capacity(current.bindings.len());
    let mut highest = current
        .bindings
        .iter()
        .map(|binding| binding.spec.id)
        .max()
        .unwrap_or(0);
    for existing in &current.bindings {
        let id = existing.spec.id;
        if let Some(key) = ids.get(&id).filter(|_| portable(existing).is_some()) {
            if let Some(trigger) = data.triggers.get(key) {
                next_ids.insert(id, *key);
                imported.insert(*key);
                bindings.push(binding(id, trigger));
            }
        } else {
            bindings.push(existing.clone());
        }
    }
    for (key, trigger) in data
        .triggers
        .iter()
        .filter(|(key, _)| !imported.contains(key))
    {
        highest = highest.checked_add(1).ok_or("触发器编号已用尽。")?;
        next_ids.insert(highest, *key);
        bindings.push(binding(highest, trigger));
    }
    settings::validate(&bindings)
        .map_err(|error| format!("云端触发器与本机配置冲突，请调整触发器后重试。{error}"))?;
    let excluded = match &data.excluded_applications {
        Some(excluded) => ExcludedApplications::new(excluded.clone()).map_err(|e| e.to_string())?,
        None => current.excluded_applications.clone(),
    };
    Ok(Plan {
        ids: next_ids,
        bindings,
        excluded,
        theme: match data.theme {
            Some(Theme::System) => Mode::System,
            Some(Theme::Light) => Mode::Light,
            Some(Theme::Dark) => Mode::Dark,
            None => theme,
        },
    })
}

impl Plan {
    pub(super) fn apply(
        self,
        config: &Path,
        previous: &TriggerConfiguration,
        previous_theme: Mode,
        changes: &mut super::Changes,
    ) -> Result<(), String> {
        if self.bindings != previous.bindings || self.excluded != previous.excluded_applications {
            settings::save_synced_configuration(config, previous, &self.bindings, &self.excluded)
                .map_err(|error| error.message())?;
            changes.configuration = true;
        }
        if self.theme != previous_theme {
            appearance::save_synced(config, previous_theme, self.theme)?;
            changes.theme = true;
        }
        Ok(())
    }
}
