//! 数据根解析、打包重定向处理与持久测试配置档，设计见 `docs/PROFILES.md`。
//!
//! 首阶段的默认配置档就是数据根本身（文件保持原位）；测试配置档位于
//! `<数据根>\profiles\<ID>\`，由 `<数据根>\profiles.json` 登记。选中配置档等价于把
//! 该目录下的 `bindings.json` 作为配置路径，其余数据文件随之切换。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::plugins::{local_manifest_metadata, read_local_manifest, RAISHOT_MANIFEST_PATH};
use serde::{Deserialize, Serialize};

mod backup_revisions;
mod config_archive;
pub(crate) use config_archive::export_config_archive;
#[cfg(windows)]
mod external_import;
mod reset_recovery;
mod restored_copies;
mod saved_profiles;
mod seed_source;
#[cfg(windows)]
pub(super) use external_import::recover as recover_external_import;
pub(super) use restored_copies::{saved_backup_copies, RestoredCopy};
pub(super) use saved_profiles::{saved_test_profiles, SavedTestProfile};
#[cfg(not(windows))]
use std::fs::rename as move_profile_directory;

const CATALOG_VERSION: u32 = 1;
const DEFAULT_ID: &str = "default";
const TEST_ALIAS: &str = "testing";
const DAILY_COPY_NAME: &str = "日常配置副本";
const RESULT_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// 启动解析结果，交给界面决定标题、标识与是否安装 Hook。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    /// 测试配置档的显示名；日常数据为 `None`。
    pub test_name: Option<String>,
    /// 动作数据是否来自测试档，包括单独从备份还原的测试档。
    pub test_data: bool,
    /// 是否安装输入 Hook。测试配置档默认不安装，`--listen` 显式开启。
    pub listen: bool,
    external_copy_roots: Option<(PathBuf, PathBuf)>,
}

impl Startup {
    #[cfg(windows)]
    pub fn offer_external_copy(&self) -> Result<Option<ExternalCopyNotice>, String> {
        if let Some((root, local_app_data)) = &self.external_copy_roots {
            return offer_external_copy(root, local_app_data);
        }
        Ok(None)
    }

