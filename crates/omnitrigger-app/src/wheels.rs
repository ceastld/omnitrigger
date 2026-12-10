//! 自定义轮盘的动作配置；热键绑定只引用轮盘标识，槽位直接保存可执行动作。
use crate::{scenes::CompiledScenes, settings::ActionSpec, shortcut::ShortcutAction};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelActionRef {
    pub wheel_id: String,
}

impl WheelActionRef {
    /// 只校验引用格式；删除或缺失的轮盘由界面标记为不可用，不改写绑定。
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.wheel_id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelAccent {
    #[default]
    Mint,
    Violet,
    Amber,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelSlot {
    pub label: String,
    pub action: ActionSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<WheelPosition>,
    /// 引用 bindings.json 中的场景；仅在目标窗口命中该场景时显示，并盖过同方位的通用槽位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
}

/// 原生方位从正上方开始顺时针编号；空方位不需要填充假动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelPosition {
    pub ring: u8,
    pub sector: u8,
    pub sectors: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub half_step: bool,
}

/// 应用特定槽位是已经解析完成的整组替换，不在运行时解释来源的继承规则。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelApplicationOverride {
    pub process: String,
    pub slots: Vec<WheelSlot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub accent: WheelAccent,
    pub slots: Vec<WheelSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_overrides: Vec<WheelApplicationOverride>,
}

impl WheelDefinition {
    const MAX_APPLICATIONS: usize = 32;

    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        validate_label(&self.name, "轮盘名称")?;
        validate_slots(&self.slots)?;
        if self.app_overrides.len() > Self::MAX_APPLICATIONS {
            return Err("每个轮盘最多配置 32 个应用覆盖。".into());
        }
        let mut processes = HashSet::new();
        for application in &self.app_overrides {
            validate_process(&application.process)?;
            if !processes.insert(application.process.to_lowercase()) {
                return Err(format!(
                    "应用覆盖重复：{}（不区分大小写）。",
                    application.process
                ));
            }
            validate_slots(&application.slots)
                .map_err(|error| format!("应用“{}”：{error}", application.process))?;
        }
        Ok(())
    }

    /// 按前台进程文件名查找对应的整组应用覆盖。
    pub fn override_for_process(&self, process: Option<&str>) -> Option<&WheelApplicationOverride> {
        let index = self.application_index(process?)?;
        self.app_overrides.get(index)
    }

    fn application_index(&self, process: &str) -> Option<usize> {
        let key = process.to_lowercase();
        self.app_overrides
            .iter()
            .position(|application| application.process.to_lowercase() == key)
    }

    pub(super) fn remove_application_layout(&mut self, process: &str) -> Result<(), String> {
        let index = self
            .application_index(process)
            .ok_or_else(|| format!("找不到应用布局“{process}”，请重新载入轮盘。"))?;
        self.app_overrides.remove(index);
        Ok(())
    }

    /// 复制完整槽位组（含场景槽位），新应用此后独立编辑。
    pub(super) fn copy_layout_to_application(
        &mut self,
        source: Option<&str>,
        target: &str,
    ) -> Result<(), String> {
        validate_process(target)?;
        if self.override_for_process(Some(target)).is_some() {
            return Err(format!("“{target}”已有布局，可在“用于”中选择并编辑。"));
        }
        if self.app_overrides.len() >= Self::MAX_APPLICATIONS {
            return Err("每个轮盘最多配置 32 个应用覆盖。".into());
        }
        let slots = match source {
            None => &self.slots,
            Some(process) => {
                &self
                    .override_for_process(Some(process))
                    .ok_or_else(|| format!("找不到来源应用布局“{process}”。"))?
                    .slots
            }
        };
        self.app_overrides.push(WheelApplicationOverride {
            process: target.into(),
            slots: slots.clone(),
        });
        Ok(())
    }
}

fn validate_slots(slots: &[WheelSlot]) -> Result<(), String> {
    let shared = slots.iter().filter(|slot| slot.scene.is_none()).count();
    if !(1..=48).contains(&shared) {
        return Err("每组轮盘需要 1–48 个通用槽位（未引用场景）。".into());
    }
    if slots.len() > 192 {
        return Err("每组轮盘连同场景槽位最多包含 192 个槽位。".into());
    }
    let explicit = slots[0].position.is_some();
    if !explicit && slots.len() > 8 {
        return Err("未指定方位的轮盘最多包含 8 个槽位。".into());
    }
    let mut ring_counts = HashMap::new();
    let mut positions = HashSet::new();
    for (index, slot) in slots.iter().enumerate() {
        if slot.position.is_some() != explicit {
            return Err("同组轮盘槽位必须全部指定方位，或全部省略方位。".into());
        }
        if let Some(scene) = &slot.scene {
            if !crate::definitions::valid_name(scene) {
                return Err(format!(
                    "槽位 {} 的场景名无效：{scene:?}；需要 1–32 个小写字母、数字、连字符或下划线。",
                    index + 1
                ));
            }
            if slot.position.is_none() {
                return Err(format!(
                    "槽位 {} 引用了场景，需要指定方位，才能确定它盖过哪个通用槽位。",
                    index + 1
                ));
            }
        }
        if let Some(position) = slot.position {
            if position.ring > 2
                || !(1..=16).contains(&position.sectors)
                || position.sector >= position.sectors
            {
                return Err(format!(
                    "槽位 {} 方位无效：圈号应为 0–2，分区数应为 1–16，分区编号需小于分区数。",
                    index + 1
                ));
            }
            if ring_counts
                .insert(position.ring, (position.sectors, position.half_step))
                .is_some_and(|geometry| geometry != (position.sectors, position.half_step))
            {
                return Err("同一圈的所有槽位必须使用相同的分区数与半分区偏移。".into());
            }
            if !positions.insert((position.ring, position.sector, slot.scene.as_deref())) {
                return Err(format!("槽位 {} 与已有槽位方位重复。", index + 1));
            }
        }
        validate_label(&slot.label, "槽位名称")
            .and_then(|()| match &slot.action {
                ActionSpec::Notification | ActionSpec::ShowSearch | ActionSpec::Window(_) => Ok(()),
                ActionSpec::Command(command) => command.validate(),
                ActionSpec::External(action) => action.validate(),
                ActionSpec::AdjustSystem(action) => action.validate(),
                ActionSpec::Local(action) => action.validate(),
                ActionSpec::Invoke(call) => call.validate().map_err(|error| error.to_string()),
                ActionSpec::Browser(action) => action.validate(),
                ActionSpec::SendShortcut(shortcut) => shortcut.validate(),
                ActionSpec::Plugin(reference) => {
                    reference.validate().map_err(|error| error.to_string())
                }
                ActionSpec::ShowPanel | ActionSpec::ShowWheel(_) => {
                    Err("轮盘槽位不能打开面板或其他轮盘。".into())
                }
            })
            .map_err(|error| format!("槽位 {}：{error}", index + 1))?;
    }
    Ok(())
}

