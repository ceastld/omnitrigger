//! 版本检查优先统一 Cloudflare 清单；下载和安装需用户操作，耗时工作均在后台执行。
use alinko_updater::{desktop, Manifest as ApiManifest, Product, CHECK_INTERVAL};
use semver::Version;
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PRODUCT: Product = Product::OmniTrigger;

#[derive(Default)]
pub(super) struct CheckSchedule {
    next: Option<Instant>,
}
impl CheckSchedule {
    pub fn claim_due(&mut self, now: Instant, ready: bool) -> bool {
        if !ready || self.next.is_some_and(|next| now < next) {
            return false;
        }
        self.checked_at(now);
        true
    }
    pub fn checked_at(&mut self, now: Instant) {
        self.next = Some(now + CHECK_INTERVAL);
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    draft: bool,
    assets: Vec<Asset>,
    #[serde(default)]
    sha256: Option<String>,
}

fn from_manifest(m: ApiManifest) -> Result<Release, String> {
    let version = PRODUCT.validate(&m).map_err(|e| e.to_string())?;
    let (tag_name, archive, sums) = PRODUCT
        .assets(&version.to_string())
        .map_err(|e| e.to_string())?;
    Ok(Release {
        tag_name,
        body: m.notes,
        draft: false,
        sha256: m.sha256,
        assets: vec![
            Asset {
                name: archive,
                browser_download_url: m.download_url,
                size: m.size.ok_or("缺少包大小")?,
                digest: None,
            },
            Asset {
                name: sums,
                browser_download_url: m.sha256_sums_url.ok_or("缺少摘要地址")?,
                size: 0,
                digest: None,
            },
        ],
    })
}

impl Release {
    fn manifest(&self) -> Result<ApiManifest, String> {
        let (archive, sums) = self.assets()?;
        let v = parse_version(&self.tag_name).ok_or("非法版本")?;
        Ok(ApiManifest {
            product: PRODUCT.id().into(),
            release: v.to_string(),
            version: if v.pre.is_empty() {
                format!("{v}.0")
            } else {
                v.to_string()
            },
            download_url: archive.browser_download_url.clone(),
            sha256_sums_url: Some(sums.browser_download_url.clone()),
            sha256_url: None,
            sha256: Some(self.archive_hash()?.into()),
            size: Some(archive.size),
            notes: self.body.clone(),
        })
    }

    fn assets(&self) -> Result<(&Asset, &Asset), String> {
        let version = parse_version(&self.tag_name).ok_or("发布版本无效。")?;
        let archive_name = format!("OmniTrigger-{version}-windows-x86_64.zip");
        let find = |name: &str, limit| {
            let mut matches = self.assets.iter().filter(|asset| asset.name == name);
            let asset = matches.next().ok_or("发布包尚未准备完整，请稍后重试。")?;
            let expected = format!(
                "https://github.com/ceastld/omnitrigger/releases/download/{}/{name}",
                self.tag_name
            );
            if matches.next().is_some()
                || asset.browser_download_url != expected
                || (asset.size == 0 && name != "SHA256SUMS.txt")
                || asset.size > limit
            {
                return Err("发布资产的地址、大小或名称无效。".to_string());
            }
            Ok(asset)
        };
        Ok((
            find(&archive_name, 512 * 1024 * 1024)?,
            find("SHA256SUMS.txt", 64 * 1024)?,
        ))
    }

    fn archive_hash(&self) -> Result<&str, String> {
        let archive = self.assets()?.0;
        let hash = self
            .sha256
            .as_deref()
            .or_else(|| archive.digest.as_deref()?.strip_prefix("sha256:"))
            .ok_or("发行包缺少 SHA-256 摘要。")?;
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("发行包 SHA-256 摘要无效。".into());
        }
        Ok(hash)
    }
}

fn parse_version(tag: &str) -> Option<Version> {
    // 不接受可编码路径的标签；资产 URL 必须与仓库现有打包约定完全一致。
    let version = tag.strip_prefix('v')?;
    if !version
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
    {
        return None;
    }
    Version::parse(version).ok()
}

fn select_release(releases: Vec<Release>, current: &str) -> Result<Option<Release>, String> {
    let current = Version::parse(current).map_err(|e| format!("当前版本无效：{e}"))?;
    let mut newest = releases
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| parse_version(&release.tag_name).map(|version| (version, release)))
        .filter(|(version, _)| version > &current)
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, release)| release);
    if let Some(release) = &mut newest {
        release.sha256 = Some(release.archive_hash()?.to_owned());
    }
    Ok(newest)
}

#[derive(Debug)]
pub enum Event {
    Progress(String),
    Checked(Option<Release>),
    Restart(RestartPermit),
    Failed(String),
}

#[derive(Debug)]
pub struct RestartPermit(desktop::Permit);
impl RestartPermit {
    pub fn authorize(self, tray: bool) -> Result<(), String> {
        self.0.authorize(tray).map_err(|e| e.to_string())
    }
}