    /// 主窗口和设置页按配置目录与监听模式复用。
    pub fn workspace_key(&self, config: &Path) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        let dir = config.parent().ok_or("找不到配置文件的父目录。")?;
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        std::fs::create_dir_all(dir).map_err(|error| format!("无法打开配置目录：{error}"))?;
        let dir = dir
            .canonicalize()
            .map_err(|error| format!("无法确定配置目录：{error}"))?;
        let id = Sha256::digest(normalize(&dir).to_lowercase().as_bytes());
        Ok(format!("{id:x}-{}", self.listen))
    }

    fn daily() -> Self {
        Self {
            test_name: None,
            test_data: false,
            listen: true,
            external_copy_roots: None,
        }
    }

    fn for_config(config: &Path) -> Result<Self, String> {
        Ok(registered_test_profile(config)?
            .map_or_else(Self::daily, |entry| Self::for_entry(&entry, true)))
    }

    fn for_entry(entry: &Entry, listen: bool) -> Self {
        let test = entry.kind == "test";
        Self {
            test_name: test.then(|| entry.name.clone()),
            test_data: test,
            listen: !test || listen,
            external_copy_roots: None,
        }
    }

    pub fn window_title(&self, base: &str) -> String {
        match &self.test_name {
            Some(name) => format!("{base} — 测试：{name}"),
            None => base.into(),
        }
    }

    /// 窗口与命令在访问测试档前共同取得共享锁，直到本次使用结束。
    fn hold_profile(&self, config: &Path) -> Result<Option<std::fs::File>, String> {
        if !self.test_data {
            return Ok(None);
        }
        let directory = profile_directory(config)
            .ok_or_else(|| format!("无法定位测试配置目录：{}", config.display()))?;
        reset_recovery::hold_for_use(&directory).map(Some)
    }

    fn prepare_access(
        &self,
        config: &Path,
        check_only: bool,
    ) -> Result<Option<std::fs::File>, String> {
        if !check_only || !self.test_data {
            return self.hold_profile(config);
        }
        let directory = profile_directory(config).ok_or("无法定位待检查的测试档目录。")?;
        let root = directory
            .parent()
            .and_then(Path::parent)
            .ok_or("找不到测试档的数据根。")?;
        // 新档可能还没有窗口锁。重置先锁登记表，查询复用已有登记锁即可避免读到一半被替换。
        let mut guard = None;
        for path in [
            directory.with_extension("window.lock"),
            root.join("profiles.lock"),
        ] {
            match std::fs::File::open(&path) {
                Ok(file) => {
                    file.lock_shared()
                        .map_err(|error| format!("无法锁定待检查的测试档：{error}"))?;
                    guard = Some(file);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("无法读取 {}：{error}", path.display())),
            }
        }
        if !reset_recovery::live_profile_present(&directory).map_err(|error| error.to_string())? {
            return Err(format!(
                "测试档目录缺失，无法校验配置。请先打开该配置档以恢复中断的创建或重置：{}",
                directory.display()
            ));
        }
        Ok(guard)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RootAccess {
    Open,
    Inspect,
    Tray,
}

/// 显式数据根可以位于另一个测试档里。先判定外层目录，再读取其中的登记与数据。
fn prepare_root_access(
    config: &Path,
    access: RootAccess,
) -> Result<(Startup, Vec<std::fs::File>), ProfileCommandError> {
    let Some(target) = config_directory(config) else {
        return Ok((Startup::daily(), Vec::new()));
    };
    let directories: Vec<_> = target
        .ancestors()
        .filter(|dir| is_profile_directory(dir))
        .collect();
    let mut guards = Vec::new();
    let mut startup = Startup::daily();
    for directory in directories.into_iter().rev() {
        let path = directory.join("bindings.json");
        let profile = Startup::for_config(&path)?;
        if !profile.test_data {
            continue;
        }
        if access == RootAccess::Tray {
            return Err(ProfileCommandError::TestInTray);
        }
        guards.extend(profile.prepare_access(&path, access == RootAccess::Inspect)?);
        // 从外到内取锁，子目录中的配置沿用最近的测试档身份。
        startup = profile;
        if directory == target {
            return Ok((startup, guards));
        }
    }
    if let Some(entry) = restored_root_identity(&target)? {
        if access == RootAccess::Tray {
            return Err(ProfileCommandError::TestInTray);
        }
        // 独立解压目录没有父档能重置它，也不应在其上级目录创建窗口锁。
        startup = Startup::for_entry(&entry, false);
    }
    Ok((startup, guards))
}

/// 测试档单独导出时，自己的 profile.json 位于 ZIP 顶层。只读取用户选中的目录。
fn restored_root_identity(directory: &Path) -> Result<Option<Entry>, String> {
    if !crate::local_files::is_plain_directory(directory) {
        return Ok(None);
    }
    let path = directory.join("profile.json");
    let identity = match read_optional_profile_json::<serde_json::Value>(&path) {
        Ok(Some(identity)) => identity,
        Ok(None) => return Ok(None),
        // 对原登记位置的损坏身份沿用 registered_test_profile 已检查的兼容行为。
        Err(_)
            if is_profile_directory(directory)
                && directory
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(generated_profile_id) =>
        {
            return Ok(None)
        }
        Err(error) => return Err(error),
    };
    if identity.get("kind").and_then(|v| v.as_str()) != Some("test") {
        return Ok(None);
    }
    let entry: Entry = serde_json::from_value(identity)
        .map_err(|e| format!("测试档身份文件 {} 无效：{e}", path.display()))?;
    if !generated_profile_id(&entry.id) {
        return Err(format!("测试档身份文件 {} 的 ID 无效。", path.display()));
    }
    validate_alias(&entry.alias)?;
    Ok(Some(entry))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    Create {
        alias: String,
        seed: Seed,
        name: Option<String>,
    },
    Reset(String),
    List,
    ExportZip {
        output: PathBuf,
        profile: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Arguments {
    data_root: Option<String>,
    profile: Option<String>,
    test_workspace: bool,
    listen: bool,
    relaunched: Option<String>,
    result_file: Option<String>,
    command: Option<Command>,
}

impl Arguments {
    fn any(&self) -> bool {
        self.data_root.is_some()
            || self.profile.is_some()
            || self.listen
            || self.relaunched.is_some()
            || self.result_file.is_some()
            || self.command.is_some()
    }

    /// 外壳使用安装目录作为工作目录，夹具来源须在调用方解析。
    fn forwarded(&self, original: &[String]) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        let mut args = original.iter().skip(1);
        while let Some(arg) = args.next() {
            match (arg.as_str(), &self.command) {
                ("--relaunched" | "--relaunch-result", _) => {
                    args.next();
                }
                ("--seed", Some(Command::Create { seed, .. })) => {
                    args.next();
                    out.extend([arg.clone(), seed.for_creation()?.record()]);
                }
                ("--profile-export-zip", Some(Command::ExportZip { output, .. })) => {
                    args.next();
                    out.extend([arg.clone(), output.to_string_lossy().into_owned()]);
                }
                _ => out.push(arg.clone()),
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seed {
    Empty,
    Fixture(PathBuf),
    Zip {
        path: PathBuf,
        digest: Option<String>,
    },
    Copy(String),
    Backup {
        source: String,
        bindings: Option<u64>,
        wheels: Option<u64>,
    },
}

impl Seed {
    fn parse(text: &str) -> Result<Self, String> {
        if text == "empty" {
            return Ok(Self::Empty);
        }
        if let Some(path) = text.strip_prefix("zip:").filter(|s| !s.is_empty()) {
            return Ok(Self::Zip {
                path: path.into(),
                digest: None,
            });
        }
        if let Some(record) = text.strip_prefix("zip-sha256:") {
            let (hash, path) = record.split_once(':').ok_or("ZIP 种子缺少路径或摘要。")?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) || path.is_empty() {
                return Err("ZIP 种子的路径或摘要无效。".into());
            }
            return Ok(Self::Zip {
                path: path.into(),
                digest: Some(hash.to_ascii_lowercase()),
            });
        }
        if let Some(path) = text
            .strip_prefix("fixture:")
            .filter(|path| !path.is_empty())
        {
            return Ok(Self::Fixture(PathBuf::from(path)));
        }
        if let Some(source) = text
            .strip_prefix("copy:")
            .filter(|source| !source.is_empty())
        {
            return Ok(Self::Copy(source.into()));
        }
        if let Some(rest) = text.strip_prefix("backup:") {
            let mut parts = rest.split(':');
            let source = parts.next().unwrap_or_default();
            if source != DEFAULT_ID {
                validate_alias(source)?;
            }
            let revision = |part: Option<&str>| match part {
                Some("current") => Ok(None),
                Some(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s
                    .parse::<u64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .map(Some)
                    .ok_or("备份编号必须是正整数。"),
                _ => Err("热键和轮盘各需指定一个备份编号或 current。"),
            };
            let bindings = revision(parts.next())?;
            let wheels = revision(parts.next())?;
            if parts.next().is_some() || (bindings.is_none() && wheels.is_none()) {
                return Err(
                    "备份种子格式为 backup:<来源档>:<热键版本>:<轮盘版本>，至少选择一份备份。"
                        .into(),
                );
            }
            return Ok(Self::Backup {
                source: source.into(),
                bindings,
                wheels,
            });
        }
        Err(format!(
            "未知种子 {text}。可使用 empty、fixture:<目录>、zip:<文件>、copy:<配置档> 或 backup:<配置档>:<热键版本>:<轮盘版本>。"
        ))
    }

    fn record(&self) -> String {
        match self {
            Self::Empty => "empty".into(),
            Self::Fixture(path) => format!("fixture:{}", path.display()),
            Self::Zip {
                path,
                digest: Some(hash),
            } => format!("zip-sha256:{hash}:{}", path.display()),
            Self::Zip { path, digest: None } => format!("zip:{}", path.display()),
            Self::Copy(source) => format!("copy:{source}"),
            Self::Backup {
                source,
                bindings,
                wheels,
            } => {
                let version =
                    |n: Option<u64>| n.map_or_else(|| "current".into(), |v| v.to_string());
                format!(
                    "backup:{source}:{}:{}",
                    version(*bindings),
                    version(*wheels)
                )
            }
        }
    }

    fn for_creation(&self) -> Result<Self, String> {
        match self {
            Self::Zip { path, digest } => {
                let path = std::path::absolute(path).map_err(|e| e.to_string())?;
                let hash = match digest {
                    Some(hash) => hash.clone(),
                    None => config_archive::archive_digest(&path)?,
                };
                Ok(Self::Zip {
                    path,
                    digest: Some(hash),
                })
            }
            Self::Fixture(path) => std::path::absolute(path)
                .map(Self::Fixture)
                .map_err(|error| format!("夹具目录 {} 无效：{error}", path.display())),
            other => Ok(other.clone()),
        }
    }
}

/// 从命令行取出配置档参数，其余参数保持原顺序留给后续入口。
fn take_arguments(arguments: &mut Vec<String>) -> Result<Arguments, String> {
    let mut parsed = Arguments::default();
    let mut create: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut seed: Option<String> = None;
    let mut name: Option<String> = None;
    let mut reset: Option<String> = None;
    let mut export = None;
    let mut list = false;
    let mut kept = Vec::with_capacity(arguments.len());
    let mut iter = arguments.drain(..);
    if let Some(program) = iter.next() {
        kept.push(program);
    }
    fn value(
        flag: &str,
        slot: &mut Option<String>,
        iter: &mut impl Iterator<Item = String>,
    ) -> Result<(), String> {
        if slot.is_some() {
            return Err(format!("{flag} 只能出现一次。"));
        }
        match iter.next() {
            Some(text) if !text.is_empty() && !text.starts_with("--") => {
                *slot = Some(text);
                Ok(())
            }
            _ => Err(format!("{flag} 后需要一个值。")),
        }
    }
    while let Some(argument) = iter.next() {
        match argument.as_str() {
            "--data-root" => value("--data-root", &mut parsed.data_root, &mut iter)?,
            "--profile" => value("--profile", &mut parsed.profile, &mut iter)?,
            "--test-workspace" if !parsed.test_workspace => parsed.test_workspace = true,
            "--relaunched" => value("--relaunched", &mut parsed.relaunched, &mut iter)?,
            "--relaunch-result" => value("--relaunch-result", &mut parsed.result_file, &mut iter)?,
            "--profile-create" => value("--profile-create", &mut create, &mut iter)?,
            "--profile-reset" => value("--profile-reset", &mut reset, &mut iter)?,
            "--profile-export-zip" => value("--profile-export-zip", &mut export, &mut iter)?,
            "--type" if create.is_some() => value("--type", &mut kind, &mut iter)?,
            "--seed" if create.is_some() => value("--seed", &mut seed, &mut iter)?,
            "--name" if create.is_some() => value("--name", &mut name, &mut iter)?,
            "--listen" if !parsed.listen => parsed.listen = true,
            "--profile-list" if !list => list = true,
            "--listen" | "--profile-list" | "--test-workspace" => {
                return Err(format!("{argument} 只能出现一次。"))
            }
            _ => kept.push(argument),
        }
    }
    drop(iter);
    *arguments = kept;
    if parsed.test_workspace {
        if parsed.profile.is_some() {
            return Err("--test-workspace 不能与 --profile 同用。".into());
        }
        parsed.profile = Some(TEST_ALIAS.into());
    }
    let commands = [create.is_some(), reset.is_some(), list, export.is_some()]
        .into_iter()
        .filter(|set| *set)
        .count();
    if commands > 1 {
        return Err("一次只能执行一个配置档命令。".into());
    }
    if create.is_none() && (kind.is_some() || seed.is_some() || name.is_some()) {
        return Err("--type、--seed、--name 只用于 --profile-create。".into());
    }
    if commands == 1 && ((parsed.profile.is_some() && export.is_none()) || parsed.listen) {
        return Err("配置档命令不能与 --profile 或 --listen 同用。".into());
    }
    if parsed.listen && parsed.profile.is_none() {
        return Err("--listen 只用于 --profile 指定的测试配置档。".into());
    }
    if let Some(alias) = create {
        validate_alias(&alias)?;
        if kind.as_deref().unwrap_or("test") != "test" {
            return Err("目前只能创建测试配置档：--type test。".into());
        }
        let seed = Seed::parse(seed.as_deref().unwrap_or("empty"))?;
        parsed.command = Some(Command::Create { alias, seed, name });
    } else if let Some(alias) = reset {
        parsed.command = Some(Command::Reset(alias));
    } else if list {
        parsed.command = Some(Command::List);
    } else if let Some(output) = export {
        parsed.command = Some(Command::ExportZip {
            output: std::path::absolute(output).map_err(|e| e.to_string())?,
            profile: parsed.profile.take(),
        });
    }
    Ok(parsed)
}

fn validate_alias(alias: &str) -> Result<(), String> {
    let mut chars = alias.chars();
    let valid = alias.len() <= 40
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid || alias == DEFAULT_ID {
        return Err(format!(
            "别名 {alias} 无效：只能用小写字母、数字和 -，以字母或数字开头，最长 40 个字符，且不能是 default。"
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RootSource {
    Flag,
    Env,
    Default,
}

impl RootSource {
    fn label(self) -> &'static str {
        match self {
            Self::Flag => "--data-root",
            Self::Env => "OMNITRIGGER_HOME",
            Self::Default => "default",
        }
    }
}

fn resolve_root(
    flag: Option<&str>,
    env: Option<std::ffi::OsString>,
    local_app_data: Option<PathBuf>,
) -> Result<(PathBuf, RootSource), String> {
    let absolute = |path: PathBuf| {
        std::path::absolute(&path)
            .map_err(|error| format!("数据根 {} 无效：{error}", path.display()))
    };
    if let Some(flag) = flag {
        return Ok((absolute(PathBuf::from(flag))?, RootSource::Flag));
    }
    if let Some(env) = env.filter(|value| !value.is_empty()) {
        return Ok((absolute(PathBuf::from(env))?, RootSource::Env));
    }
    let base = local_app_data.ok_or("找不到 LOCALAPPDATA，请用 --data-root 指定数据根。")?;
    Ok((base.join("OmniTrigger"), RootSource::Default))
}

fn normalize(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.replace('/', "\\").trim_end_matches('\\').to_string()
}

/// 实际目录落在 `<LOCALAPPDATA>\Packages\<包名>\` 之下且与预期不同时，返回包名。
fn redirected_package(expected: &Path, actual: &Path, local_app_data: &Path) -> Option<String> {
    let actual = normalize(actual);
    if actual.eq_ignore_ascii_case(&normalize(expected)) {
        return None;
    }
    let prefix = format!("{}\\Packages\\", normalize(local_app_data));
    if !actual.get(..prefix.len())?.eq_ignore_ascii_case(&prefix) {
        return None;
    }
    actual[prefix.len()..]
        .split('\\')
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// 按 Windows 命令行规则（MSVC 运行库解析方式）转义单个参数。
fn quote_argument(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '\n', '"']) {
        return argument.into();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

pub(super) fn join_arguments(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|argument| quote_argument(argument))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Restart Manager 使用自己的工作目录和环境，恢复日常监听时显式选回原配置。
#[cfg(windows)]
pub(super) fn set_update_restart(config: &Path, listening: bool) -> Result<(), String> {
    use windows::{
        core::HSTRING,
        Win32::System::Recovery::{
            RegisterApplicationRestart, UnregisterApplicationRestart, RESTART_NO_CRASH,
            RESTART_NO_HANG, RESTART_NO_REBOOT,
        },
    };
    let result = if listening {
        let path = std::path::absolute(config).map_err(|error| error.to_string())?;
        let path = path.to_str().ok_or("无法把当前配置路径传给 Windows。")?;
        let args = join_arguments(&["--tray".into(), "--config".into(), path.into()]);
        unsafe {
            RegisterApplicationRestart(
                &HSTRING::from(args),
                RESTART_NO_CRASH | RESTART_NO_HANG | RESTART_NO_REBOOT,
            )
        }
    } else {
        unsafe { UnregisterApplicationRestart() }
    };
    result.map_err(|error| format!("无法更新 Windows 的覆盖安装恢复登记：{error}"))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    version: u32,
    profiles: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    alias: String,
    kind: String,
    name: String,
    seed: String,
    created_ms: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or_default()
}

fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default(),
    );
    hasher.write_u32(std::process::id());
    format!("t{:012x}", hasher.finish() & 0xffff_ffff_ffff)
}

fn catalog_path(root: &Path) -> PathBuf {
    root.join("profiles.json")
}

fn profile_dir(root: &Path, id: &str) -> PathBuf {
    root.join("profiles").join(id)
}

fn checked_profile_dir(root: &Path, entry: &Entry) -> Result<PathBuf, String> {
    let directory = profile_dir(root, &entry.id);
    if directory.parent() != Some(root.join("profiles").as_path())
        || directory.file_name() != Some(entry.id.as_ref())
    {
        return Err(format!("配置档登记中的目录无效：{}", entry.id));
    }
    Ok(directory)
}

/// 确定配置所在的实际目录。重置期间目录可能暂时缺失，从最近的现有祖先补回后缀。
fn config_directory(config_path: &Path) -> Option<PathBuf> {
    let parent = config_path.parent()?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let parent = std::path::absolute(parent).ok()?;
    for ancestor in parent.ancestors() {
        match ancestor.canonicalize() {
            Ok(real) if ancestor == parent => return Some(real),
            Ok(real) => return Some(real.join(parent.strip_prefix(ancestor).ok()?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        }
    }
    None
}

fn is_profile_directory(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name.eq_ignore_ascii_case("profiles"))
}

fn profile_directory(config_path: &Path) -> Option<PathBuf> {
    config_directory(config_path).filter(|dir| is_profile_directory(dir))
}

impl Entry {
    fn is_test_at(&self, directory: &Path) -> bool {
        self.kind == "test" && self.id_matches_directory(directory)
    }

    fn id_matches_directory(&self, directory: &Path) -> bool {
        directory.file_name().is_some_and(|id| {
            let expected = std::ffi::OsStr::new(&self.id);
            if cfg!(windows) {
                id.eq_ignore_ascii_case(expected)
            } else {
                id == expected
            }
        })
    }

    fn check_directory_id(&self, directory: &Path) -> std::io::Result<()> {
        if self.id_matches_directory(directory) {
            return Ok(());
        }
        Err(std::io::Error::other(format!(
            "{} 记载的配置档 ID 为 {}，与目录名不符，请核对恢复的目录。",
            directory.join("profile.json").display(),
            self.id
        )))
    }
}

/// 旧版 --config 仍从文件所在目录读取动作数据。以实际目录和登记表确认其身份。
fn registered_test_profile(config_path: &Path) -> Result<Option<Entry>, String> {
    let Some(directory) = profile_directory(config_path) else {
        return Ok(None);
    };
    let Some(root) = directory.parent().and_then(Path::parent) else {
        return Ok(None);
    };
    let generated_id = directory
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(generated_profile_id);
    match read_catalog(root) {
        Ok(catalog) => {
            let entry = catalog
                .profiles
                .into_iter()
                .find(|entry| entry.is_test_at(&directory));
            // 有效总登记是权威来源；别名、备份和相邻的普通目录都不算已登记的测试档。
            if entry.is_some() || catalog_path(root).exists() {
                return Ok(entry);
            }
        }
        Err(error) if generated_id && !directory.is_dir() => {
            // 目录替换中途退出时，本地身份也被移走。登记有冲突时不能把这个路径当作日常档打开。
            return Err(error);
        }
        Err(_) => {}
    }
    // 总登记缺失或损坏时，以原目录自己的身份文件保守隔离动作，保留 --config 启动能力。
    let Ok(entry) = reset_recovery::identity(&directory) else {
        return Ok(None);
    };
    if generated_id {
        entry
            .check_directory_id(&directory)
            .map_err(|e| e.to_string())?;
    }
    Ok(entry.is_test_at(&directory).then_some(entry))
}

/// 只有已登记配置档的安装可用于运行复制来的脚本；夹具仅提供动作和测试数据。
pub(crate) fn copied_profile_sources(config: &Path) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    let mut directory = profile_directory(config);
    while let Some(current) = directory {
        let Some(root) = current.parent().and_then(Path::parent) else {
            break;
        };
        let Ok(catalog) = read_catalog(root) else {
            break;
        };
        let Some(entry) = catalog
            .profiles
            .iter()
            .find(|entry| entry.is_test_at(&current))
        else {
            break;
        };
        let chain = trace_seed_sources(root, None, &catalog, entry, SeedPaths::Profiles);
        // copy:default 指向本层数据根。只有到达它且它也是已登记测试档，才继续沿外层来源查找。
        let reached_root = chain.last().is_some_and(|source| source == root);
        sources.extend(chain);
        if !reached_root || !is_profile_directory(root) {
            break;
        }
        directory = Some(root.to_path_buf());
    }
    sources
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SeedPaths {
    All,
    Profiles,
}

/// 识别复制来的连接器登记时，同时考虑夹具路径和数据根的别名。
pub(crate) fn seed_sources_for_config(config: &Path) -> Vec<PathBuf> {
    let Some(directory) = profile_directory(config) else {
        return Vec::new();
    };
    let Some(root) = directory.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let Ok(catalog) = read_catalog(root) else {
        return Vec::new();
    };
    let Some(entry) = catalog
        .profiles
        .iter()
        .find(|entry| entry.is_test_at(&directory))
    else {
        return Vec::new();
    };
    // TEMP、8.3 短名或目录联接可能让调用者使用另一条数据根路径。只从已经
    // 核对身份的目标档推导这个别名，不打开可能已移走的种子目录。
    let supplied = std::path::absolute(config).ok();
    let root_alias = supplied
        .as_deref()
        .and_then(Path::parent)
        .filter(|dir| entry.is_test_at(dir))
        .and_then(Path::parent)
        .filter(|dir| {
            dir.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("profiles"))
        })
        .and_then(Path::parent)
        .filter(|alias| !normalize(alias).eq_ignore_ascii_case(&normalize(root)));
    trace_seed_sources(root, root_alias, &catalog, entry, SeedPaths::All)
}

fn trace_seed_sources<'a>(
    root: &Path,
    root_alias: Option<&Path>,
    catalog: &'a Catalog,
    mut entry: &'a Entry,
    paths: SeedPaths,
) -> Vec<PathBuf> {
    let mut seen = BTreeSet::from([normalize(&profile_dir(root, &entry.id)).to_lowercase()]);
    if let Some(alias) = root_alias {
        seen.insert(normalize(&profile_dir(alias, &entry.id)).to_lowercase());
    }
    let mut sources = Vec::new();
    loop {
        let (path, alias, upstream) = match Seed::parse(&entry.seed) {
            Ok(Seed::Empty | Seed::Zip { .. }) => break,
            Ok(Seed::Copy(key) | Seed::Backup { source: key, .. }) if key == DEFAULT_ID => {
                (root.to_path_buf(), root_alias.map(Path::to_path_buf), None)
            }
            Ok(Seed::Copy(key) | Seed::Backup { source: key, .. }) => {
                let Ok(source) =
                    seed_source::resolve(catalog, Some(&profile_dir(root, &entry.id)), entry, &key)
                else {
                    return Vec::new();
                };
                let Ok(directory) = checked_profile_dir(root, source) else {
                    return Vec::new();
                };
                (
                    directory,
                    root_alias.map(|alias| profile_dir(alias, &source.id)),
                    Some(source),
                )
            }
            Ok(Seed::Fixture(_)) if paths == SeedPaths::Profiles => break,
            Ok(Seed::Fixture(path)) if path.is_absolute() => (path, None, None),
            _ => return Vec::new(),
        };
        for candidate in std::iter::once(path).chain(alias) {
            if !seen.insert(normalize(&candidate).to_lowercase()) {
                return Vec::new();
            }
            sources.push(candidate);
        }
        let Some(source) = upstream else { break };
        entry = source;
    }
    sources
}

fn read_catalog(root: &Path) -> Result<Catalog, String> {
    match read_saved_catalog(root)? {
        Some(catalog) => Ok(catalog),
        None => validate_catalog(root, recover_catalog(root)?),
    }
}

fn read_saved_catalog(root: &Path) -> Result<Option<Catalog>, String> {
    let path = catalog_path(root);
    let catalog = match std::fs::read_to_string(&path) {
        Ok(text) => {
            let catalog: Catalog = crate::local_files::parse_config_json(&text)
                .map_err(|error| format!("{} 格式有误：{error}", path.display()))?;
            if catalog.version != CATALOG_VERSION {
                return Err(format!(
                    "{} 的版本 {} 不受支持。",
                    path.display(),
                    catalog.version
                ));
            }
            catalog
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
    };
    validate_catalog(root, catalog).map(Some)
}

fn validate_catalog(root: &Path, catalog: Catalog) -> Result<Catalog, String> {
    let mut keys = BTreeSet::new();
    for entry in &catalog.profiles {
        validate_alias(&entry.alias)?;
        let id = entry.id.to_ascii_lowercase();
        if (entry.alias != id && !keys.insert(entry.alias.clone())) || !keys.insert(id) {
            return Err(format!(
                "配置档标识或别名重复：{}（{}）。请核对 {} 下的配置档登记、身份文件和重置备份。",
                entry.alias,
                entry.id,
                root.display()
            ));
        }
    }
    Ok(catalog)
}

fn generated_profile_id(id: &str) -> bool {
    id.strip_prefix(['t', 'T'])
        .is_some_and(|hex| hex.len() == 12 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// 总登记缺失时，只读取本根的配置档身份，包括尚未完成目录替换的重置现场。
fn recover_catalog(root: &Path) -> Result<Catalog, String> {
    let mut catalog = Catalog {
        version: CATALOG_VERSION,
        profiles: Vec::new(),
    };
    let directory = root.join("profiles");
    let fail = |error| format!("无法恢复 {} 中的配置档登记：{error}", directory.display());
    let live = match directory.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(fail(error)),
        Ok(_) if !crate::local_files::is_plain_directory(&directory) => {
            return Err(format!(
                "无法从普通本机目录读取配置档：{}",
                directory.display()
            ));
        }
        Ok(_) => Some(std::fs::read_dir(&directory).map_err(fail)?),
    };
    for item in live.into_iter().flatten() {
        let item = item.map_err(fail)?;
        let id = item.file_name();
        // 历代测试档均由 new_id 生成。忽略旁置的备份、别名目录及非本机条目。
        if !id.to_str().is_some_and(generated_profile_id) {
            continue;
        }
        let metadata = item.metadata().map_err(fail)?;
        if !metadata.is_dir() || !crate::local_files::is_plain(&metadata) {
            continue;
        }
        let path = item.path().join("profile.json");
        let unavailable = |error| format!("无法读取配置档身份文件 {}：{error}", path.display());
        let metadata = path.symlink_metadata().map_err(unavailable)?;
        if !metadata.is_file() || !crate::local_files::is_plain(&metadata) {
            return Err(format!(
                "配置档身份文件须为普通本机文件：{}",
                path.display()
            ));
        }
        let text = std::fs::read_to_string(&path).map_err(unavailable)?;
        let entry: Entry = crate::local_files::parse_config_json(&text)
            .map_err(|error| format!("{} 格式有误：{error}", path.display()))?;
        if !entry.is_test_at(&item.path()) {
            return Err(format!("配置档身份与目录不符：{}", path.display()));
        }
        catalog.profiles.push(entry);
    }
    let pending =
        reset_recovery::interrupted_resets(root, generated_profile_id).map_err(|error| {
            format!(
                "无法从 {} 恢复配置档登记：{error}",
                root.join("backups/profile-reset").display()
            )
        })?;
    catalog
        .profiles
        .extend(pending.into_iter().map(|(entry, _)| entry));
    catalog
        .profiles
        .sort_by(|a, b| (a.created_ms, &a.id).cmp(&(b.created_ms, &b.id)));
    Ok(catalog)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    let staging = path.with_extension("json.tmp");
    std::fs::write(&staging, text)
        .and_then(|()| std::fs::rename(&staging, path))
        .map_err(|error| format!("写入 {} 失败：{error}", path.display()))
}

impl Catalog {
    fn find(&self, key: &str) -> Option<&Entry> {
        self.profiles
            .iter()
            .find(|entry| entry.alias == key || entry.id == key)
    }

    fn source_profile(&self, key: &str) -> Option<&Entry> {
        self.find(key).filter(|entry| {
            Path::new(&entry.id).file_name() == Some(std::ffi::OsStr::new(&entry.id))
        })
    }
}

/// 参与复制、导入与备份的数据文件：顶层普通文件，排除锁、旧备份与配置档自身的登记文件。
fn is_data_file(name: &str) -> bool {
    #[cfg(windows)]
    let name = name.to_ascii_lowercase();
    !(name.ends_with(".lock")
        || name.ends_with(".bak")
        || name.ends_with(".tmp")
        || name.starts_with(".root-probe-")
        || name.contains(".previous-registration-")
        || name == "profiles.json"
        || name == "profile.json")
}

/// 浏览器连接器的程序路径与桥接进程属于当前安装，只在原配置的备份中保留。
fn transferable_file(name: &str) -> bool {
    is_data_file(name)
        && !is_browser_connector_state(name)
        && !name.eq_ignore_ascii_case(crate::legacy_upgrade::MARKER)
}

fn is_browser_connector_state(name: &str) -> bool {
    if name.eq_ignore_ascii_case("browser-connector.json") {
        return true;
    }
    // Atomic-Json 在替换登记时使用无连字符的 GUID；用户自命名的草稿仍随配置复制。
    name.rsplit_once('-').is_some_and(|(prefix, id)| {
        (prefix.eq_ignore_ascii_case("browser-connector.json.tmp")
            || prefix.eq_ignore_ascii_case("browser-connector.json.backup"))
            && id.len() == 32
            && id.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DataCopy {
    Backup,
    Profile,
    FixtureOrImport,
}

impl DataCopy {
    fn copy_file(self, from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::copy(from, to)?;
        #[cfg(windows)]
        if self != Self::Backup {
            // Windows 复制文件时保留只读属性。工作副本需要能被编辑器原子替换。
            let mut permissions = to.metadata()?.permissions();
            if permissions.readonly() {
                #[expect(
                    clippy::permissions_set_readonly_false,
                    reason = "此分支仅在 Windows 编译，只清除副本的只读属性"
                )]
                permissions.set_readonly(false);
                std::fs::set_permissions(to, permissions)?;
            }
        }
        Ok(())
    }
}

fn copy_action_tree(from: &Path, to: &Path, mode: DataCopy, top: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.path().symlink_metadata()?;
        if !crate::local_files::is_plain(&kind) || crate::local_files::is_cloud_path(&entry.path())
        {
            continue;
        }
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            if !top
                || mode == DataCopy::Backup
                || !omnitrigger_actions::catalog::is_legacy_stage(&entry.file_name())
            {
                copy_action_tree(&entry.path(), &target, mode, false)?;
            }
        } else if kind.is_file() {
            mode.copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn is_action_state_document(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| {
                stem.len() == 64 && stem.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
}

/// 显式使用旧档或重置备份作夹具时，恢复每个动作独立提交的状态文档。
fn copy_fixture_action_state(from: &Path, to: &Path) -> std::io::Result<()> {
    let source = from.join("action-state");
    if !reset_recovery::directory_present(&source)? {
        return Ok(());
    }
    let destination = to.join("action-state");
    std::fs::create_dir(&destination)?;
    for item in std::fs::read_dir(source)? {
        let item = item?;
        let path = item.path();
        if !is_action_state_document(&path) {
            continue;
        }
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || !crate::local_files::is_plain(&metadata) {
            return Err(std::io::Error::other(format!(
                "动作状态文档须为普通本机文件：{}",
                path.display()
            )));
        }
        crate::action_state_store::FileActionStateStorage::restore_document(&path, &destination)?;
    }
    Ok(())
}

/// 复制配置档的顶层数据、托管动作包与 RaiShot 自定义动作清单。
fn copy_data(from: &Path, to: &Path, mode: DataCopy) -> Result<usize, String> {
    let fail = |error: std::io::Error| {
        format!(
            "从 {} 复制数据到 {} 失败：{error}",
            from.display(),
            to.display()
        )
    };
    let source_manifest = from.join(RAISHOT_MANIFEST_PATH);
    let manifest = read_local_manifest(&source_manifest)
        .map_err(|error| format!("读取 {} 失败：{error}", source_manifest.display()))?;
    let destination = to.join(RAISHOT_MANIFEST_PATH);
    if manifest.is_some() {
        local_manifest_metadata(&destination)
            .map_err(|error| format!("检查 {} 失败：{error}", destination.display()))?;
    }
    std::fs::create_dir_all(to).map_err(fail)?;
    let config_locks = if mode == DataCopy::Backup {
        None
    } else {
        Some([
            crate::settings::ConfigReadGuard::for_copy(&from.join("bindings.json"), "热键")?,
            crate::settings::ConfigReadGuard::for_copy(&from.join("wheels.json"), "轮盘")?,
        ])
    };
    let mut copied = 0;
    for entry in std::fs::read_dir(from).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let name = entry.file_name();
        let kind = entry.path().symlink_metadata().map_err(fail)?;
        if kind.is_file()
            && crate::local_files::is_plain(&kind)
            && !crate::local_files::is_cloud_path(&entry.path())
            && match mode {
                DataCopy::Backup => is_data_file(&name.to_string_lossy()),
                DataCopy::FixtureOrImport => transferable_file(&name.to_string_lossy()),
                DataCopy::Profile => {
                    transferable_file(&name.to_string_lossy())
                        && !name.eq_ignore_ascii_case(crate::clipboard_history_store::FILE_NAME)
                }
            }
        {
            mode.copy_file(&entry.path(), &to.join(name))
                .map_err(fail)?;
            copied += 1;
        }
    }
    if let Some(locks) = config_locks {
        for lock in &locks {
            lock.verify()?;
        }
    }
    // 复制动作包时，来源窗口已经可以继续保存热键和轮盘。
    // 与动作目录服务使用同一路径，由文件系统解析大小写；不跟随目录符号链接。
    let actions = from.join("actions");
    match actions.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() && crate::local_files::is_plain(&metadata) => {
            copy_action_tree(&actions, &to.join("actions"), mode, true).map_err(fail)?
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(fail(error)),
    }
    if let Some(bytes) = manifest {
        crate::settings::atomic_write(&destination, &bytes)?;
    }
    Ok(copied)
}

/// 配置档数据的最近修改时间。仅读元数据。
fn data_modified_ms(directory: &Path) -> Option<u64> {
    if !crate::local_files::is_plain_directory(directory) {
        return None;
    }
    let mut latest = local_manifest_metadata(&directory.join(RAISHOT_MANIFEST_PATH))
        .ok()
        .flatten()
        .and_then(|metadata| metadata.modified().ok());
    let mut directories = vec![directory.to_owned()];
    while let Some(path) = directories.pop() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        let top = path == directory;
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !crate::local_files::is_plain(&metadata) {
                continue;
            }
            let name = entry.file_name();
            if metadata.is_dir() {
                let actions = if cfg!(windows) {
                    name.eq_ignore_ascii_case("actions")
                } else {
                    name == "actions"
                };
                let install_stage = path.parent() == Some(directory)
                    && omnitrigger_actions::catalog::is_legacy_stage(&name);
                if (!top || actions)
                    && !install_stage
                    && !crate::local_files::is_cloud_path(Path::new(&name))
                {
                    directories.push(entry.path());
                }
            } else if metadata.is_file() && (!top || transferable_file(&name.to_string_lossy())) {
                latest = latest.max(metadata.modified().ok());
            }
        }
    }
    Some(
        latest?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis() as u64,
    )
}

fn source_dir(root: &Path, catalog: &Catalog, key: &str) -> Result<PathBuf, String> {
    if key == DEFAULT_ID {
        return Ok(root.to_path_buf());
    }
    let entry = catalog
        .source_profile(key)
        .ok_or_else(|| format!("找不到配置档 {key}；可用 --profile-list 查看。"))?;
    let dir = profile_dir(root, &entry.id);
    if !reset_recovery::live_profile_present(&dir).map_err(|e| e.to_string())?
        && entry.is_test_at(&dir)
    {
        // 调用者持有总登记锁，此时其他重置及启动恢复都不会进入目录交换。
        let file = open_profile_use_file(&dir)?;
        file.try_lock()
            .map_err(|e| format!("待恢复的来源档 {key} 正在使用：{e}"))?;
        if !reset_recovery::restore_missing(&dir, entry)? {
            return Err(format!("来源配置档 {key} 的目录缺失：{}", dir.display()));
        }
    }
    Ok(dir)
}

fn seed_into(
    root: &Path,
    catalog: &Catalog,
    seed: &Seed,
    entry: &Entry,
    target: &Path,
    previous_profile: Option<&Path>,
) -> Result<(), String> {
    match seed {
        Seed::Zip { path, digest } => config_archive::restore_archive(
            path,
            digest.as_deref().ok_or("ZIP 种子缺少原文件摘要。")?,
            target,
        ),
        Seed::Empty => std::fs::create_dir_all(target)
            .map_err(|error| format!("创建 {} 失败：{error}", target.display())),
        Seed::Fixture(path) => {
            if !path.is_dir() {
                return Err(format!("夹具目录 {} 不存在。", path.display()));
            }
            copy_transferable_data(path, target, DataCopy::FixtureOrImport)?;
            copy_fixture_action_state(path, target)
                .map_err(|error| format!("从 {} 恢复扩展的持久状态失败：{error}", path.display()))
        }
        Seed::Copy(key) | Seed::Backup { source: key, .. } => {
            #[cfg(windows)]
            if key == DEFAULT_ID {
                if let Some(pending) = external_import::recorded_import(root)? {
                    external_import::recover_with_catalog_lock(root, &pending)?;
                }
            }
            let parent = if key == DEFAULT_ID {
                None
            } else {
                Some(seed_source::resolve(catalog, previous_profile, entry, key)?)
            };
            let source = source_dir(
                root,
                catalog,
                parent.map_or(key.as_str(), |parent| parent.id.as_str()),
            )?;
            copy_transferable_data(&source, target, DataCopy::Profile)?;
            if let Seed::Backup {
                bindings, wheels, ..
            } = seed
            {
                backup_revisions::restore(&source, target, previous_profile, *bindings, *wheels)?;
                crate::check_config(&target.join("bindings.json"), true)
                    .map_err(|error| format!("选择的热键和轮盘无法一起使用：{error}"))?;
            }
            if let Some(parent) = parent {
                seed_source::save(target, entry, parent, seed.record())?;
            }
            Ok(())
        }
    }
}

/// 只读取来源，夹具可以位于只读目录。既有索引锁和升级写入互斥；
/// 首次升级还没有锁文件，则在复制结束时检测它是否刚刚创建。
fn copy_transferable_data(from: &Path, to: &Path, mode: DataCopy) -> Result<(), String> {
    let lock_path = from.join(crate::legacy_upgrade::INDEX_LOCK);
    crate::script_runtime::check_local_path(&lock_path)?;
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let source_lock = match options.open(&lock_path) {
        Ok(file) => Some(file),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(format!(
                "无法读取来源插件索引锁 {}。{e}",
                lock_path.display()
            ))
        }
    };
    check_copy_source_state(from)?;
    copy_data(from, to, mode)?;
    if source_lock.is_none() && lock_path.try_exists().map_err(|e| e.to_string())? {
        return Err("来源插件在复制期间发生写入，请稍后重试。".into());
    }
    Ok(())
}

fn check_copy_source_state(from: &Path) -> Result<(), String> {
    crate::legacy_upgrade::block_config(&from.join("bindings.json"))
        .map_err(|e| format!("无法复制 {}。{}", from.display(), e.message))?;
    #[cfg(windows)]
    if let Some(pending) = external_import::recorded_import(from)? {
        return Err(format!(
            "来源配置有未恢复的导入：{}。请先恢复来源，或选择该次导入前的备份作为夹具。",
            pending.display()
        ));
    }
    Ok(())
}

fn create_profile(
    root: &Path,
    alias: &str,
    seed: &Seed,
    name: Option<&str>,
) -> Result<Entry, String> {
    let _lock = lock_catalog(root)?;
    let mut catalog = read_catalog(root)?;
    if let Some(entry) = catalog.find(alias) {
        let dir = profile_dir(root, &entry.id);
        let staged = dir.with_extension("creating");
        if entry.alias == alias
            && generated_profile_id(&entry.id)
            && entry.kind == "test"
            && entry.name == name.unwrap_or(alias)
            && !reset_recovery::live_profile_present(&dir).map_err(|e| e.to_string())?
            && reset_recovery::directory_present(&staged).map_err(|e| e.to_string())?
        {
            let requested = seed.for_creation()?.record();
            if entry.seed == requested || seed_source::requested(&staged, entry, &requested)? {
                source_dir(root, &catalog, alias)?;
                return Ok(entry.clone());
            }
        }
        return Err(format!(
            "配置档 {alias} 已存在；要恢复种子数据请用 --profile-reset {alias}。"
        ));
    }
    insert_profile(root, &mut catalog, alias, seed, name, CopyOrigin::Custom)
}

fn lock_catalog(root: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("profiles.lock"))
        .map_err(|error| format!("打开配置档目录锁失败：{error}"))?;
    lock.lock()
        .map_err(|error| format!("锁定配置档目录失败：{error}"))?;
    Ok(lock)
}

fn testing_workspace(root: &Path, check_only: bool) -> Result<Entry, String> {
    // 已发布的登记可直接读取。目标档的使用锁仍由打开者取得，重置该档时照常等待。
    if let Some(entry) = read_saved_catalog(root)?
        .as_ref()
        .and_then(|catalog| catalog.find(TEST_ALIAS))
        .filter(|entry| entry.kind == "test")
    {
        return Ok(entry.clone());
    }
    let _lock = lock_catalog(root)?;
    let mut catalog = read_catalog(root)?;
    if let Some(entry) = catalog.find(TEST_ALIAS) {
        if entry.kind != "test" {
            return Err(format!("配置档 {TEST_ALIAS} 已用于其他用途。"));
        }
        if !check_only {
            persist_recovered_catalog(root, &catalog)?;
        }
        return Ok(entry.clone());
    }
    insert_profile(
        root,
        &mut catalog,
        TEST_ALIAS,
        &Seed::Empty,
        Some("本机测试"),
        CopyOrigin::Custom,
    )
}

fn persist_recovered_catalog(root: &Path, catalog: &Catalog) -> Result<(), String> {
    let path = catalog_path(root);
    if !path.try_exists().map_err(|error| error.to_string())? {
        write_json(&path, catalog)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum CopyOrigin {
    Settings,
    Custom,
}

/// 旧版设置只会创建 daily-copy 或从 2 起不带前导零的编号。
fn daily_copy_slot(entry: &Entry) -> Option<u64> {
    if entry.kind != "test"
        || entry.name != DAILY_COPY_NAME
        || entry.seed != "copy:default"
        || !generated_profile_id(&entry.id)
    {
        return None;
    }
    if entry.alias == "daily-copy" {
        return Some(1);
    }
    let suffix = entry.alias.strip_prefix("daily-copy-")?;
    if !suffix.starts_with('0') && suffix.bytes().all(|c| c.is_ascii_digit()) {
        return suffix.parse::<u64>().ok().filter(|n| *n >= 2);
    }
    None
}

fn read_optional_profile_json<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> Result<Option<T>, String> {
    let fail = |e| format!("无法读取配置档记录 {}：{e}", path.display());
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(fail(e)),
        Ok(meta) if meta.is_file() && crate::local_files::is_plain(&meta) => {
            let bytes = std::fs::read(path).map_err(fail)?;
            crate::local_files::parse_config_json_bytes(&bytes)
                .map(Some)
                .map_err(|e| format!("{} 格式有误：{e}", path.display()))
        }
        Ok(_) => Err(format!("配置档记录须为普通本机文件：{}", path.display())),
    }
}

fn daily_test_copy(root: &Path) -> Result<Entry, String> {
    let _lock = lock_catalog(root)?;
    let mut catalog = read_catalog(root)?;
    let mut selected = None;
    let mut unreadable_origin = None;
    for entry in &catalog.profiles {
        let Some(slot) = daily_copy_slot(entry) else {
            continue;
        };
        let path = profile_dir(root, &entry.id).with_extension("copy-origin.json");
        let origin = match read_optional_profile_json(&path) {
            Ok(origin) => origin,
            Err(error) => {
                unreadable_origin.get_or_insert(error);
                continue;
            }
        };
        // 先选设置创建的副本，其次按旧版的别名顺序兼容没有来源记录的副本。
        let rank = (origin.is_none(), slot);
        if origin != Some(CopyOrigin::Custom) && selected.is_none_or(|(best, _)| rank < best) {
            selected = Some((rank, entry));
        }
    }
    if let Some(error) =
        unreadable_origin.filter(|_| selected.is_none_or(|((legacy, _), _)| legacy))
    {
        return Err(error);
    }
    if let Some(((legacy, _), entry)) = selected {
        source_dir(root, &catalog, &entry.alias)?;
        persist_recovered_catalog(root, &catalog)?;
        if legacy {
            let path = profile_dir(root, &entry.id).with_extension("copy-origin.json");
            write_json(&path, &CopyOrigin::Settings)?;
        }
        return Ok(entry.clone());
    }
    let mut alias = String::from("daily-copy");
    let mut suffix = 2;
    while catalog.find(&alias).is_some() {
        alias = format!("daily-copy-{suffix}");
        suffix += 1;
    }
    insert_profile(
        root,
        &mut catalog,
        &alias,
        &Seed::Copy(DEFAULT_ID.into()),
        Some(DAILY_COPY_NAME),
        CopyOrigin::Settings,
    )
}

pub(super) fn open_daily_test_copy(root: &Path) -> Result<(), String> {
    let entry = daily_test_copy(root)?;
    open_test_profile(root, &entry.id)
}

pub(super) fn new_restore_alias() -> String {
    format!("restore-{}", new_id())
}

fn backup_source(config: &Path) -> Result<(PathBuf, String), String> {
    let directory = config_directory(config).ok_or("配置目录不可用。")?;
    if let Some(entry) = registered_test_profile(config)? {
        let root = directory
            .parent()
            .and_then(Path::parent)
            .ok_or("测试档缺少数据根。")?;
        Ok((root.to_owned(), entry.id))
    } else {
        Ok((directory, DEFAULT_ID.to_owned()))
    }
}

/// 从所选档的历史新建测试副本。重试未完成的创建时沿用原别名。
pub(super) fn create_backup_copy(
    config: &Path,
    alias: &str,
    bindings: Option<u64>,
    wheels: Option<u64>,
) -> Result<RestoredCopy, String> {
    if bindings.is_none() && wheels.is_none() {
        return Err("请至少选择一份备份。".into());
    }
    let (root, source) = backup_source(config)?;
    let seed = Seed::Backup {
        source: source.clone(),
        bindings,
        wheels,
    };
    let entry = create_profile(&root, alias, &seed, Some("备份恢复副本"))?;
    Ok(RestoredCopy::from_entry(
        &root, &source, &entry, bindings, wheels,
    ))
}

pub(super) fn open_test_profile(root: &Path, key: &str) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    spawn_test_profile(&program, root, key).map(drop)
}

fn spawn_test_profile(
    program: &Path,
    root: &Path,
    key: &str,
) -> Result<std::process::Child, String> {
    let mut launch = std::process::Command::new(program);
    launch
        .arg("--data-root")
        .arg(root)
        .arg("--profile")
        .arg(key);
    launch
        .env_remove("OMNITRIGGER_UPDATE_HEALTH")
        .env_remove("OMNITRIGGER_UPDATE_ERROR");
    launch
        .spawn()
        .map_err(|error| format!("无法启动测试窗口：{error}"))
}

fn insert_profile(
    root: &Path,
    catalog: &mut Catalog,
    alias: &str,
    seed: &Seed,
    name: Option<&str>,
    origin: CopyOrigin,
) -> Result<Entry, String> {
    let seed = seed.for_creation()?;
    let mut stored_seed = seed.clone();
    if let Seed::Copy(key) | Seed::Backup { source: key, .. } = &mut stored_seed {
        if key != DEFAULT_ID {
            *key = catalog
                .source_profile(key)
                .ok_or_else(|| format!("找不到配置档 {key}；可用 --profile-list 查看。"))?
                .id
                .clone();
        }
    }
    let entry = Entry {
        id: new_id(),
        alias: alias.into(),
        kind: "test".into(),
        name: name.unwrap_or(alias).into(),
        seed: stored_seed.record(),
        created_ms: now_ms(),
    };
    let directory = profile_dir(root, &entry.id);
    if catalog.find(&entry.id).is_some() {
        return Err("新配置档标识已被使用，请重试创建。".into());
    }
    // 来源按稳定 ID 保存在档外，重置不替换它，旧版也能读取原登记与身份文件。
    let origin_path = daily_copy_slot(&entry).map(|_| directory.with_extension("copy-origin.json"));
    stage_profile_directory(&directory, |staging| {
        seed_into(root, catalog, &seed, &entry, staging, None)?;
        write_json(&staging.join("profile.json"), &entry)?;
        if let Some(path) = &origin_path {
            write_json(path, &origin)?;
        }
        Ok(())
    })?;
    if let Err(error) = publish_staged_profile(root, catalog, &entry, &directory) {
        if let Some(path) = origin_path.filter(|_| catalog.find(&entry.id).is_none()) {
            let _ = std::fs::remove_file(path);
        }
        return Err(error);
    }
    Ok(entry)
}

fn stage_profile_directory(
    directory: &Path,
    prepare: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if reset_recovery::directory_present(directory).map_err(|error| error.to_string())? {
        return Err(format!("配置档目录已存在：{}", directory.display()));
    }
    let staging = directory.with_extension("creating");
    std::fs::create_dir_all(directory.parent().ok_or("找不到测试配置档的父目录。")?)
        .and_then(|()| std::fs::create_dir(&staging))
        .map_err(|error| format!("创建 {} 失败：{error}", staging.display()))?;
    if let Err(error) = prepare(&staging) {
        let _ = std::fs::remove_dir_all(staging);
        return Err(error);
    }
    Ok(())
}

/// Windows 短暂占用刚写完的目录时，重试同一次改名。目标必须始终为空位。
#[cfg(windows)]
fn move_profile_directory(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{io::ErrorKind, thread, time::Duration};

    for delay_ms in [20, 40, 80, 160] {
        match external_import::move_new(from, to) {
            // ERROR_ACCESS_DENIED、ERROR_SHARING_VIOLATION、ERROR_LOCK_VIOLATION。
            Err(error)
                if matches!(error.raw_os_error(), Some(5 | 32 | 33))
                    && matches!(to.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound) =>
            {
                thread::sleep(Duration::from_millis(delay_ms));
            }
            result => return result,
        }
    }
    external_import::move_new(from, to)
}

/// 完整副本先登记再改名。登记一旦写入，就保留可按原身份恢复的副本。
fn publish_staged_profile(
    root: &Path,
    catalog: &mut Catalog,
    entry: &Entry,
    directory: &Path,
) -> Result<(), String> {
    let staging = directory.with_extension("creating");
    catalog.profiles.push(entry.clone());
    if let Err(error) = write_json(&catalog_path(root), catalog) {
        catalog.profiles.pop();
        let _ = std::fs::remove_dir_all(staging);
        return Err(error);
    }
    move_profile_directory(&staging, directory).map_err(|error| {
        format!(
            "测试配置档已登记，完整副本保存在 {}，请稍后重试。{error}",
            staging.display()
        )
    })
}

#[derive(Debug)]
struct ResetResult {
    entry: Entry,
    backup: Option<PathBuf>,
    runtime_warning: Option<String>,
}

/// 用记录的种子重建测试配置档；原目录整体移入 `backups\profile-reset\`。
fn reset_profile(root: &Path, key: &str) -> Result<ResetResult, ProfileCommandError> {
    let _lock = lock_catalog(root)?;
    let catalog = read_catalog(root)?;
    let entry = catalog
        .find(key)
        .cloned()
        .ok_or_else(|| format!("找不到配置档 {key}；可用 --profile-list 查看。"))?;
    if entry.kind != "test" {
        return Err(format!("只有测试配置档可以重置，{key} 的类型是 {}。", entry.kind).into());
    }
    let seed = Seed::parse(&entry.seed)?;
    let directory = profile_dir(root, &entry.id);
    let use_file = open_profile_use_file(&directory)?;
    use_file.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => ProfileCommandError::InUse(entry.alias.clone()),
        std::fs::TryLockError::Error(error) => format!("无法锁定测试配置档：{error}").into(),
    })?;
    reset_recovery::restore_missing(&directory, &entry)?;
    let backup_root = root.join("backups").join("profile-reset");
    let tag = format!("{}-{}-{}", entry.id, now_ms(), new_id());
    let backup = backup_root.join(&tag);
    let staging = backup_root.join(format!(".{tag}.tmp"));
    std::fs::create_dir_all(&backup_root)
        .map_err(|error| format!("创建 {} 失败：{error}", backup_root.display()))?;
    std::fs::create_dir(&staging)
        .map_err(|error| format!("创建 {} 失败：{error}", staging.display()))?;
    let result = (|| {
        seed_into(root, &catalog, &seed, &entry, &staging, Some(&directory))?;
        let runtime_warning = if matches!(seed, Seed::Zip { .. }) {
            None
        } else {
            crate::script_runtime::preserve_on_reset(&directory, &staging)?
        };
        write_json(&staging.join("profile.json"), &entry)?;
        // 还原后可能只有各档的身份文件。在移走原目录前先保存其登记。
        persist_recovered_catalog(root, &catalog)?;
        std::fs::create_dir_all(root.join("profiles")).map_err(|error| error.to_string())?;
        let backed_up = match move_profile_directory(&directory, &backup) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("备份 {} 失败：{error}", directory.display())),
        };
        if let Err(error) = move_profile_directory(&staging, &directory) {
            if backed_up {
                move_profile_directory(&backup, &directory).map_err(|restore| {
                    format!(
                        "重置失败：{error}；恢复原配置失败：{restore}。原配置位于 {}",
                        backup.display()
                    )
                })?;
            }
            return Err(format!("替换 {} 失败：{error}", directory.display()));
        }
        Ok(ResetResult {
            entry,
            backup: backed_up.then(|| backup.clone()),
            runtime_warning,
        })
    })();
    if result.is_err() && matches!(backup.try_exists(), Ok(false)) {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result.map_err(Into::into)
}

/// 锁文件与配置档目录并列，两次目录重命名不会改变打开的锁。
fn open_profile_use_file(directory: &Path) -> Result<std::fs::File, String> {
    let path = directory.with_extension("window.lock");
    let parent = path.parent().ok_or("找不到测试配置档的父目录。")?;
    std::fs::create_dir_all(parent)
        .and_then(|()| {
            std::fs::File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
        })
        .map_err(|error| format!("打开测试配置档使用锁 {} 失败：{error}", path.display()))
}

fn list_profiles(
    root: &Path,
    source: RootSource,
    test_name: Option<&str>,
) -> Result<serde_json::Value, String> {
    let catalog = read_catalog(root)?;
    let mut profiles = vec![serde_json::json!({
        "id": DEFAULT_ID,
        "alias": DEFAULT_ID,
        "kind": if test_name.is_some() { "test" } else { "local" },
        "name": test_name.unwrap_or("我的配置"),
        "directory": root,
        "default": true,
    })];
    profiles.extend(catalog.profiles.iter().map(|entry| {
        serde_json::json!({
            "id": entry.id,
            "alias": entry.alias,
            "kind": entry.kind,
            "name": entry.name,
            "seed": entry.seed,
            "directory": profile_dir(root, &entry.id),
            "default": false,
        })
    }));
    Ok(serde_json::json!({
        "status": "ok",
        "data_root": root,
        "data_root_source": source.label(),
        "profiles": profiles,
    }))
}

#[derive(Debug)]
enum ProfileCommandError {
    InUse(String),
    TestInTray,
    Other(String),
}

impl From<String> for ProfileCommandError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl ProfileCommandError {
    fn response(self) -> String {
        match self {
            Self::InUse(alias) => rejection(
                "profile_in_use",
                &format!("测试配置档 {alias} 正在使用，请关闭该档窗口或等待正在使用它的命令结束，再重置。"),
            ),
            Self::TestInTray => rejection(
                "invalid_cli_arguments",
                "--tray 只用于日常工作区，测试档请从测试入口打开。",
            ),
            Self::Other(message) => rejected(&message),
        }
    }
}

fn run_command(
    root: &Path,
    source: RootSource,
    command: &Command,
    root_startup: &Startup,
) -> Result<String, ProfileCommandError> {
    let value = match command {
        Command::Create { alias, seed, name } => {
            let entry = create_profile(root, alias, seed, name.as_deref())?;
            serde_json::json!({
                "status": "created",
                "id": entry.id,
                "alias": entry.alias,
                "seed": entry.seed,
                "directory": profile_dir(root, &entry.id),
            })
        }
        Command::Reset(key) => {
            let reset = reset_profile(root, key)?;
            let mut receipt = serde_json::json!({
                "status": "reset",
                "id": reset.entry.id,
                "alias": reset.entry.alias,
                "seed": reset.entry.seed,
                "directory": profile_dir(root, &reset.entry.id),
                "backup": reset.backup,
            });
            if let Some(warning) = reset.runtime_warning {
                receipt["runtime_warning"] = warning.into();
            }
            receipt
        }
        Command::List => list_profiles(root, source, root_startup.test_name.as_deref())?,
        Command::ExportZip { output, profile } => {
            let (directory, _profile_guard) =
                if let Some(key) = profile.as_deref().filter(|key| *key != DEFAULT_ID) {
                    let catalog = read_catalog(root)?;
                    let entry = catalog
                        .find(key)
                        .ok_or_else(|| format!("找不到配置档 {key}。"))?;
                    let directory = checked_profile_dir(root, entry)?;
                    crate::script_runtime::check_local_path(&directory)?;
                    let guard = Startup::for_entry(entry, false)
                        .prepare_access(&directory.join("bindings.json"), true)?;
                    (directory, guard)
                } else {
                    (root.to_owned(), None)
                };
            serde_json::to_value(config_archive::export_to(
                &directory.join("bindings.json"),
                output,
            )?)
            .map_err(|e| e.to_string())?
        }
    };
    Ok(value.to_string())
}

fn rejected(message: &str) -> String {
    rejection("invalid_profile_arguments", message)
}

fn rejection(code: &str, message: &str) -> String {
    serde_json::json!({"status":"rejected","error":{
        "code":code,"message":message,"effect_state":"not_started"
    }})
    .to_string()
}

fn exit_rejected(message: &str) -> ! {
    eprintln!("{}", rejected(message));
    std::process::exit(1);
}

#[derive(Serialize, Deserialize)]
struct Relayed {
    ok: bool,
    text: String,
}

fn finish_command(result: Result<String, String>, result_file: Option<&str>) -> ! {
    let ok = result.is_ok();
    let text = result.unwrap_or_else(|error| error);
    if let Some(file) = result_file {
        let path = Path::new(file);
        let _ = write_json(path, &Relayed { ok, text });
    } else if ok {
        println!("{text}");
    } else {
        eprintln!("{text}");
    }
    std::process::exit(if ok { 0 } else { 1 });
}

/// 配置档选择参数已经取出。校验模式须在取得配置锁、创建 testing 或分发界面命令前确定。
fn config_check_requested(arguments: &[String]) -> Result<bool, String> {
    let flags = arguments.get(1..).unwrap_or_default();
    if !flags
        .iter()
        .any(|arg| arg == "--check-config" || arg.starts_with("--check-config="))
    {
        return Ok(false);
    }
    let path = match flags {
        [check] if check == "--check-config" => return Ok(true),
        [check, config, path] if check == "--check-config" && config == "--config" => Some(path),
        [config, path, check] if check == "--check-config" && config == "--config" => Some(path),
        _ => None,
    };
    if path.is_some_and(|p| !p.is_empty() && !p.starts_with("--")) {
        return Ok(true);
    }
    if crate::mouse_shortcut_dispatch::parse_plan_path(arguments)
        .map_err(|error| rejection(error.code, &error.message))?
        .is_some()
    {
        return Ok(true);
    }
    Err(rejection("invalid_cli_arguments",
        "--check-config 只能使用一次，可选择一个配置文件或配置档，并可附带 --mouse-shortcut-queue 计划；请单独运行其他命令。"))
}

/// 解析配置档参数并设置配置路径。配置档命令、脱离重定向的重启在此直接退出进程。
pub fn startup(arguments: &mut Vec<String>) -> (Startup, Vec<std::fs::File>) {
    let original = arguments.clone();
    let parsed = take_arguments(arguments).unwrap_or_else(|message| exit_rejected(&message));
    let tray = crate::workspace_mode::WindowArguments::tray_launch(arguments)
        .unwrap_or_else(|message| exit_rejected(&message));
    if tray && (parsed.test_workspace || parsed.listen || parsed.command.is_some()) {
        exit_rejected("--tray 只用于启动日常工作区。");
    }
    // 打开配置档可能创建测试档或发布中断的副本，先拒绝无效的动作命令。
    let action_command = crate::action_target_context::action_cli_requested(arguments);
    if action_command {
        crate::action_target_context::validate_cli(arguments)
            .unwrap_or_else(|error| crate::reject_cli_arguments(&error));
    }
    let inspect_actions = arguments
        .iter()
        .any(|arg| matches!(arg.as_str(), "--list-package-actions" | "--check-action"));
    let inspect_profile_tree = matches!(
        parsed.command,
        Some(Command::List | Command::ExportZip { .. })
    );
    let check_only = config_check_requested(arguments)
        .unwrap_or_else(|error| finish_command(Err(error), parsed.result_file.as_deref()))
        || inspect_actions;
    let access = if tray {
        RootAccess::Tray
    } else if check_only || inspect_profile_tree {
        RootAccess::Inspect
    } else {
        RootAccess::Open
    };
    let open_root = |config: &Path| {
        prepare_root_access(config, access).unwrap_or_else(|error| {
            finish_command(Err(error.response()), parsed.result_file.as_deref())
        })
    };
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let config_index = arguments.iter().position(|argument| argument == "--config");
    if let Some(index) = config_index {
        if parsed.any() {
            exit_rejected(
                "--config 是临时配置路径，不能与 --data-root、--profile 或配置档命令同用。",
            );
        }
        let Some(path) = arguments
            .get(index + 1)
            .filter(|path| !path.starts_with("--"))
        else {
            return (Startup::daily(), Vec::new());
        };
        #[cfg(windows)]
        if inspect_actions {
            let config = std::path::absolute(path)
                .unwrap_or_else(|error| exit_rejected(&format!("无法定位配置路径：{error}")));
            if let Some(root) = config.parent() {
                escape_redirect(
                    root,
                    local_app_data.as_deref(),
                    &parsed,
                    &original,
                    Some(Inspection::Actions),
                );
            }
        }
        return open_root(Path::new(path));
    }
    let profile = parsed.profile.as_deref().filter(|key| *key != DEFAULT_ID);
    if tray && profile.is_some() {
        finish_command(
            Err(ProfileCommandError::TestInTray.response()),
            parsed.result_file.as_deref(),
        );
    }
    let plain = arguments.len() == 1;
    if parsed.command.is_some() && !plain {
        exit_rejected("配置档命令不能与其他参数混用。");
    }
    let interactive =
        arguments.iter().skip(1).all(|arg| arg == "--settings") && parsed.command.is_none();
    let workspace_page = parsed.command.is_none()
        && crate::workspace_mode::WindowArguments::shared_page(arguments).is_some();
    let check_config = matches!(&arguments[1..], [arg] if arg == "--check-config");
    let env_root = std::env::var_os("OMNITRIGGER_HOME").filter(|root| !root.is_empty());
    if !parsed.any()
        && !workspace_page
        && !tray
        && !check_config
        && !inspect_actions
        && env_root.is_none()
    {
        // 动作和窗口也可能打开还原到默认目录的测试档。辅助命令无需读取配置身份。
        if action_command || crate::workspace_mode::WindowArguments::parse(arguments).is_ok() {
            return open_root(&crate::settings::path());
        }
        return (Startup::daily(), Vec::new());
    }
    if (check_config || inspect_actions || (workspace_page && !interactive))
        && !parsed.any()
        && env_root.is_none()
        && local_app_data.is_none()
    {
        return open_root(&crate::settings::path());
    }
    let (root, source) = resolve_root(
        parsed.data_root.as_deref(),
        env_root,
        local_app_data.clone(),
    )
    .unwrap_or_else(|message| exit_rejected(&message));
    #[cfg(windows)]
    if inspect_actions || inspect_profile_tree {
        // 先选定真实数据视图，避免查询在重定向副本中的测试档上取锁或报告重置中断。
        escape_redirect(
            &root,
            local_app_data.as_deref(),
            &parsed,
            &original,
            Some(if inspect_profile_tree {
                Inspection::Profiles
            } else {
                Inspection::Actions
            }),
        );
    }
    let root_config = root.join("bindings.json");
    // 显式目录可能处在重置中，须先锁住现场；默认目录则在确定真实数据视图后再读身份。
    let explicit_access = (source != RootSource::Default).then(|| open_root(&root_config));
    if (plain && !inspect_profile_tree) || workspace_page || tray || check_config {
        #[cfg(windows)]
        escape_redirect(
            &root,
            local_app_data.as_deref(),
            &parsed,
            &original,
            check_config.then_some(Inspection::Config),
        );
    }
    if let Some(link) = &parsed.relaunched {
        let _ = std::fs::remove_file(link);
    }
    let (root_startup, mut guards) = explicit_access.unwrap_or_else(|| open_root(&root_config));
    if let Some(command) = &parsed.command {
        finish_command(
            run_command(&root, source, command, &root_startup)
                .map_err(ProfileCommandError::response),
            parsed.result_file.as_deref(),
        );
    }
    let (config, startup) = match profile {
        Some(key) => {
            let result = if parsed.test_workspace && !inspect_actions {
                testing_workspace(&root, check_only)
            } else {
                read_catalog(&root).and_then(|catalog| {
                    catalog.find(key).cloned().ok_or_else(|| {
                        format!("找不到配置档 {key}；先用 --profile-create {key} --type test 创建，或用 --profile-list 查看。")
                    })
                })
            };
            let entry = result.unwrap_or_else(|message| {
                #[cfg(windows)]
                if interactive {
                    omnitrigger_windows::show_error_dialog("OmniTrigger", &message);
                }
                finish_command(Err(rejected(&message)), parsed.result_file.as_deref())
            });
            let config = profile_dir(&root, &entry.id).join("bindings.json");
            let startup = Startup::for_entry(&entry, parsed.listen);
            guards.extend(
                startup
                    .prepare_access(&config, check_only)
                    .unwrap_or_else(|message| {
                        #[cfg(windows)]
                        if interactive {
                            omnitrigger_windows::show_error_dialog(
                                "OmniTrigger 无法打开配置档",
                                &message,
                            );
                        }
                        finish_command(Err(rejected(&message)), parsed.result_file.as_deref())
                    }),
            );
            (Some(config), startup)
        }
        None => {
            let config = (source != RootSource::Default).then(|| root.join("bindings.json"));
            let mut startup = root_startup;
            // 用配置档名称选择测试档时只接受显式监听。同一目录也可能通过旧的裸路径入口启动。
            if startup.test_data && parsed.profile.as_deref() == Some(DEFAULT_ID) {
                startup.listen = parsed.listen;
            }
            if interactive && source == RootSource::Default && !startup.test_data {
                startup.external_copy_roots = local_app_data.map(|local| (root, local));
            }
            (config, startup)
        }
    };
    if let Some(config) = config {
        if let Err(message) = crate::settings::use_path(config) {
            finish_command(Err(rejected(&message)), parsed.result_file.as_deref());
        }
    }
    if check_config {
        finish_command(
            crate::check_config(&crate::settings::path(), true),
            parsed.result_file.as_deref(),
        );
    }
    if let Some(file) = parsed.result_file.as_deref().filter(|_| inspect_actions) {
        let result = parsed
            .relaunched
            .as_deref()
            .map(|link| {
                if Path::new(link).with_extension("json") != Path::new(file) {
                    return Err(rejected("动作查询回执与本次重启不匹配。"));
                }
                crate::script_runtime::check_local_path(Path::new(file))
                    .map_err(|error| rejected(&error))?;
                let input =
                    std::fs::File::open(file).map_err(|error| rejected(&error.to_string()))?;
                // 回执最初保存调用方解析出的运行时选择，完成校验后由结果原子替换。
                use std::io::Read;
                serde_json::from_reader(input.take(1024 * 1024))
                    .map_err(|error| rejected(&format!("动作查询的运行时选择无效：{error}")))
            })
            .transpose()
            .and_then(|runtimes| {
                crate::action_packages::cli(arguments, startup.test_data, runtimes)
                    .expect("已验证的动作查询")
            });
        finish_command(result, Some(file));
    }
    (startup, guards)
}

#[cfg(windows)]
fn fail_redirect(is_command: bool, result_file: Option<&str>, message: &str) -> ! {
    if is_command {
        finish_command(Err(rejected(message)), result_file);
    }
    omnitrigger_windows::show_error_dialog("OmniTrigger 无法使用真实数据目录", message);
    std::process::exit(1);
}

/// 只读校验逐个检查将读取的现存文件。MSIX 可以在同一个目录内只重定向部分文件。
#[cfg(windows)]
fn redirected_check_file(
    root: &Path,
    parsed: &Arguments,
    local: &Path,
    inspection: Inspection,
) -> Result<Option<String>, String> {
    fn package(file: &Path, local: &Path) -> Result<Option<String>, String> {
        if !file
            .try_exists()
            .map_err(|error| format!("检查 {} 失败：{error}", file.display()))?
        {
            return Ok(None);
        }
        let actual = omnitrigger_windows::final_file_path(file)?;
        Ok(redirected_package(file, &actual, local))
    }
    let dir = match parsed.profile.as_deref().filter(|key| *key != DEFAULT_ID) {
        Some(key) => {
            if let Some(name) = package(&catalog_path(root), local)? {
                return Ok(Some(name));
            }
            let catalog = read_catalog(root)?;
            let Some(entry) = catalog.find(key) else {
                if parsed.test_workspace && inspection == Inspection::Config {
                    // 首次创建 testing 会写登记文件，沿用普通启动时的写入探针。
                    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
                    let actual = omnitrigger_windows::probe_final_directory(root)?;
                    return Ok(redirected_package(root, &actual, local));
                }
                return Ok(None);
            };
            profile_dir(root, &entry.id)
        }
        None => root.to_path_buf(),
    };
    let files: &[&str] = match inspection {
        Inspection::Config => &[
            "bindings.json",
            "wheels.json",
            "bindings.json.lock",
            "wheels.json.lock",
        ],
        Inspection::Actions => &["bindings.json", "wheels.json"],
        Inspection::Profiles => &["profiles.json"],
    };
    for name in files {
        if let Some(name) = package(&dir.join(name), local)? {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inspection {
    Config,
    Actions,
    Profiles,
}

/// 外部夹具及显式选择的缓存副本沿用调用者看到的目录。日常根和其中的测试档应使用安装版的数据。
#[cfg(windows)]
fn daily_data_tree(root: &Path, local: &Path) -> bool {
    let daily = normalize(&local.join("OmniTrigger")).to_ascii_lowercase();
    let root = normalize(root).to_ascii_lowercase();
    root == daily
        || root
            .strip_prefix(&daily)
            .is_some_and(|tail| tail.starts_with('\\'))
}

/// 数据根被打包应用重定向时，经系统外壳重启自身；命令等待新进程转交结果。
#[cfg(windows)]
fn escape_redirect(
    root: &Path,
    local_app_data: Option<&Path>,
    parsed: &Arguments,
    original: &[String],
    inspection: Option<Inspection>,
) {
    let Some(local_app_data) = local_app_data else {
        return;
    };
    let is_command = parsed.command.is_some() || inspection.is_some();
    let fail = |message: &str| -> ! {
        fail_redirect(
            is_command || original.iter().skip(1).any(|arg| arg == "--tray"),
            parsed.result_file.as_deref(),
            message,
        )
    };
    let redirected = match inspection {
        Some(Inspection::Actions) => {
            if !daily_data_tree(root, local_app_data)
                || !crate::local_files::is_plain_directory(local_app_data)
            {
                return;
            }
            // 即使目录句柄指向日常根，单个清单或脚本仍可能来自打包副本。
            // 探针关闭即删除，放在配置档之外，查询不创建配置档或改动其内容。
            omnitrigger_windows::probe_final_directory(local_app_data)
                .map(|actual| redirected_package(local_app_data, &actual, local_app_data))
                .or_else(|_| {
                    redirected_check_file(root, parsed, local_app_data, Inspection::Actions)
                })
        }
        Some(Inspection::Profiles) => {
            match redirected_check_file(root, parsed, local_app_data, Inspection::Profiles) {
                Ok(None)
                    if daily_data_tree(root, local_app_data)
                        && crate::local_files::is_plain_directory(local_app_data) =>
                {
                    // 登记文件尚未创建时，在配置树之外辨认打包视图，保留原档或重置现场。
                    Ok(omnitrigger_windows::probe_final_directory(local_app_data)
                        .ok()
                        .and_then(|actual| {
                            redirected_package(local_app_data, &actual, local_app_data)
                        }))
                }
                other => other,
            }
        }
        Some(Inspection::Config) => {
            redirected_check_file(root, parsed, local_app_data, Inspection::Config)
        }
        None => std::fs::create_dir_all(root)
            .map_err(|error| format!("创建数据根 {} 失败：{error}", root.display()))
            .and_then(|()| omnitrigger_windows::probe_final_directory(root))
            .map(|actual| redirected_package(root, &actual, local_app_data)),
    };
    let Some(package) = redirected.unwrap_or_else(|error| fail(&error)) else {
        return;
    };
    if parsed.relaunched.is_some() {
        fail(&format!(
            "当前进程仍处在打包应用 {package} 的文件重定向中。\n\n预期数据目录：\n{}\n\n请从开始菜单或资源管理器启动 OmniTrigger，或用 --data-root 显式指定数据目录。",
            root.display()
        ));
    }
    let program = std::env::current_exe()
        .and_then(std::path::absolute)
        .map_err(|error| error.to_string())
        .and_then(|path| omnitrigger_windows::final_file_path(&path))
        .unwrap_or_else(|error| fail(&format!("无法确定程序路径：{error}")));
    let scratch = std::env::temp_dir().join("OmniTrigger");
    let _ = std::fs::create_dir_all(&scratch);
    let tag = format!("{}-{}", std::process::id(), now_ms());
    let link = scratch.join(format!("relaunch-{tag}.lnk"));
    let result_file = scratch.join(format!("relaunch-{tag}.json"));
    let mut forwarded = parsed
        .forwarded(original)
        .unwrap_or_else(|error| fail(&error));
    if inspection == Some(Inspection::Actions) {
        // 查询以文件所在目录选取动作与测试档身份。转交数据根后，由新进程重新取得配置档使用锁。
        if let Some(index) = forwarded.iter().position(|arg| arg == "--config") {
            forwarded.drain(index..index + 2);
        }
        if let Some(index) = forwarded.iter().position(|arg| arg == "--check-action") {
            let path = omnitrigger_windows::final_file_path(Path::new(&forwarded[index + 1]))
                .unwrap_or_else(|error| {
                    finish_command(
                        Err(rejection(
                            "invalid_action_request",
                            &format!("读取动作调用失败：{error}"),
                        )),
                        parsed.result_file.as_deref(),
                    )
                });
            forwarded[index + 1] = path.to_string_lossy().into_owned();
        }
    }
    if inspection.is_some()
        || parsed.data_root.is_some()
        || std::env::var_os("OMNITRIGGER_HOME").is_some_and(|root| !root.is_empty())
    {
        // 外壳使用自己的工作目录与环境，显式选择的数据根按已解析的绝对路径转交。
        if let Some(index) = forwarded.iter().position(|arg| arg == "--data-root") {
            forwarded[index + 1] = root.to_string_lossy().into_owned();
        } else {
            forwarded.extend(["--data-root".into(), root.to_string_lossy().into_owned()]);
        }
    }
    forwarded.extend(["--relaunched".into(), link.to_string_lossy().into_owned()]);
    if is_command {
        forwarded.extend([
            "--relaunch-result".into(),
            result_file.to_string_lossy().into_owned(),
        ]);
    }
    if inspection == Some(Inspection::Actions) {
        write_json(
            &result_file,
            &crate::action_packages::RuntimeSelection::current(),
        )
        .unwrap_or_else(|error| fail(&error));
    }
    let working = program
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| scratch.clone());
    if let Err(error) = omnitrigger_windows::relaunch_via_shell(
        &program,
        &join_arguments(&forwarded),
        &working,
        &link,
    ) {
        let _ = std::fs::remove_file(&result_file);
        let _ = std::fs::remove_file(&link);
        fail(&error);
    }
    if !is_command {
        std::process::exit(0);
    }
    let deadline = std::time::Instant::now() + RESULT_WAIT;
    while std::time::Instant::now() < deadline {
        if let Some(relayed) = std::fs::read_to_string(&result_file)
            .ok()
            .and_then(|text| serde_json::from_str::<Relayed>(&text).ok())
        {
            let _ = std::fs::remove_file(&result_file);
            let _ = std::fs::remove_file(&link);
            finish_command(
                if relayed.ok {
                    Ok(relayed.text)
                } else {
                    Err(relayed.text)
                },
                parsed.result_file.as_deref(),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&result_file);
    let _ = std::fs::remove_file(&link);
    exit_rejected("已脱离打包重定向重启，但新进程没有在 60 秒内返回结果。");
}

/// 已导入或已忽略的外部副本：目录 → 用户选择时看到的最后修改时间。
fn copy_choices_path(root: &Path) -> PathBuf {
    root.join("device").join("external-copies.json")
}

#[derive(Clone)]
pub(super) struct ExternalCopyChoice {
    root: PathBuf,
    directory: PathBuf,
    modified: u64,
    digest: Option<[u8; 32]>,
}

pub(super) struct ExternalCopyNotice {
    pub message: String,
    pub retry: Option<ExternalCopyChoice>,
}

fn read_choice_record<T: serde::de::DeserializeOwned>(
    root: &Path,
    file: &Path,
) -> Result<Option<T>, String> {
    let read = || {
        let device = file.parent().unwrap();
        if !crate::local_files::is_plain_directory(root) {
            return Err(std::io::Error::other("配置目录不是普通本机目录"));
        }
        let dir = device.symlink_metadata()?;
        if !dir.is_dir() || !crate::local_files::is_plain(&dir) {
            return Err(std::io::Error::other("device 不是普通本机目录"));
        }
        let meta = file.symlink_metadata()?;
        if !meta.is_file() || !crate::local_files::is_plain(&meta) {
            return Err(std::io::Error::other("外部副本处理记录不是普通本机文件"));
        }
        serde_json::from_slice(&std::fs::read(file)?).map_err(std::io::Error::other)
    };
    match read() {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取 {}。{e}", file.display())),
    }
}

fn read_copy_choices(root: &Path) -> Result<BTreeMap<String, u64>, String> {
    Ok(read_choice_record(root, &copy_choices_path(root))?.unwrap_or_default())
}

// 旧版也会更新来源时间，只使用与该时间对应的摘要。每个来源只保留一份。
#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct CopyReceipt {
    modified: u64,
    digest: [u8; 32],
}

fn receipt_path(root: &Path, key: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let source = Sha256::digest(key.as_bytes());
    root.join("device")
        .join(format!("external-copy-{source:x}.json"))
}

impl ExternalCopyChoice {
    pub fn save(&self) -> Result<(), String> {
        let file = copy_choices_path(&self.root);
        let result = (|| {
            if !crate::local_files::is_plain_directory(&self.root) {
                return Err(format!("无法访问本机配置目录 {}。", self.root.display()));
            }
            let _lock = lock_catalog(&self.root)?;
            let mut ignored = read_copy_choices(&self.root)?;
            let key = normalize(&self.directory).to_ascii_lowercase();
            let seen = ignored.get(&key).copied();
            if seen.is_some_and(|seen| seen > self.modified) {
                return Ok(());
            }
            if seen != Some(self.modified) {
                ignored.insert(key.clone(), self.modified);
                let bytes = serde_json::to_vec_pretty(&ignored).map_err(|e| e.to_string())?;
                crate::settings::atomic_write(&file, &bytes)?;
            }
            if let Some(digest) = self.digest {
                let path = receipt_path(&self.root, &key);
                let old: Option<CopyReceipt> = read_choice_record(&self.root, &path)?;
                if old.is_none_or(|old| old.modified != self.modified) {
                    let receipt = CopyReceipt {
                        modified: self.modified,
                        digest,
                    };
                    let bytes = serde_json::to_vec(&receipt).map_err(|e| e.to_string())?;
                    crate::settings::atomic_write(&path, &bytes)?;
                }
            }
            Ok(())
        })();
        result.map_err(|e: String| format!("外部副本的处理记录未保存。{e}"))
    }
}

fn relative_age(modified_ms: u64) -> String {
    let minutes = now_ms().saturating_sub(modified_ms) / 60_000;
    match minutes {
        0 => "刚刚".into(),
        1..=59 => format!("{minutes} 分钟前"),
        60..=1439 => format!("{} 小时前", minutes / 60),
        _ => format!("{} 天前", minutes / 1440),
    }
}

/// 外部副本：打包应用重定向产生的 `<LOCALAPPDATA>\Packages\<包>\LocalCache\Local\OmniTrigger`。
fn external_copies(root: &Path, local_app_data: &Path) -> Vec<(String, PathBuf, u64)> {
    let packages = local_app_data.join("Packages");
    if crate::legacy_upgrade::block_config(&root.join("bindings.json")).is_err()
        || !crate::local_files::is_plain_directory(&packages)
    {
        return Vec::new();
    }
    let Ok(packages) = std::fs::read_dir(packages) else {
        return Vec::new();
    };
    packages
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let directory = entry
                .path()
                .join("LocalCache")
                .join("Local")
                .join("OmniTrigger");
            if !crate::local_files::is_plain_directory(&directory) {
                return None;
            }
            let bindings = directory.join("bindings.json").symlink_metadata().ok()?;
            if !bindings.is_file()
                || !crate::local_files::is_plain(&bindings)
                || check_copy_source_state(&directory).is_err()
            {
                return None;
            }
            let modified = data_modified_ms(&directory)?;
            Some((
                entry.file_name().to_string_lossy().into_owned(),
                directory,
                modified,
            ))
        })
        .collect()
}

/// 从最新开始返回候选，已经处理过的来源版本不再参与内容比较。
fn newer_copies(
    copies: Vec<(String, PathBuf, u64)>,
    current_ms: Option<u64>,
    ignored: &BTreeMap<String, u64>,
) -> impl Iterator<Item = (String, PathBuf, u64)> {
    let mut candidates: Vec<_> = copies
        .into_iter()
        .filter(|(_, _, modified)| current_ms.is_none_or(|current| *modified > current))
        .filter(|(_, directory, modified)| {
            ignored
                .get(&normalize(directory).to_ascii_lowercase())
                .is_none_or(|seen| modified > seen)
        })
        .collect();
    candidates.sort_by_key(|(_, _, modified)| *modified);
    candidates.into_iter().rev()
}

#[cfg(windows)]
fn pending_external_copy(
    root: &Path,
    copies: Vec<(String, PathBuf, u64)>,
    current_ms: Option<u64>,
    ignored: &BTreeMap<String, u64>,
) -> Option<(String, ExternalCopyChoice)> {
    newer_copies(copies, current_ms, ignored).find_map(|(package, directory, modified)| {
        // 在显示提示前固定用户看到的版本。关闭提示或稍后重试时不重新读取来源。
        let digest = std::cell::LazyCell::new(|| external_import::copy_digest(&directory).ok());
        let key = normalize(&directory).to_ascii_lowercase();
        if let Some(&seen) = ignored.get(&key) {
            let receipt = read_choice_record::<CopyReceipt>(root, &receipt_path(root, &key));
            if matches!(receipt, Ok(Some(saved)) if saved.modified == seen && Some(saved.digest) == *digest) {
                return None;
            }
        }
        if external_import::already_present(root, &directory).unwrap_or(false) {
            return None;
        }
        let digest = *digest;
        Some((package, ExternalCopyChoice { root: root.to_owned(), directory, modified, digest }))
    })
}

/// 发现比当前数据更新的外部副本时询问用户：导入（先备份当前数据）、忽略或本次不处理。
#[cfg(windows)]
fn offer_external_copy(
    root: &Path,
    local_app_data: &Path,
) -> Result<Option<ExternalCopyNotice>, String> {
    let current = data_modified_ms(root);
    let copies = external_copies(root, local_app_data);
    if !copies
        .iter()
        .any(|(_, _, ms)| current.is_none_or(|current| *ms > current))
    {
        return Ok(None);
    }
    let ignored = match read_copy_choices(root) {
        Ok(map) => map,
        Err(error) => {
            return Ok(Some(ExternalCopyNotice {
                message: format!("本次已跳过外部副本提示。{error}"),
                retry: None,
            }))
        }
    };
    let Some((package, choice)) = pending_external_copy(root, copies, current, &ignored) else {
        return Ok(None);
    };
    let current_text = current
        .map(|ms| format!("修改于 {}", relative_age(ms)))
        .unwrap_or_else(|| "还没有数据".into());
    let text = format!(
        "发现另一份更新的 OmniTrigger 数据：\n{}\n（来自 {package}，修改于 {}）\n\n当前数据目录：\n{}\n（{current_text}）\n\n这份副本通常是从其他应用的终端启动时被系统重定向保存的。\n\n是：导入这份数据，当前数据先备份到 backups 目录\n否：忽略这份副本，之后有新修改时再提示\n取消：本次不处理",
        choice.directory.display(),
        relative_age(choice.modified),
        root.display(),
    );
    let Some(import) =
        omnitrigger_windows::ask_yes_no_cancel("OmniTrigger 发现外部数据副本", &text)
    else {
        return Ok(None);
    };
    apply_external_copy_choice(choice, import)
}

#[cfg(windows)]
fn apply_external_copy_choice(
    choice: ExternalCopyChoice,
    import: bool,
) -> Result<Option<ExternalCopyNotice>, String> {
    if import {
        if let Err(error) =
            external_import::import_offered_copy(&choice.root, &choice.directory, choice.digest)
        {
            // 允许主窗口打开前，确认之前的日常数据已完整恢复。
            external_import::recover(&choice.root)
                .map_err(|recovery| format!("{error}\n{recovery}"))?;
            return Ok(Some(ExternalCopyNotice {
                message: format!("未导入外部副本。{error}"),
                retry: None,
            }));
        }
    }
    // 导入已完成时，“重试保存”只写本机处理记录，不重复覆盖用户的修改。
    Ok(choice.save().err().map(|error| ExternalCopyNotice {
        message: if import {
            format!("副本已导入。{error}")
        } else {
            error
        },
        retry: Some(choice),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("omnitrigger.exe")
            .chain(list.iter().copied())
            .map(String::from)
            .collect()
    }

    pub(super) fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("omnitrigger-profiles-{tag}-{}", new_id()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn profile_arguments_are_taken_and_others_kept_in_order() {
        let mut list = args(&["--settings", "--profile", "ui", "--listen", "--panel"]);
        let parsed = take_arguments(&mut list).unwrap();
        assert_eq!(parsed.profile.as_deref(), Some("ui"));
        assert!(parsed.listen);
        assert_eq!(list, args(&["--settings", "--panel"]));
    }

    #[test]
    fn type_and_seed_belong_to_create_only() {
        let mut list = args(&["--create-script-action", "--type", "node"]);
        let parsed = take_arguments(&mut list).unwrap();
        assert!(!parsed.any());
        assert_eq!(list, args(&["--create-script-action", "--type", "node"]));

        let mut list = args(&[
            "--profile-create",
            "ui",
            "--type",
            "test",
            "--seed",
            "copy:default",
        ]);
        let parsed = take_arguments(&mut list).unwrap();
        assert_eq!(
            parsed.command,
            Some(Command::Create {
                alias: "ui".into(),
                seed: Seed::Copy("default".into()),
                name: None
            })
        );
        assert_eq!(list, args(&[]));
    }

    #[test]
    fn conflicting_profile_arguments_are_rejected() {
        for list in [
            args(&["--profile-list", "--profile-reset", "ui"]),
            args(&["--profile-list", "--profile-export-zip", "backup.zip"]),
            args(&[
                "--profile-export-zip",
                "a.zip",
                "--profile-export-zip",
                "b.zip",
            ]),
            args(&[
                "--profile",
                "ui",
                "--listen",
                "--profile-export-zip",
                "backup.zip",
            ]),
            args(&["--profile-list", "--profile", "ui"]),
            args(&["--listen"]),
            args(&["--profile", "a", "--profile", "b"]),
            args(&["--profile"]),
            args(&["--profile", "--listen"]),
            args(&["--profile-create", "ui", "--type", "local"]),
            args(&["--profile-create", "UI"]),
            args(&["--profile-create", "default"]),
            args(&["--profile-create", "ui", "--seed", "examples"]),
        ] {
            let mut list = list;
            assert!(take_arguments(&mut list).is_err(), "{list:?}");
        }
    }

    #[test]
    fn root_prefers_flag_then_env_then_local_app_data() {
        let base = PathBuf::from(r"C:\Users\u\AppData\Local");
        let (root, source) =
            resolve_root(Some(r"D:\data"), Some("E:\\env".into()), Some(base.clone())).unwrap();
        assert_eq!(
            (root, source),
            (PathBuf::from(r"D:\data"), RootSource::Flag)
        );
        let (root, source) =
            resolve_root(None, Some("E:\\env".into()), Some(base.clone())).unwrap();
        assert_eq!((root, source), (PathBuf::from(r"E:\env"), RootSource::Env));
        let (root, source) = resolve_root(None, Some("".into()), Some(base.clone())).unwrap();
        assert_eq!(
            (root, source),
            (base.join("OmniTrigger"), RootSource::Default)
        );
        assert!(resolve_root(None, None, None).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn action_queries_use_the_installed_view_only_inside_the_daily_tree() {
        let local = Path::new(r"C:\UserData\Local");
        for root in [
            r"C:\UserData\Local\OmniTrigger",
            r"\\?\C:\userdata\LOCAL\omnitrigger\profiles\test",
        ] {
            assert!(daily_data_tree(Path::new(root), local));
        }
        for root in [
            r"C:\UserData\Local\OmniTrigger-old",
            r"C:\UserData\Local\Packages\example\LocalCache\Local\OmniTrigger",
            r"D:\fixtures\OmniTrigger",
        ] {
            assert!(!daily_data_tree(Path::new(root), local));
        }
    }

    #[test]
    fn redirect_is_reported_only_for_package_copies() {
        let local = Path::new(r"C:\Users\u\AppData\Local");
        let root = local.join("OmniTrigger");
        assert_eq!(
            redirected_package(
                &root,
                Path::new(r"\\?\C:\Users\u\AppData\Local\OmniTrigger"),
                local
            ),
            None
        );
        assert_eq!(
            redirected_package(
                &root,
                Path::new(r"c:\users\u\appdata\local\omnitrigger\"),
                local
            ),
            None
        );
        assert_eq!(
            redirected_package(
                &root,
                Path::new(r"\\?\C:\Users\u\AppData\Local\Packages\Vendor.App_abc\LocalCache\Local\OmniTrigger"),
                local
            )
            .as_deref(),
            Some("Vendor.App_abc")
        );
        assert_eq!(
            redirected_package(&root, Path::new(r"D:\linked\OmniTrigger"), local),
            None
        );
        let chinese = PathBuf::from(format!("D:\\{}", "配置".repeat(10)));
        assert_eq!(redirected_package(&root, &chinese, local), None);
    }

    #[test]
    fn arguments_are_quoted_for_windows_command_lines() {
        assert_eq!(quote_argument("plain"), "plain");
        assert_eq!(quote_argument(""), "\"\"");
        assert_eq!(quote_argument(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote_argument(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_argument(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(
            join_arguments(&["--profile".into(), "ui".into(), r"C:\x y".into()]),
            r#"--profile ui "C:\x y""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn update_restart_registers_the_selected_tray_config_and_can_be_withdrawn() {
        use windows::{
            core::PWSTR,
            Win32::System::{
                Recovery::GetApplicationRestartSettings, Threading::GetCurrentProcess,
            },
        };
        let config = Path::new(r"C:\测试 日常档\bindings.json");
        set_update_restart(config, true).unwrap();
        let mut text = [0u16; 1024];
        let mut size = text.len() as u32;
        let mut flags = 0;
        let settings = unsafe {
            GetApplicationRestartSettings(
                GetCurrentProcess(),
                Some(PWSTR(text.as_mut_ptr())),
                &mut size,
                Some(&mut flags),
            )
        };
        set_update_restart(config, false).unwrap();
        settings.unwrap();
        let end = text.iter().position(|unit| *unit == 0).unwrap();
        assert_eq!(
            String::from_utf16(&text[..end]).unwrap(),
            r#"--tray --config "C:\测试 日常档\bindings.json""#
        );
        assert_eq!(flags, 0x0b);
        size = text.len() as u32;
        let result = unsafe {
            GetApplicationRestartSettings(
                GetCurrentProcess(),
                Some(PWSTR(text.as_mut_ptr())),
                &mut size,
                Some(&mut flags),
            )
        };
        assert_eq!(
            result.unwrap_err().code(),
            windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult()
        );
    }

    #[test]
    fn forwarded_arguments_drop_relaunch_markers() {
        let original = args(&[
            "--profile",
            "ui",
            "--relaunched",
            "x.lnk",
            "--relaunch-result",
            "r.json",
        ]);
        let parsed = Arguments::default();
        assert_eq!(
            parsed.forwarded(&original).unwrap(),
            vec!["--profile", "ui"]
        );
    }

    #[test]
    fn relayed_zip_export_keeps_the_selected_profile_and_output_directory() {
        let original = args(&["--profile", "ui", "--profile-export-zip", "测试备份.zip"]);
        let parsed = take_arguments(&mut original.clone()).unwrap();
        let output = std::path::absolute("测试备份.zip").unwrap();
        assert_eq!(
            parsed.command,
            Some(Command::ExportZip {
                output: output.clone(),
                profile: Some("ui".into())
            })
        );
        assert_eq!(
            parsed.forwarded(&original).unwrap(),
            [
                "--profile",
                "ui",
                "--profile-export-zip",
                output.to_str().unwrap()
            ]
        );
    }

    #[test]
    fn relayed_profile_create_keeps_the_callers_fixture_directory() {
        let original = args(&[
            "--profile-create",
            "ui",
            "--name",
            "轮盘测试",
            "--seed",
            "fixture:测试资料/轮盘 示例",
        ]);
        let parsed = take_arguments(&mut original.clone()).unwrap();
        let mut incoming = vec![original[0].clone()];
        incoming.extend(parsed.forwarded(&original).unwrap());
        let Some(Command::Create {
            seed: Seed::Fixture(path),
            name,
            ..
        }) = take_arguments(&mut incoming).unwrap().command
        else {
            panic!("未收到测试夹具");
        };
        // 外壳在安装目录启动。即使那里也存有同名夹具，仍应读发起命令时选择的目录。
        let caller = std::env::current_dir().unwrap();
        let installed = caller.join("安装目录");
        assert_eq!(installed.join(path), caller.join("测试资料/轮盘 示例"));
        assert_eq!(name.as_deref(), Some("轮盘测试"));
    }

    #[test]
    fn inspecting_a_new_test_profile_holds_the_catalog_lock_until_the_query_finishes() {
        let root = temp_root("inspect-lock");
        let entry = create_profile(&root, "inspect", &Seed::Empty, None).unwrap();
        let directory = profile_dir(&root, &entry.id);
        let (_, guards) =
            prepare_root_access(&directory.join("bindings.json"), RootAccess::Inspect).unwrap();
        let catalog_lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join("profiles.lock"))
            .unwrap();
        assert!(!directory.with_extension("window.lock").exists());
        assert!(matches!(
            catalog_lock.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(guards);
        catalog_lock.try_lock().unwrap();
        drop(catalog_lock);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn partial_creation_stays_out_of_catalog_recovery_and_allows_retry() {
        let root = temp_root("interrupted-create");
        let existing = create_profile(&root, "existing", &Seed::Empty, None).unwrap();
        std::fs::remove_file(catalog_path(&root)).unwrap();
        let directory = profile_dir(&root, &new_id());
        let result = stage_profile_directory(&directory, |staging| {
            std::fs::write(staging.join("bindings.json"), "partial").unwrap();
            let visible = read_catalog(&root).unwrap();
            assert_eq!(visible.profiles.as_slice(), std::slice::from_ref(&existing));
            assert!(!directory.exists());
            Err("复制失败".into())
        });
        assert_eq!(result.unwrap_err(), "复制失败");
        let staging = directory.with_extension("creating");
        assert!(!staging.exists() && !directory.exists());

        // 进程突然退出不会执行清理。旧暂存目录仍在时，下一次创建应能登记完整副本。
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join("bindings.json"), "partial").unwrap();
        std::fs::write(root.join("bindings.json"), "complete").unwrap();
        let copied = create_profile(&root, "retry", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let catalog = read_catalog(&root).unwrap();
        assert_eq!(catalog.profiles, [existing, copied.clone()]);
        let registered = profile_dir(&root, &copied.id);
        assert_eq!(reset_recovery::identity(&registered).unwrap(), copied);
        assert_eq!(
            std::fs::read(registered.join("bindings.json")).unwrap(),
            b"complete"
        );
        assert_eq!(
            std::fs::read(staging.join("bindings.json")).unwrap(),
            b"partial"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interrupted_creation_retries_the_registered_snapshot_without_reseeding() {
        let root = temp_root("registered-create");
        create_profile(&root, "unrelated", &Seed::Empty, None).unwrap();
        let mut previous = read_catalog(&root).unwrap();
        let seed = Seed::Copy(DEFAULT_ID.into());
        std::fs::write(root.join("wheels.json"), b"original layout").unwrap();
        let entry = create_profile(&root, "work", &seed, None).unwrap();
        let directory = profile_dir(&root, &entry.id);
        let staging = directory.with_extension("creating");
        std::fs::rename(&directory, &staging).unwrap();
        write_json(&catalog_path(&root), &previous).unwrap();
        // 最后改名时发现同名目录。保留两个目录，且登记已指向第一次复制的身份。
        std::fs::create_dir(&directory).unwrap();
        assert!(publish_staged_profile(&root, &mut previous, &entry, &directory).is_err());
        assert!(reset_profile(&root, "work").is_err());
        assert!(directory.read_dir().unwrap().next().is_none());
        std::fs::remove_dir(&directory).unwrap();
        std::fs::write(root.join("wheels.json"), b"new daily layout").unwrap();
        assert_eq!(read_catalog(&root).unwrap().find("work"), Some(&entry));
        assert!(
            prepare_root_access(&directory.join("bindings.json"), RootAccess::Inspect).is_err()
        );
        assert!(create_profile(&root, "work", &Seed::Empty, None).is_err());
        assert!(!directory.exists());

        let mut wrong_identity = entry.clone();
        wrong_identity.alias = "different".into();
        write_json(&staging.join("profile.json"), &wrong_identity).unwrap();
        assert!(create_profile(&root, "work", &seed, None).is_err());
        assert!(!directory.exists());
        write_json(&staging.join("profile.json"), &entry).unwrap();

        assert_eq!(create_profile(&root, "work", &seed, None).unwrap(), entry);
        assert_eq!(
            std::fs::read(directory.join("wheels.json")).unwrap(),
            b"original layout"
        );
        assert!(!staging.exists());
        assert!(create_profile(&root, "work", &seed, None).is_err());
        assert_eq!(read_catalog(&root).unwrap().profiles.len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn test_profile_persists_resets_and_copies() {
        let root = temp_root("persist");
        std::fs::write(root.join("bindings.json"), "daily").unwrap();
        std::fs::write(root.join("bindings.json.old.bak"), "skip").unwrap();
        std::fs::create_dir_all(root.join("actions").join("pkg")).unwrap();
        std::fs::write(root.join("actions").join("pkg").join("a.mjs"), "x").unwrap();

        let entry =
            create_profile(&root, "ui", &Seed::Copy("default".into()), Some("浏览视图")).unwrap();
        let directory = profile_dir(&root, &entry.id);
        assert_eq!(
            std::fs::read_to_string(directory.join("bindings.json")).unwrap(),
            "daily"
        );
        assert!(!directory.join("bindings.json.old.bak").exists());
        assert!(directory
            .join("actions")
            .join("pkg")
            .join("a.mjs")
            .is_file());
        assert!(create_profile(&root, "ui", &Seed::Empty, None).is_err());

        // 同一别名再次查找得到同一目录，修改保留。
        std::fs::write(directory.join("bindings.json"), "edited").unwrap();
        let catalog = read_catalog(&root).unwrap();
        assert_eq!(catalog.find("ui").unwrap().id, entry.id);
        assert_eq!(catalog.find(&entry.id).unwrap().name, "浏览视图");
        assert_eq!(
            std::fs::read_to_string(directory.join("bindings.json")).unwrap(),
            "edited"
        );

        let backup = reset_profile(&root, "ui").unwrap().backup;
        assert_eq!(
            std::fs::read_to_string(directory.join("bindings.json")).unwrap(),
            "daily"
        );
        assert_eq!(
            std::fs::read_to_string(backup.unwrap().join("bindings.json")).unwrap(),
            "edited"
        );
        assert!(reset_profile(&root, "missing").is_err());

        let copy = create_profile(&root, "ui-copy", &Seed::Copy("ui".into()), None).unwrap();
        assert_eq!(
            std::fs::read_to_string(profile_dir(&root, &copy.id).join("bindings.json")).unwrap(),
            "daily"
        );
        let empty = create_profile(&root, "blank", &Seed::Empty, None).unwrap();
        assert!(!profile_dir(&root, &empty.id).join("bindings.json").exists());

        let listed = list_profiles(&root, RootSource::Flag, None).unwrap();
        let aliases: Vec<_> = listed["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["alias"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(aliases, ["default", "ui", "ui-copy", "blank"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn read_only_seeds_create_editable_files_and_keep_originals_in_backups() {
        let root = temp_root("read-only-seed");
        let files = ["bindings.json", "wheels.json", "actions/pkg/lib/main.mjs"];
        std::fs::create_dir_all(root.join("actions/pkg/lib")).unwrap();
        let set_readonly = |path: &Path, readonly| {
            let mut permissions = path.metadata().unwrap().permissions();
            permissions.set_readonly(readonly);
            std::fs::set_permissions(path, permissions).unwrap();
        };
        for file in files {
            let path = root.join(file);
            std::fs::write(&path, file).unwrap();
            set_readonly(&path, true);
        }
        let snapshot = root.join("snapshot");
        copy_data(&root, &snapshot, DataCopy::Backup).unwrap();
        for (alias, seed) in [
            ("copy", Seed::Copy(DEFAULT_ID.into())),
            ("fixture", Seed::Fixture(root.clone())),
        ] {
            let entry = create_profile(&root, alias, &seed, None).unwrap();
            let directory = profile_dir(&root, &entry.id);
            for file in files {
                let path = directory.join(file);
                assert_eq!(std::fs::read(&path).unwrap(), file.as_bytes());
                crate::settings::atomic_write(&path, b"edited").unwrap();
            }
            let backup = reset_profile(&root, alias).unwrap().backup;
            let backup = backup.unwrap();
            for file in files {
                assert_eq!(std::fs::read(backup.join(file)).unwrap(), b"edited");
                let path = directory.join(file);
                assert_eq!(std::fs::read(&path).unwrap(), file.as_bytes());
                crate::settings::atomic_write(&path, b"edited again").unwrap();
            }
        }
        for dir in [&root, &snapshot] {
            for file in files {
                let path = dir.join(file);
                assert_eq!(std::fs::read(&path).unwrap(), file.as_bytes());
                assert!(path.metadata().unwrap().permissions().readonly());
                set_readonly(&path, false);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn daily_theme_is_preserved_when_opening_a_copy_saved_with_a_bom() {
        use crate::appearance::{self, Mode};
        let root = temp_root("appearance-bom");
        let saved = "\u{feff}{\"mode\":\"dark\"}";
        std::fs::write(root.join("appearance.json"), saved).unwrap();
        let entry = daily_test_copy(&root).unwrap();
        let config = profile_dir(&root, &entry.id).join("bindings.json");
        assert_eq!(appearance::load(&config).unwrap(), Mode::Dark);
        assert_eq!(
            std::fs::read(appearance::path_for(&config)).unwrap(),
            saved.as_bytes()
        );
        assert_eq!(
            std::fs::read(root.join("appearance.json")).unwrap(),
            saved.as_bytes()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn custom_raishot_actions_follow_profile_copies_resets_and_imports() {
        let root = temp_root("raishot-manifest");
        let manifest = root.join(RAISHOT_MANIFEST_PATH);
        let plugin = manifest.parent().unwrap();
        std::fs::create_dir_all(plugin.join("runtime")).unwrap();
        std::fs::write(plugin.join("runtime/local-only"), "runtime").unwrap();
        let mut custom: serde_json::Value =
            serde_json::from_str(include_str!("../plugins/raishot.json")).unwrap();
        let mut second = custom["actions"][0].clone();
        second["id"] = "custom-capture".into();
        custom["actions"].as_array_mut().unwrap().push(second);
        let bytes =
            format!("\u{feff}{}", serde_json::to_string_pretty(&custom).unwrap()).into_bytes();
        std::fs::write(&manifest, &bytes).unwrap();

        let entry = create_profile(&root, "ui", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let copied = profile_dir(&root, &entry.id);
        let catalogue = || {
            crate::plugins::Plugins::load(&copied.join("bindings.json"))
                .unwrap()
                .catalogue()
        };
        assert!(catalogue()
            .iter()
            .any(|action| action.reference.action_id == "custom-capture"));
        assert!(!copied.join("plugins/raishot/runtime").exists());
        std::fs::write(copied.join(RAISHOT_MANIFEST_PATH), "edited").unwrap();
        let backup = reset_profile(&root, "ui").unwrap().backup;
        assert_eq!(
            std::fs::read(backup.unwrap().join(RAISHOT_MANIFEST_PATH)).unwrap(),
            b"edited"
        );
        assert_eq!(
            std::fs::read(copied.join(RAISHOT_MANIFEST_PATH)).unwrap(),
            bytes
        );
        assert_eq!(std::fs::read(&manifest).unwrap(), bytes);

        let restore = root.join("before-import");
        copy_data(&copied, &restore, DataCopy::Backup).unwrap();
        std::fs::write(copied.join(RAISHOT_MANIFEST_PATH), "before restore").unwrap();
        copy_data(&restore, &copied, DataCopy::Backup).unwrap();
        let restored = catalogue();
        let actions = restored
            .iter()
            .filter(|action| action.reference.plugin_id == "raishot")
            .map(|action| action.reference.action_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(actions, ["capture", "custom-capture"]);
        assert!(restored
            .iter()
            .any(|action| action.reference == crate::plugins::PluginActionRef::inspector()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copies_the_actions_directory_resolved_by_the_filesystem() {
        let root = temp_root("actions-spelling");
        let fixture = root.join("fixture");
        let package = Path::new("actions/example/action.json");
        let mixed = fixture.join("Actions/example/action.json");
        std::fs::create_dir_all(mixed.parent().unwrap()).unwrap();
        std::fs::write(&mixed, "source").unwrap();
        std::fs::write(fixture.join("PrOfIlEs.JsOn"), "foreign catalog").unwrap();
        let entry = create_profile(&root, "ui", &Seed::Fixture(fixture.clone()), None).unwrap();
        let directory = profile_dir(&root, &entry.id);
        assert_eq!(directory.join("PrOfIlEs.JsOn").exists(), !cfg!(windows));
        if !fixture.join(package).exists() {
            // 在区分大小写的目录中，Actions 并不是动作服务使用的目录。
            assert!(!directory.join("Actions").exists());
            assert!(!directory.join("actions").exists());
        } else {
            assert_eq!(std::fs::read(directory.join(package)).unwrap(), b"source");
            std::fs::write(directory.join(package), "edited").unwrap();
            let previous = reset_profile(&root, "ui").unwrap().backup;
            assert_eq!(std::fs::read(directory.join(package)).unwrap(), b"source");
            assert_eq!(
                std::fs::read(previous.unwrap().join(package)).unwrap(),
                b"edited"
            );

            // 外部副本导入先备份现有动作；两侧原有目录可使用不同大小写。
            let existing = root.join("ACTIONS/example");
            std::fs::create_dir_all(&existing).unwrap();
            std::fs::write(existing.join("action.json"), "original").unwrap();
            let backup = root.join("backups/before-import");
            let catalog = std::fs::read(catalog_path(&root)).unwrap();
            copy_data(&root, &backup, DataCopy::Backup).unwrap();
            copy_data(&fixture, &root, DataCopy::FixtureOrImport).unwrap();
            assert_eq!(std::fs::read(catalog_path(&root)).unwrap(), catalog);
            assert_eq!(std::fs::read(root.join(package)).unwrap(), b"source");
            assert_eq!(std::fs::read(backup.join(package)).unwrap(), b"original");
            copy_data(&backup, &root, DataCopy::Backup).unwrap();
            assert_eq!(std::fs::read(root.join(package)).unwrap(), b"original");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profile_file_exclusions_follow_platform_case_rules() {
        for name in [
            "profiles.json",
            "profile.json",
            "bindings.lock",
            "wheels.old.bak",
            "save.tmp",
            ".root-probe-123",
            "connector.previous-registration-123.json",
        ] {
            assert!(!is_data_file(name));
            assert_eq!(is_data_file(&name.to_ascii_uppercase()), !cfg!(windows));
        }
        assert!(is_data_file("My Actions.JSON"));
    }

    #[test]
    fn test_seeds_skip_connector_registration_and_backups_preserve_it() {
        let root = temp_root("connector-registration");
        let fixture = root.join("fixture");
        std::fs::create_dir(&fixture).unwrap();
        let registration = "browser-connector.json";
        let leftovers = [
            "browser-connector.json.tmp-0123456789abcdef0123456789abcdef",
            "BROWSER-CONNECTOR.JSON.BACKUP-0123456789ABCDEF0123456789ABCDEF",
        ];
        let user_file = "browser-connector.json.backup-personal";
        for source in [&root, &fixture] {
            std::fs::write(source.join(registration), "source installation").unwrap();
            std::fs::write(source.join("bindings.json"), "binding data").unwrap();
            std::fs::write(source.join(user_file), "personal copy").unwrap();
            let modified = data_modified_ms(source).unwrap();
            for name in leftovers {
                let file = std::fs::File::create(source.join(name)).unwrap();
                file.set_modified(
                    std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
                )
                .unwrap();
            }
            assert_eq!(data_modified_ms(source), Some(modified));
        }
        for (alias, seed) in [
            ("copy", Seed::Copy(DEFAULT_ID.into())),
            ("fixture", Seed::Fixture(fixture.clone())),
        ] {
            let entry = create_profile(&root, alias, &seed, None).unwrap();
            let directory = profile_dir(&root, &entry.id);
            assert!(!directory.join(registration).exists());
            for name in leftovers {
                assert!(!directory.join(name).exists());
            }
            assert_eq!(
                std::fs::read(directory.join(user_file)).unwrap(),
                b"personal copy"
            );
            assert_eq!(
                std::fs::read(directory.join("bindings.json")).unwrap(),
                b"binding data"
            );
            std::fs::write(directory.join(registration), "test installation").unwrap();
            let backup = reset_profile(&root, alias).unwrap().backup;
            assert!(!directory.join(registration).exists());
            for name in leftovers {
                assert!(!directory.join(name).exists());
            }
            assert_eq!(
                std::fs::read(backup.unwrap().join(registration)).unwrap(),
                b"test installation"
            );
        }
        let backup = root.join("full-backup");
        copy_data(&root, &backup, DataCopy::Backup).unwrap();
        for name in leftovers {
            assert!(backup.join(name).is_file());
        }
        assert_eq!(
            std::fs::read(backup.join(registration)).unwrap(),
            b"source installation"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copies_skip_install_stages_and_retry_after_source_upgrade() {
        use crate::legacy_upgrade::{INDEX_LOCK, MARKER};
        use std::fs;
        let root = temp_root("upgrade-copy");
        let source = root.join("fixture");
        let actions = source.join("Actions");
        #[cfg(not(windows))]
        let actions = source.join("actions");
        for path in [
            ".install-legacy-17-23-0",
            ".install-legacy-upgrade-17-23-1",
            ".install-legacy-custom",
            "work/.install-legacy-upgrade-17-23-1",
        ] {
            fs::create_dir_all(actions.join(path)).unwrap();
            fs::write(actions.join(path).join("notes"), path).unwrap();
        }
        let stamp = data_modified_ms(&source).unwrap();
        let future = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(actions.join(".install-legacy-upgrade-17-23-1/notes"))
            .unwrap()
            .set_modified(future)
            .unwrap();
        assert_eq!(data_modified_ms(&source), Some(stamp));
        let seed = Seed::Fixture(source.clone());
        let target = create_profile(&root, "child", &seed, None).unwrap();
        let child = profile_dir(&root, &target.id);
        for path in [".install-legacy-17-23-0", ".install-legacy-upgrade-17-23-1"] {
            assert!(!child.join("actions").join(path).exists());
        }
        assert!(child.join("actions/.install-legacy-custom/notes").is_file());
        assert!(child
            .join("actions/work/.install-legacy-upgrade-17-23-1/notes")
            .is_file());
        assert!(!source.join(INDEX_LOCK).exists());
        fs::write(child.join("bindings.json"), "test edits").unwrap();
        // 旧版曾把来源的升级标记和暂存文件带进子档；显式重置应完整保留这份旧档。
        let carried_stage = "actions/.install-legacy-upgrade-17-23-1/plugins.before.json";
        fs::create_dir_all(child.join(carried_stage).parent().unwrap()).unwrap();
        fs::write(child.join(carried_stage), "copied state").unwrap();
        fs::write(child.join(MARKER), "copied marker").unwrap();
        fs::write(source.join(MARKER), "source pending").unwrap();
        assert!(create_profile(&root, "new", &seed, None).is_err());
        assert!(
            create_profile(&source, "from-daily", &Seed::Copy(DEFAULT_ID.into()), None).is_err()
        );
        assert!(reset_profile(&root, "child").is_err());
        assert_eq!(
            fs::read(child.join("bindings.json")).unwrap(),
            b"test edits"
        );
        assert_eq!(fs::read(source.join(MARKER)).unwrap(), b"source pending");
        fs::remove_file(source.join(MARKER)).unwrap();
        #[cfg(windows)]
        {
            let lock =
                crate::legacy_upgrade::IndexGuard::acquire(&source.join("bindings.json")).unwrap();
            assert!(reset_profile(&root, "child").is_err());
            drop(lock);
        }
        let backup = reset_profile(&root, "child").unwrap().backup.unwrap();
        assert_eq!(
            fs::read(backup.join("bindings.json")).unwrap(),
            b"test edits"
        );
        assert_eq!(fs::read(backup.join(MARKER)).unwrap(), b"copied marker");
        assert_eq!(
            fs::read(backup.join(carried_stage)).unwrap(),
            b"copied state"
        );
        assert!(!child.join(MARKER).exists());
        assert!(!child.join(carried_stage).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profile_copies_start_with_empty_history_and_reset_backs_up_the_old_history() {
        let root = temp_root("copy-history");
        let filename = crate::clipboard_history_store::FILE_NAME;
        let history = |dir: &Path| dir.join(filename);
        let daily = history(&root);
        #[cfg(windows)]
        let daily = daily.with_file_name(filename.to_ascii_uppercase());
        std::fs::write(daily, b"daily history").unwrap();

        let copy = create_profile(&root, "copy", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let directory = profile_dir(&root, &copy.id);
        assert!(!history(&directory).exists());
        std::fs::write(history(&directory), b"test history").unwrap();
        let nested = create_profile(&root, "nested", &Seed::Copy(copy.id), None).unwrap();
        assert!(!history(&profile_dir(&root, &nested.id)).exists());

        let backup = reset_profile(&root, "copy").unwrap().backup;
        let backup = backup.unwrap();
        assert!(!history(&directory).exists());
        assert_eq!(std::fs::read(history(&backup)).unwrap(), b"test history");
        assert_eq!(std::fs::read(history(&root)).unwrap(), b"daily history");

        let fixture = create_profile(&root, "fixture", &Seed::Fixture(backup), None).unwrap();
        assert_eq!(
            std::fs::read(history(&profile_dir(&root, &fixture.id))).unwrap(),
            b"test history"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn seed_sources_follow_registered_copies_without_probing_the_sources() {
        let root = temp_root("seed-source");
        let canonical = root.canonicalize().unwrap();
        let fixture = root.join("fixture");
        std::fs::create_dir(&fixture).unwrap();
        let base = create_profile(&root, "base", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let from_base = create_profile(&root, "second", &Seed::Copy("base".into()), None).unwrap();
        let from_fixture =
            create_profile(&root, "third", &Seed::Fixture(fixture.clone()), None).unwrap();
        let fixture_copy = create_profile(
            &root,
            "fixture-copy",
            &Seed::Copy(from_fixture.id.clone()),
            None,
        )
        .unwrap();
        let empty = create_profile(&root, "empty", &Seed::Empty, None).unwrap();
        let empty_copy =
            create_profile(&root, "empty-copy", &Seed::Copy(empty.id.clone()), None).unwrap();
        let config = |id: &str| profile_dir(&root, id).join("bindings.json");
        let registered = |at: &Path| {
            let relative = at.strip_prefix(&canonical).unwrap();
            let mut paths = vec![at.to_path_buf()];
            if !normalize(&root).eq_ignore_ascii_case(&normalize(&canonical)) {
                paths.push(root.join(relative));
            }
            paths
        };
        assert_eq!(
            seed_sources_for_config(&config(&base.id)),
            registered(&canonical)
        );
        assert!(seed_sources_for_config(&config(&empty.id)).is_empty());
        assert_eq!(
            seed_sources_for_config(&config(&empty_copy.id)),
            registered(&profile_dir(&canonical, &empty.id))
        );
        // 源目录已移动也可识别旧状态中的源路径。
        std::fs::rename(profile_dir(&root, &base.id), root.join("moved-base")).unwrap();
        std::fs::rename(&fixture, root.join("moved-fixture")).unwrap();
        assert_eq!(
            seed_sources_for_config(&config(&from_base.id)),
            [
                registered(&profile_dir(&canonical, &base.id)),
                registered(&canonical)
            ]
            .concat()
        );
        assert_eq!(
            seed_sources_for_config(&config(&fixture_copy.id)),
            [
                registered(&profile_dir(&canonical, &from_fixture.id)),
                vec![fixture]
            ]
            .concat()
        );
        assert!(seed_sources_for_config(&root.join("bindings.json")).is_empty());
        let unregistered = profile_dir(&root, &from_base.alias);
        std::fs::create_dir(&unregistered).unwrap();
        std::fs::copy(
            profile_dir(&root, &from_base.id).join("profile.json"),
            unregistered.join("profile.json"),
        )
        .unwrap();
        assert!(seed_sources_for_config(&config(&from_base.alias)).is_empty());
        std::fs::write(catalog_path(&root), "{").unwrap();
        assert!(seed_sources_for_config(&config(&from_base.id)).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nested_script_sources_follow_registered_copies_across_data_roots() {
        let root = temp_root("nested-script-sources");
        let daily = root.canonicalize().unwrap();
        let base = create_profile(&daily, "base", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let parent = create_profile(&daily, "parent", &Seed::Copy(base.id.clone()), None).unwrap();
        let parent_dir = profile_dir(&daily, &parent.id);
        let child =
            create_profile(&parent_dir, "child", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let nested =
            create_profile(&parent_dir, "nested", &Seed::Copy(child.id.clone()), None).unwrap();
        let config = profile_dir(&parent_dir, &nested.id).join("bindings.json");
        let immediate = profile_dir(&parent_dir, &child.id);
        assert_eq!(
            copied_profile_sources(&config),
            [
                immediate.clone(),
                parent_dir.clone(),
                profile_dir(&daily, &base.id),
                daily.clone()
            ]
        );

        let mut catalog = read_catalog(&daily).unwrap();
        let entry = catalog
            .profiles
            .iter_mut()
            .find(|entry| entry.id == parent.id)
            .unwrap();
        entry.seed = Seed::Fixture(daily.clone()).record();
        write_json(&catalog_path(&daily), &catalog).unwrap();
        assert_eq!(
            copied_profile_sources(&config),
            [immediate.clone(), parent_dir.clone()]
        );
        catalog.profiles.retain(|entry| entry.id != parent.id);
        write_json(&catalog_path(&daily), &catalog).unwrap();
        assert_eq!(copied_profile_sources(&config), [immediate, parent_dir]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn broken_or_cyclic_seed_chain_cannot_identify_an_installation() {
        let root = temp_root("cyclic-seed-source");
        let first = create_profile(&root, "first", &Seed::Empty, None).unwrap();
        let second = create_profile(&root, "second", &Seed::Copy(first.id.clone()), None).unwrap();
        let config = profile_dir(&root, &second.id).join("bindings.json");
        let mut catalog = read_catalog(&root).unwrap();
        let alternate = root.with_file_name("alternate-root-name");
        assert_eq!(
            trace_seed_sources(&root, Some(&alternate), &catalog, &second, SeedPaths::All),
            [
                profile_dir(&root, &first.id),
                profile_dir(&alternate, &first.id)
            ]
        );
        catalog.profiles[0].seed = Seed::Fixture(profile_dir(&alternate, &first.id)).record();
        assert!(
            trace_seed_sources(&root, Some(&alternate), &catalog, &second, SeedPaths::All)
                .is_empty()
        );
        for seed in [
            Seed::Copy(first.id.clone()),
            Seed::Copy(second.alias.clone()),
            Seed::Copy("no-longer-registered".into()),
            Seed::Fixture(profile_dir(&root, &first.id)),
        ] {
            catalog.profiles[0].seed = seed.record();
            write_json(&catalog_path(&root), &catalog).unwrap();
            assert!(seed_sources_for_config(&config).is_empty(), "{seed:?}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_fixture_leaves_no_profile_behind() {
        let root = temp_root("fixture");
        let missing = root.join("no-such-fixture");
        assert!(create_profile(&root, "ui", &Seed::Fixture(missing), None).is_err());
        assert!(read_catalog(&root).unwrap().profiles.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_requires_all_windows_using_the_target_profile_to_close() {
        let root = temp_root("live-reset");
        let edited = create_profile(&root, "editing", &Seed::Empty, None).unwrap();
        let other = create_profile(&root, "other", &Seed::Empty, None).unwrap();
        let config = profile_dir(&root, &edited.id).join("bindings.json");
        std::fs::write(&config, b"saved").unwrap();
        let window = Startup::for_entry(&edited, false)
            .hold_profile(&config)
            .unwrap()
            .unwrap();
        let explicit = Startup::for_config(&config)
            .unwrap()
            .hold_profile(&config)
            .unwrap()
            .unwrap();
        assert!(Startup::daily()
            .hold_profile(&root.join("bindings.json"))
            .unwrap()
            .is_none());
        assert!(matches!(
            reset_profile(&root, &edited.id),
            Err(ProfileCommandError::InUse(_))
        ));
        assert!(!root.join("backups/profile-reset").exists());
        assert!(reset_profile(&root, &other.alias).is_ok());
        drop(window);
        assert!(matches!(
            reset_profile(&root, &edited.alias),
            Err(ProfileCommandError::InUse(_))
        ));
        assert_eq!(std::fs::read(&config).unwrap(), b"saved");
        drop(explicit);
        let backup = reset_profile(&root, &edited.alias).unwrap().backup;
        assert_eq!(
            std::fs::read(backup.unwrap().join("bindings.json")).unwrap(),
            b"saved"
        );
        assert!(!config.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_reset_preserves_live_files_and_can_be_retried() {
        let root = temp_root("reset-retry");
        let fixture = root.join("fixture");
        std::fs::create_dir(&fixture).unwrap();
        std::fs::write(fixture.join("bindings.json"), "seed").unwrap();
        let entry = create_profile(&root, "ui", &Seed::Fixture(fixture.clone()), None).unwrap();
        let directory = profile_dir(&root, &entry.id);
        std::fs::write(directory.join("bindings.json"), "edited").unwrap();
        std::fs::write(directory.join("wheels.json"), "wheel").unwrap();
        let moved = root.join("moved");
        std::fs::rename(&fixture, &moved).unwrap();
        assert!(reset_profile(&root, "ui").is_err());
        assert_eq!(
            std::fs::read(directory.join("bindings.json")).unwrap(),
            b"edited"
        );
        assert_eq!(
            std::fs::read(directory.join("wheels.json")).unwrap(),
            b"wheel"
        );
        assert!(directory.join("profile.json").is_file());
        assert_eq!(
            std::fs::read_dir(root.join("backups/profile-reset"))
                .unwrap()
                .count(),
            0
        );
        std::fs::rename(moved, fixture).unwrap();
        let backup = reset_profile(&root, "ui").unwrap().backup;
        assert_eq!(
            std::fs::read(directory.join("bindings.json")).unwrap(),
            b"seed"
        );
        assert_eq!(
            std::fs::read(backup.unwrap().join("wheels.json")).unwrap(),
            b"wheel"
        );
        // 已登记的目录意外缺失时也能从种子恢复，回执只列真实备份。
        std::fs::rename(&directory, root.join("displaced")).unwrap();
        assert!(reset_profile(&root, "ui").unwrap().backup.is_none());
        assert_eq!(
            std::fs::read(directory.join("bindings.json")).unwrap(),
            b"seed"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn reset_waits_for_a_directory_reader_and_backs_up_the_edited_profile_once() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

        let root = temp_root("reset-reader");
        std::fs::write(root.join("wheels.json"), b"daily layout").unwrap();
        let entry = create_profile(&root, "work", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let directory = profile_dir(&root, &entry.id);
        std::fs::write(directory.join("wheels.json"), b"edited layout").unwrap();
        let reader = std::fs::File::options()
            .read(true)
            .share_mode(3) // 允许其他读写者，目录改名须等待读者关闭。
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(&directory)
            .unwrap();
        assert!(reset_profile(&root, "work").is_err());
        assert_eq!(
            std::fs::read(directory.join("wheels.json")).unwrap(),
            b"edited layout"
        );
        let backups = root.join("backups/profile-reset");
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 0);

        let backup = std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(80));
                drop(reader);
            });
            reset_profile(&root, "work").unwrap().backup
        });
        assert_eq!(std::fs::read_dir(backups).unwrap().count(), 1);
        assert_eq!(
            std::fs::read(backup.unwrap().join("wheels.json")).unwrap(),
            b"edited layout"
        );
        assert_eq!(
            std::fs::read(directory.join("wheels.json")).unwrap(),
            b"daily layout"
        );
        assert_eq!(read_catalog(&root).unwrap().find("work"), Some(&entry));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn newer_identical_external_copy_does_not_hide_an_older_real_change() {
        use std::time::{Duration, UNIX_EPOCH};
        let local = temp_root("identical-external-copy");
        let daily = local.join("daily");
        let identical = local.join("Packages/Latest/LocalCache/Local/OmniTrigger");
        let changed = local.join("Packages/Changed/LocalCache/Local/OmniTrigger");
        for (path, bytes, time) in [
            (&daily, "daily", 100),
            (&identical, "daily", 300),
            (&changed, "other", 200),
        ] {
            std::fs::create_dir_all(path).unwrap();
            let file = path.join("bindings.json");
            std::fs::write(&file, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(time))
                .unwrap();
        }
        let choose = |ignored| {
            pending_external_copy(
                &daily,
                external_copies(&daily, &local),
                data_modified_ms(&daily),
                ignored,
            )
        };
        let empty = BTreeMap::new();
        let first = choose(&empty);
        let ignored = BTreeMap::from([(normalize(&changed).to_ascii_lowercase(), 200_000)]);
        let second = choose(&ignored);
        std::fs::remove_dir_all(local).unwrap();
        assert_eq!(first.unwrap().0, "Changed");
        assert!(second.is_none());
    }

    #[test]
    #[cfg(windows)]
    fn ignored_external_copy_only_prompts_again_for_changed_contents() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::{Duration, UNIX_EPOCH};
        let local = temp_root("ignored-copy-contents");
        let daily = local.join("daily");
        let source = local.join("Packages/sample/LocalCache/Local/OmniTrigger");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir(&daily).unwrap();
        let set_time = |path: &Path, seconds| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        };
        let file = source.join("bindings.json");
        std::fs::write(daily.join("bindings.json"), b"daily").unwrap();
        set_time(&daily.join("bindings.json"), 100);
        std::fs::write(&file, b"external").unwrap();
        set_time(&file, 200);
        let pending = || {
            pending_external_copy(
                &daily,
                external_copies(&daily, &local),
                data_modified_ms(&daily),
                &read_copy_choices(&daily).unwrap(),
            )
        };
        let (_, choice) = pending().unwrap();
        assert!(apply_external_copy_choice(choice, false).unwrap().is_none());
        set_time(&file, 300);
        assert!(pending().is_none(), "副本仅更新时间，程序却要再次询问");
        std::fs::write(&file, b"External").unwrap();
        set_time(&file, 300);
        let (_, changed) = pending().expect("同长度的真实修改仍应提示");
        let receipt = receipt_path(&daily, &normalize(&source).to_ascii_lowercase());
        let lock = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&receipt)
            .unwrap();
        let retry = apply_external_copy_choice(changed, false)
            .unwrap()
            .unwrap()
            .retry
            .unwrap();
        std::fs::write(&file, b"external").unwrap();
        set_time(&file, 400);
        assert!(pending().is_some(), "时间记录更新后不能继续采用旧摘要");
        std::fs::write(&file, b"newer!!!").unwrap();
        set_time(&file, 400);
        drop(lock);
        retry.save().unwrap();
        assert!(pending().is_some(), "重试不得忽略用户未见的新内容");
        std::fs::write(&file, b"External").unwrap();
        set_time(&file, 400);
        assert!(pending().is_none());
        std::fs::remove_file(&receipt).unwrap();
        assert!(pending().is_some(), "只有旧版时间记录时不能推断内容相同");
        assert_eq!(
            std::fs::read(daily.join("bindings.json")).unwrap(),
            b"daily"
        );
        std::fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn external_copy_with_a_newer_managed_action_is_offered_again() {
        use std::time::{Duration, UNIX_EPOCH};
        let root = temp_root("action-copy-time");
        let source = root.join("Packages/sample/LocalCache/Local/OmniTrigger");
        let daily = root.join("daily");
        let package = source.join("actions/package/scripts");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::create_dir(&daily).unwrap();
        let write_at = |path: PathBuf, seconds| {
            let file = std::fs::File::create(path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        };
        write_at(daily.join("bindings.json"), 1_700_000_020);
        write_at(source.join("bindings.json"), 1_700_000_010);
        write_at(source.join("browser-connector.json"), 1_700_000_090);
        write_at(daily.join("browser-connector.json"), 1_700_000_100);
        write_at(package.join("action.mjs"), 1_700_000_030);
        for unrelated in [source.join("backups/old"), package.join("OneDrive")] {
            std::fs::create_dir_all(&unrelated).unwrap();
            write_at(unrelated.join("ignored.json"), 1_700_000_050);
        }
        let ignored =
            BTreeMap::from([(normalize(&source).to_ascii_lowercase(), 1_700_000_010_000)]);
        let pending = |choices| {
            newer_copies(
                external_copies(&daily, &root),
                data_modified_ms(&daily),
                choices,
            )
            .next()
        };
        let offered = pending(&ignored);
        let seen = BTreeMap::from([(normalize(&source).to_ascii_lowercase(), 1_700_000_030_000)]);
        assert!(pending(&seen).is_none());
        // 来源恢复了旧脚本：它仍比日常档新，但用户已经处理过此来源更晚的版本。
        write_at(package.join("action.mjs"), 1_700_000_025);
        assert!(pending(&seen).is_none());
        let local_package = daily.join("actions/local");
        std::fs::create_dir_all(&local_package).unwrap();
        write_at(local_package.join("action.json"), 1_700_000_040);
        assert!(pending(&ignored).is_none());
        let manifest = source.join(RAISHOT_MANIFEST_PATH);
        let plugin = manifest.parent().unwrap();
        std::fs::create_dir_all(plugin.join("runtime")).unwrap();
        write_at(plugin.join("runtime/manifest.json"), 1_700_000_100);
        assert!(pending(&ignored).is_none());
        write_at(manifest, 1_700_000_050);
        assert_eq!(pending(&seen).map(|entry| entry.2), Some(1_700_000_050_000));
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(offered.map(|entry| entry.2), Some(1_700_000_030_000));
    }

    #[cfg(windows)]
    #[test]
    fn accepted_copy_uses_the_contents_seen_when_offered() {
        use std::fs;
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("changed-before-import");
        let daily = root.join("daily");
        let source = root.join("Packages/sample/LocalCache/Local/OmniTrigger");
        fs::create_dir(&daily).unwrap();
        fs::create_dir_all(&source).unwrap();
        let file = daily.join("bindings.json");
        fs::write(&file, b"daily").unwrap();
        let incoming = source.join("bindings.json");
        let stamp = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let save = |bytes| {
            fs::write(&incoming, bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&incoming)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
        };
        let pending = || {
            pending_external_copy(
                &daily,
                external_copies(&daily, &root),
                data_modified_ms(&daily),
                &read_copy_choices(&daily).unwrap(),
            )
            .unwrap()
            .1
        };
        save(b"first");
        let offered = pending();
        save(b"other");
        let notice = apply_external_copy_choice(offered, true).unwrap();
        assert!(notice.unwrap().message.contains("外部副本在提示后已有变化"));
        assert_eq!(fs::read(&file).unwrap(), b"daily");
        assert!(read_copy_choices(&daily).unwrap().is_empty());

        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&incoming)
            .unwrap();
        let unreadable = pending();
        assert!(unreadable.digest.is_none());
        drop(lock);
        let notice = apply_external_copy_choice(unreadable, true)
            .unwrap()
            .unwrap();
        assert!(notice.message.contains("提示时无法完整读取副本"));
        assert_eq!(fs::read(&file).unwrap(), b"daily");
        assert!(read_copy_choices(&daily).unwrap().is_empty());

        assert!(apply_external_copy_choice(pending(), true)
            .unwrap()
            .is_none());
        assert_eq!(fs::read(&file).unwrap(), b"other");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn imported_copy_does_not_prompt_again_after_restoring_older_daily_files() {
        use std::time::{Duration, UNIX_EPOCH};
        let root = temp_root("remember-import");
        let source = root.join("Packages/sample/LocalCache/Local/OmniTrigger");
        let daily = root.join("daily");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir(&daily).unwrap();
        let save_at = |path: PathBuf, bytes: &[u8], seconds| {
            std::fs::write(&path, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        };
        let before = 1_700_000_000;
        save_at(daily.join("bindings.json"), b"daily", before);
        save_at(source.join("bindings.json"), b"imported", before + 60);
        let pending = || {
            pending_external_copy(
                &daily,
                external_copies(&daily, &root),
                data_modified_ms(&daily),
                &read_copy_choices(&daily).unwrap(),
            )
        };
        let (_, choice) = pending().unwrap();
        assert_eq!(choice.modified, (before + 60) * 1000);
        assert!(apply_external_copy_choice(choice, true).unwrap().is_none());
        assert_eq!(
            std::fs::read(daily.join("bindings.json")).unwrap(),
            b"imported"
        );
        save_at(daily.join("bindings.json"), b"daily", before);
        assert!(
            pending().is_none(),
            "已接受的同一副本在恢复本地备份后重复提示"
        );
        save_at(source.join("bindings.json"), b"new edit", before + 120);
        assert_eq!(pending().unwrap().1.modified, (before + 120) * 1000);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn retrying_the_record_after_an_import_keeps_later_edits() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("remember-import-locked");
        let daily = root.join("daily");
        let source = root.join("external");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir_all(daily.join("device")).unwrap();
        let file = daily.join("bindings.json");
        std::fs::write(&file, b"daily").unwrap();
        std::fs::write(source.join("bindings.json"), b"imported").unwrap();
        let record = copy_choices_path(&daily);
        std::fs::write(&record, br#"{"other":15}"#).unwrap();
        let lock = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&record)
            .unwrap();
        let choice = ExternalCopyChoice {
            root: daily.clone(),
            directory: source.clone(),
            modified: data_modified_ms(&source).unwrap(),
            digest: external_import::copy_digest(&source).ok(),
        };
        let notice = apply_external_copy_choice(choice, true).unwrap().unwrap();
        assert!(notice.message.contains("副本已导入"));
        assert_eq!(std::fs::read(&file).unwrap(), b"imported");
        assert_eq!(read_copy_choices(&daily).unwrap().len(), 1);
        std::fs::write(&file, b"edited after import").unwrap();
        drop(lock);
        let choice = notice.retry.unwrap();
        choice.save().unwrap();
        let saved = read_copy_choices(&daily).unwrap();
        assert_eq!(saved.get("other"), Some(&15));
        assert_eq!(
            saved.get(&normalize(&source).to_ascii_lowercase()),
            Some(&choice.modified)
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"edited after import");
        assert_eq!(std::fs::read_dir(daily.join("backups")).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignore_choices_merge_and_keep_the_version_seen_by_the_user() {
        let root = temp_root("ignore-merge");
        let a = ExternalCopyChoice {
            root: root.clone(),
            directory: root.join("a"),
            modified: 10,
            digest: None,
        };
        let b = ExternalCopyChoice {
            root: root.clone(),
            directory: root.join("b"),
            modified: 20,
            digest: None,
        };
        assert!(read_copy_choices(&root).unwrap().is_empty());
        a.save().unwrap();
        b.save().unwrap();
        // 旧窗口重试写入同一来源的处理记录。
        ExternalCopyChoice {
            modified: 9,
            ..a.clone()
        }
        .save()
        .unwrap();
        let ignored = read_copy_choices(&root).unwrap();
        let copies = vec![
            ("a".into(), a.directory.clone(), 10),
            ("b".into(), b.directory.clone(), 20),
        ];
        assert!(newer_copies(copies, None, &ignored).next().is_none());
        assert!(
            newer_copies(vec![("a".into(), a.directory, 11)], None, &ignored)
                .next()
                .is_some()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_ignore_records_are_reported_and_preserved() {
        let root = temp_root("ignore-invalid");
        let device = root.join("device");
        let path = copy_choices_path(&root);
        let choice = ExternalCopyChoice {
            root: root.clone(),
            directory: root.join("copy"),
            modified: 10,
            digest: None,
        };
        std::fs::write(&device, "占用目录名").unwrap();
        assert!(choice.save().is_err());
        assert_eq!(std::fs::read_to_string(&device).unwrap(), "占用目录名");
        std::fs::remove_file(&device).unwrap();
        std::fs::create_dir(&device).unwrap();
        std::fs::write(&path, b"{").unwrap();
        assert!(read_copy_choices(&root).is_err());
        assert!(choice.save().is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn retry_after_sharing_violation_preserves_other_choices() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("ignore-locked");
        let choice = ExternalCopyChoice {
            root: root.clone(),
            directory: root.join("copy"),
            modified: 10,
            digest: None,
        };
        let path = copy_choices_path(&root);
        let device = path.parent().unwrap();
        std::fs::create_dir(device).unwrap();
        std::fs::write(&path, br#"{"other":20}"#).unwrap();
        let hold_for_read = || {
            std::fs::File::options()
                .read(true)
                .share_mode(1)
                .open(&path)
                .unwrap()
        };
        let lock = hold_for_read();
        assert!(choice.save().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"other":20}"#);
        assert_eq!(std::fs::read_dir(device).unwrap().count(), 1);
        drop(lock);
        choice.save().unwrap();
        let ignored = read_copy_choices(&root).unwrap();
        assert_eq!(ignored.get("other"), Some(&20));
        assert_eq!(
            ignored.get(&normalize(&choice.directory).to_ascii_lowercase()),
            Some(&10)
        );
        let lock = hold_for_read();
        choice.save().unwrap();
        drop(lock);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_newer_unignored_copies_are_offered() {
        let a = (
            String::from("A"),
            PathBuf::from(r"C:\L\Packages\A\LocalCache\Local\OmniTrigger"),
            200,
        );
        let b = (
            String::from("B"),
            PathBuf::from(r"C:\L\Packages\B\LocalCache\Local\OmniTrigger"),
            300,
        );
        let none = BTreeMap::new();
        assert_eq!(
            newer_copies(vec![a.clone(), b.clone()], Some(100), &none)
                .next()
                .unwrap()
                .0,
            "B"
        );
        assert_eq!(
            newer_copies(vec![a.clone(), b.clone()], Some(250), &none)
                .next()
                .unwrap()
                .0,
            "B"
        );
        assert!(newer_copies(vec![a.clone(), b.clone()], Some(300), &none)
            .next()
            .is_none());
        assert_eq!(
            newer_copies(vec![a.clone()], None, &none).next().unwrap().0,
            "A"
        );
        let mut ignored = BTreeMap::new();
        ignored.insert(normalize(&b.1).to_ascii_lowercase(), 300);
        assert_eq!(
            newer_copies(vec![a.clone(), b.clone()], Some(100), &ignored)
                .next()
                .unwrap()
                .0,
            "A"
        );
        ignored.insert(normalize(&b.1).to_ascii_lowercase(), 250);
        assert_eq!(
            newer_copies(vec![a, b], Some(100), &ignored)
                .next()
                .unwrap()
                .0,
            "B"
        );
    }

    #[test]
    fn shortcut_recovers_all_original_profiles_only_when_the_catalog_is_missing() {
        let root = temp_root("recover-catalog");
        let other = create_profile(
            &root,
            "other",
            &Seed::Copy(DEFAULT_ID.into()),
            Some("轮盘测试"),
        )
        .unwrap();
        let testing = testing_workspace(&root, false).unwrap();
        let config = profile_dir(&root, &testing.id).join("bindings.json");
        std::fs::write(&config, b"test bindings").unwrap();
        let path = catalog_path(&root);
        std::fs::remove_file(&path).unwrap();
        let archive = root.join("profiles/old-backup");
        std::fs::create_dir(&archive).unwrap();
        std::fs::copy(
            profile_dir(&root, &testing.id).join("profile.json"),
            archive.join("profile.json"),
        )
        .unwrap();
        let recovered = read_catalog(&root).unwrap();
        assert_eq!(recovered.profiles.len(), 2);
        assert_eq!(recovered.find("other"), Some(&other));
        assert_eq!(recovered.find(TEST_ALIAS), Some(&testing));
        assert!(!path.exists());
        assert_eq!(testing_workspace(&root, false).unwrap(), testing);
        assert_eq!(read_catalog(&root).unwrap(), recovered);
        assert!(path.is_file());
        assert_eq!(std::fs::read(&config).unwrap(), b"test bindings");

        write_json(
            &path,
            &Catalog {
                version: CATALOG_VERSION,
                profiles: vec![testing.clone()],
            },
        )
        .unwrap();
        assert!(read_catalog(&root).unwrap().find("other").is_none());
        std::fs::write(&path, "{").unwrap();
        assert!(testing_workspace(&root, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        std::fs::remove_file(&path).unwrap();
        let mut duplicate = other.clone();
        duplicate.alias = TEST_ALIAS.into();
        write_json(
            &profile_dir(&root, &other.id).join("profile.json"),
            &duplicate,
        )
        .unwrap();
        assert!(testing_workspace(&root, false)
            .unwrap_err()
            .contains("重复"));
        assert!(!path.exists());
        assert_eq!(std::fs::read(&config).unwrap(), b"test bindings");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ambiguous_saved_catalog_keeps_both_profiles_edits_on_reset() {
        let root = temp_root("ambiguous-catalog");
        let first = create_profile(&root, "work", &Seed::Empty, None).unwrap();
        let second = create_profile(&root, "review", &Seed::Empty, None).unwrap();
        let paths =
            [&first, &second].map(|entry| profile_dir(&root, &entry.id).join("wheels.json"));
        for (path, value) in paths.iter().zip(["work wheels", "review wheels"]) {
            std::fs::write(path, value).unwrap();
        }
        let path = catalog_path(&root);
        let mut catalog = read_catalog(&root).unwrap();
        for (alias, id, key) in [
            (&first.alias, &second.id, &first.alias),
            (&first.id, &second.id, &first.id),
            (&second.alias, &first.id, &first.id),
        ] {
            catalog.profiles[1].alias.clone_from(alias);
            catalog.profiles[1].id.clone_from(id);
            write_json(&path, &catalog).unwrap();
            let original = std::fs::read(&path).unwrap();
            let error = reset_profile(&root, key).unwrap_err().response();
            assert!(error.contains("配置档标识或别名重复") && error.contains(key));
            assert_eq!(std::fs::read(&path).unwrap(), original);
            assert_eq!(std::fs::read(&paths[0]).unwrap(), b"work wheels");
            assert_eq!(std::fs::read(&paths[1]).unwrap(), b"review wheels");
            assert!(!root.join("backups/profile-reset").exists());
        }
        catalog.profiles[1] = second;
        write_json(&path, &catalog).unwrap();
        let backup = reset_profile(&root, "review").unwrap().backup.unwrap();
        assert_eq!(
            std::fs::read(backup.join("wheels.json")).unwrap(),
            b"review wheels"
        );
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"work wheels");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copying_from_a_fixture_leaves_no_lock_files_and_detects_the_first_writer() {
        let root = temp_root("fixture-config-locks");
        let destination = root.join("copy");
        copy_transferable_data(&root, &destination, DataCopy::FixtureOrImport).unwrap();
        for (name, kind) in [("bindings.json", "热键"), ("wheels.json", "轮盘")] {
            let path = root.join(name);
            let first_copy = crate::settings::ConfigReadGuard::for_copy(&path, kind).unwrap();
            assert!(!root.join(format!("{name}.lock")).exists());
            first_copy.verify().unwrap();
            drop(crate::settings::lock_config(&path, kind).unwrap());
            assert!(first_copy.verify().unwrap_err().contains(kind));

            let reader = crate::settings::ConfigReadGuard::for_copy(&path, kind).unwrap();
            let other_reader = crate::settings::ConfigReadGuard::for_copy(&path, kind).unwrap();
            drop(reader);
            assert!(crate::settings::lock_config(&path, kind).is_err());
            other_reader.verify().unwrap();
            drop(other_reader);
            drop(crate::settings::lock_config(&path, kind).unwrap());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copying_and_resetting_a_profile_require_one_saved_binding_and_wheel_snapshot() {
        let root = temp_root("copy-while-saving");
        let config = root.join("bindings.json");
        let wheels = root.join("wheels.json");
        let mut bindings: serde_json::Value =
            serde_json::from_str(include_str!("../../../examples/literal-text.json")).unwrap();
        bindings["version"] = 24.into();
        bindings["bindings"][0]["action"] =
            serde_json::json!({"kind":"show_wheel","wheel_id":"work"});
        let layout = serde_json::json!({"version":6,"wheels":[{"id":"work","name":"测试轮盘","slots":[
            {"label":"动作","action":{"kind":"notification"}}
        ]}]});
        std::fs::write(&config, bindings.to_string()).unwrap();
        std::fs::write(&wheels, layout.to_string()).unwrap();
        for (path, kind) in [(&config, "热键"), (&wheels, "轮盘")] {
            let _saving = crate::settings::lock_config(path, kind).unwrap();
            let error = daily_test_copy(&root).unwrap_err();
            assert!(error.contains(kind), "{error}");
            assert!(read_catalog(&root).unwrap().profiles.is_empty());
        }
        let copy = daily_test_copy(&root).unwrap();
        let child = profile_dir(&root, &copy.id);
        let snapshot = crate::wheels::Wheels::default()
            .reload_with_bindings(&child.join("bindings.json"), false)
            .unwrap();
        let refs = crate::settings::wheel_references(&snapshot.bindings).collect::<Vec<_>>();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].1, snapshot.wheels.wheels[0].id);

        let local_edit = child.join("wheels.json");
        std::fs::write(&local_edit, b"test edit").unwrap();
        let saving = crate::settings::lock_config(&wheels, "轮盘").unwrap();
        assert!(reset_profile(&root, &copy.alias).is_err());
        assert_eq!(std::fs::read(&local_edit).unwrap(), b"test edit");
        drop(saving);
        let backup = reset_profile(&root, &copy.alias).unwrap().backup;
        assert_eq!(
            std::fs::read(backup.unwrap().join("wheels.json")).unwrap(),
            b"test edit"
        );
        assert_eq!(
            std::fs::read(&local_edit).unwrap(),
            std::fs::read(wheels).unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restore_settings_selects_history_from_the_open_profile_and_validates_before_publication() {
        let root = temp_root("settings-backup-copy");
        let source = create_profile(&root, "notes", &Seed::Copy(DEFAULT_ID.into()), None).unwrap();
        let config = profile_dir(&root, &source.id).join("bindings.json");
        std::fs::write(&config, r#"{"version":24,"bindings":[]}"#).unwrap();
        let raw = "\u{feff}{\"version\":24,\r\n\"bindings\":[]}\r\n";
        let backup = config
            .parent()
            .unwrap()
            .join("backups/edits/bindings.json/edit-0000000000000001.json");
        std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
        std::fs::write(&backup, raw).unwrap();
        let versions = crate::settings::edit_versions(&config, "bindings.json").unwrap();
        assert_eq!(versions.iter().map(|v| v.0).collect::<Vec<_>>(), [1]);
        assert!(crate::settings::edit_versions(&config, "wheels.json")
            .unwrap()
            .is_empty());
        let alias = new_restore_alias();
        std::fs::write(&backup, "bad").unwrap();
        assert!(create_backup_copy(&config, &alias, Some(1), None).is_err());
        let mut archived = serde_json::from_str::<serde_json::Value>(include_str!(
            "../../../examples/literal-text.json"
        ))
        .unwrap();
        archived["version"] = 24.into();
        archived["bindings"][0]["action"] =
            serde_json::json!({"kind":"show_wheel","wheel_id":"archived-wheel"});
        std::fs::write(&backup, archived.to_string()).unwrap();
        let incompatible = create_backup_copy(&config, &alias, Some(1), None).unwrap_err();
        assert!(incompatible.contains("archived-wheel"), "{incompatible}");
        assert!(read_catalog(&root).unwrap().find(&alias).is_none());
        std::fs::write(&backup, raw).unwrap();
        let created = create_backup_copy(&config, &alias, Some(1), None).unwrap();
        assert_eq!(
            saved_backup_copies(&config).unwrap().items[0].alias,
            created.alias
        );
        let catalog = read_catalog(&root).unwrap();
        let entry = catalog.find(&created.alias).unwrap();
        assert_eq!(entry.seed, format!("backup:{}:1:current", source.id));
        let copy = profile_dir(&root, &entry.id);
        assert_eq!(
            std::fs::read(copy.join("bindings.json")).unwrap(),
            raw.as_bytes()
        );
        assert!(!copy.join("backups/edits").exists());
        assert_eq!(std::fs::read(&backup).unwrap(), raw.as_bytes());
        assert_eq!(
            std::fs::read(&config).unwrap(),
            br#"{"version":24,"bindings":[]}"#
        );
        let inherited = copied_profile_sources(&copy.join("bindings.json"));
        assert_eq!(inherited.len(), 2);
        assert_eq!(
            inherited[0].canonicalize().unwrap(),
            config.parent().unwrap().canonicalize().unwrap()
        );
        assert_eq!(
            inherited[1].canonicalize().unwrap(),
            root.canonicalize().unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn backup_seed_accepts_only_revisions_or_current_and_requires_a_backup() {
        for seed in [
            "backup:default:current:8",
            "backup:test-1:1:current",
            "backup:t1234:2:3",
        ] {
            assert_eq!(Seed::parse(seed).unwrap().record(), seed);
        }
        for seed in [
            "backup:default:current:current",
            "backup:default:0:8",
            "backup:default:1",
            "backup:../other:1:2",
            "backup::1:current",
            "backup:default:+1:2",
            "backup:x:2:18446744073709551616",
            "backup:x:1:2:3",
        ] {
            assert!(Seed::parse(seed).is_err(), "{seed}");
        }
    }

    #[test]
    fn settings_copy_keeps_user_named_copies_separate_even_after_reset() {
        let root = temp_root("settings-user-copies");
        let seed = Seed::Copy(DEFAULT_ID.into());
        let custom = create_profile(&root, "daily-copy", &seed, Some("轮盘实验")).unwrap();
        let same_name = create_profile(&root, "daily-copy-2", &seed, Some("日常配置副本")).unwrap();
        reset_profile(&root, &same_name.alias).unwrap();
        for entry in [&custom, &same_name] {
            std::fs::write(
                profile_dir(&root, &entry.id).join("wheels.json"),
                &entry.alias,
            )
            .unwrap();
        }
        std::fs::write(root.join("wheels.json"), "daily wheels").unwrap();

        let settings = daily_test_copy(&root).unwrap();
        assert_eq!(settings.alias, "daily-copy-3");
        assert_eq!(
            std::fs::read(profile_dir(&root, &settings.id).join("wheels.json")).unwrap(),
            b"daily wheels"
        );
        std::fs::remove_file(catalog_path(&root)).unwrap();
        assert_eq!(daily_test_copy(&root).unwrap(), settings);
        // 恢复一个没有来源标记的旧同名档，已经确认属于设置的副本仍然优先。
        let marker = profile_dir(&root, &same_name.id).with_extension("copy-origin.json");
        std::fs::remove_file(&marker).unwrap();
        assert_eq!(daily_test_copy(&root).unwrap(), settings);
        std::fs::write(&marker, "broken").unwrap();
        assert_eq!(daily_test_copy(&root).unwrap(), settings);
        let owned = profile_dir(&root, &settings.id).with_extension("copy-origin.json");
        std::fs::write(&owned, "broken").unwrap();
        assert!(daily_test_copy(&root).unwrap_err().contains("格式有误"));
        assert_eq!(read_catalog(&root).unwrap().profiles.len(), 3);
        for entry in [&custom, &same_name] {
            assert_eq!(
                std::fs::read_to_string(profile_dir(&root, &entry.id).join("wheels.json")).unwrap(),
                entry.alias
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_copy_reopens_legacy_numbered_copy_across_alias_gaps() {
        let root = temp_root("settings-legacy-gap");
        // 旧版的副本只在登记表和档内身份文件里记录别名、显示名和种子。
        let legacy = Entry {
            id: new_id(),
            alias: "daily-copy-7".into(),
            kind: "test".into(),
            name: "日常配置副本".into(),
            seed: "copy:default".into(),
            created_ms: 1,
        };
        let dir = profile_dir(&root, &legacy.id);
        std::fs::create_dir_all(&dir).unwrap();
        write_json(&dir.join("profile.json"), &legacy).unwrap();
        std::fs::write(dir.join("bindings.json"), "edited legacy hotkeys").unwrap();

        assert_eq!(daily_test_copy(&root).unwrap(), legacy);
        assert_eq!(read_catalog(&root).unwrap().profiles, [legacy]);
        assert_eq!(
            std::fs::read(dir.join("bindings.json")).unwrap(),
            b"edited legacy hotkeys"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_test_copy_reuses_edits_and_preserves_existing_workspaces() {
        let root = temp_root("settings-copy");
        let testing = testing_workspace(&root, false).unwrap();
        let occupied = create_profile(&root, "daily-copy", &Seed::Empty, None).unwrap();
        let file = |entry: &Entry| profile_dir(&root, &entry.id).join("bindings.json");
        std::fs::write(file(&testing), "testing").unwrap();
        std::fs::write(file(&occupied), "existing").unwrap();
        std::fs::write(root.join("bindings.json"), "daily").unwrap();
        std::fs::write(root.join("clipboard-history.json"), "personal history").unwrap();
        let copy = std::thread::scope(|scope| {
            let first = scope.spawn(|| daily_test_copy(&root).unwrap());
            let second = daily_test_copy(&root).unwrap();
            assert_eq!(first.join().unwrap(), second);
            second
        });
        assert_eq!(copy.alias, "daily-copy-2");
        assert_eq!(std::fs::read(file(&copy)).unwrap(), b"daily");
        assert!(!profile_dir(&root, &copy.id)
            .join("clipboard-history.json")
            .exists());
        std::fs::write(file(&copy), "edited").unwrap();
        std::fs::remove_file(catalog_path(&root)).unwrap();
        assert_eq!(daily_test_copy(&root).unwrap(), copy);
        assert!(catalog_path(&root).is_file());
        assert_eq!(std::fs::read(file(&copy)).unwrap(), b"edited");
        assert_eq!(std::fs::read(file(&occupied)).unwrap(), b"existing");
        assert_eq!(std::fs::read(file(&testing)).unwrap(), b"testing");
        assert_eq!(std::fs::read(root.join("bindings.json")).unwrap(), b"daily");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_checks_and_recovers_its_registered_test_copy_before_launch() {
        let root = temp_root("settings-missing-copy");
        let entry = daily_test_copy(&root).unwrap();
        let directory = profile_dir(&root, &entry.id);
        std::fs::write(directory.join("wheels.json"), "edited wheels").unwrap();
        let backups = root.join("backups/profile-reset");
        let tag = format!("{}-12-{}", entry.id, new_id());
        let backup = backups.join(&tag);
        let staging = backups.join(format!(".{tag}.tmp"));
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::rename(&directory, &backup).unwrap();

        let error = daily_test_copy(&root).unwrap_err();
        assert!(error.contains(&entry.alias) && error.contains("目录缺失"));
        assert!(!directory.exists());
        assert_eq!(read_catalog(&root).unwrap().profiles.len(), 1);

        std::fs::create_dir(&staging).unwrap();
        std::fs::copy(backup.join("profile.json"), staging.join("profile.json")).unwrap();
        assert_eq!(daily_test_copy(&root).unwrap(), entry);
        assert_eq!(
            std::fs::read(directory.join("wheels.json")).unwrap(),
            b"edited wheels"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shortcut_reuses_one_isolated_test_profile_even_on_concurrent_first_launch() {
        let root = temp_root("testing-shortcut");
        std::fs::write(root.join("bindings.json"), "daily").unwrap();
        let ids = std::thread::scope(|scope| {
            let first = scope.spawn(|| testing_workspace(&root, false).unwrap().id);
            let second = testing_workspace(&root, false).unwrap().id;
            (first.join().unwrap(), second)
        });
        assert_eq!(ids.0, ids.1);
        let config = profile_dir(&root, &ids.0).join("bindings.json");
        assert!(!config.exists());
        std::fs::write(&config, "test").unwrap();
        assert_eq!(testing_workspace(&root, false).unwrap().id, ids.0);
        assert_eq!(std::fs::read_to_string(config).unwrap(), "test");
        assert_eq!(
            std::fs::read_to_string(root.join("bindings.json")).unwrap(),
            "daily"
        );
        let parsed = take_arguments(&mut args(&["--test-workspace"])).unwrap();
        assert_eq!(parsed.profile.as_deref(), Some(TEST_ALIAS));
        assert!(!parsed.listen);
        assert!(take_arguments(&mut args(&["--test-workspace", "--profile", "default"])).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shortcut_reopens_a_saved_test_profile_while_the_catalog_is_locked() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let expected = testing_workspace(root, false).unwrap();
        let lock = lock_catalog(root).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let result = std::thread::scope(|scope| {
            scope.spawn(move || {
                send.send(testing_workspace(root, false)).unwrap();
            });
            let result = receive.recv_timeout(std::time::Duration::from_secs(8));
            drop(lock);
            result
        });
        assert_eq!(
            result.expect("已有测试档不应等待其他档的登记写入").unwrap(),
            expected
        );
    }

    #[test]
    fn nested_test_workspaces_hold_each_registered_directory_and_restore_the_parent_first() {
        let root = temp_root("nested-profile-use");
        let outer = create_profile(&root, "parent", &Seed::Empty, None).unwrap();
        let parent = profile_dir(&root, &outer.id);
        let inner = create_profile(&parent, "child", &Seed::Empty, None).unwrap();
        let child = profile_dir(&parent, &inner.id);
        for daily in [
            root.join("bindings.json"),
            root.join("profiles/unregistered/bindings.json"),
        ] {
            let (profile, guards) = prepare_root_access(&daily, RootAccess::Tray).unwrap();
            assert_eq!(profile, Startup::daily());
            assert!(guards.is_empty());
        }
        let config = child.join("alternate.json");
        let history = crate::clipboard_history_store::FILE_NAME;
        std::fs::write(child.join(history), b"child record").unwrap();
        std::fs::write(parent.join(history), b"parent record").unwrap();
        let backup_root = root.join("backups/profile-reset");
        let tag = format!("{}-123-{}", outer.id, new_id());
        let stage = backup_root.join(format!(".{tag}.tmp"));
        let saved = backup_root.join(tag);
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::copy(parent.join("profile.json"), stage.join("profile.json")).unwrap();
        std::fs::rename(&parent, &saved).unwrap();
        assert!(prepare_root_access(&config, RootAccess::Inspect).is_err());
        assert!(!parent.exists());
        for nested in [&config, &parent.join("scratch/bindings.json")] {
            assert!(matches!(
                prepare_root_access(nested, RootAccess::Tray),
                Err(ProfileCommandError::TestInTray)
            ));
            assert!(!parent.exists() && !parent.with_extension("window.lock").exists());
        }
        let (profile, guards) = prepare_root_access(&config, RootAccess::Open).unwrap();
        assert_eq!(profile.test_name.as_deref(), Some("child"));
        assert_eq!(guards.len(), 2);
        assert!(matches!(
            reset_profile(&root, "parent"),
            Err(ProfileCommandError::InUse(_))
        ));
        assert!(matches!(
            reset_profile(&parent, "child"),
            Err(ProfileCommandError::InUse(_))
        ));
        assert_eq!(std::fs::read(child.join(history)).unwrap(), b"child record");
        drop(guards);
        let backup = reset_profile(&parent, "child").unwrap().backup;
        assert_eq!(
            std::fs::read(backup.unwrap().join(history)).unwrap(),
            b"child record"
        );
        assert_eq!(
            std::fs::read(parent.join(history)).unwrap(),
            b"parent record"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn config_below_a_test_profile_inherits_the_nearest_registered_identity() {
        let root = temp_root("test-subdirectory-identity");
        let outer = create_profile(&root, "outer", &Seed::Empty, None).unwrap();
        let parent = profile_dir(&root, &outer.id);
        let inner = create_profile(&parent, "inner", &Seed::Empty, None).unwrap();
        let child = profile_dir(&parent, &inner.id);

        for (directory, owner, lock_count) in [
            (parent.join("scenario"), &outer, 1),
            (child.join("scenario"), &inner, 2),
            (child.join("profiles/unregistered"), &inner, 2),
        ] {
            let config = directory.join("bindings.json");
            let expected = Startup::for_entry(owner, true);
            let (inspected, guards) = prepare_root_access(&config, RootAccess::Inspect).unwrap();
            assert_eq!(inspected, expected);
            drop(guards);
            let (opened, guards) = prepare_root_access(&config, RootAccess::Open).unwrap();
            assert_eq!(opened, expected);
            assert_eq!(guards.len(), lock_count);
            assert!(!directory.exists());
        }
        let (plain, guards) =
            prepare_root_access(&root.join("scenario/bindings.json"), RootAccess::Open).unwrap();
        assert_eq!(plain, Startup::daily());
        assert!(guards.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_config_recognizes_test_action_data_without_changing_launch_mode() {
        let root = temp_root("explicit-action-identity");
        let entry = create_profile(&root, "scene-test", &Seed::Empty, Some("动作测试")).unwrap();
        let directory = profile_dir(&root, &entry.id);
        let config = directory.join("alternate.json");
        assert!(!config.exists());
        let mut arguments = args(&["--config", config.to_str().unwrap(), "--settings"]);
        let original = arguments.clone();
        let (explicit, guard) = startup(&mut arguments);
        assert_eq!(guard.len(), 1);
        drop(guard);
        assert_eq!(arguments, original);
        assert!(explicit.test_data && explicit.listen);
        assert_eq!(explicit.test_name.as_deref(), Some("动作测试"));
        assert_eq!(
            explicit.window_title("OmniTrigger"),
            "OmniTrigger — 测试：动作测试"
        );
        assert!(registered_test_profile(&root.join("bindings.json"))
            .unwrap()
            .is_none());
        assert!(
            registered_test_profile(&directory.join("nested/unknown.json"))
                .unwrap()
                .is_none()
        );

        let alias_dir = profile_dir(&root, &entry.alias);
        std::fs::create_dir(&alias_dir).unwrap();
        std::fs::copy(
            directory.join("profile.json"),
            alias_dir.join("profile.json"),
        )
        .unwrap();
        assert!(registered_test_profile(&alias_dir.join("bindings.json"))
            .unwrap()
            .is_none());
        for listen in [false, true] {
            let selected = Startup::for_entry(&entry, listen);
            assert!(selected.test_data);
            assert_eq!(selected.listen, listen);
            assert_eq!(selected.test_name.as_deref(), Some("动作测试"));
        }

        std::fs::write(catalog_path(&root), "{").unwrap();
        assert_eq!(startup(&mut arguments).0, explicit);
        assert!(registered_test_profile(&alias_dir.join("bindings.json"))
            .unwrap()
            .is_none());
        std::fs::remove_file(catalog_path(&root)).unwrap();
        assert_eq!(registered_test_profile(&config).unwrap(), Some(entry));
        std::fs::write(directory.join("profile.json"), "broken").unwrap();
        assert_eq!(startup(&mut arguments).0, Startup::daily());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn flag_and_env_roots_share_the_explicit_config_identity() {
        let root = temp_root("root-action-identity");
        let test = create_profile(&root, "testing-root", &Seed::Empty, None).unwrap();
        let directory = profile_dir(&root, &test.id);
        for (flag, env) in [
            (directory.to_str(), None),
            (None, Some(directory.as_os_str().to_owned())),
        ] {
            let (resolved, source) = resolve_root(flag, env, None).unwrap();
            assert_ne!(source, RootSource::Default);
            let startup = Startup::for_config(&resolved.join("bindings.json")).unwrap();
            assert!(startup.test_data && startup.listen);
            assert_eq!(startup.test_name.as_deref(), Some(test.name.as_str()));
        }
        assert_eq!(
            Startup::for_config(&root.join("bindings.json")).unwrap(),
            Startup::daily()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn startup_title_marks_test_data() {
        let test = Startup {
            test_name: Some("浏览视图".into()),
            test_data: true,
            listen: false,
            ..Startup::daily()
        };
        assert_eq!(
            test.window_title("OmniTrigger"),
            "OmniTrigger — 测试：浏览视图"
        );
        assert_eq!(Startup::daily().window_title("OmniTrigger"), "OmniTrigger");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "在 Windows 安装验收机验证测试副本的搜索窗口与焦点"]
    fn copied_search_focuses_only_the_test_history() {
        let scratch = crate::wheels::tests::Scratch::new();
        let config = scratch.bindings();
        let root = config.parent().unwrap();
        let binding = serde_json::json!({"version":7, "bindings":[{
            "id":65, "held":[{"kind":"key","value":32}],
            "activation":{"kind":"press","value":{"kind":"key","value":70}},
            "enabled":true,"message":"测试聚合搜索","action":{
                "kind":"command","program":root.join("eaclip-cli.exe"),
                "args":["search-toggle","--host",root.join("cliphost-gpui.exe"),"--json"]
            }
        }]});
        let saved = serde_json::to_vec(&binding).unwrap();
        std::fs::write(&config, &saved).unwrap();
        let history = |text: &str| {
            serde_json::to_vec(&serde_json::json!({
            "version":1,"lastId":"1","revision":"1","items":[{"id":"1","text":text,"createdAt":"1"}]
        })).unwrap()
        };
        let daily_history = root.join(crate::clipboard_history_store::FILE_NAME);
        let daily_bytes = history("daily-only");
        std::fs::write(&daily_history, &daily_bytes).unwrap();
        let copy = daily_test_copy(root).unwrap();
        let dir = profile_dir(root, &copy.id);
        let test_history = dir.join(crate::clipboard_history_store::FILE_NAME);
        let test_bytes = history("test-only");
        std::fs::write(&test_history, &test_bytes).unwrap();
        let (profile, _locks) = startup(&mut args(&[
            "--data-root",
            root.to_str().unwrap(),
            "--profile",
            &copy.id,
        ]));
        assert!(profile.test_data && !profile.listen);
        assert_eq!(crate::settings::path(), dir.join("bindings.json"));
        crate::clipboard_history_ui::keyboard_smoke::verify_profile_search(profile);
        assert_eq!(std::fs::read(daily_history).unwrap(), daily_bytes);
        assert_eq!(std::fs::read(test_history).unwrap(), test_bytes);
        for path in [config, dir.join("bindings.json")] {
            assert_eq!(std::fs::read(path).unwrap(), saved);
        }
    }
}
