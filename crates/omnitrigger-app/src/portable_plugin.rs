//! 内置单程序包。下载地址、文件名和摘要只来自编译进应用的适配，配置不能指定可执行文件。
use super::{discovery, ensure_plain_ancestors};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) const INSPECTOR: PortablePackage = PortablePackage {
    id: "clipboard-inspector",
    package: "cea.clipboard-inspector",
    version: "1.3.3.0",
    program: "ClipboardInspector.exe",
    url:
        "https://quicker-pkgs.s3.bitiful.net/cea.clipboard-inspector/ClipboardInspector.1.3.3.0.zip",
    archive: Pin {
        bytes: 455_288,
        sha256: "6691799ec437f2adaea03da7ebe77b2c441c4a36eaf94d32a4e8c5ee1dc1f701",
    },
    executable: Pin {
        bytes: 723_456,
        sha256: "77e8e6cb820baa917da9790e8ad0fa35f1b6e33d9d4eb70ef20d0d3a7d18290e",
    },
};

pub(crate) struct PortablePackage {
    pub(crate) id: &'static str,
    package: &'static str,
    version: &'static str,
    program: &'static str,
    url: &'static str,
    archive: Pin,
    executable: Pin,
}

struct Pin {
    bytes: u64,
    sha256: &'static str,
}

impl Pin {
    fn read(&self, input: impl Read) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        input
            .take(self.bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("读取依赖失败：{e}"))?;
        if bytes.len() as u64 != self.bytes
            || format!("{:x}", Sha256::digest(&bytes)) != self.sha256
        {
            return Err("依赖大小或 SHA-256 校验失败。".into());
        }
        Ok(bytes)
    }
}

impl PortablePackage {
    fn destination(&self) -> Result<PathBuf, String> {
        let base = std::env::var_os("LOCALAPPDATA").ok_or("无法确定本机程序目录。")?;
        Ok(self.program_in(Path::new(&base)))
    }

    fn program_in(&self, base: &Path) -> PathBuf {
        base.join("Programs")
            .join("OmniTriggerPlugins")
            .join(self.id)
            .join(self.version)
            .join(self.program)
    }

    fn check_path(&self, path: &Path) -> Result<(), String> {
        if !discovery::local_install_path(path) {
            return Err("插件必须安装在本机磁盘。".into());
        }
        ensure_plain_ancestors(path)
    }

    fn read_program(&self, path: &Path) -> Result<Vec<u8>, String> {
        self.check_path(path)?;
        let meta = path.symlink_metadata().map_err(|_| "找不到运行程序。")?;
        if !meta.is_file() || meta.len() != self.executable.bytes {
            return Err("程序文件不完整。".into());
        }
        self.executable
            .read(fs::File::open(path).map_err(|e| format!("读取程序失败：{e}"))?)
    }

    pub(crate) fn verified_program(&self) -> Result<PathBuf, String> {
        let path = self.destination()?;
        self.read_program(&path)?;
        Ok(path)
    }

    fn download(&self) -> Result<Vec<u8>, String> {
        // 固定公开对象不需要鉴权或跳转，其他安装器的下载白名单保持独立。
        let client: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        let mut response = client
            .get(self.url)
            .call()
            .map_err(|e| format!("下载依赖失败：{e}"))?;
        if response.status() != 200 {
            return Err(format!("下载依赖失败（HTTP {}）。", response.status()));
        }
        self.unpack(response.body_mut().as_reader())
    }

    fn unpack(&self, source: impl Read) -> Result<Vec<u8>, String> {
        let archive = self.archive.read(source)?;
        self.extract_program(archive)
    }