pub enum Operation {
    Check,
    Install(Release),
}

enum Response {
    Releases(Vec<Release>),
    Manifest(ApiManifest),
}

fn checked_response(response: Response, current: &str) -> Result<Option<Release>, String> {
    match response {
        Response::Manifest(manifest) => select_release(vec![from_manifest(manifest)?], current),
        Response::Releases(releases) => select_release(releases, current),
    }
}

fn with_fallback(
    primary: impl FnOnce() -> Result<Option<Release>, String>,
    fallback: impl FnOnce() -> Result<Option<Release>, String>,
) -> Result<Option<Release>, String> {
    primary().or_else(|primary_error| {
        fallback().map_err(|fallback_error| {
            format!("版本 API：{primary_error}；GitHub 回退：{fallback_error}")
        })
    })
}

pub fn start(operation: Operation, config: PathBuf) -> Result<Receiver<Event>, String> {
    let (sender, receiver) = mpsc::sync_channel(128);
    thread::Builder::new()
        .name("omnitrigger-update".into())
        .spawn(move || {
            if let Err(error) = run(operation, &config, &sender) {
                let _ = sender.send(Event::Failed(error));
            }
        })
        .map_err(|e| format!("无法启动更新线程：{e}"))?;
    Ok(receiver)
}

fn plain_path(path: &Path) -> Result<(), String> {
    alinko_updater::transaction::plain(path).map_err(|e| e.to_string())
}

fn run(operation: Operation, config: &Path, sender: &SyncSender<Event>) -> Result<(), String> {
    match operation {
        Operation::Check => {
            let checked = with_fallback(
                || {
                    let data =
                        desktop::metadata(&PRODUCT.endpoint(), 65536).map_err(|e| e.to_string())?;
                    let manifest = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
                    checked_response(Response::Manifest(manifest), VERSION)
                },
                || {
                    let _ = sender
                        .try_send(Event::Progress("版本 API 暂不可用，正在检查备用源…".into()));
                    let data = desktop::metadata(
                        "https://api.github.com/repos/ceastld/omnitrigger/releases?per_page=100",
                        4 * 1024 * 1024,
                    )
                    .map_err(|e| e.to_string())?;
                    let releases = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
                    checked_response(Response::Releases(releases), VERSION)
                },
            )?;
            let _ = sender.send(Event::Checked(checked));
        }
        Operation::Install(release) => {
            let config = std::path::absolute(config).map_err(|e| e.to_string())?;
            let mut percent = 0;
            let permit = desktop::prepare(
                PRODUCT,
                &release.manifest()?,
                VERSION,
                Some(&config),
                |done, total| {
                    let next = done * 100 / total.unwrap_or(1).max(1);
                    if next > percent {
                        percent = next;
                        let msg = if next == 100 {
                            "正在校验并准备更新…".into()
                        } else {
                            format!("正在下载更新 {next}%")
                        };
                        if let Err(mpsc::TrySendError::Disconnected(_)) =
                            sender.try_send(Event::Progress(msg))
                        {
                            return Err(std::io::ErrorKind::Interrupted.into());
                        }
                    }
                    Ok(())
                },
            )
            .map_err(|e| e.to_string())?;
            let _ = sender.send(Event::Restart(RestartPermit(permit)));
        }
    }
    Ok(())
}

pub fn mark_healthy() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(path) = std::env::var_os("OMNITRIGGER_UPDATE_HEALTH") {
            std::env::remove_var("OMNITRIGGER_UPDATE_HEALTH");
            let path = PathBuf::from(path);
            if path.file_name().is_some_and(|name| name == "healthy") {
                // 短暂的文件占用不能阻塞主窗口和托盘消息。
                let worker = thread::Builder::new()
                    .name("update-health".into())
                    .spawn(move || {
                        if let Err(error) = publish_health(&path) {
                            eprintln!("写入更新启动回执失败：{error}");
                        }
                    });
                if let Err(error) = worker {
                    eprintln!("无法启动更新回执线程：{error}");
                }
            }
        }
    });
}

