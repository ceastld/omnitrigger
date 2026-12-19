//! 声明式插件目录、本机设置与调用解析。所有文件访问均在输入 Hook 之外。
use crate::eaclip::{self, Verb};
use crate::execution::CommandAction;
use crate::plugin_install::INSPECTOR;
use crate::skydive;
use omnitrigger_core::{Activation, Button, Engine, MouseButton, TriggerSpec, WheelDirection};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::Read,
    path::{Path, PathBuf},
};

const RAISHOT_MANIFEST: &str = include_str!("../plugins/raishot.json");
static SKYDIVE_MANIFEST: std::sync::LazyLock<PluginManifest> = std::sync::LazyLock::new(|| {
    PluginManifest::decode_for(include_str!("../plugins/skydive.json"), skydive::ID)
        .expect("内置 Skydive 清单必须有效")
});
static EACLIP_MANIFEST: std::sync::LazyLock<PluginManifest> = std::sync::LazyLock::new(|| {
    PluginManifest::decode_for(include_str!("../plugins/eaclip.json"), eaclip::ID)
        .expect("内置 EaClip 清单必须有效")
});
static INSPECTOR_MANIFEST: std::sync::LazyLock<PluginManifest> = std::sync::LazyLock::new(|| {
    PluginManifest::decode_for(
        include_str!("../plugins/clipboard-inspector.json"),
        INSPECTOR.id,
    )
    .expect("内置剪贴板查看器清单必须有效")
});
pub(crate) const RAISHOT_MANIFEST_PATH: &str = "plugins/raishot/manifest.json";
const MAX_MANIFEST_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginActionRef {
    pub plugin_id: String,
    pub action_id: String,
    pub action_version: u32,
    #[serde(default)]
    pub parameters: BTreeMap<String, serde_json::Value>,
}

impl PluginActionRef {
    pub fn eaclip(verb: Verb) -> Self {
        let action = EACLIP_MANIFEST
            .actions
            .iter()
            .find(|a| a.id == verb.id())
            .expect("EaClip 动作已声明");
        EACLIP_MANIFEST.reference(action)
    }
    pub fn inspector() -> Self {
        INSPECTOR_MANIFEST.reference(&INSPECTOR_MANIFEST.actions[0])
    }

    pub fn skydive() -> Self {
        SKYDIVE_MANIFEST.reference(&SKYDIVE_MANIFEST.actions[0])
    }

    #[cfg(test)]
    pub fn raishot_capture() -> Self {
        Self {
            plugin_id: "raishot".into(),
            action_id: "capture".into(),
            action_version: 1,
            parameters: BTreeMap::new(),
        }
    }

    /// 只检查引用结构，不要求目标已安装；丢失插件的绑定仍可保存和修复。
    pub fn validate(&self) -> Result<(), PluginError> {
        if !valid_name(&self.plugin_id) || !valid_name(&self.action_id) || self.action_version == 0
        {
            return Err(PluginError::InvalidReference);
        }
        if self.parameters.len() > 128
            || serde_json::to_vec(&self.parameters)
                .map_err(|error| PluginError::InvalidParameters(error.to_string()))?
                .len()
                > 64 * 1024
        {
            return Err(PluginError::InvalidParameters(
                "动作参数不能超过 128 项或 64 KiB。".into(),
            ));
        }
        Ok(())
    }
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.'))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginError {
    InvalidReference,
    PluginMissing(String),
    Disabled,
    PathNotConfigured,
    InvalidPath(String),
    ProgramMissing(String),
    InspectorUnavailable(String),
    EaClipUnavailable(String),
    SkydiveUnavailable(String),
    ActionMissing(String),
    IncompatibleVersion,
    InvalidParameters(String),
    InvalidManifest(String),
    Settings(String),
}

impl PluginError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidReference => "invalid_reference",
            Self::PluginMissing(_) => "plugin_missing",
            Self::Disabled => "plugin_disabled",
            Self::PathNotConfigured => "path_not_configured",
            Self::InvalidPath(_) => "invalid_path",
            Self::ProgramMissing(_) => "program_missing",
            Self::InspectorUnavailable(_) => "inspector_unavailable",
            Self::EaClipUnavailable(_) => "eaclip_unavailable",
            Self::SkydiveUnavailable(_) => "skydive_unavailable",
            Self::ActionMissing(_) => "action_missing",
            Self::IncompatibleVersion => "incompatible_version",
            Self::InvalidParameters(_) => "invalid_parameters",
            Self::InvalidManifest(_) => "invalid_manifest",
            Self::Settings(_) => "plugin_settings",
        }
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidReference => formatter.write_str("插件动作引用格式有误。"),
            Self::PluginMissing(id) => write!(formatter, "插件 {id} 不可用，请安装对应适配。"),
            Self::Disabled => formatter.write_str("插件尚未启用，请在“扩展”页启用。"),
            Self::EaClipUnavailable(reason) => write!(formatter, "EaClip 不可用，{reason}"),
            Self::SkydiveUnavailable(reason) => formatter.write_str(reason),
            Self::InspectorUnavailable(reason) => {
                write!(formatter, "剪贴板查看器不可用，{reason}请重新启用。")
            }
            Self::PathNotConfigured => formatter.write_str("RaiShot 尚未就绪，请在“扩展”页启用。"),
            Self::InvalidPath(reason) => write!(formatter, "RaiShot CLI 路径无效：{reason}"),
            Self::ProgramMissing(path) => {
                write!(
                    formatter,
                    "找不到 RaiShot CLI：{path}，请在“扩展”页重新启用 RaiShot。"
                )
            }
            Self::ActionMissing(id) => {
                write!(formatter, "插件不提供动作 {id}，请检查适配版本。")
            }
            Self::IncompatibleVersion => formatter.write_str("插件动作版本不兼容，原绑定已保留。"),
            Self::InvalidParameters(reason) => write!(formatter, "插件动作参数有误：{reason}"),
            Self::InvalidManifest(reason) => write!(formatter, "插件清单有误：{reason}"),
            Self::Settings(reason) => write!(formatter, "插件设置错误：{reason}"),
        }
    }
}

impl std::error::Error for PluginError {}

#[derive(Clone, Debug)]
pub struct ResolvedPluginAction {
    pub runner: ResolvedRunner,
    pub group: String,
    pub plugin_version: String,
}

#[derive(Clone, Debug)]
pub enum ResolvedRunner {
    Process(CommandAction, ProcessCompletion),
    Skydive,
}

/// 从同一份已验证清单生成动作库，显示名不参与动作身份匹配。
#[derive(Clone, Debug)]
pub struct PluginCatalogAction {
    pub reference: PluginActionRef,
    pub plugin_name: String,
    pub title: String,
    pub description: String,
}