fn validate_process(process: &str) -> Result<(), String> {
    if process.is_empty()
        || process.chars().count() > 260
        || process.trim() != process
        || matches!(process, "." | "..")
        || process.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
                )
        })
    {
        return Err("应用覆盖需要 1–260 字的进程文件名，不能包含目录、通配符或控制字符。".into());
    }
    Ok(())
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wheels {
    pub wheels: Vec<WheelDefinition>,
}

#[derive(Debug)]
pub(super) struct WheelSnapshot {
    pub wheels: Wheels,
    pub bindings: Vec<crate::settings::Binding>,
    pub scenes: CompiledScenes,
    pub excluded_applications: omnitrigger_core::ExcludedApplications,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WheelsFile {
    version: u32,
    wheels: Vec<WheelDefinition>,
}

impl Default for Wheels {
    fn default() -> Self {
        let slots = [
            ("复制", 0x43),
            ("粘贴", 0x56),
            ("全选", 0x41),
            ("撤销", 0x5a),
        ]
        .into_iter()
        .map(|(label, terminal)| WheelSlot {
            label: label.into(),
            action: ActionSpec::SendShortcut(ShortcutAction::new(vec![0xa2, terminal])),
            position: None,
            scene: None,
        })
        .collect();
        Self {
            wheels: vec![WheelDefinition {
                id: "orbit-edit".into(),
                name: "编辑轨道".into(),
                accent: WheelAccent::Mint,
                slots,
                app_overrides: Vec::new(),
            }],
        }
    }
}

impl Wheels {
    /// 配置路径为当前 bindings.json；轮盘存于同目录 wheels.json。
    pub fn load(config_path: &Path) -> Result<Self, String> {
        Self::read(config_path, true)
    }

    pub(super) fn reload_with_bindings(
        &self,
        config_path: &Path,
        allow_missing_bindings: bool,
    ) -> Result<WheelSnapshot, String> {
        // 与保存方使用相同锁序，避免把新热键注册到另一窗口刚刚替换的旧轮盘。
        let _bindings_lock = crate::settings::lock_config(config_path, "热键")?;
        let _wheels_lock =
            crate::settings::lock_config(&config_path.with_file_name("wheels.json"), "轮盘")?;
        let wheels = Self::read(config_path, self == &Self::default())?;
        let configuration =
            crate::settings::load_trigger_configuration(config_path, allow_missing_bindings)?;
        Ok(WheelSnapshot {
            wheels,
            bindings: configuration.bindings,
            scenes: configuration.scenes,
            excluded_applications: configuration.excluded_applications,
        })
    }

    fn read(config_path: &Path, allow_missing: bool) -> Result<Self, String> {
        let destination = config_path.with_file_name("wheels.json");
        match std::fs::read_to_string(destination) {
            Ok(text) => Self::decode(&text),
            Err(error) if allow_missing && error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self::default())
            }
            Err(error) => Err(format!("读取轮盘配置失败：{error}")),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.wheels.len() > 16 {
            return Err("最多可配置 16 个轮盘。".into());
        }
        let mut ids = HashSet::new();
        for wheel in &self.wheels {
            wheel
                .validate()
                .map_err(|error| format!("轮盘“{}”：{error}", wheel.name))?;
            if !ids.insert(&wheel.id) {
                return Err(format!("轮盘标识重复：{}。", wheel.id));
            }
        }
        Ok(())
    }

    /// 删除轮盘或引用场景时按热键、轮盘的顺序持锁，直到核对基线、备份和写入完成。
    pub fn save_changes(
        &self,
        config_path: &Path,
        previous: &Self,
        loaded_scenes: &CompiledScenes,
    ) -> Result<(), String> {
        self.validate()?;
        let referenced: BTreeSet<_> = self
            .wheels
            .iter()
            .flat_map(|wheel| {
                wheel
                    .slots
                    .iter()
                    .chain(wheel.app_overrides.iter().flat_map(|app| &app.slots))
            })
            .filter_map(|slot| slot.scene.as_deref())
            .collect();
        let removed: BTreeSet<_> = previous
            .wheels
            .iter()
            .filter(|old| !self.wheels.iter().any(|wheel| wheel.id == old.id))
            .map(|wheel| wheel.id.as_str())
            .collect();
        let _bindings_lock = if !removed.is_empty() || !referenced.is_empty() {
            Some(crate::settings::lock_config(config_path, "热键")?)
        } else {
            None
        };
        if !removed.is_empty() {
            let bindings = crate::settings::load_from(config_path)
                .map_err(|error| format!("无法核对待删除轮盘的呼出绑定：{error}"))?;
            for (binding_id, wheel_id) in crate::settings::wheel_references(&bindings) {
                if removed.contains(wheel_id) {
                    return Err(format!("触发器 #{binding_id} 仍引用轮盘“{wheel_id}”，请先移除或更改对应的呼出绑定。"));
                }
            }
        }
        if !referenced.is_empty() {
            let current = crate::settings::load_scenes_from(config_path)
                .map_err(|error| format!("读取轮盘引用的场景失败：{error} 请修复后重新载入。"))?;
            for name in referenced {
                let disk = crate::wheel_scenes::effective_scene_scope(&current, name)
                    .map_err(|error| format!("{error} 请修复场景引用或重新载入。"))?;
                if disk != crate::wheel_scenes::effective_scene_scope(loaded_scenes, name)? {
                    return Err(format!(
                        "场景 {name} 的应用范围已在其他窗口或文件中修改，请重新载入后再编辑轮盘。"
                    ));
                }
            }
        }
        let destination = config_path.with_file_name("wheels.json");
        let _lock = crate::settings::lock_config(&destination, "轮盘")?;
        let (stored, original) = match std::fs::read_to_string(&destination) {
            Ok(original) => {
                let (stored, version) = Self::decode_version(&original)?;
                (stored, Some((version, original)))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Self::default(), None),
            Err(error) => {
                return Err(format!("读取原轮盘配置失败，原文件已保留：{error}"));
            }
        };
        if &stored != previous {
            return Err("轮盘配置已在其他窗口或文件中修改，请点击“重新载入”后再编辑。".into());
        }
        if let Some((version, text)) = &original {
            if *version < 6 {
                crate::settings::backup_legacy(&destination, *version, text.as_bytes())?;
            }
        }
        crate::settings::save_editor_file(
            &destination,
            original.as_ref().map(|(_, text)| text.as_str()),
            &self.contents()?,
        )
    }

