//! 桌面端和同步服务共用的第一版数据契约。
use omnitrigger_core::{Button, Engine, MouseButton, TriggerSpec, WheelDirection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use uuid::Uuid;

pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const MAX_TRIGGERS: usize = 512;
pub const MAX_EXCLUSIONS: usize = 256;
pub const MAX_MESSAGE_BYTES: usize = 1024;
pub const PAIR_SECONDS: u64 = 600;
pub const ALINKO_ENDPOINT: &str = "https://account.alinko.cc/omnitrigger/";

/// 设备与服务端各自计算，浏览器地址里没有配对码。
pub fn pairing_pin(token_hash: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(token_hash.as_bytes());
    let number = u32::from_be_bytes(hash[..4].try_into().unwrap());
    format!("{:06}", number % 1_000_000)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairRequest {
    pub token_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairTicket {
    pub code: Uuid,
}

/// 同机登录只登记本机临时端口。回调主机和路径由服务端固定。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopLogin {
    pub token_hash: String,
    pub port: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopTicket {
    pub pair: Uuid,
    pub launch: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopGrant {
    pub pair: Uuid,
    pub code: String,
}

pub fn desktop_callback_path(pair: Uuid) -> String {
    format!("/omnitrigger/login/{pair}")
}

pub fn valid_login_code(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub revision: u64,
    pub data: WorkspaceData,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub base_revision: u64,
    pub data: WorkspaceData,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceData {
    /// 空值表示账号尚未保存这项设置。
    pub theme: Option<Theme>,
    pub excluded_applications: Option<Vec<String>>,
    pub triggers: BTreeMap<Uuid, Trigger>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    pub held: Vec<InputButton>,
    pub activation: Activation,
    pub message: String,
    pub enabled: bool,
    pub action: BuiltInAction,
}

impl Trigger {
    pub fn spec(&self, id: u64) -> TriggerSpec {
        TriggerSpec {
            id,
            held: self.held.iter().copied().map(Into::into).collect(),
            activation: self.activation.into(),
            pointer_scope: Default::default(),
            process_scope: Default::default(),
            keyboard: Default::default(),
            wheel: Default::default(),
            conditions: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum InputButton {
    Key(u16),
    Left,
    Right,
    Middle,
    X1,
    X2,
}

impl From<Button> for InputButton {
    fn from(button: Button) -> Self {
        match button {
            Button::Key(code) => Self::Key(code),
            Button::Mouse(MouseButton::Left) => Self::Left,
            Button::Mouse(MouseButton::Right) => Self::Right,
            Button::Mouse(MouseButton::Middle) => Self::Middle,
            Button::Mouse(MouseButton::X1) => Self::X1,
            Button::Mouse(MouseButton::X2) => Self::X2,
        }
    }
}

impl From<InputButton> for Button {
    fn from(button: InputButton) -> Self {
        match button {
            InputButton::Key(code) => Self::Key(code),
            InputButton::Left => Self::Mouse(MouseButton::Left),
            InputButton::Right => Self::Mouse(MouseButton::Right),
            InputButton::Middle => Self::Mouse(MouseButton::Middle),
            InputButton::X1 => Self::Mouse(MouseButton::X1),
            InputButton::X2 => Self::Mouse(MouseButton::X2),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Activation {
    Press(InputButton),
    Hold {
        button: InputButton,
        duration_ms: u32,
    },
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

impl From<Activation> for omnitrigger_core::Activation {
    fn from(activation: Activation) -> Self {
        match activation {
            Activation::Press(button) => Self::Press(button.into()),
            Activation::Hold {
                button,
                duration_ms,
            } => Self::Hold {
                button: button.into(),
                duration_ms,
            },
            Activation::WheelUp => Self::Wheel(WheelDirection::Up),
            Activation::WheelDown => Self::Wheel(WheelDirection::Down),
            Activation::WheelLeft => Self::Wheel(WheelDirection::Left),
            Activation::WheelRight => Self::Wheel(WheelDirection::Right),
        }
    }
}

impl TryFrom<omnitrigger_core::Activation> for Activation {
    type Error = ();

    fn try_from(activation: omnitrigger_core::Activation) -> Result<Self, Self::Error> {
        use omnitrigger_core::Activation as Input;
        Ok(match activation {
            Input::Press(button) => Self::Press(button.into()),
            Input::Hold {
                button,
                duration_ms,
            } => Self::Hold {
                button: button.into(),
                duration_ms,
            },
            Input::Wheel(WheelDirection::Up) => Self::WheelUp,
            Input::Wheel(WheelDirection::Down) => Self::WheelDown,
            Input::Wheel(WheelDirection::Left) => Self::WheelLeft,
            Input::Wheel(WheelDirection::Right) => Self::WheelRight,
            Input::Drag { .. } | Input::Gesture { .. } => return Err(()),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltInAction {
    Notification,
    ShowPanel,
    ShowSearch,
}

impl WorkspaceData {
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Some(names) = &self.excluded_applications {
            if names.len() > MAX_EXCLUSIONS
                || names.iter().any(|name| name.is_empty() || name.len() > 256)
                || omnitrigger_core::ExcludedApplications::new(names.clone()).is_err()
            {
                return Err("全局黑名单包含无效的进程名或条目过多。");
            }
        }
        if self.triggers.len() > MAX_TRIGGERS || self.triggers.keys().any(Uuid::is_nil) {
            return Err("触发器编号无效或条目过多。");
        }
        for trigger in self.triggers.values() {
            if trigger.held.len() > 16
                || trigger.message.len() > MAX_MESSAGE_BYTES
                || trigger.message.contains('\0')
            {
                return Err("触发器内容超出首版同步范围。");
            }
        }
        let specs = self
            .triggers
            .values()
            .enumerate()
            .map(|(index, trigger)| trigger.spec(index as u64 + 1))
            .collect();
        Engine::new(specs).map_err(|_| "同步触发器有无效的组合或彼此冲突。")?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Theme,
    ExcludedApplications,
    Trigger(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    Local,
    Remote,
}

#[derive(Debug)]
pub struct Merge {
    pub data: WorkspaceData,
    pub conflicts: Vec<Conflict>,
}

/// 从本机和服务端的共同版本出发，各字段、各触发器独立合并。
/// 有冲突且未选择处理方式时，调用方只可展示差异。
pub fn reconcile(
    base: &WorkspaceData,
    local: &WorkspaceData,
    remote: &WorkspaceData,
    choice: Option<ConflictChoice>,
) -> Merge {
    let mut conflicts = Vec::new();
    let mut conflict = |item| {
        conflicts.push(item);
        choice == Some(ConflictChoice::Remote)
    };
    let theme = merge_value(&base.theme, &local.theme, &remote.theme, || {
        conflict(Conflict::Theme)
    });
    let excluded_applications = merge_value(
        &base.excluded_applications,
        &local.excluded_applications,
        &remote.excluded_applications,
        || conflict(Conflict::ExcludedApplications),
    );
    let ids: BTreeSet<_> = base
        .triggers
        .keys()
        .chain(local.triggers.keys())
        .chain(remote.triggers.keys())
        .copied()
        .collect();
    let triggers = ids
        .into_iter()
        .filter_map(|id| {
            let trigger = merge_value(
                &base.triggers.get(&id),
                &local.triggers.get(&id),
                &remote.triggers.get(&id),
                || conflict(Conflict::Trigger(id)),
            )?;
            Some((id, trigger.clone()))
        })
        .collect();
    Merge {
        data: WorkspaceData {
            theme,
            excluded_applications,
            triggers,
        },
        conflicts,
    }
}

fn merge_value<T: Clone + Eq>(
    base: &T,
    local: &T,
    remote: &T,
    choose_remote: impl FnOnce() -> bool,
) -> T {
    if local == base {
        remote.clone()
    } else if remote == base || local == remote || !choose_remote() {
        local.clone()
    } else {
        remote.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(message: &str) -> Trigger {
        Trigger {
            held: vec![InputButton::Key(20)],
            activation: Activation::Press(InputButton::Key(32)),
            message: message.into(),
            enabled: true,
            action: BuiltInAction::Notification,
        }
    }

    #[test]
    fn merges_independent_changes_and_preserves_delete_edit_conflict() {
        let id = Uuid::from_u128(7);
        let base = WorkspaceData {
            theme: Some(Theme::System),
            excluded_applications: Some(vec!["editor.exe".into()]),
            triggers: BTreeMap::from([(id, notice("原始"))]),
        };
        let local = WorkspaceData {
            theme: Some(Theme::Light),
            triggers: BTreeMap::new(),
            ..base.clone()
        };
        let remote = WorkspaceData {
            excluded_applications: Some(vec![]),
            triggers: BTreeMap::from([(id, notice("云端已编辑"))]),
            ..base.clone()
        };
        let preview = reconcile(&base, &local, &remote, None);
        assert_eq!(preview.conflicts, [Conflict::Trigger(id)]);
        let merged = reconcile(&base, &local, &remote, Some(ConflictChoice::Remote)).data;
        assert_eq!(merged.theme, Some(Theme::Light));
        assert_eq!(merged.excluded_applications, Some(vec![]));
        assert_eq!(merged.triggers, remote.triggers);
        assert!(
            reconcile(&base, &local, &remote, Some(ConflictChoice::Local))
                .data
                .triggers
                .is_empty()
        );
    }
}