#[derive(Clone)]
pub struct Plugins {
    settings: PluginSettings,
    manifest_path: Option<PathBuf>,
    manifest: Result<PluginManifest, PluginError>,
    available: Result<(), PluginError>,
    inspector_available: Result<(), PluginError>,
    skydive_available: Result<(), PluginError>,
    eaclip_version: Result<semver::Version, PluginError>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginSettings {
    version: u32,
    raishot: RaiShotSettings,
    #[serde(
        default,
        rename = "clipboardInspectorEnabled",
        skip_serializing_if = "std::ops::Not::not"
    )]
    inspector_enabled: bool,
    #[serde(
        default,
        rename = "eaclipEnabled",
        skip_serializing_if = "std::ops::Not::not"
    )]
    eaclip_enabled: bool,
    #[serde(
        default,
        rename = "skydiveEnabled",
        skip_serializing_if = "std::ops::Not::not"
    )]
    skydive_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy: Option<LegacySettings>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacySettings {
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manifest_sha256: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RaiShotSettings {
    enabled: bool,
    cli_path: String,
}

impl Default for Plugins {
    fn default() -> Self {
        let mut plugins = Self {
            settings: PluginSettings {
                version: 1,
                inspector_enabled: false,
                eaclip_enabled: false,
                skydive_enabled: false,
                legacy: None,
                raishot: RaiShotSettings {
                    enabled: true,
                    cli_path: String::new(),
                },
            },
            manifest_path: None,
            manifest: PluginManifest::decode(RAISHOT_MANIFEST),
            available: Err(PluginError::PathNotConfigured),
            inspector_available: Err(PluginError::Disabled),
            skydive_available: Err(PluginError::Disabled),
            eaclip_version: Err(PluginError::Disabled),
        };
        plugins.refresh();
        plugins
    }
}

impl Plugins {
    pub fn load(config_path: &Path) -> Result<Self, PluginError> {
        let destination = settings_directory(config_path).join("plugins.json");
        let settings = match std::fs::read_to_string(&destination) {
            Ok(text) => decode_settings(&text)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default().settings,
            Err(error) => return Err(PluginError::Settings(format!("读取失败：{error}"))),
        };
        let mut plugins = Self {
            settings,
            manifest_path: Some(settings_directory(config_path).join(RAISHOT_MANIFEST_PATH)),
            ..Self::default()
        };
        plugins.refresh();
        Ok(plugins)
    }

    fn edit_settings(
        config_path: &Path,
        edit: impl FnOnce(&mut Self) -> Result<(), PluginError>,
    ) -> Result<Self, PluginError> {
        let _guard = crate::legacy_upgrade::IndexGuard::acquire(config_path)
            .map_err(|e| PluginError::Settings(e.message))?;
        crate::legacy_upgrade::block_config(config_path)
            .map_err(|e| PluginError::Settings(e.message))?;
        let mut latest = Self::load(config_path)?;
        edit(&mut latest)?;
        latest.save_unlocked(config_path)?;
        Ok(latest)
    }

    #[cfg(test)]
    pub fn save(&self, config_path: &Path) -> Result<(), PluginError> {
        Self::edit_settings(config_path, |latest| {
            latest.settings = self.settings.clone();
            Ok(())
        })
        .map(drop)
    }
    pub(crate) fn save_for_legacy_upgrade(
        &self,
        config_path: &Path,
        guard: &crate::legacy_upgrade::IndexGuard,
    ) -> Result<(), PluginError> {
        if !guard.matches(config_path) {
            return Err(PluginError::Settings("升级索引锁不属于此配置。".into()));
        }
        self.save_unlocked(config_path)
    }
    fn save_unlocked(&self, config_path: &Path) -> Result<(), PluginError> {
        let destination = settings_directory(config_path).join("plugins.json");
        match std::fs::read_to_string(&destination) {
            Ok(text) => {
                decode_settings(&text)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(PluginError::Settings(format!("读取原设置失败：{error}"))),
        }
        let text = serde_json::to_vec_pretty(&self.settings)
            .map_err(|error| PluginError::Settings(error.to_string()))?;
        crate::settings::atomic_write(&destination, &text).map_err(PluginError::Settings)
    }

    pub fn legacy_enabled(&self) -> bool {
        self.settings
            .legacy
            .as_ref()
            .is_some_and(|settings| settings.enabled)
    }

    pub fn configure_legacy_enabled(&mut self, enabled: bool) {
        self.settings
            .legacy
            .get_or_insert(LegacySettings {
                enabled: false,
                manifest_sha256: None,
            })
            .enabled = enabled;
    }

    pub fn legacy_manifest_sha256(&self) -> Option<&str> {
        self.settings
            .legacy
            .as_ref()
            .and_then(|value| value.manifest_sha256.as_deref())
    }

    pub(crate) fn legacy_pin_matches(&self, expected: Option<&str>) -> bool {
        match (self.legacy_manifest_sha256(), expected) {
            (Some(current), Some(expected)) => current.eq_ignore_ascii_case(expected),
            (None, None) => true,
            _ => false,
        }
    }

    pub(crate) fn set_legacy_enabled(
        config: &Path,
        enabled: bool,
        expected_pin: Option<&str>,
    ) -> Result<Self, PluginError> {
        Self::edit_settings(config, |latest| {
            if enabled && !latest.legacy_pin_matches(expected_pin) {
                return Err(PluginError::Settings(
                    "legacy_update_requires_installer：已登记的宿主版本已变更，请刷新后重试。"
                        .into(),
                ));
            }
            latest.configure_legacy_enabled(enabled);
            Ok(())
        })
    }
    pub fn pin_legacy_manifest(&mut self, digest: String) {
        self.settings
            .legacy
            .get_or_insert(LegacySettings {
                enabled: false,
                manifest_sha256: None,
            })
            .manifest_sha256 = Some(digest);
    }

    pub fn eaclip_enabled(&self) -> bool {
        self.settings.eaclip_enabled
    }

    pub fn eaclip_version(&self) -> Option<&semver::Version> {
        self.eaclip_version.as_ref().ok()
    }

    pub fn set_eaclip_enabled(
        &self,
        config: &Path,
        enabled: bool,
        prepared: Option<&semver::Version>,
    ) -> Result<Self, PluginError> {
        Self::edit_settings(config, |latest| {
            if self.eaclip_enabled() != latest.eaclip_enabled() {
                return Err(PluginError::Settings(
                    "EaClip 启用状态已改变，请刷新后重试。".into(),
                ));
            }
            latest.settings.eaclip_enabled = enabled;
            latest.refresh_availability();
            if let Some(version) = prepared {
                if latest.eaclip_version.as_ref().map_err(Clone::clone)? != version {
                    return Err(PluginError::Settings(
                        "EaClip 安装版本已改变，请重新启用。".into(),
                    ));
                }
            }
            Ok(())
        })
    }

    pub fn inspector_enabled(&self) -> bool {
        self.settings.inspector_enabled
    }

    pub fn skydive_enabled(&self) -> bool {
        self.settings.skydive_enabled
    }

    pub fn set_skydive_enabled(&self, config: &Path, enabled: bool) -> Result<Self, PluginError> {
        Self::edit_settings(config, |latest| {
            if self.skydive_enabled() != latest.skydive_enabled() {
                return Err(PluginError::Settings(
                    "Skydive 设置已变更，请刷新后重试。".into(),
                ));
            }
            latest.settings.skydive_enabled = enabled;
            latest.refresh_skydive();
            if enabled {
                latest.skydive_available.clone()?;
            }
            Ok(())
        })
    }

    fn refresh_skydive(&mut self) {
        self.skydive_available = if self.skydive_enabled() {
            skydive::check().map_err(PluginError::SkydiveUnavailable)
        } else {
            Err(PluginError::Disabled)
        };
    }

    pub fn set_inspector_enabled(&self, config: &Path, enabled: bool) -> Result<Self, PluginError> {
        Self::edit_settings(config, |latest| {
            if self.inspector_enabled() != latest.inspector_enabled() {
                return Err(PluginError::Settings(
                    "剪贴板查看器设置已变更，请刷新后重试。".into(),
                ));
            }
            latest.settings.inspector_enabled = enabled;
            latest.refresh_availability();
            if enabled {
                latest.inspector_available.clone()?;
            }
            Ok(())
        })
    }

    pub fn raishot_path(&self) -> &str {
        &self.settings.raishot.cli_path
    }

    pub fn raishot_enabled(&self) -> bool {
        self.settings.raishot.enabled
    }

    pub(crate) fn set_raishot_enabled(config: &Path, enabled: bool) -> Result<Self, PluginError> {
        Self::edit_settings(config, |latest| {
            latest.configure_raishot(latest.raishot_path().to_string(), enabled)
        })
    }

    /// 自动定位或安装回执只能接入发起查找时的设置和动作清单。
    pub(crate) fn save_raishot_install(
        &self,
        config: &Path,
        path: String,
    ) -> Result<Self, PluginError> {
        Self::edit_settings(config, |latest| {
            let manifest = latest.manifest.as_ref().map_err(Clone::clone)?;
            if self.raishot_enabled() != latest.raishot_enabled()
                || self.raishot_path() != latest.raishot_path()
                || self.manifest.as_ref().map_err(Clone::clone)?.fingerprint != manifest.fingerprint
            {
                return Err(PluginError::Settings(
                    "RaiShot 设置或动作清单已变更，请刷新后重新启用。".into(),
                ));
            }
            latest.configure_raishot(path, true)
        })
    }

    pub fn configure_raishot(&mut self, path: String, enabled: bool) -> Result<(), PluginError> {
        if path.contains('\0') || path.len() > 64 * 1024 {
            return Err(PluginError::InvalidPath("路径过长或含空字符。".into()));
        }
        if enabled {
            validate_program(&path)?;
        }
        let mut candidate = self.clone();
        candidate.settings.raishot = RaiShotSettings {
            enabled,
            cli_path: path,
        };
        candidate.refresh_availability();
        candidate.manifest.as_ref().map_err(Clone::clone)?;
        *self = candidate;
        Ok(())
    }

    /// 在设置刷新等应用层时机更新缓存，渲染和实际注册仅查询缓存。
    pub fn refresh(&mut self) {
        if let Some(path) = &self.manifest_path {
            self.manifest = load_manifest(path);
        }
        self.refresh_availability();
    }

    /// 程序启动失败时仅重查当前适配快照，避免运行中的其他动作切换清单。
    pub fn refresh_availability(&mut self) {
        self.refresh_skydive();
        self.eaclip_version = if self.eaclip_enabled() {
            eaclip::installed().map_err(PluginError::EaClipUnavailable)
        } else {
            Err(PluginError::Disabled)
        };
        self.inspector_available = self.inspector_program().map(drop);
        self.available = self.manifest.as_ref().map_err(Clone::clone).and_then(|_| {
            if !self.settings.raishot.enabled {
                return Err(PluginError::Disabled);
            }
            validate_program(&self.settings.raishot.cli_path)
        });
    }

    fn inspector_program(&self) -> Result<PathBuf, PluginError> {
        if !self.inspector_enabled() {
            return Err(PluginError::Disabled);
        }
        INSPECTOR
            .verified_program()
            .map_err(PluginError::InspectorUnavailable)
    }

    pub fn raishot_error(&self) -> Option<&PluginError> {
        self.manifest.as_ref().err()
    }

    pub fn catalogue(&self) -> Vec<PluginCatalogAction> {
        // 无效的本地清单只影响对应插件，不隐藏其它已知动作。
        self.manifest
            .iter()
            .chain(std::iter::once(&*INSPECTOR_MANIFEST))
            .chain(std::iter::once(&*EACLIP_MANIFEST))
            .chain(std::iter::once(&*SKYDIVE_MANIFEST))
            .flat_map(|manifest| {
                manifest
                    .actions
                    .iter()
                    .map(move |action| PluginCatalogAction {
                        reference: manifest.reference(action),
                        plugin_name: manifest.name.clone(),
                        title: action.title.clone(),
                        description: action.description.clone(),
                    })
            })
            .collect()
    }

    pub fn action_title(&self, reference: &PluginActionRef) -> Option<String> {
        let (manifest, action) = self.definition(reference).ok()?;
        Some(format!("{} / {}", manifest.name, action.title))
    }

    pub fn availability(&self, reference: &PluginActionRef) -> Result<(), PluginError> {
        if reference.plugin_id == eaclip::ID {
            return self.eaclip_verb(reference, false).map(drop);
        }
        self.definition(reference)?;
        match reference.plugin_id.as_str() {
            skydive::ID => self.skydive_available.clone(),
            id if id == INSPECTOR.id => self.inspector_available.clone(),
            _ => self.available.clone(),
        }
    }

    pub fn eaclip_verb(
        &self,
        reference: &PluginActionRef,
        test_data: bool,
    ) -> Result<Verb, PluginError> {
        let (_, action) = self.definition(reference)?;
        let Runner::EaClip { verb } = action.runner else {
            return Err(PluginError::InvalidReference);
        };
        if !self.eaclip_enabled() {
            return Err(PluginError::Disabled);
        }
        if !test_data {
            self.eaclip_version.as_ref().map_err(Clone::clone)?;
        }
        Ok(verb)
    }

    pub fn concurrency_group(&self, reference: &PluginActionRef) -> Option<String> {
        let (_, action) = self.definition(reference).ok()?;
        Some(format!(
            "{}/{}",
            reference.plugin_id, action.concurrency.group
        ))
    }

    pub fn default_trigger(
        &self,
        reference: &PluginActionRef,
        id: u64,
    ) -> Result<TriggerSpec, PluginError> {
        let (_, action) = self.definition(reference)?;
        let spec = action.default_trigger.spec(id);
        Engine::new(vec![spec.clone()])
            .map_err(|error| PluginError::InvalidManifest(error.to_string()))?;
        Ok(spec)
    }

    pub fn resolve(
        &self,
        reference: &PluginActionRef,
    ) -> Result<ResolvedPluginAction, PluginError> {
        let (manifest, action) = self.definition(reference)?;
        let runner = match &action.runner {
            Runner::Skydive {} => {
                self.skydive_available.clone()?;
                ResolvedRunner::Skydive
            }
            Runner::Process(runner) => {
                ResolvedRunner::Process(self.resolve_process(manifest, runner)?, runner.completion)
            }
            Runner::EaClip { .. } => return Err(PluginError::InvalidReference),
        };
        Ok(ResolvedPluginAction {
            runner,
            group: format!("{}/{}", manifest.id, action.concurrency.group),
            plugin_version: manifest.version.clone(),
        })
    }

    fn resolve_process(
        &self,
        manifest: &PluginManifest,
        runner: &ProcessRunner,
    ) -> Result<CommandAction, PluginError> {
        let program = if manifest.id == INSPECTOR.id {
            self.inspector_program()?
                .into_os_string()
                .into_string()
                .map_err(|_| {
                    PluginError::InspectorUnavailable("程序路径不是有效的 Unicode。".into())
                })?
        } else {
            if !self.settings.raishot.enabled {
                return Err(PluginError::Disabled);
            }
            validate_program(&self.settings.raishot.cli_path)?;
            self.settings.raishot.cli_path.clone()
        };
        let command = CommandAction {
            working_directory: Path::new(&program)
                .parent()
                .map(|path| path.to_string_lossy().into_owned()),
            program,
            args: runner
                .args
                .iter()
                .map(|argument| argument.literal.clone())
                .collect(),
        };
        command.validate().map_err(PluginError::InvalidParameters)?;
        Ok(command)
    }

    fn definition(
        &self,
        reference: &PluginActionRef,
    ) -> Result<(&PluginManifest, &ActionDefinition), PluginError> {
        reference.validate()?;
        let manifest = match reference.plugin_id.as_str() {
            "raishot" => self.manifest.as_ref().map_err(Clone::clone)?,
            id if id == INSPECTOR.id => &*INSPECTOR_MANIFEST,
            eaclip::ID => &*EACLIP_MANIFEST,
            skydive::ID => &*SKYDIVE_MANIFEST,
            _ => return Err(PluginError::PluginMissing(reference.plugin_id.clone())),
        };
        let action = manifest
            .actions
            .iter()
            .find(|action| action.id == reference.action_id)
            .ok_or_else(|| PluginError::ActionMissing(reference.action_id.clone()))?;
        if reference.action_version != action.version {
            return Err(PluginError::IncompatibleVersion);
        }
        if !reference.parameters.is_empty() {
            return Err(PluginError::InvalidParameters(
                "当前插件清单只支持无参数动作。".into(),
            ));
        }
        Ok((manifest, action))
    }
}

fn load_manifest(path: &Path) -> Result<PluginManifest, PluginError> {
    let Some(bytes) = read_local_manifest(path)? else {
        return PluginManifest::decode(RAISHOT_MANIFEST);
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| PluginError::InvalidManifest(format!("清单必须是 UTF-8：{error}")))?;
    PluginManifest::decode(text)
}

/// 返回原字节供配置档复制，保留可由用户修复的清单内容。
pub(crate) fn read_local_manifest(path: &Path) -> Result<Option<Vec<u8>>, PluginError> {
    if local_manifest_metadata(path)?.is_none() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_MANIFEST_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| PluginError::InvalidManifest(format!("读取清单失败：{error}")))?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(PluginError::InvalidManifest("清单超过 64 KiB。".into()));
    }
    Ok(Some(bytes))
}