    /// 给外部编辑器准备文件。已有文件直接打开，包括等待用户修复的损坏文件。
    pub fn prepare_file(&self, config_path: &Path) -> Result<(), String> {
        let destination = config_path.with_file_name("wheels.json");
        if destination
            .try_exists()
            .map_err(|error| format!("无法检查轮盘配置：{error}"))?
        {
            return Ok(());
        }
        let _lock = crate::settings::lock_config(&destination, "轮盘")?;
        if destination
            .try_exists()
            .map_err(|error| format!("无法检查轮盘配置：{error}"))?
        {
            return Ok(());
        }
        if self != &Self::default() {
            return Err("轮盘配置文件已移走，请先恢复文件，再点击“重新载入”。".into());
        }
        crate::settings::atomic_create(&destination, &self.contents()?)
    }

    fn contents(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(&WheelsFile {
            version: 6,
            wheels: self.wheels.clone(),
        })
        .map_err(|error| format!("编码轮盘配置失败：{error}"))
    }

    fn decode(text: &str) -> Result<Self, String> {
        Self::decode_version(text).map(|(wheels, _)| wheels)
    }

    fn decode_version(text: &str) -> Result<(Self, u32), String> {
        let file: WheelsFile = crate::local_files::parse_config_json(text)
            .map_err(|error| format!("轮盘配置格式有误：{error}"))?;
        if !(1..=6).contains(&file.version) {
            return Err("轮盘配置版本不受支持，原文件已保留。".into());
        }
        if file.version < 2
            && file.wheels.iter().any(|wheel| {
                wheel
                    .slots
                    .iter()
                    .chain(
                        wheel
                            .app_overrides
                            .iter()
                            .flat_map(|application| application.slots.iter()),
                    )
                    .any(|slot| matches!(slot.action, ActionSpec::Local(_)))
            })
        {
            return Err("本地步骤动作需要版本 2 轮盘配置。".into());
        }
        if file.version < 3
            && file.wheels.iter().any(|wheel| {
                wheel
                    .slots
                    .iter()
                    .chain(wheel.app_overrides.iter().flat_map(|app| app.slots.iter()))
                    .any(|slot| matches!(slot.action, ActionSpec::Invoke(_)))
            })
        {
            return Err("动作包调用需要版本 3 轮盘配置。".into());
        }
        if file.version < 4
            && file.wheels.iter().any(|wheel| {
                wheel
                    .slots
                    .iter()
                    .chain(wheel.app_overrides.iter().flat_map(|app| app.slots.iter()))
                    .any(|slot| matches!(slot.action, ActionSpec::Browser(_)))
            })
        {
            return Err("浏览器动作需要版本 4 轮盘配置。".into());
        }
        if file.version < 5
            && file.wheels.iter().any(|wheel| {
                wheel.slots.iter()
                    .chain(wheel.app_overrides.iter().flat_map(|app| app.slots.iter()))
                    .any(|slot| matches!(&slot.action, ActionSpec::SendShortcut(shortcut) if !shortcut.timing.is_default()))
            })
        {
            return Err("按键时序需要版本 5 轮盘配置。".into());
        }
        if file.version < 6
            && file.wheels.iter().any(|wheel| {
                wheel
                    .slots
                    .iter()
                    .chain(wheel.app_overrides.iter().flat_map(|app| app.slots.iter()))
                    .any(|slot| slot.scene.is_some())
            })
        {
            return Err("槽位场景需要版本 6 轮盘配置。".into());
        }
        let wheels = Self {
            wheels: file.wheels,
        };
        wheels.validate()?;
        Ok((wheels, file.version))
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, b'-' | b'_'))
    {
        return Err("轮盘标识需要 1–64 个 ASCII 字母、数字、连字符或下划线。".into());
    }
    Ok(())
}