fn publish_health(path: &Path) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        plain_path(path)?;
        if !path.parent().is_some_and(Path::is_dir) {
            return Err("更新暂存目录已不存在。".into());
        }
        match crate::settings::atomic_write(path, VERSION.as_bytes()) {
            Ok(()) => return Ok(()),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[cfg(windows)]
    #[test]
    fn health_receipt_survives_a_temporary_file_lock() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = std::env::temp_dir().join(format!(
            "omni-health-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join("healthy");
        assert!(publish_health(&path).is_err());
        assert!(!root.exists());
        fs::create_dir(&root).unwrap();
        fs::write(&path, "previous").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        thread::scope(|scope| {
            let worker = scope.spawn(|| publish_health(&path));
            thread::sleep(Duration::from_millis(250));
            assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
            drop(held);
            worker.join().unwrap().unwrap();
        });
        assert_eq!(fs::read_to_string(&path).unwrap(), VERSION);
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }

    fn release(tag: &str) -> Release {
        let mut release = Release {
            tag_name: tag.into(),
            body: None,
            draft: false,
            assets: vec![],
            sha256: Some("a".repeat(64)),
        };
        for name in [
            format!("OmniTrigger-{}-windows-x86_64.zip", &tag[1..]),
            "SHA256SUMS.txt".into(),
        ] {
            release.assets.push(Asset {
                browser_download_url: format!(
                    "https://github.com/ceastld/omnitrigger/releases/download/{tag}/{name}"
                ),
                name,
                size: 100,
                digest: None,
            });
        }
        release
    }
    #[test]
    fn release_selection_uses_semver_and_includes_preview_channel() {
        let releases = vec![
            release("v0.9.0"),
            release("v0.10.0-beta.2"),
            release("v0.10.0-beta.10"),
        ];
        assert_eq!(
            select_release(releases, "0.9.0").unwrap().unwrap().tag_name,
            "v0.10.0-beta.10"
        );
        assert!(select_release(vec![release("v0.1.0")], "0.1.0")
            .unwrap()
            .is_none());
        assert!(select_release(vec![release("v0.1.0")], "0.2.0")
            .unwrap()
            .is_none());
        let mut draft = release("v9.0.0");
        draft.draft = true;
        assert!(select_release(vec![draft], "0.1.0").unwrap().is_none());
    }
    #[test]
    fn malformed_or_external_assets_cannot_be_installed() {
        let mut candidate = release("v0.2.0");
        candidate.assets[0].browser_download_url = "https://example.com/program.zip".into();
        assert!(select_release(vec![candidate], "0.1.0").is_err());
        let mut missing = release("v0.2.0");
        missing.assets.pop();
        assert!(select_release(vec![missing], "0.1.0").is_err());
        assert!(parse_version("v0.2.0/../x").is_none());
        assert!(parse_version("v0.2.0+metadata").is_none());
    }

    fn manifest(version: &str) -> ApiManifest {
        release(&format!("v{version}")).manifest().unwrap()
    }

    #[test]
    fn cloudflare_manifest_identity_versions_and_hash_are_validated_before_fallback() {
        for version in ["0.2.0", "0.2.0-beta.1"] {
            let release = from_manifest(manifest(version)).unwrap();
            assert_eq!(release.tag_name, format!("v{version}"));
            assert_eq!(release.archive_hash().unwrap(), "a".repeat(64));
        }
        for field in ["product", "version", "download", "checksum", "hash", "size"] {
            let mut bad = manifest("0.2.0");
            match field {
                "product" => bad.product = "eaclip".into(),
                "version" => bad.version = "0.3.0.0".into(),
                "download" => bad.download_url = "https://example.test/update.zip".into(),
                "checksum" => {
                    bad.sha256_sums_url = Some("https://example.test/SHA256SUMS.txt".into())
                }
                "hash" => bad.sha256 = Some("invalid".into()),
                _ => bad.size = Some(0),
            }
            assert!(from_manifest(bad).is_err(), "{field}");
        }
        let fallback_called = std::cell::Cell::new(false);
        assert!(with_fallback(
            || Ok(None),
            || {
                fallback_called.set(true);
                Err("不应访问备用源".into())
            }
        )
        .unwrap()
        .is_none());
        assert!(!fallback_called.get());
        let selected = with_fallback(
            || {
                checked_response(
                    Response::Manifest(ApiManifest {
                        product: "wrong".into(),
                        ..manifest("0.2.0")
                    }),
                    "0.1.0",
                )
            },
            || checked_response(Response::Releases(vec![release("v0.3.0")]), "0.1.0"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.tag_name, "v0.3.0");
        let error =
            with_fallback(|| Err("API 失败".into()), || Err("备用源失败".into())).unwrap_err();
        assert!(error.contains("API 失败") && error.contains("备用源失败"));
    }

    #[test]
    fn automatic_check_waits_for_readiness_and_coalesces_missed_intervals() {
        let start = Instant::now();
        let mut schedule = CheckSchedule::default();
        assert!(!schedule.claim_due(start, false));
        assert!(schedule.claim_due(start, true));
        assert!(!schedule.claim_due(start + CHECK_INTERVAL - Duration::from_secs(1), true));
        let resumed = start + CHECK_INTERVAL * 4;
        assert!(schedule.claim_due(resumed, true));
        assert!(!schedule.claim_due(resumed, true));
        schedule.checked_at(resumed + Duration::from_secs(10));
        assert!(!schedule.claim_due(resumed + CHECK_INTERVAL, true));
        assert!(schedule.claim_due(resumed + CHECK_INTERVAL + Duration::from_secs(10), true));
    }
}