pub(crate) fn local_manifest_metadata(
    path: &Path,
) -> Result<Option<std::fs::Metadata>, PluginError> {
    let path = std::path::absolute(path)
        .map_err(|error| PluginError::InvalidManifest(format!("解析清单路径失败：{error}")))?;
    if crate::local_files::is_cloud_path(&path) {
        return Err(PluginError::InvalidManifest(
            "清单位于云盘同步目录，请使用本机配置目录。".into(),
        ));
    }
    // 仅访问一个明确路径；逐层检查，防止通过目录联接点进入云盘或读取占位文件。
    for ancestor in path
        .ancestors()
        .filter(|path| !path.as_os_str().is_empty())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if !crate::local_files::is_plain(&metadata) {
                    return Err(PluginError::InvalidManifest(
                        "清单路径含链接或云端占位文件，请使用普通本机文件。".into(),
                    ));
                }
                if ancestor == path {
                    if !metadata.is_file() || metadata.len() > MAX_MANIFEST_BYTES as u64 {
                        return Err(PluginError::InvalidManifest(
                            "清单必须是最大 64 KiB 的本机文件。".into(),
                        ));
                    }
                    return Ok(Some(metadata));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PluginError::InvalidManifest(format!(
                    "检查清单路径失败：{error}"
                )))
            }
        }
    }
    Ok(None)
}