    fn extract_program(&self, archive: Vec<u8>) -> Result<Vec<u8>, String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|_| "无法打开依赖包。")?;
        if zip.len() != 1 {
            return Err("依赖包只能包含一个程序。".into());
        }
        let entry = zip.by_index(0).map_err(|_| "无法读取依赖包中的程序。")?;
        if entry.name() != self.program
            || !entry.is_file()
            || entry.is_symlink()
            || entry.size() != self.executable.bytes
        {
            return Err("依赖包中的程序名称、类型或大小不符。".into());
        }
        self.executable.read(entry)
    }

    pub(super) fn prepare(&self) -> Result<(), String> {
        let path = self.destination()?;
        self.install(&path, || {
            for root in discovery::package_roots(self.package) {
                if let Ok(bytes) = self.read_program(&root.join(self.version).join(self.program)) {
                    return Ok(bytes);
                }
            }
            self.download()
        })
    }

    fn install(
        &self,
        path: &Path,
        acquire: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        self.check_path(path)?;
        if self.read_program(path).is_ok() {
            return Ok(());
        }
        let bytes = acquire()?;
        let parent = path.parent().ok_or("插件安装目录无效。")?;
        self.check_path(path)?;
        fs::create_dir_all(parent).map_err(|e| format!("创建插件目录失败：{e}"))?;
        self.check_path(path)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)
            .map_err(|e| format!("创建暂存文件失败：{e}"))?;
        staged
            .write_all(&bytes)
            .and_then(|_| staged.as_file().sync_all())
            .map_err(|e| format!("写入插件失败：{e}"))?;
        self.read_program(staged.path())?;
        // 仅替换本应用管理的固定版本文件。下载或验证失败时不触碰原文件。
        self.check_path(path)?;
        staged
            .persist(path)
            .map_err(|e| format!("安装插件失败：{e}"))?;
        self.read_program(path).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn fixture() -> PortablePackage {
        PortablePackage {
            executable: Pin {
                bytes: 3,
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            },
            ..INSPECTOR
        }
    }

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for &(name, content) in files {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn inspector_rejects_changed_zip_path_extra_entries_and_changed_executable() {
        let package = fixture();
        let valid = archive(&[(package.program, b"abc")]);
        assert!(package.unpack(&valid[..]).is_err());
        assert!(package
            .unpack(vec![0; package.archive.bytes as usize].as_slice())
            .is_err());
        assert_eq!(package.extract_program(valid).unwrap(), b"abc");
        for zip in [
            archive(&[("../ClipboardInspector.exe", b"abc")]),
            archive(&[(package.program, b"abc"), ("extra.dll", b"abc")]),
            archive(&[(package.program, b"abd")]),
            archive(&[(package.program, b"abcd")]),
        ] {
            assert!(package.extract_program(zip).is_err());
        }
    }

    #[test]
    fn inspector_install_reuses_verified_file_and_only_repairs_after_validation() {
        let root = tempfile::tempdir().unwrap();
        let package = fixture();
        let path = root.path().join("临时 目录").join(package.program);
        let install = || package.install(&path, || Ok(b"abc".to_vec()));
        install().unwrap();
        package.install(&path, || panic!("不应重新下载")).unwrap();
        fs::write(&path, b"bad").unwrap();
        assert!(package.install(&path, || Ok(b"xxx".to_vec())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"bad");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        install().unwrap();
        assert_eq!(package.read_program(&path).unwrap(), b"abc");
        let cloud = root.path().join("OneDrive - Work").join(package.program);
        assert!(package.install(&cloud, || panic!("禁止访问云盘")).is_err());
    }

    #[test]
    #[ignore = "联网验证固定发布源和真实安装包，不执行程序"]
    fn inspector_public_download() {
        let root = tempfile::tempdir().unwrap();
        let path = INSPECTOR.program_in(root.path());
        INSPECTOR.install(&path, || INSPECTOR.download()).unwrap();
        // 用独立子进程验证实际的启用入口，避免改变并行测试或日常配置的环境。
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "plugin_install::portable::tests::inspector_registration",
            ])
            .env("LOCALAPPDATA", root.path())
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "由 inspector_public_download 提供独立运行目录"]
    fn inspector_registration() {
        use crate::plugin_install::{start_inspector, InstallEvent};
        use crate::plugins::{PluginActionRef, Plugins, ProcessCompletion};
        let program = INSPECTOR.verified_program().unwrap();
        let events = start_inspector().unwrap();
        let event = events.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(event, InstallEvent::InspectorPrepared(Ok(()))));
        let config = tempfile::tempdir().unwrap();
        let path = config.path().join("bindings.json");
        let reference = PluginActionRef::inspector();
        Plugins::load(&path)
            .unwrap()
            .set_inspector_enabled(&path, true)
            .unwrap();
        let enabled = Plugins::load(&path).unwrap();
        enabled.availability(&reference).unwrap();
        let resolved = enabled.resolve(&reference).unwrap();
        let crate::plugins::ResolvedRunner::Process(command, completion) = resolved.runner else {
            panic!("剪贴板查看器应解析为进程动作");
        };
        assert_eq!(Path::new(&command.program), program);
        assert!(command.args.is_empty());
        assert_eq!(completion, ProcessCompletion::ProcessStarted);
        let disabled = enabled.set_inspector_enabled(&path, false).unwrap();
        assert!(disabled.resolve(&reference).is_err());
        assert!(!path.exists());
    }
}
