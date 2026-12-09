//! 当前用户的登录启动项，与 Windows 安装器共用同一个托盘快捷方式。

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use windows::Win32::UI::Shell::FOLDERID_Startup;

use super::{data_root::write_shell_link, shell_apps::known_folder_path};

const SHORTCUT_NAME: &str = "OmniTrigger 托盘.lnk";

fn shortcut_path() -> Result<PathBuf, String> {
    known_folder_path(&FOLDERID_Startup).map(|folder| PathBuf::from(folder).join(SHORTCUT_NAME))
}

pub fn login_startup_enabled() -> Result<bool, String> {
    shortcut_path()?
        .try_exists()
        .map_err(|error| format!("无法读取开机自启状态：{error}"))
}

pub fn set_login_startup(enabled: bool) -> Result<(), String> {
    let shortcut = shortcut_path()?;
    if enabled {
        let executable = std::env::current_exe()
            .map_err(|error| format!("无法获取当前 OmniTrigger 程序路径：{error}"))?;
        enable(&shortcut, &executable)
    } else {
        disable(&shortcut)
    }
}

fn enable(shortcut: &Path, executable: &Path) -> Result<(), String> {
    let folder = shortcut.parent().ok_or("无法获取登录启动文件夹。")?;
    fs::create_dir_all(folder).map_err(|error| format!("无法创建登录启动文件夹：{error}"))?;
    let working_directory = executable
        .parent()
        .ok_or("无法获取 OmniTrigger 安装目录。")?;
    write_shell_link(executable, "--tray", working_directory, shortcut)
        .map_err(|error| format!("无法开启开机自启：{error}"))
}

fn disable(shortcut: &Path) -> Result<(), String> {
    match fs::remove_file(shortcut) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("无法关闭开机自启：{error}")),
    }
}