fn validate_label(label: &str, field: &str) -> Result<(), String> {
    if label.trim().is_empty() || label.chars().count() > 30 || label.chars().any(char::is_control)
    {
        return Err(format!(
            "{field}需要 1–30 个字符，不能全为空白或包含控制字符。"
        ));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::local_action::{LocalAction, LocalStep};
    use crate::{execution::CommandAction, plugins::PluginActionRef};
    use serde_json::json;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let directory = std::env::temp_dir().join(format!(
                "omnitrigger-wheels-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&directory).unwrap();
            Self(directory)
        }

        pub(crate) fn save(&self, proposed: &Wheels) -> Result<(), String> {
            let previous = Wheels::load(&self.bindings()).unwrap_or_default();
            proposed.save_changes(&self.bindings(), &previous, &CompiledScenes::default())
        }

        fn assert_files(&self, expected: &[&str]) {
            let mut files: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            files.sort();
            assert_eq!(files, expected);
        }

        pub(crate) fn bindings(&self) -> PathBuf {
            self.0.join("bindings.json")
        }

        fn wheels(&self) -> PathBuf {
            self.0.join("wheels.json")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn encode(wheels: &Wheels) -> String {
        serde_json::to_string(&WheelsFile {
            version: 6,
            wheels: wheels.wheels.clone(),
        })
        .unwrap()
    }

    #[test]
    fn reload_does_not_replace_missing_custom_wheels_with_defaults() {
        let scratch = Scratch::new();
        let defaults = Wheels::default();
        assert_eq!(
            defaults
                .reload_with_bindings(&scratch.bindings(), true)
                .unwrap()
                .wheels,
            defaults
        );
        let mut custom = defaults.clone();
        custom.wheels[0].name = "自定义轮盘".into();
        assert!(custom
            .reload_with_bindings(&scratch.bindings(), true)
            .is_err());
        assert!(!scratch.bindings().exists() && !scratch.wheels().exists());
        std::fs::write(scratch.wheels(), encode(&custom)).unwrap();
        assert_eq!(
            custom
                .reload_with_bindings(&scratch.bindings(), true)
                .unwrap()
                .wheels,
            custom
        );
    }

    #[test]
    fn wheel_reload_reads_external_bindings_and_layout_only_after_both_writers_finish() {
        let scratch = Scratch::new();
        let path = scratch.bindings();
        let previous = Wheels::default();
        let mut updated = previous.clone();
        updated.wheels[0].slots[0].label = "外部更新".into();
        let mut bindings: serde_json::Value =
            serde_json::from_str(include_str!("../../../examples/literal-text.json")).unwrap();
        bindings["version"] = 24.into();
        bindings["bindings"][0]["action"] = json!({"kind":"show_wheel", "wheel_id":"orbit-edit"});
        for (file, kind) in [(&path, "热键"), (&scratch.wheels(), "轮盘")] {
            let lock = crate::settings::lock_config(file, kind).unwrap();
            let error = previous.reload_with_bindings(&path, true).unwrap_err();
            assert!(error.contains(&format!("正在保存{kind}")), "{error}");
            drop(lock);
        }
        std::fs::write(scratch.wheels(), encode(&updated)).unwrap();
        std::fs::write(&path, bindings.to_string()).unwrap();
        let snapshot = previous.reload_with_bindings(&path, false).unwrap();
        assert_eq!(snapshot.wheels, updated);
        assert_eq!(
            crate::settings::wheel_references(&snapshot.bindings).collect::<Vec<_>>(),
            [(9401, "orbit-edit")]
        );
        bindings["bindings"] = json!([]);
        std::fs::write(&path, bindings.to_string()).unwrap();
        assert!(updated
            .reload_with_bindings(&path, false)
            .unwrap()
            .bindings
            .is_empty());
    }

    #[test]
    fn stale_edit_preserves_external_application_layout_and_reloaded_edit_can_save() {
        let scratch = Scratch::new();
        let baseline = Wheels::default();
        let mut external = baseline.clone();
        external.wheels[0]
            .app_overrides
            .push(WheelApplicationOverride {
                process: "notepad.exe".into(),
                slots: baseline.wheels[0].slots.clone(),
            });
        let original = encode(&external);
        std::fs::write(scratch.wheels(), &original).unwrap();
        let mut proposed = baseline.clone();
        proposed.wheels[0].accent = WheelAccent::Amber;
        assert!(proposed
            .save_changes(&scratch.bindings(), &baseline, &CompiledScenes::default())
            .unwrap_err()
            .contains("重新载入"));
        assert_eq!(std::fs::read_to_string(scratch.wheels()).unwrap(), original);
        let mut edited = Wheels::load(&scratch.bindings()).unwrap();
        edited.wheels[0].accent = WheelAccent::Amber;
        edited
            .save_changes(&scratch.bindings(), &external, &CompiledScenes::default())
            .unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), edited);
    }

    #[test]
    fn only_one_wheel_editor_can_save_from_the_same_baseline() {
        let scratch = Scratch::new();
        let baseline = Wheels::default();
        let barrier = std::sync::Barrier::new(2);
        let save = |name: &str| {
            let mut edited = baseline.clone();
            edited.wheels[0].name = name.into();
            barrier.wait();
            edited
                .save_changes(&scratch.bindings(), &baseline, &CompiledScenes::default())
                .map(|()| edited)
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| save("窗口一"));
            let second = save("窗口二");
            (first.join().unwrap(), second)
        });
        assert_ne!(first.is_ok(), second.is_ok());
        assert_eq!(
            Wheels::load(&scratch.bindings()).unwrap(),
            first.or(second).unwrap()
        );
    }

    #[test]
    fn opening_json_only_initializes_a_missing_default_file() {
        let scratch = Scratch::new();
        let defaults = Wheels::default();
        let mut moved = defaults.clone();
        moved.wheels[0].name = "移走的轮盘".into();
        assert!(moved.prepare_file(&scratch.bindings()).is_err());
        assert!(!scratch.wheels().exists());
        defaults.prepare_file(&scratch.bindings()).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), defaults);
        std::fs::write(scratch.wheels(), b"{").unwrap();
        moved.prepare_file(&scratch.bindings()).unwrap();
        crate::settings::atomic_create(&scratch.wheels(), b"replacement").unwrap();
        assert_eq!(std::fs::read(scratch.wheels()).unwrap(), b"{");
    }

    #[test]
    fn timed_shortcuts_require_v5_for_global_and_override_slots_and_backup_v4() {
        let scratch = Scratch::new();
        let mut wheels = Wheels::default();
        let mut original: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
        original["version"] = 4.into();
        let original = format!(" \r\n{original}\r\n");
        std::fs::write(scratch.wheels(), &original).unwrap();
        let mut slot = wheels.wheels[0].slots[0].clone();
        if let ActionSpec::SendShortcut(action) = &mut slot.action {
            action.timing.key_down_delay_ms = 10;
        } else {
            unreachable!();
        }
        for in_override in [false, true] {
            wheels = Wheels::default();
            if in_override {
                wheels.wheels[0]
                    .app_overrides
                    .push(WheelApplicationOverride {
                        process: "editor.exe".into(),
                        slots: vec![slot.clone()],
                    });
            } else {
                wheels.wheels[0].slots[0] = slot.clone();
            }
            assert_eq!(Wheels::decode(&encode(&wheels)).unwrap(), wheels);
            let mut old: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
            old["version"] = 4.into();
            assert_eq!(
                Wheels::decode(&old.to_string()).unwrap_err(),
                "按键时序需要版本 5 轮盘配置。"
            );
        }
        scratch.save(&wheels).unwrap();
        assert_eq!(
            std::fs::read(scratch.0.join("wheels.json.v4.bak")).unwrap(),
            original.as_bytes()
        );
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), wheels);
    }

    #[test]
    fn browser_slots_preserve_profile_and_require_v4_even_in_application_override() {
        let mut wheels = Wheels::default();
        let slot = WheelSlot {
            label: "浏览器静音".into(),
            action: ActionSpec::Browser(crate::browser_actions::BrowserAction {
                command: crate::browser_actions::BrowserCommand::ToggleMute,
                profile: Some("work-browser".into()),
            }),
            position: None,
            scene: None,
        };
        wheels.wheels[0]
            .app_overrides
            .push(WheelApplicationOverride {
                process: "chrome.exe".into(),
                slots: vec![slot],
            });
        let text = encode(&wheels);
        assert_eq!(Wheels::decode(&text).unwrap(), wheels);
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        old["version"] = 3.into();
        assert_eq!(
            Wheels::decode(&old.to_string()).unwrap_err(),
            "浏览器动作需要版本 4 轮盘配置。"
        );
    }

    #[test]
    fn package_calls_round_trip_in_global_and_override_slots_and_upgrade_v2() {
        let scratch = Scratch::new();
        let mut expected = Wheels::default();
        let mut slot = expected.wheels[0].slots[0].clone();
        slot.action = ActionSpec::Invoke(omnitrigger_actions::ActionCall {
            package_id: "not.installed".into(),
            action_id: "run".into(),
            action_version: 2,
            input: serde_json::json!({"steps":["first","second"]}),
        });
        expected.wheels[0].slots[0] = slot.clone();
        expected.wheels[0].app_overrides = vec![WheelApplicationOverride {
            process: "Code.exe".into(),
            slots: vec![slot],
        }];
        assert_eq!(Wheels::decode(&encode(&expected)).unwrap(), expected);
        let mut old: serde_json::Value = serde_json::from_str(&encode(&expected)).unwrap();
        old["version"] = 2.into();
        assert!(Wheels::decode(&old.to_string())
            .unwrap_err()
            .contains("版本 3"));
        let mut original: serde_json::Value =
            serde_json::from_str(&encode(&Wheels::default())).unwrap();
        original["version"] = 2.into();
        let bytes = format!(" \r\n{original}\r\n");
        std::fs::write(scratch.wheels(), &bytes).unwrap();
        scratch.save(&expected).unwrap();
        assert_eq!(
            std::fs::read_to_string(scratch.0.join("wheels.json.v2.bak")).unwrap(),
            bytes
        );
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
    }

    #[test]
    fn absent_file_has_editing_slots_without_registering_or_writing_bindings() {
        let scratch = Scratch::new();
        let wheels = Wheels::load(&scratch.bindings()).unwrap();
        assert_eq!(wheels, Wheels::default());
        wheels.validate().unwrap();
        let editing = &wheels.wheels[0];
        assert_eq!(editing.id, "orbit-edit");
        assert_eq!(editing.name, "编辑轨道");
        assert_eq!(editing.accent, WheelAccent::Mint);
        for (slot, terminal) in editing.slots.iter().zip([0x43, 0x56, 0x41, 0x5a]) {
            assert_eq!(
                slot.action,
                ActionSpec::SendShortcut(ShortcutAction::new(vec![0xa2, terminal]))
            );
        }
        assert!(!scratch.bindings().exists());
        assert!(!scratch.wheels().exists());
    }

    #[test]
    fn round_trip_preserves_order_accents_and_independent_slot_actions() {
        let scratch = Scratch::new();
        std::fs::write(scratch.bindings(), "绑定原样保留").unwrap();
        let mut expected = Wheels::default();
        let mut second = expected.wheels[0].clone();
        second.id = "custom_2".into();
        second.name = "自定义".into();
        second.accent = WheelAccent::Violet;
        second.slots = vec![
            WheelSlot {
                label: "提示".into(),
                action: ActionSpec::Notification,
                position: None,
                scene: None,
            },
            WheelSlot {
                label: "程序".into(),
                action: ActionSpec::Command(CommandAction {
                    program: "C:\\工具\\tool.exe".into(),
                    args: vec!["中文 参数".into()],
                    working_directory: None,
                }),
                position: None,
                scene: None,
            },
            WheelSlot {
                label: "插件".into(),
                action: ActionSpec::Plugin(PluginActionRef::raishot_capture()),
                position: None,
                scene: None,
            },
        ];
        expected.wheels.push(second);
        scratch.save(&expected).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        expected.wheels[0].accent = WheelAccent::Amber;
        expected.wheels.swap(0, 1);
        scratch.save(&expected).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        assert_eq!(
            std::fs::read_to_string(scratch.bindings()).unwrap(),
            "绑定原样保留"
        );
        let value: serde_json::Value = serde_json::from_str(&encode(&expected)).unwrap();
        assert_eq!(value["version"], 6);
        assert_eq!(value["wheels"][1]["accent"], "amber");
    }

    #[test]
    fn invalid_ids_duplicates_labels_and_sizes_are_rejected() {
        for id in ["", "中文", "a/b", "has space", ".", &"a".repeat(65)] {
            assert!(WheelActionRef {
                wheel_id: id.into()
            }
            .validate()
            .is_err());
        }
        assert!(WheelActionRef {
            wheel_id: "A-z_09".into()
        }
        .validate()
        .is_ok());
        let valid = Wheels::default();
        let mut invalid = valid.clone();
        invalid.wheels.push(valid.wheels[0].clone());
        assert!(invalid.validate().is_err());
        invalid.wheels = (0..17)
            .map(|index| WheelDefinition {
                id: format!("wheel-{index}"),
                ..valid.wheels[0].clone()
            })
            .collect();
        assert!(invalid.validate().is_err());
        for label in ["", "  ", "a\nb", &"中".repeat(31)] {
            let mut wheel = valid.wheels[0].clone();
            wheel.name = label.into();
            assert!(wheel.validate().is_err());
            wheel.name = "轮盘".into();
            wheel.slots[0].label = label.into();
            assert!(wheel.validate().is_err());
        }
        for count in [0, 9] {
            let mut wheel = valid.wheels[0].clone();
            wheel.slots = vec![wheel.slots[0].clone(); count];
            assert!(wheel.validate().is_err());
        }
    }

    #[test]
    fn rejects_recursive_slots_and_invalid_actions_without_rewriting_them() {
        for action in [
            ActionSpec::ShowPanel,
            ActionSpec::ShowWheel(WheelActionRef {
                wheel_id: "orbit-edit".into(),
            }),
            ActionSpec::SendShortcut(ShortcutAction::new(vec![])),
            ActionSpec::Command(CommandAction {
                program: String::new(),
                args: vec![],
                working_directory: None,
            }),
        ] {
            let mut wheels = Wheels::default();
            wheels.wheels[0].slots[0].action = action.clone();
            assert!(wheels.validate().is_err());
            assert_eq!(wheels.wheels[0].slots[0].action, action);
        }
    }

    #[test]
    fn unknown_fields_future_versions_and_bad_originals_are_never_overwritten() {
        let scratch = Scratch::new();
        let wheels = Wheels::default();
        let base: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
        let mut bad_values = vec!["not-json".to_string()];
        let mut future = base.clone();
        future["version"] = 7.into();
        bad_values.push(future.to_string());
        for pointer in [
            "",
            "/wheels/0",
            "/wheels/0/slots/0",
            "/wheels/0/slots/0/action",
        ] {
            let mut value = base.clone();
            value
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unknown".into(), json!(true));
            bad_values.push(value.to_string());
        }
        let mut recursive = base.clone();
        recursive["wheels"][0]["slots"][0]["action"] =
            json!({"kind":"show_wheel", "wheel_id":"orbit-edit"});
        bad_values.push(recursive.to_string());
        for original in bad_values {
            std::fs::write(scratch.wheels(), &original).unwrap();
            assert!(Wheels::load(&scratch.bindings()).is_err());
            assert!(scratch.save(&wheels).is_err());
            assert_eq!(std::fs::read_to_string(scratch.wheels()).unwrap(), original);
        }
    }

    #[test]
    fn absent_accent_defaults_to_mint_and_explicit_empty_collection_is_preserved() {
        let wheels = Wheels::default();
        let mut value: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
        value["wheels"][0].as_object_mut().unwrap().remove("accent");
        assert_eq!(Wheels::decode(&value.to_string()).unwrap(), wheels);
        assert!(Wheels::decode(r#"{"version":1,"wheels":[]}"#)
            .unwrap()
            .wheels
            .is_empty());
    }

    #[test]
    fn invalid_edits_leave_the_last_valid_file_unchanged() {
        let scratch = Scratch::new();
        let mut wheels = Wheels::default();
        scratch.save(&wheels).unwrap();
        let original = std::fs::read(scratch.wheels()).unwrap();
        wheels.wheels[0].slots.clear();
        assert!(scratch.save(&wheels).is_err());
        assert_eq!(std::fs::read(scratch.wheels()).unwrap(), original);
        assert_eq!(
            Wheels::load(&scratch.bindings()).unwrap(),
            Wheels::default()
        );
    }

    fn positioned(ring: u8, sector: u8, sectors: u8, half_step: bool) -> WheelSlot {
        WheelSlot {
            label: format!("圈{ring}槽{sector}"),
            action: ActionSpec::SendShortcut(ShortcutAction::new(vec![0x08])),
            position: Some(WheelPosition {
                ring,
                sector,
                sectors,
                half_step,
            }),
            scene: None,
        }
    }

    #[test]
    fn save_checks_only_the_effective_scopes_still_used_by_wheel_slots() {
        let scratch = Scratch::new();
        let config = scratch.bindings();
        let source = json!({
            "version": 24, "bindings": [],
            "app_sets": {"editors": ["code", "notepad"]},
            "scenes": {
                "editing": {"process_scope": {"allow": ["@editors"]}},
                "writer": {"extends": ["editing"]},
                "other": {}
            }
        });
        std::fs::write(&config, source.to_string()).unwrap();
        let loaded = crate::settings::load_scenes_from(&config).unwrap();
        let mut baseline = Wheels::default();
        let mut slots = vec![positioned(0, 0, 8, false), positioned(0, 0, 8, false)];
        slots[1].scene = Some("writer".into());
        baseline.wheels[0]
            .app_overrides
            .push(WheelApplicationOverride {
                process: "code.exe".into(),
                slots,
            });
        let original = encode(&baseline);
        std::fs::write(scratch.wheels(), &original).unwrap();
        let mut proposed = baseline.clone();
        proposed.wheels[0].accent = WheelAccent::Violet;

        let mut removed = source.clone();
        removed["scenes"].as_object_mut().unwrap().remove("writer");
        let mut pointer = source.clone();
        pointer["scenes"]["editing"]["pointer_scope"] = json!({"allow":["code"]});
        let mut membership = source.clone();
        membership["app_sets"]["editors"] = json!(["chrome"]);
        let mut identity = source.clone();
        identity["scenes"]["editing"]["process_scope"]["identity"] = "shell_context".into();
        for modified in [removed, pointer, membership, identity] {
            std::fs::write(&config, modified.to_string()).unwrap();
            let error = proposed
                .save_changes(&config, &baseline, &loaded)
                .unwrap_err();
            assert!(
                error.contains("writer") && error.contains("重新载入"),
                "{modified}: {error}"
            );
            assert_eq!(std::fs::read_to_string(scratch.wheels()).unwrap(), original);
        }

        let mut equivalent = source;
        equivalent["app_sets"]["editors"] = json!(["NOTEPAD.EXE", "Code"]);
        equivalent["scenes"]["editing"]["process_scope"]["deny"] = json!(["calc"]);
        equivalent["scenes"]["other"] = json!({"pointer_scope":{"allow":["explorer"]}});
        std::fs::write(&config, equivalent.to_string()).unwrap();
        let lock = crate::settings::lock_config(&config, "热键").unwrap();
        assert!(proposed
            .save_changes(&config, &baseline, &loaded)
            .unwrap_err()
            .contains("正在保存热键"));
        drop(lock);
        proposed.save_changes(&config, &baseline, &loaded).unwrap();
        assert_eq!(Wheels::load(&config).unwrap(), proposed);

        // 即使热键文件损坏，也允许删掉最后一个场景槽位来修复轮盘。
        std::fs::write(&config, "{").unwrap();
        let mut repaired = proposed.clone();
        repaired.wheels[0].app_overrides[0].slots.pop();
        repaired.save_changes(&config, &proposed, &loaded).unwrap();
        assert_eq!(Wheels::load(&config).unwrap(), repaired);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "{");
    }

    #[test]
    fn sparse_three_ring_layout_preserves_gaps_and_half_step_on_round_trip() {
        let scratch = Scratch::new();
        let mut expected = Wheels::default();
        expected.wheels[0].slots = vec![
            positioned(0, 7, 8, false),
            positioned(1, 3, 16, true),
            positioned(1, 12, 16, true),
            positioned(2, 6, 8, false),
        ];
        scratch.save(&expected).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        let value: serde_json::Value = serde_json::from_str(&encode(&expected)).unwrap();
        assert_eq!(
            value["wheels"][0]["slots"][0]["position"],
            json!({"ring":0,"sector":7,"sectors":8})
        );
        assert_eq!(
            value["wheels"][0]["slots"][1]["position"],
            json!({"ring":1,"sector":3,"sectors":16,"half_step":true})
        );
        assert_eq!(expected.wheels[0].slots.len(), 4);
    }

    #[test]
    fn legacy_fields_stay_optional_and_legacy_and_positioned_layouts_have_separate_limits() {
        let mut wheels = Wheels::default();
        let value: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
        assert!(value["wheels"][0].get("app_overrides").is_none());
        assert!(value["wheels"][0]["slots"][0].get("position").is_none());
        wheels.wheels[0].slots = vec![wheels.wheels[0].slots[0].clone(); 8];
        wheels.validate().unwrap();
        let extra = wheels.wheels[0].slots[0].clone();
        wheels.wheels[0].slots.push(extra);
        assert!(wheels.validate().is_err());
        wheels.wheels[0].slots = (0..3)
            .flat_map(|ring| (0..16).map(move |sector| positioned(ring, sector, 16, ring == 1)))
            .collect();
        assert_eq!(wheels.wheels[0].slots.len(), 48);
        wheels.validate().unwrap();
        wheels.wheels[0].slots.push(positioned(0, 0, 16, false));
        assert!(wheels.validate().is_err());
    }

    #[test]
    fn scene_slots_need_v6_positions_and_valid_names_and_stay_outside_the_shared_limit() {
        let scratch = Scratch::new();
        std::fs::write(scratch.bindings(), r#"{"version":24,"scenes":{"chrome":{"process_scope":{"allow":["chrome"]}},"code":{"process_scope":{"allow":["code"]}}},"bindings":[]}"#).unwrap();
        let scenes = crate::settings::load_scenes_from(&scratch.bindings()).unwrap();
        let mut original: serde_json::Value =
            serde_json::from_str(&encode(&Wheels::default())).unwrap();
        original["version"] = 5.into();
        std::fs::write(scratch.wheels(), original.to_string()).unwrap();
        let mut wheels = Wheels::default();
        wheels.wheels[0].slots = (0..8)
            .map(|sector| positioned(0, sector, 8, false))
            .collect();
        let scoped = |sector, scene: &str| WheelSlot {
            scene: Some(scene.into()),
            ..positioned(0, sector, 8, false)
        };
        wheels.wheels[0].slots.push(scoped(1, "chrome"));
        wheels.wheels[0].slots.push(scoped(1, "code"));
        wheels.validate().unwrap();
        let mut old: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
        old["version"] = 5.into();
        assert_eq!(
            Wheels::decode(&old.to_string()).unwrap_err(),
            "槽位场景需要版本 6 轮盘配置。"
        );
        wheels
            .save_changes(&scratch.bindings(), &Wheels::default(), &scenes)
            .unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), wheels);
        assert_eq!(
            std::fs::read_to_string(scratch.0.join("wheels.json.v5.bak")).unwrap(),
            original.to_string()
        );
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(scratch.wheels()).unwrap()).unwrap();
        assert_eq!(saved["wheels"][0]["slots"][8]["scene"], "chrome");
        assert!(saved["wheels"][0]["slots"][0].get("scene").is_none());
        for (slot, message) in [
            (scoped(1, "chrome"), "方位重复"),
            (scoped(2, "Bad Name"), "场景名无效"),
            (
                WheelSlot {
                    position: None,
                    ..scoped(3, "chrome")
                },
                "全部指定方位",
            ),
        ] {
            let mut invalid = wheels.clone();
            invalid.wheels[0].slots.push(slot);
            let error = invalid.validate().unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        let mut only_scoped = wheels.clone();
        only_scoped.wheels[0]
            .slots
            .retain(|slot| slot.scene.is_some());
        assert!(only_scoped.validate().unwrap_err().contains("通用槽位"));
    }

    #[test]
    fn invalid_position_geometry_and_mixed_layouts_are_rejected_without_reordering() {
        for slots in [
            vec![positioned(3, 0, 8, false)],
            vec![positioned(0, 0, 0, false)],
            vec![positioned(0, 0, 17, false)],
            vec![positioned(0, 8, 8, false)],
            vec![positioned(0, 1, 8, false), positioned(0, 1, 8, false)],
            vec![positioned(0, 1, 8, false), positioned(0, 2, 16, false)],
            vec![positioned(1, 1, 16, true), positioned(1, 2, 16, false)],
            vec![
                positioned(0, 1, 8, false),
                Wheels::default().wheels[0].slots[0].clone(),
            ],
        ] {
            let mut wheels = Wheels::default();
            wheels.wheels[0].slots = slots.clone();
            assert!(wheels.validate().is_err());
            assert_eq!(wheels.wheels[0].slots, slots);
        }
    }

    #[test]
    fn application_overrides_replace_the_full_snapshot_without_mutating_the_definition() {
        let scratch = Scratch::new();
        let mut expected = Wheels::default();
        let replacement = vec![positioned(1, 7, 16, true), positioned(2, 0, 8, false)];
        expected.wheels[0].app_overrides = vec![WheelApplicationOverride {
            process: "Chrome.EXE".into(),
            slots: replacement.clone(),
        }];
        scratch.save(&expected).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        let original = expected.wheels[0].clone();
        let scenes =
            crate::scenes::compile(&Default::default(), &crate::app_sets::AppSets::new()).unwrap();
        let resolve = |process| {
            crate::wheel_scenes::resolve_for_target(
                &original,
                &scenes,
                process,
                crate::wheel_scenes::TargetContext {
                    process,
                    role: omnitrigger_core::WindowRole::Application,
                },
            )
            .0
        };
        let resolved = resolve(Some("chrome.exe"));
        assert_eq!(resolved.slots, replacement);
        assert!(resolved.app_overrides.is_empty());
        assert_eq!(
            (&resolved.id, &resolved.name, resolved.accent),
            (&original.id, &original.name, original.accent)
        );
        for process in [None, Some("other.exe")] {
            let fallback = resolve(process);
            assert_eq!(fallback.slots, original.slots);
            assert!(fallback.app_overrides.is_empty());
        }
        assert_eq!(expected.wheels[0], original);
    }

    #[test]
    fn removing_one_app_layout_resumes_the_live_shared_layout_after_reload() {
        let scratch = Scratch::new();
        let mut before = Wheels::default();
        let wheel = &mut before.wheels[0];
        wheel.copy_layout_to_application(None, "编辑.exe").unwrap();
        wheel.copy_layout_to_application(None, "@desktop").unwrap();
        wheel.app_overrides[0].slots[0].label = "编辑器专用".into();
        wheel.app_overrides[1].slots[0].label = "桌面专用".into();
        scratch.save(&before).unwrap();
        let mut after = before.clone();
        after.wheels[0]
            .remove_application_layout("编辑.EXE")
            .unwrap();
        assert!(after.wheels[0]
            .remove_application_layout("编辑.exe")
            .is_err());
        after
            .save_changes(&scratch.bindings(), &before, &CompiledScenes::default())
            .unwrap();
        let mut saved = Wheels::load(&scratch.bindings()).unwrap();
        assert_eq!(saved, after);
        assert_eq!(saved.wheels[0].slots, before.wheels[0].slots);
        assert_eq!(
            saved.wheels[0].app_overrides,
            before.wheels[0].app_overrides[1..]
        );
        saved.wheels[0].slots[0].label = "新的通用动作".into();
        scratch.save(&saved).unwrap();
        let active = Wheels::load(&scratch.bindings()).unwrap();
        let resolve = |process| {
            crate::wheel_scenes::resolve_for_target(
                &active.wheels[0],
                &CompiledScenes::default(),
                Some(process),
                crate::wheel_scenes::TargetContext {
                    process: Some(process),
                    role: omnitrigger_core::WindowRole::Application,
                },
            )
            .0
            .slots
        };
        assert_eq!(resolve("编辑.exe"), active.wheels[0].slots);
        assert_eq!(resolve("@desktop"), before.wheels[0].app_overrides[1].slots);
    }

    #[test]
    fn copied_application_layout_keeps_scene_slots_and_edits_independently() {
        let mut wheel = Wheels::default().wheels.remove(0);
        let mut scene_slot = positioned(1, 4, 8, true);
        scene_slot.scene = Some("writing".into());
        wheel.slots = vec![positioned(1, 0, 8, true), scene_slot];
        wheel.copy_layout_to_application(None, "编辑.exe").unwrap();
        assert_eq!(wheel.app_overrides[0].slots, wheel.slots);
        wheel.app_overrides[0].slots[0].label = "源应用专用".into();
        wheel
            .copy_layout_to_application(Some("编辑.EXE"), "@desktop")
            .unwrap();
        assert_eq!(wheel.app_overrides[1].slots, wheel.app_overrides[0].slots);
        wheel.app_overrides[1].slots[0].label = "桌面专用".into();
        assert_ne!(wheel.slots[0].label, wheel.app_overrides[0].slots[0].label);
        assert_ne!(
            wheel.app_overrides[0].slots[0].label,
            wheel.app_overrides[1].slots[0].label
        );
        wheel.validate().unwrap();
        let before = wheel.clone();
        for (source, target) in [
            (None, "编辑.EXE"),
            (None, "dir/other.exe"),
            (Some("missing.exe"), "other.exe"),
        ] {
            assert!(wheel.copy_layout_to_application(source, target).is_err());
            assert_eq!(wheel, before);
        }
    }

    #[test]
    fn application_overrides_require_unique_basenames_bounded_count_and_valid_full_slots() {
        let base_slots = Wheels::default().wheels.remove(0).slots;
        for process in [
            "",
            " ",
            " chrome.exe",
            "chrome.exe ",
            "../chrome.exe",
            "C:\\chrome.exe",
            "C:chrome.exe",
            "*.exe",
            "a\nb",
            ".",
            "..",
            &"x".repeat(261),
        ] {
            let mut wheels = Wheels::default();
            wheels.wheels[0].app_overrides = vec![WheelApplicationOverride {
                process: process.into(),
                slots: base_slots.clone(),
            }];
            assert!(wheels.validate().is_err(), "错误接纳进程名 {process:?}");
        }
        let mut wheels = Wheels::default();
        wheels.wheels[0].app_overrides = vec![
            WheelApplicationOverride {
                process: "chrome.exe".into(),
                slots: base_slots.clone(),
            },
            WheelApplicationOverride {
                process: "CHROME.EXE".into(),
                slots: base_slots.clone(),
            },
        ];
        assert!(wheels.validate().is_err());
        wheels.wheels[0].app_overrides = (0..32)
            .map(|index| WheelApplicationOverride {
                process: format!("app-{index}.exe"),
                slots: base_slots.clone(),
            })
            .collect();
        wheels.validate().unwrap();
        assert!(wheels.wheels[0]
            .copy_layout_to_application(None, "extra.exe")
            .is_err());
        assert_eq!(wheels.wheels[0].app_overrides.len(), 32);
        wheels.wheels[0]
            .app_overrides
            .push(WheelApplicationOverride {
                process: "extra.exe".into(),
                slots: base_slots,
            });
        assert!(wheels.validate().is_err());
        wheels.wheels[0].app_overrides.truncate(1);
        wheels.wheels[0].app_overrides[0].slots.clear();
        assert!(wheels.validate().is_err());
        wheels.wheels[0].app_overrides[0].slots = vec![WheelSlot {
            label: "递归".into(),
            action: ActionSpec::ShowWheel(WheelActionRef {
                wheel_id: "orbit-edit".into(),
            }),
            position: None,
            scene: None,
        }];
        assert!(wheels.validate().is_err());
    }

    #[test]
    fn extended_geometry_and_application_fields_still_reject_unknown_parameters() {
        let mut wheels = Wheels::default();
        wheels.wheels[0].slots = vec![positioned(0, 1, 8, false)];
        wheels.wheels[0].app_overrides = vec![WheelApplicationOverride {
            process: "app.exe".into(),
            slots: vec![positioned(2, 1, 8, false)],
        }];
        let base: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
        for pointer in [
            "/wheels/0/slots/0/position",
            "/wheels/0/app_overrides/0",
            "/wheels/0/app_overrides/0/slots/0/position",
        ] {
            let mut value = base.clone();
            value
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("future".into(), json!(true));
            assert!(Wheels::decode(&value.to_string()).is_err());
        }
    }

    fn local_slot() -> WheelSlot {
        WheelSlot {
            label: "本地步骤".into(),
            action: ActionSpec::Local(LocalAction {
                version: 1,
                steps: vec![
                    LocalStep::ReadClipboard {
                        variable: "clip".into(),
                    },
                    LocalStep::InputText {
                        text: "中文 $$\n${clip}".into(),
                    },
                    LocalStep::Delay { milliseconds: 25 },
                ],
            }),
            position: None,
            scene: None,
        }
    }

    #[test]
    fn local_actions_round_trip_in_v2_global_and_application_slots() {
        let scratch = Scratch::new();
        let mut expected = Wheels::default();
        expected.wheels[0].slots[1] = local_slot();
        expected.wheels[0].app_overrides = vec![WheelApplicationOverride {
            process: "Code.EXE".into(),
            slots: vec![local_slot()],
        }];
        scratch.save(&expected).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(scratch.wheels()).unwrap()).unwrap();
        assert_eq!(saved["version"], 6);
        assert_eq!(saved["wheels"][0]["slots"][1]["action"]["kind"], "local");
        assert_eq!(
            saved["wheels"][0]["app_overrides"][0]["slots"][0]["action"]["version"],
            1
        );
        expected.wheels[0].slots.swap(0, 1);
        scratch.save(&expected).unwrap();
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        scratch.assert_files(&["backups", "wheels.json", "wheels.json.lock"]);
    }

    #[test]
    fn local_actions_in_v1_global_or_override_slots_reject_without_overwriting() {
        let scratch = Scratch::new();
        for application_only in [false, true] {
            let mut wheels = Wheels::default();
            if application_only {
                wheels.wheels[0].app_overrides = vec![WheelApplicationOverride {
                    process: "app.exe".into(),
                    slots: vec![local_slot()],
                }];
            } else {
                wheels.wheels[0].slots[0] = local_slot();
            }
            let mut old: serde_json::Value = serde_json::from_str(&encode(&wheels)).unwrap();
            old["version"] = 1.into();
            let original = old.to_string();
            std::fs::write(scratch.wheels(), original.as_bytes()).unwrap();
            assert!(Wheels::load(&scratch.bindings())
                .unwrap_err()
                .contains("版本 2"));
            assert!(scratch.save(&wheels).is_err());
            assert_eq!(
                std::fs::read(scratch.wheels()).unwrap(),
                original.as_bytes()
            );
        }
        scratch.assert_files(&["wheels.json", "wheels.json.lock"]);
    }

    #[test]
    fn adding_local_slot_to_v1_keeps_exact_legacy_backup_and_saves_v2() {
        let scratch = Scratch::new();
        let backup = scratch.0.join("wheels.json.v1.bak");
        let mut old: serde_json::Value = serde_json::from_str(&encode(&Wheels::default())).unwrap();
        old["version"] = 1.into();
        let original = format!("\u{feff} \r\n{}\r\n ", old);
        std::fs::write(scratch.wheels(), original.as_bytes()).unwrap();
        let mut expected = Wheels::load(&scratch.bindings()).unwrap();
        expected.wheels[0].slots[0] = local_slot();
        scratch.save(&expected).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), original.as_bytes());
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(scratch.wheels()).unwrap()).unwrap();
        assert_eq!(saved["version"], 6);
        expected.wheels[0].slots[0].label = "再次修改".into();
        scratch.save(&expected).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), original.as_bytes());
        assert_eq!(Wheels::load(&scratch.bindings()).unwrap(), expected);
        scratch.assert_files(&[
            "backups",
            "wheels.json",
            "wheels.json.lock",
            "wheels.json.v1.bak",
        ]);
    }
}