fn settings_directory(config_path: &Path) -> &Path {
    config_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn decode_settings(text: &str) -> Result<PluginSettings, PluginError> {
    let settings: PluginSettings = crate::local_files::parse_config_json(text)
        .map_err(|error| PluginError::Settings(format!("格式有误，原文件已保留：{error}")))?;
    if settings
        .legacy
        .as_ref()
        .and_then(|value| value.manifest_sha256.as_ref())
        .is_some_and(|digest| {
            digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err(PluginError::Settings(
            "宿主安装清单摘要无效，原文件已保留。".into(),
        ));
    }
    if settings.version != 1 {
        return Err(PluginError::Settings(
            "不支持此设置版本，原文件已保留。".into(),
        ));
    }
    if settings.raishot.cli_path.len() > 64 * 1024 || settings.raishot.cli_path.contains('\0') {
        return Err(PluginError::Settings("程序路径过长或含空字符。".into()));
    }
    Ok(settings)
}

fn validate_program(path: &str) -> Result<(), PluginError> {
    if path.trim().is_empty() {
        return Err(PluginError::PathNotConfigured);
    }
    if path.contains('\0') || path.len() > 64 * 1024 {
        return Err(PluginError::InvalidPath("路径过长或含空字符。".into()));
    }
    let program = Path::new(path);
    if !program.is_absolute() {
        return Err(PluginError::InvalidPath(
            "请使用程序的完整路径，不加外层引号。".into(),
        ));
    }
    let metadata = std::fs::metadata(program).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            PluginError::ProgramMissing(path.into())
        } else {
            PluginError::InvalidPath(error.to_string())
        }
    })?;
    if !metadata.is_file() {
        return Err(PluginError::InvalidPath("所选路径不是文件。".into()));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // 不对云端占位程序触发下载；插件安装和刷新都不执行程序。
        if metadata.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0 {
            return Err(PluginError::InvalidPath(
                "程序仍是云端占位文件，请先将其保存在本机。".into(),
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PluginManifest {
    #[serde(skip)]
    fingerprint: [u8; 32],
    schema_version: u32,
    host_api_version: u32,
    id: String,
    version: String,
    name: String,
    description: String,
    settings: Vec<SettingDefinition>,
    actions: Vec<ActionDefinition>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingDefinition {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    title: String,
    required: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionDefinition {
    id: String,
    version: u32,
    title: String,
    description: String,
    parameters: Vec<serde_json::Value>,
    default_trigger: DefaultTrigger,
    runner: Runner,
    concurrency: Concurrency,
    effects: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Runner {
    Process(ProcessRunner),
    Skydive {},
    #[serde(rename = "eaclip")]
    EaClip {
        verb: Verb,
    },
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProcessRunner {
    program: SettingReference,
    args: Vec<LiteralArgument>,
    working_directory: ParentReference,
    completion: ProcessCompletion,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessCompletion {
    ProcessExit,
    ProcessStarted,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingReference {
    setting: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct LiteralArgument {
    literal: String,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ParentReference {
    parent_of_setting: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Concurrency {
    group: String,
    max_running: u32,
    on_busy: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultTrigger {
    held: Vec<ButtonDescription>,
    activation: ActivationDescription,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
enum ButtonDescription {
    Key(u16),
    Left,
    Right,
    Middle,
    X1,
    X2,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
enum ActivationDescription {
    Press(ButtonDescription),
    Hold {
        button: ButtonDescription,
        duration_ms: u32,
    },
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

impl ButtonDescription {
    fn button(self) -> Button {
        match self {
            Self::Key(code) => Button::Key(code),
            Self::Left => Button::Mouse(MouseButton::Left),
            Self::Right => Button::Mouse(MouseButton::Right),
            Self::Middle => Button::Mouse(MouseButton::Middle),
            Self::X1 => Button::Mouse(MouseButton::X1),
            Self::X2 => Button::Mouse(MouseButton::X2),
        }
    }
}

impl DefaultTrigger {
    fn spec(&self, id: u64) -> TriggerSpec {
        TriggerSpec {
            pointer_scope: Default::default(),
            wheel: Default::default(),
            keyboard: Default::default(),
            process_scope: Default::default(),
            conditions: Vec::new(),
            id,
            held: self.held.iter().map(|button| button.button()).collect(),
            activation: match self.activation {
                ActivationDescription::Press(button) => Activation::Press(button.button()),
                ActivationDescription::Hold {
                    button,
                    duration_ms,
                } => Activation::Hold {
                    button: button.button(),
                    duration_ms,
                },
                ActivationDescription::WheelUp => Activation::Wheel(WheelDirection::Up),
                ActivationDescription::WheelDown => Activation::Wheel(WheelDirection::Down),
                ActivationDescription::WheelLeft => Activation::Wheel(WheelDirection::Left),
                ActivationDescription::WheelRight => Activation::Wheel(WheelDirection::Right),
            },
        }
    }
}

impl PluginManifest {
    fn reference(&self, action: &ActionDefinition) -> PluginActionRef {
        PluginActionRef {
            plugin_id: self.id.clone(),
            action_id: action.id.clone(),
            action_version: action.version,
            parameters: BTreeMap::new(),
        }
    }

    fn decode(text: &str) -> Result<Self, PluginError> {
        Self::decode_for(text, "raishot")
    }

    fn decode_for(text: &str, expected_id: &str) -> Result<Self, PluginError> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(PluginError::InvalidManifest("清单超过 64 KiB。".into()));
        }
        let mut manifest: Self = crate::local_files::parse_config_json(text)
            .map_err(|error| PluginError::InvalidManifest(error.to_string()))?;
        if manifest.schema_version != 1 || manifest.host_api_version != 1 {
            return Err(PluginError::IncompatibleVersion);
        }
        if manifest.id != expected_id
            || !valid_name(&manifest.version)
            || manifest.name.trim().is_empty()
            || manifest.description.trim().is_empty()
            || manifest.actions.is_empty()
            || manifest.actions.len() > 128
        {
            return Err(PluginError::InvalidManifest(
                "清单身份或描述不符，需提供 1 到 128 个动作。".into(),
            ));
        }
        let process = match manifest.settings.as_slice() {
            [setting]
                if expected_id == "raishot"
                    && setting.key == "cliPath"
                    && setting.kind == "executable_path"
                    && setting.required
                    && !setting.title.trim().is_empty() =>
            {
                Some(("cliPath", ProcessCompletion::ProcessExit))
            }
            [] if expected_id == INSPECTOR.id => {
                Some(("installedProgram", ProcessCompletion::ProcessStarted))
            }
            [] if expected_id == eaclip::ID && manifest.actions.len() == 2 => None,
            [] if expected_id == skydive::ID && manifest.actions.len() == 1 => None,
            _ => {
                return Err(PluginError::InvalidManifest(
                    "程序路径设置不符合适配契约。".into(),
                ))
            }
        };
        let mut action_ids = BTreeSet::new();
        for action in &manifest.actions {
            let valid_runner = match (&action.runner, process) {
                (Runner::Process(runner), Some((program, completion))) => {
                    runner.program.setting == program
                        && runner.working_directory.parent_of_setting == program
                        && runner.completion == completion
                        && (expected_id != INSPECTOR.id || runner.args.is_empty())
                        && runner.args.len() <= 128
                        && runner.args.iter().all(|arg| !arg.literal.contains('\0'))
                }
                (Runner::Skydive {}, None) if expected_id == skydive::ID => {
                    action.id == "open" && action.concurrency.group == "open"
                }
                (Runner::EaClip { verb }, None) if expected_id == eaclip::ID => {
                    action.id == verb.id() && action.concurrency.group == "window"
                }
                _ => false,
            };
            if !valid_name(&action.id)
                || !action_ids.insert(&action.id)
                || action.version == 0
                || action.title.trim().is_empty()
                || action.description.trim().is_empty()
                || !action.parameters.is_empty()
                || action.effects.is_empty()
                || action.effects.len() > 16
                || action.effects.iter().any(|effect| !valid_name(effect))
                || !valid_runner
                || !valid_name(&action.concurrency.group)
                || action.concurrency.max_running != 1
                || action.concurrency.on_busy != "reject"
            {
                return Err(PluginError::InvalidManifest(
                    "动作身份重复、定义有误，或调用与并发契约不受支持。".into(),
                ));
            }
            Engine::new(vec![action.default_trigger.spec(1)])
                .map_err(|error| PluginError::InvalidManifest(error.to_string()))?;
        }
        use sha2::{Digest, Sha256};
        manifest.fingerprint = Sha256::digest(text.as_bytes()).into();
        Ok(manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn scratch() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "omnitrigger-plugins-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn external_manifest(directory: &Path, text: &str) -> PathBuf {
        let path = directory.join("plugins/raishot/manifest.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn two_action_manifest() -> serde_json::Value {
        let mut manifest: serde_json::Value = serde_json::from_str(RAISHOT_MANIFEST).unwrap();
        let mut action = manifest["actions"][0].clone();
        action["id"] = "custom-capture".into();
        action["title"] = "自定义截图".into();
        action["runner"]["args"] = serde_json::json!([
            {"literal": "--capture"},
            {"literal": "literal $(not-a-shell) & 中文 参数"}
        ]);
        manifest["actions"].as_array_mut().unwrap().push(action);
        manifest
    }

    #[test]
    fn local_catalogue_loads_without_settings_and_resolves_each_action_from_manifest() {
        let directory = scratch();
        let manifest = two_action_manifest();
        let path = external_manifest(&directory, &manifest.to_string());
        let config_path = directory.join("bindings.json");
        let mut plugins = Plugins::load(&config_path).unwrap();
        let catalogue = plugins.catalogue();
        assert_eq!(catalogue.len(), 6);
        assert_eq!(catalogue[2].reference, PluginActionRef::inspector());
        assert_eq!(catalogue[0].reference, PluginActionRef::raishot_capture());
        assert_eq!(catalogue[0].plugin_name, "RaiShot");
        assert_eq!(catalogue[1].title, "自定义截图");
        assert!(!catalogue[1].description.is_empty());
        assert_eq!(
            plugins.action_title(&catalogue[1].reference).as_deref(),
            Some("RaiShot / 自定义截图")
        );
        assert!(matches!(
            plugins.availability(&catalogue[1].reference),
            Err(PluginError::PathNotConfigured)
        ));
        assert!(!directory.join("plugins.json").exists());
        let executable = directory.join("raishot-cli.exe");
        std::fs::write(&executable, "不执行").unwrap();
        plugins
            .configure_raishot(executable.to_string_lossy().into_owned(), true)
            .unwrap();
        let ResolvedRunner::Process(command, _) =
            plugins.resolve(&catalogue[1].reference).unwrap().runner
        else {
            panic!("RaiShot 应解析为进程动作");
        };
        assert_eq!(
            command.args,
            ["--capture", "literal $(not-a-shell) & 中文 参数"]
        );
        assert_eq!(
            plugins
                .default_trigger(&catalogue[1].reference, 73)
                .unwrap()
                .id,
            73
        );

        // 后台错误重查和路径设置沿用当前快照，只有显式刷新才切换清单。
        std::fs::write(&path, "{broken").unwrap();
        plugins.refresh_availability();
        plugins
            .configure_raishot(executable.to_string_lossy().into_owned(), true)
            .unwrap();
        assert_eq!(plugins.catalogue().len(), 6);
        plugins.refresh();
        assert!(plugins.raishot_error().is_some());
        assert_eq!(plugins.catalogue().len(), 4);
        assert_eq!(
            plugins.catalogue()[0].reference,
            PluginActionRef::inspector()
        );

        // 删除自定义清单恢复内置目录，原引用仍保留且明确报告缺失动作。
        std::fs::remove_file(path).unwrap();
        plugins.refresh();
        assert_eq!(plugins.catalogue().len(), 5);
        assert!(matches!(
            plugins.availability(&catalogue[1].reference),
            Err(PluginError::ActionMissing(_))
        ));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn invalid_local_manifest_does_not_fall_back_or_rewrite_existing_settings() {
        let directory = scratch();
        std::fs::create_dir_all(&directory).unwrap();
        let config_path = directory.join("bindings.json");
        let executable = directory.join("raishot-cli.exe");
        std::fs::write(&executable, "不执行").unwrap();
        let mut plugins = Plugins::default();
        plugins
            .configure_raishot(executable.to_string_lossy().into_owned(), true)
            .unwrap();
        plugins.save(&config_path).unwrap();
        let original_settings = std::fs::read(directory.join("plugins.json")).unwrap();
        let path = external_manifest(&directory, "{broken");
        let mut loaded = Plugins::load(&config_path).unwrap();
        assert!(matches!(
            loaded.raishot_error(),
            Some(PluginError::InvalidManifest(_))
        ));
        assert!(matches!(
            loaded.availability(&PluginActionRef::raishot_capture()),
            Err(PluginError::InvalidManifest(_))
        ));
        assert_eq!(loaded.raishot_path(), executable.to_str().unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        assert_eq!(
            std::fs::read(directory.join("plugins.json")).unwrap(),
            original_settings
        );

        std::fs::write(
            &path,
            RAISHOT_MANIFEST.replace("\"hostApiVersion\": 1", "\"hostApiVersion\": 2"),
        )
        .unwrap();
        loaded.refresh();
        assert!(matches!(
            loaded.raishot_error(),
            Some(PluginError::IncompatibleVersion)
        ));
        std::fs::write(&path, RAISHOT_MANIFEST).unwrap();
        loaded.refresh();
        assert!(loaded
            .availability(&PluginActionRef::raishot_capture())
            .is_ok());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_duplicate_actions_unknown_contracts_and_unbounded_or_invalid_arguments() {
        let mut duplicate = two_action_manifest();
        duplicate["actions"][1]["id"] = "capture".into();
        duplicate["actions"][1]["version"] = 2.into();
        assert!(matches!(
            PluginManifest::decode(&duplicate.to_string()),
            Err(PluginError::InvalidManifest(_))
        ));
        for (pointer, invalid) in [
            ("/actions/0/id", serde_json::json!("../outside")),
            ("/actions/0/version", serde_json::json!(0)),
            (
                "/actions/0/parameters",
                serde_json::json!([{"name": "unknown"}]),
            ),
            (
                "/actions/0/runner/program/setting",
                serde_json::json!("arbitraryPath"),
            ),
            (
                "/actions/0/runner/workingDirectory/parentOfSetting",
                serde_json::json!("arbitraryPath"),
            ),
            ("/actions/0/runner/kind", serde_json::json!("shell")),
            (
                "/actions/0/runner/completion",
                serde_json::json!("detached"),
            ),
            (
                "/actions/0/runner/args",
                serde_json::json!([{"literal": "bad\0argument"}]),
            ),
            (
                "/actions/0/runner/args",
                serde_json::json!(vec![serde_json::json!({"literal": "x"}); 129]),
            ),
            (
                "/actions/0/concurrency/group",
                serde_json::json!("../capture"),
            ),
            ("/actions/0/concurrency/onBusy", serde_json::json!("queue")),
            (
                "/actions/0/defaultTrigger/held",
                serde_json::json!([{"kind": "key", "value": 162}, {"kind": "key", "value": 162}]),
            ),
        ] {
            let mut manifest = two_action_manifest();
            *manifest.pointer_mut(pointer).unwrap() = invalid;
            assert!(
                PluginManifest::decode(&manifest.to_string()).is_err(),
                "accepted {pointer}"
            );
        }
    }

    #[test]
    fn local_manifest_rejects_oversized_files_and_cloud_directory_paths() {
        let directory = scratch();
        let path = external_manifest(&directory, &" ".repeat(MAX_MANIFEST_BYTES + 1));
        assert!(matches!(
            load_manifest(&path),
            Err(PluginError::InvalidManifest(_))
        ));
        for name in ["OneDrive", "OneDrive - Work", "Dropbox", "iCloudDrive"] {
            let cloud_path = directory.join(name).join("plugins/raishot/manifest.json");
            assert!(matches!(
                load_manifest(&cloud_path),
                Err(PluginError::InvalidManifest(_))
            ));
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn eaclip_only_accepts_builtin_verbs_and_test_profile_stays_local() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bindings.json");
        let disabled = Plugins::load(&config).unwrap();
        let mut enabled = disabled.set_eaclip_enabled(&config, true, None).unwrap();
        enabled.eaclip_version = Err(PluginError::EaClipUnavailable("没有日常程序".into()));
        for (verb, key) in [(Verb::ClipToggle, 81), (Verb::SearchToggle, 70)] {
            let mut action = PluginActionRef::eaclip(verb);
            assert_eq!(
                disabled.eaclip_verb(&action, true),
                Err(PluginError::Disabled)
            );
            assert_eq!(enabled.eaclip_verb(&action, true), Ok(verb));
            assert!(enabled.eaclip_verb(&action, false).is_err());
            assert!(enabled.resolve(&action).is_err());
            assert_eq!(
                enabled.concurrency_group(&action).as_deref(),
                Some(eaclip::GROUP)
            );
            let spec = enabled.default_trigger(&action, 99).unwrap();
            assert_eq!(spec.held, [Button::Key(20)]);
            assert_eq!(spec.activation, Activation::Press(Button::Key(key)));
            action.parameters.insert("line".into(), "other".into());
            assert!(matches!(
                enabled.eaclip_verb(&action, true),
                Err(PluginError::InvalidParameters(_))
            ));
        }
        let text = include_str!("../plugins/eaclip.json");
        assert!(PluginManifest::decode(text).is_err());
        assert!(
            PluginManifest::decode_for(&text.replace("clip-toggle", "arbitrary"), eaclip::ID)
                .is_err()
        );
        assert!(PluginManifest::decode_for(
            &text.replace(
                "\"kind\": \"eaclip\"",
                "\"kind\": \"eaclip\", \"url\": \"external\""
            ),
            eaclip::ID
        )
        .is_err());
        assert!(disabled.set_eaclip_enabled(&config, false, None).is_err());
        assert!(!enabled
            .set_eaclip_enabled(&config, false, None)
            .unwrap()
            .eaclip_enabled());
        assert!(!config.exists());
    }

    #[test]
    fn skydive_only_accepts_the_builtin_open_action_and_original_shortcut_draft() {
        let plugins = Plugins::default();
        let mut reference = PluginActionRef::skydive();
        assert!(plugins
            .catalogue()
            .iter()
            .any(|item| item.reference == reference && item.title == "唤起 Skydive"));
        assert_eq!(plugins.availability(&reference), Err(PluginError::Disabled));
        assert_eq!(
            plugins.resolve(&reference).unwrap_err(),
            PluginError::Disabled
        );
        assert_eq!(
            plugins.concurrency_group(&reference).as_deref(),
            Some("skydive/open")
        );
        let draft = plugins.default_trigger(&reference, 37).unwrap();
        assert_eq!(draft.id, 37);
        assert_eq!(draft.held, [Button::Key(0xa2), Button::Key(0xa4)]);
        assert_eq!(draft.activation, Activation::Press(Button::Key(0x53)));
        reference.parameters.insert("appId".into(), "other".into());
        assert!(matches!(
            plugins.resolve(&reference),
            Err(PluginError::InvalidParameters(_))
        ));
        reference.parameters.clear();
        reference.action_version += 1;
        assert_eq!(
            plugins.resolve(&reference).unwrap_err(),
            PluginError::IncompatibleVersion
        );
        reference.action_id = "run".into();
        assert!(matches!(
            plugins.availability(&reference),
            Err(PluginError::ActionMissing(_))
        ));

        let text = include_str!("../plugins/skydive.json");
        assert!(PluginManifest::decode(text).is_err());
        let mut manifest: serde_json::Value = serde_json::from_str(text).unwrap();
        for runner in [
            serde_json::json!({"kind":"skydive", "appId":"other"}),
            serde_json::json!({"kind":"eaclip", "verb":"clip-toggle"}),
            serde_json::json!({"kind":"process"}),
        ] {
            manifest["actions"][0]["runner"] = runner;
            assert!(PluginManifest::decode_for(&manifest.to_string(), skydive::ID).is_err());
        }
    }

    #[test]
    fn skydive_preserves_settings_and_bindings_when_unavailable_or_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bindings.json");
        let stale = Plugins::load(&config).unwrap();
        let mut plugins = stale.clone();
        plugins.configure_legacy_enabled(true);
        plugins.settings.skydive_enabled = true;
        plugins.save(&config).unwrap();
        let mut loaded = Plugins::load(&config).unwrap();
        assert!(loaded.skydive_enabled());
        assert!(matches!(
            stale.set_skydive_enabled(&config, true),
            Err(PluginError::Settings(_))
        ));
        let reference = PluginActionRef::skydive();
        // 模拟安装、卸载后的两个检测快照，测试环境无需安装 Codex。
        loaded.skydive_available = Ok(());
        loaded.availability(&reference).unwrap();
        let action = loaded.resolve(&reference).unwrap();
        assert_eq!(action.group, "skydive/open");
        assert!(matches!(action.runner, ResolvedRunner::Skydive));
        let missing = PluginError::SkydiveUnavailable("入口已移除".into());
        loaded.skydive_available = Err(missing.clone());
        assert_eq!(loaded.availability(&reference), Err(missing.clone()));
        assert_eq!(loaded.resolve(&reference).unwrap_err(), missing);
        loaded.set_skydive_enabled(&config, false).unwrap();
        let disabled = Plugins::load(&config).unwrap();
        assert!(disabled.legacy_enabled());
        assert!(!disabled.skydive_enabled());
        assert_eq!(
            disabled.availability(&reference),
            Err(PluginError::Disabled)
        );
        assert!(!config.exists());
    }

    #[test]
    fn inspector_contract_is_independent_and_disabled_without_explicit_enable() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("bindings.json");
        let mut plugins = Plugins::default();
        plugins.configure_legacy_enabled(true);
        plugins.save(&config).unwrap();
        let old_settings = std::fs::read_to_string(root.path().join("plugins.json")).unwrap();
        assert!(!old_settings.contains("clipboardInspectorEnabled"));
        let loaded = Plugins::load(&config).unwrap();
        let mut reference = PluginActionRef::inspector();
        assert_eq!(reference.plugin_id, "clipboard-inspector");
        assert_eq!(reference.action_id, "open");
        assert_eq!(loaded.availability(&reference), Err(PluginError::Disabled));
        assert_eq!(
            loaded.resolve(&reference).unwrap_err(),
            PluginError::Disabled
        );
        assert_eq!(
            loaded.concurrency_group(&reference).as_deref(),
            Some("clipboard-inspector/open")
        );
        let trigger = loaded.default_trigger(&reference, 7).unwrap();
        assert_eq!(trigger.id, 7);
        assert_eq!(trigger.held, [Button::Key(0xa2), Button::Key(0xa4)]);
        assert_eq!(trigger.activation, Activation::Press(Button::Key(0x49)));
        assert!(matches!(
            loaded.definition(&reference).unwrap().1.runner,
            Runner::Process(ProcessRunner {
                completion: ProcessCompletion::ProcessStarted,
                ..
            })
        ));
        reference
            .parameters
            .insert("path".into(), "other.exe".into());
        assert!(matches!(
            loaded.resolve(&reference),
            Err(PluginError::InvalidParameters(_))
        ));
        assert!(
            PluginManifest::decode(include_str!("../plugins/clipboard-inspector.json")).is_err()
        );
        assert!(PluginManifest::decode(
            &RAISHOT_MANIFEST.replace("process_exit", "process_started")
        )
        .is_err());
        plugins.settings.inspector_enabled = true;
        plugins.save(&config).unwrap();
        assert!(loaded.set_inspector_enabled(&config, false).is_err());
        let latest = Plugins::load(&config).unwrap();
        assert!(latest.inspector_enabled());
        let disabled = latest.set_inspector_enabled(&config, false).unwrap();
        assert!(!disabled.inspector_enabled());
        assert!(disabled.legacy_enabled());
        assert_eq!(
            std::fs::read_to_string(root.path().join("plugins.json")).unwrap(),
            old_settings
        );
    }

    #[test]
    fn builtin_manifest_and_default_trigger_are_valid_without_installing_program() {
        let plugins = Plugins::default();
        let reference = PluginActionRef::raishot_capture();
        assert!(matches!(
            plugins.availability(&reference),
            Err(PluginError::PathNotConfigured)
        ));
        let trigger = plugins.default_trigger(&reference, 42).unwrap();
        assert_eq!(trigger.id, 42);
        assert_eq!(trigger.held, vec![Button::Key(0xa2), Button::Key(0xa4)]);
        assert_eq!(trigger.activation, Activation::Press(Button::Key(0x41)));
        assert!(PluginManifest::decode(
            &RAISHOT_MANIFEST.replace("\"maxRunning\": 1", "\"maxRunning\": 2")
        )
        .is_err());
        assert!(PluginManifest::decode(
            &RAISHOT_MANIFEST.replace("\"hostApiVersion\": 1", "\"hostApiVersion\": 2")
        )
        .is_err());
    }

    #[test]
    fn resolves_saved_unicode_path_and_refreshes_missing_program_without_losing_settings() {
        let directory = scratch();
        std::fs::create_dir_all(&directory).unwrap();
        let executable = directory.join("中文 截图 & tool.exe");
        std::fs::write(&executable, "仅测试路径，不执行").unwrap();
        let config_path = directory.join("custom-bindings.json");
        let reference = PluginActionRef::raishot_capture();
        let mut plugins = Plugins::default();
        plugins
            .configure_raishot(executable.to_string_lossy().into_owned(), true)
            .unwrap();
        plugins.save(&config_path).unwrap();
        let settings = directory.join("plugins.json");
        let saved = format!("\u{feff}{}", std::fs::read_to_string(&settings).unwrap());
        std::fs::write(&settings, &saved).unwrap();
        let mut loaded = Plugins::load(&config_path).unwrap();
        assert_eq!(std::fs::read(&settings).unwrap(), saved.as_bytes());
        assert!(loaded.availability(&reference).is_ok());
        let resolved = loaded.resolve(&reference).unwrap();
        let ResolvedRunner::Process(command, ProcessCompletion::ProcessExit) = resolved.runner
        else {
            panic!("RaiShot 应等待 CLI 退出");
        };
        assert_eq!(command.program, executable.to_string_lossy());
        assert_eq!(command.args, ["--capture"]);
        assert_eq!(
            command.working_directory.as_deref(),
            Some(directory.to_str().unwrap())
        );
        assert_eq!(resolved.group, "raishot/capture");
        std::fs::remove_file(&executable).unwrap();
        assert!(matches!(
            loaded.resolve(&reference),
            Err(PluginError::ProgramMissing(_))
        ));
        loaded.refresh();
        assert!(matches!(
            loaded.availability(&reference),
            Err(PluginError::ProgramMissing(_))
        ));
        assert_eq!(loaded.raishot_path(), executable.to_str().unwrap());
        std::fs::remove_file(directory.join("plugins.json")).unwrap();
        std::fs::remove_file(directory.join("plugins.legacy-write.lock")).unwrap();
        std::fs::remove_dir(&directory).unwrap();
    }

    #[test]
    fn rejects_unknown_identity_version_and_parameters_independently_of_install_state() {
        let plugins = Plugins::default();
        let mut reference = PluginActionRef::raishot_capture();
        reference.plugin_id = "missing".into();
        assert!(matches!(
            plugins.availability(&reference),
            Err(PluginError::PluginMissing(_))
        ));
        reference.plugin_id = "raishot".into();
        reference.action_id = "missing".into();
        assert!(matches!(
            plugins.availability(&reference),
            Err(PluginError::ActionMissing(_))
        ));
        reference.action_id = "capture".into();
        reference.action_version = 2;
        assert!(matches!(
            plugins.availability(&reference),
            Err(PluginError::IncompatibleVersion)
        ));
        reference.action_version = 1;
        reference.parameters.insert("unknown".into(), true.into());
        assert!(matches!(
            plugins.availability(&reference),
            Err(PluginError::InvalidParameters(_))
        ));
        reference.plugin_id = "../raishot".into();
        assert!(matches!(
            reference.validate(),
            Err(PluginError::InvalidReference)
        ));
    }

    #[test]
    fn invalid_configuration_is_not_overwritten_and_disable_keeps_path() {
        let directory = scratch();
        std::fs::create_dir_all(&directory).unwrap();
        let config_path = directory.join("bindings.json");
        let destination = directory.join("plugins.json");
        let original = "{\"version\":99,\"raishot\":{\"enabled\":true,\"cliPath\":\"\"}}";
        std::fs::write(&destination, original).unwrap();
        assert!(Plugins::load(&config_path).is_err());
        assert!(Plugins::default().save(&config_path).is_err());
        assert_eq!(std::fs::read_to_string(&destination).unwrap(), original);
        let mut plugins = Plugins::default();
        plugins.configure_raishot("旧路径".into(), false).unwrap();
        assert!(!plugins.raishot_enabled());
        assert_eq!(plugins.raishot_path(), "旧路径");
        assert_eq!(
            plugins
                .availability(&PluginActionRef::raishot_capture())
                .unwrap_err()
                .code(),
            "plugin_disabled"
        );
        assert!(plugins
            .configure_raishot("relative.exe".into(), true)
            .is_err());
        assert_eq!(plugins.raishot_path(), "旧路径");
        std::fs::remove_file(destination).unwrap();
        std::fs::remove_file(directory.join("plugins.legacy-write.lock")).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
    #[test]
    fn legacy_absent_setting_does_not_enable_or_add_default_field() {
        let settings =
            decode_settings(r#"{"version":1,"raishot":{"enabled":true,"cliPath":""}}"#).unwrap();
        assert!(settings.legacy.is_none());
        assert!(settings.raishot.enabled);
        assert!(serde_json::to_value(settings)
            .unwrap()
            .get("legacy")
            .is_none());
    }
    #[test]
    fn legacy_explicit_state_preserves_raishot_settings() {
        let mut settings = decode_settings(
            r#"{"version":1,"raishot":{"enabled":false,"cliPath":"D:/owned/raishot-cli.exe"}}"#,
        )
        .unwrap();
        settings.legacy = Some(LegacySettings {
            enabled: false,
            manifest_sha256: None,
        });
        let output = serde_json::to_value(settings).unwrap();
        assert_eq!(output["legacy"]["enabled"], false);
        assert_eq!(output["raishot"]["enabled"], false);
        assert_eq!(output["raishot"]["cliPath"], "D:/owned/raishot-cli.exe");
    }

    #[cfg(windows)]
    #[test]
    fn plugin_toggles_keep_the_other_plugins_latest_settings_after_reset() {
        let directory = scratch();
        std::fs::create_dir(&directory).unwrap();
        let config = directory.join("bindings.json");
        let executable = directory.join("current.exe");
        std::fs::write(&executable, b"fixture").unwrap();
        let mut seed = Plugins::load(&config).unwrap();
        seed.configure_raishot(executable.to_string_lossy().into_owned(), true)
            .unwrap();
        seed.pin_legacy_manifest("b".repeat(64));
        seed.configure_legacy_enabled(true);
        seed.save(&config).unwrap();

        let stopped = Plugins::set_legacy_enabled(&config, false, Some(&"a".repeat(64))).unwrap();
        assert_eq!(stopped.raishot_path(), executable.to_str().unwrap());
        assert!(stopped
            .availability(&PluginActionRef::raishot_capture())
            .is_ok());
        assert!(!stopped.legacy_enabled());
        assert_eq!(
            stopped.legacy_manifest_sha256(),
            seed.legacy_manifest_sha256()
        );
        assert!(Plugins::set_legacy_enabled(&config, true, Some(&"a".repeat(64))).is_err());

        let enabled = Plugins::set_legacy_enabled(&config, true, Some(&"B".repeat(64))).unwrap();
        let stopped = Plugins::set_raishot_enabled(&config, false).unwrap();
        assert!(stopped.legacy_enabled());
        assert_eq!(
            stopped.legacy_manifest_sha256(),
            enabled.legacy_manifest_sha256()
        );
        let disk = Plugins::load(&config).unwrap();
        assert_eq!(disk.raishot_path(), executable.to_str().unwrap());
        assert!(!disk.raishot_enabled());
        assert!(disk.legacy_enabled());

        std::fs::remove_file(directory.join("plugins.json")).unwrap();
        let fresh = Plugins::set_legacy_enabled(&config, false, None).unwrap();
        assert!(fresh.raishot_enabled());
        assert!(fresh.raishot_path().is_empty());
        assert!(fresh.legacy_manifest_sha256().is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn raishot_install_merges_legacy_and_rejects_replaced_settings_or_manifest() {
        let directory = scratch();
        std::fs::create_dir(&directory).unwrap();
        let config = directory.join("bindings.json");
        let destination = directory.join("plugins.json");
        let executable = directory.join("selected.exe");
        std::fs::write(&executable, b"fixture").unwrap();
        let path = executable.to_str().unwrap();
        let origin = Plugins::load(&config).unwrap();
        let mut latest = Plugins::load(&config).unwrap();
        latest.pin_legacy_manifest("b".repeat(64));
        latest.configure_legacy_enabled(true);
        latest.save(&config).unwrap();
        let installed = origin.save_raishot_install(&config, path.into()).unwrap();
        assert!(installed.legacy_enabled());
        assert_eq!(
            installed.legacy_manifest_sha256(),
            latest.legacy_manifest_sha256()
        );
        assert!(installed
            .availability(&PluginActionRef::raishot_capture())
            .is_ok());
        assert!(origin.save_raishot_install(&config, path.into()).is_err());

        let current_bytes = std::fs::read(&destination).unwrap();
        external_manifest(&directory, &two_action_manifest().to_string());
        assert!(installed
            .save_raishot_install(&config, path.into())
            .is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), current_bytes);
        std::fs::write(&destination, b"{").unwrap();
        assert!(Plugins::set_legacy_enabled(&config, false, None).is_err());
        assert!(Plugins::set_raishot_enabled(&config, false).is_err());
        assert_eq!(std::fs::read(destination).unwrap(), b"{");
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn legacy_manifest_pin_preserves_enable_state_and_survives_explicit_toggle() {
        let mut plugins = Plugins::default();
        let raishot = plugins.raishot_enabled();
        plugins.pin_legacy_manifest("a".repeat(64));
        assert!(!plugins.legacy_enabled());
        plugins.configure_legacy_enabled(true);
        assert_eq!(
            plugins.legacy_manifest_sha256(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        plugins.configure_legacy_enabled(false);
        assert!(plugins.legacy_manifest_sha256().is_some());
        assert_eq!(plugins.raishot_enabled(), raishot);
    }
}
