//! 使用 EaClip 官方版本源和原始便携包，仅管理标准程序目录，不读写用户数据库。
use super::{connect, root, running, stop_for_update, EXE};
use alinko_updater::{desktop, transaction, Manifest, Product};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::Path,
    time::Duration,
};

const INFO: &str = "build-info.json";
const META: [&str; 3] = [INFO, "SHA256SUMS.txt", "README.txt"];
const MAX_ZIP: u64 = 128 * 1024 * 1024;
const MAX_EXPANDED: u64 = 384 * 1024 * 1024;
const PRODUCT: Product = Product::EaClip;

#[derive(Debug)]
pub(crate) enum Operation {
    Enable,
    Check,
    Update(Version),
}
#[derive(Debug)]
pub(crate) enum Prepared {
    Ready(Version),
    Checked { current: Version, latest: Version },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Build {
    product: String,
    executable: String,
    version: String,
    architecture: String,
    renderer: String,
    profile: String,
    target: String,
    sha256: String,
    files: Vec<Payload>,
    #[serde(default)]
    local_deployment: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Payload {
    name: String,
    size_bytes: u64,
    sha256: String,
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        EXE | "eaclip-cli.exe"
            | "Start-ClipHostDiagnostics.cmd"
            | "Start-ClipHostDiagnostics.ps1"
            | "msvcp140.dll"
            | "msvcp140_1.dll"
            | "msvcp140_2.dll"
            | "msvcp140_atomic_wait.dll"
            | "msvcp140_codecvt_ids.dll"
            | "vcruntime140.dll"
            | "vcruntime140_1.dll"
            | "vcruntime140_threads.dll"
            | "vccorlib140.dll"
            | "concrt140.dll"
    )
}

fn plain(path: &Path) -> Result<(), String> {
    transaction::plain(path).map_err(|e| format!("EaClip 目录检查失败：{e}"))
}

fn file_size(path: &Path) -> Result<u64, String> {
    plain(path)?;
    path.symlink_metadata()
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .ok_or_else(|| "EaClip 程序文件缺失，请修复安装。".into())
}

impl Build {
    fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join(INFO);
        if file_size(&path)? > 64 * 1024 {
            return Err("EaClip 安装清单过大。".into());
        }
        let mut bytes = vec![];
        File::open(path)
            .and_then(|f| f.take(65537).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        let info: Self = crate::local_files::parse_config_json_bytes(&bytes)
            .map_err(|_| "EaClip 安装清单格式无效。")?;
        if info.product != "ClipHost Rust"
            || info.executable != EXE
            || info.architecture != "x64"
            || info.renderer != "gpui"
            || info.profile != "release"
            || info.target != "x86_64-pc-windows-msvc"
            || info.local_deployment
            || info.files.len() > 32
        {
            return Err("仅支持 EaClip 官方 Windows x64 发行包，已有目录未改动。".into());
        }
        let mut names = BTreeSet::new();
        let mut bytes = 0;
        for file in &info.files {
            if !allowed(&file.name)
                || !names.insert(file.name.as_str())
                || !alinko_updater::valid_hash(&file.sha256)
                || !(1..=MAX_EXPANDED).contains(&file.size_bytes)
                || (file.name == EXE && !info.sha256.eq_ignore_ascii_case(&file.sha256))
            {
                return Err("EaClip 文件清单存在未知、重复或无效条目。".into());
            }
            bytes += file.size_bytes;
        }
        if bytes > MAX_EXPANDED
            || ![EXE, "vcruntime140.dll", "msvcp140.dll"]
                .iter()
                .all(|name| names.contains(name))
        {
            return Err("EaClip 清单缺少运行文件或超出大小限制。".into());
        }
        info.version()?;
        Ok(info)
    }
    fn version(&self) -> Result<Version, String> {
        let value = if self.version.matches('.').count() == 3 {
            self.version
                .strip_suffix(".0")
                .ok_or("不支持的 EaClip 构建版本。")?
        } else {
            &self.version
        };
        PRODUCT.assets(value).map_err(|e| e.to_string())?;
        Version::parse(value).map_err(|e| e.to_string())
    }
    fn names(&self) -> BTreeSet<String> {
        self.files
            .iter()
            .map(|f| f.name.clone())
            .chain(META.map(String::from))
            .collect()
    }
    fn verify(&self, dir: &Path, hash: bool) -> Result<(), String> {
        for file in &self.files {
            let path = dir.join(&file.name);
            if file_size(&path)? != file.size_bytes {
                return Err("EaClip 运行文件大小不符。".into());
            }
            if hash {
                let mut digest = Sha256::new();
                let mut reader = File::open(&path)
                    .map_err(|e| e.to_string())?
                    .take(file.size_bytes + 1);
                let len = io::copy(&mut reader, &mut digest).map_err(|e| e.to_string())?;
                if len != file.size_bytes
                    || !format!("{:x}", digest.finalize()).eq_ignore_ascii_case(&file.sha256)
                {
                    return Err(format!("EaClip 文件校验失败：{}", file.name));
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn installed() -> Result<Version, String> {
    let dir = root()?;
    let info = Build::load(&dir)?;
    info.verify(&dir, false)?;
    info.version()
}
pub(super) fn verify_installed(dir: &Path) -> Result<Version, String> {
    let info = Build::load(dir)?;
    info.verify(dir, true)?;
    info.version()
}

fn validate_release(m: &Manifest) -> Result<Version, String> {
    let v = PRODUCT.validate(m).map_err(|e| e.to_string())?;
    if m.sha256.is_none() || !matches!(m.size, Some(1..=MAX_ZIP)) || v < Version::new(0, 32, 11) {
        return Err("EaClip 更新包版本、大小或校验信息无效。".into());
    }
    Ok(v)
}

fn release() -> Result<(Manifest, Version), String> {
    let data = desktop::metadata(&PRODUCT.endpoint(), 65536)
        .map_err(|e| format!("检查 EaClip 更新失败：{e}"))?;
    let manifest: Manifest = serde_json::from_slice(&data).map_err(|_| "EaClip 更新清单无效。")?;
    let v = validate_release(&manifest)?;
    Ok((manifest, v))
}

fn download(m: &Manifest, path: &Path) -> Result<(), String> {
    validate_release(m)?;
    let (tag, asset, _) = PRODUCT.assets(&m.release).map_err(|e| e.to_string())?;
    let github = format!("https://github.com/ceastld/eaclip/releases/download/{tag}/{asset}");
    let mirror = format!("https://quicker-pkgs.s3.bitiful.net/eaclip/{tag}/{asset}");
    let hash = m.sha256.as_deref().ok_or("缺少 EaClip 发布包摘要。")?;
    let fetch = |url: &str| -> io::Result<()> {
        if url == mirror {
            let mut response = ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(90)))
                .build()
                .new_agent()
                .get(url)
                .call()
                .map_err(io::Error::other)?;
            if response.status() != 200 {
                return Err(io::Error::other("下载源不可用。"));
            }
            alinko_updater::download(
                response.body_mut().as_reader(),
                path,
                m.size,
                hash,
                |_, _| Ok(()),
            )
        } else {
            let bytes = desktop::metadata(&github, m.size.unwrap_or(MAX_ZIP))?;
            alinko_updater::download(bytes.as_slice(), path, m.size, hash, |_, _| Ok(()))
        }
    };
    fetch(&m.download_url)
        .or_else(|_| {
            fetch(if m.download_url == mirror {
                &github
            } else {
                &mirror
            })
        })
        .map_err(|e| format!("下载或校验 EaClip 失败：{e}"))
}

fn unpack(input: File, dir: &Path, version: &Version) -> Result<BTreeSet<String>, String> {
    let mut zip = zip::ZipArchive::new(input).map_err(|_| "无法打开 EaClip 发布包。")?;
    if zip.len() > 36 {
        return Err("EaClip 发布包条目过多。".into());
    }
    let mut total = 0;
    let mut names = BTreeSet::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|_| "读取 EaClip 包条目失败。")?;
        if entry.is_dir() && entry.name() == "ClipHost-Rust/" && !entry.is_symlink() {
            continue;
        }
        let name = entry
            .name()
            .strip_prefix("ClipHost-Rust/")
            .ok_or("EaClip 包内路径无效。")?;
        let size = entry.size();
        if !entry.is_file()
            || entry.is_symlink()
            || !names.insert(name.to_string())
            || !(allowed(name) || META.contains(&name))
            || (META.contains(&name) && size > 1024 * 1024)
            || size == 0
            || size > MAX_EXPANDED - total
        {
            return Err("EaClip 包中含有未知、重复或过大的文件。".into());
        }
        total += size;
        let path = dir.join(name);
        plain(&path)?;
        let mut out = File::create_new(path).map_err(|e| e.to_string())?;
        if io::copy(&mut entry.take(size + 1), &mut out).map_err(|e| e.to_string())? != size {
            return Err("EaClip 解包大小不符。".into());
        }
    }
    let info = Build::load(dir)?;
    if info.version()? != *version || info.names() != names {
        return Err("EaClip 版本或包内文件清单不匹配。".into());
    }
    info.verify(dir, true)?;
    Ok(names)
}

/// 当前版本可用时启用不依赖网络。检查不会下载程序或退出宿主。
pub(crate) fn prepare(operation: Operation, progress: impl Fn(String)) -> Result<Prepared, String> {
    let dir = root()?;
    if matches!(operation, Operation::Check) {
        let current = installed()?;
        let (_, latest) = release()?;
        return Ok(Prepared::Checked { current, latest });
    }
    let parent = dir.parent().ok_or("程序目录无效。")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let lock_path = parent.join(".omnitrigger-eaclip.lock");
    plain(&lock_path)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|_| "另一项 EaClip 安装正在进行。")?;
    let previous = if dir.try_exists().map_err(|e| e.to_string())? {
        Some(Build::load(&dir)?)
    } else {
        None
    };
    if matches!(operation, Operation::Enable) {
        if let Some(info) = &previous {
            if info.verify(&dir, true).is_ok() {
                progress("正在连接 EaClip…".into());
                connect(&dir)?;
                return Ok(Prepared::Ready(info.version()?));
            }
        }
    }
    progress("正在检查 EaClip 发行版本…".into());
    let (manifest, latest) = release()?;
    if let Operation::Update(expected) = operation {
        if expected != latest || previous.is_none() {
            return Err("可用版本或安装状态已改变，请重新检查更新。".into());
        }
    }
    if let Some(info) = &previous {
        let current = info.version()?;
        if latest < current || (latest == current && info.verify(&dir, true).is_ok()) {
            return Err("本机版本已改变，已取消更新。".into());
        }
    }
    progress(format!("正在下载并校验 EaClip {latest}…"));
    let stage = tempfile::Builder::new()
        .prefix(".omnitrigger-eaclip-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let archive = stage.path().join("release.zip");
    download(&manifest, &archive)?;
    let payload = stage.path().join("payload");
    fs::create_dir(&payload).map_err(|e| e.to_string())?;
    let new = unpack(
        File::open(archive).map_err(|e| e.to_string())?,
        &payload,
        &latest,
    )?;
    progress("正在安装并连接 EaClip…".into());
    if let Some(old) = previous {
        if Build::load(&dir)?.version()? != old.version()? {
            return Err("安装版本已变化，请重试。".into());
        }
        let old_files = old.names();
        for name in new.difference(&old_files) {
            plain(&dir.join(name))?;
            if dir.join(name).try_exists().map_err(|e| e.to_string())? {
                return Err("更新与已有非受管文件冲突。".into());
            }
        }
        let restart = stop_for_update(&dir)?;
        if running()? {
            return Err("检测到新的 EaClip 实例，已取消更新。".into());
        }
        replace_and_start(
            &dir,
            stage,
            &old_files,
            &new,
            restart,
            || connect(&dir).map(drop),
            running,
        )?;
    } else {
        if running()? || super::owner(&dir)?.is_some() {
            return Err("已有另一份 EaClip 运行，请先从托盘正常退出。".into());
        }
        plain(&dir)?;
        fs::rename(payload, &dir).map_err(|e| format!("安装 EaClip 失败：{e}"))?;
        connect(&dir)?;
    }
    Ok(Prepared::Ready(latest))
}

fn replace_and_start(
    dir: &Path,
    stage: tempfile::TempDir,
    old_files: &BTreeSet<String>,
    new: &BTreeSet<String>,
    restart: bool,
    start: impl Fn() -> Result<(), String>,
    is_running: impl Fn() -> Result<bool, String>,
) -> Result<(), String> {
    let changes = match transaction::replace(dir, stage.path(), old_files, new) {
        Ok(changes) => changes,
        Err(e) => {
            let backup = stage.keep();
            if restart && verify_installed(dir).is_ok() {
                let _ = start();
            }
            return Err(format!(
                "EaClip 文件替换失败，已保留恢复目录 {}：{e}",
                backup.display()
            ));
        }
    };
    if let Err(e) = start() {
        if matches!(is_running(), Ok(false))
            && transaction::rollback(dir, stage.path(), &changes).is_ok()
        {
            if restart && verify_installed(dir).is_ok() {
                let _ = start();
            }
            return Err(format!("EaClip 未能就绪，已回退程序文件。{e}"));
        }
        return Err(format!(
            "无法确认更新完成，已保留恢复目录 {}。{e}",
            stage.keep().display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn fixture(extra: Option<&str>, tamper: bool) -> File {
        let mut zip = ZipWriter::new(tempfile::tempfile().unwrap());
        let content = b"fixture";
        let digest = format!("{:x}", Sha256::digest(content));
        let names = [EXE, "vcruntime140.dll", "msvcp140.dll"];
        let files: Vec<_> = names
            .iter()
            .map(|name| json!({"name":name,"sizeBytes":content.len(),"sha256":digest}))
            .collect();
        let info = json!({"product":"ClipHost Rust","profile":"release","target":"x86_64-pc-windows-msvc","version":"0.32.11.0",
            "renderer":"gpui","architecture":"x64","files":files,"executable":EXE,"sha256":digest});
        for name in names.into_iter().chain(META).chain(extra) {
            zip.start_file(
                format!("ClipHost-Rust/{name}"),
                SimpleFileOptions::default(),
            )
            .unwrap();
            if name == INFO {
                zip.write_all(info.to_string().as_bytes()).unwrap();
            } else if tamper && name == EXE {
                zip.write_all(b"invalid").unwrap();
            } else {
                zip.write_all(content).unwrap();
            }
        }
        zip.finish().unwrap()
    }

    #[test]
    fn unpack_checks_layout_digest_version_and_ignores_no_extra_files() {
        let v = Version::new(0, 32, 11);
        let tmp = tempfile::tempdir().unwrap();
        let names = unpack(fixture(None, false), tmp.path(), &v).unwrap();
        assert_eq!(names.len(), 6);
        assert_eq!(verify_installed(tmp.path()).unwrap(), v);
        for bad in [
            fixture(Some("other.dll"), false),
            fixture(Some("../other.exe"), false),
            fixture(None, true),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            assert!(unpack(bad, tmp.path(), &v).is_err());
        }
        assert!(unpack(
            fixture(None, false),
            tempfile::tempdir().unwrap().path(),
            &Version::new(0, 32, 12)
        )
        .is_err());
    }

    #[test]
    fn upgrade_reverts_unhealthy_start_without_touching_unmanaged_files() {
        for succeeds in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("ClipHostRust");
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(EXE), "old").unwrap();
            fs::write(dir.join("unrelated.txt"), "keep").unwrap();
            let stage = tempfile::tempdir_in(tmp.path()).unwrap();
            let payload = stage.path().join("payload");
            fs::create_dir(&payload).unwrap();
            fs::write(payload.join(EXE), "new").unwrap();
            fs::write(payload.join("msvcp140.dll"), "dll").unwrap();
            let old = BTreeSet::from([EXE.to_string()]);
            let new = BTreeSet::from([EXE.to_string(), "msvcp140.dll".to_string()]);
            let result = replace_and_start(
                &dir,
                stage,
                &old,
                &new,
                false,
                || {
                    assert_eq!(fs::read_to_string(dir.join(EXE)).unwrap(), "new");
                    if succeeds {
                        Ok(())
                    } else {
                        Err("启动失败".into())
                    }
                },
                || Ok(false),
            );
            assert_eq!(result.is_ok(), succeeds);
            assert_eq!(
                fs::read_to_string(dir.join(EXE)).unwrap(),
                if succeeds { "new" } else { "old" }
            );
            assert_eq!(dir.join("msvcp140.dll").exists(), succeeds);
            assert_eq!(
                fs::read_to_string(dir.join("unrelated.txt")).unwrap(),
                "keep"
            );
        }
    }

    #[test]
    fn release_requires_matching_product_version_source_and_hash() {
        let mut m=Manifest{
            product:"eaclip".into(),version:"0.32.11.0".into(),release:"0.32.11".into(),
            download_url:"https://quicker-pkgs.s3.bitiful.net/eaclip/rust-v0.32.11/eaclip-0.32.11-windows-x64.zip".into(),
            sha256_sums_url:Some("https://github.com/ceastld/eaclip/releases/download/rust-v0.32.11/eaclip-0.32.11-windows-x64.SHA256SUMS.txt".into()),
            sha256:Some("b".repeat(64)),size:Some(1234),sha256_url:None,notes:None,
        };
        assert_eq!(validate_release(&m).unwrap(), Version::new(0, 32, 11));
        m.sha256 = None;
        assert!(validate_release(&m).is_err());
        m.sha256 = Some("b".repeat(64));
        m.download_url = m
            .download_url
            .replace("quicker-pkgs.s3.bitiful.net", "invalid.test");
        assert!(validate_release(&m).is_err());
    }
    #[test]
    #[ignore = "下载并校验真实发行包，仅解压到隔离目录，不启动或更改宿主"]
    fn actual_eaclip_release() {
        let (m, v) = release().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("package.zip");
        download(&m, &archive).unwrap();
        let payload = tmp.path().join("payload");
        fs::create_dir(&payload).unwrap();
        unpack(File::open(archive).unwrap(), &payload, &v).unwrap();
        assert_eq!(verify_installed(&payload).unwrap(), v);
    }
}
