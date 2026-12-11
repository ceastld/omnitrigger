//! 从本机可执行文件提取小图标，供进程选择器在后台加载。

use std::{
    collections::HashMap,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        },
        Storage::FileSystem::{
            GetDriveTypeW, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
        },
        UI::{
            Shell::ExtractIconExW,
            WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON},
        },
    },
};

pub const PROCESS_ICON_SIZE: u32 = 32;

/// 每个进程名至多返回一张 BGRA 图标。失败时由界面显示通用图标。
pub fn running_process_icons(names: &[&str]) -> HashMap<String, Vec<u8>> {
    let mut icons = HashMap::new();
    for path in crate::process_paths::running_process_paths(names) {
        let Some(key) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(omnitrigger_core::canonical_process_name)
        else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(entry) = icons.entry(key) {
            if let Some(pixels) = extract_icon(&path) {
                entry.insert(pixels);
            }
        }
    }
    icons
}

fn is_local_executable(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return false;
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return false;
    };
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // DRIVE_FIXED。映射网络盘、可移除卷和 UNC 路径使用默认图标。
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != 3 || !path.is_absolute() {
        return false;
    }

    let skipped_attributes = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_REPARSE_POINT;
    let mut current = PathBuf::from(prefix.as_os_str());
    for component in components {
        match component {
            Component::RootDir => current.push(component.as_os_str()),
            Component::Normal(name) => {
                let name_key = name.to_string_lossy().to_ascii_lowercase();
                if name_key.starts_with("onedrive")
                    || name_key == "dropbox"
                    || name_key.starts_with("icloud")
                {
                    return false;
                }
                current.push(name);
                match current.symlink_metadata() {
                    Ok(metadata) if metadata.file_attributes() & skipped_attributes.0 == 0 => {}
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    true
}

fn extract_icon(path: &Path) -> Option<Vec<u8>> {
    if !is_local_executable(path) {
        return None;
    }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut handle = HICON::default();
    let count = unsafe { ExtractIconExW(PCWSTR(path.as_ptr()), 0, Some(&mut handle), None, 1) };
    if handle.is_invalid() {
        return None;
    }
    let pixels = (count == 1).then(|| render_icon(handle)).flatten();
    let _ = unsafe { DestroyIcon(handle) };
    pixels
}

fn render_icon(icon: HICON) -> Option<Vec<u8>> {
    let size = PROCESS_ICON_SIZE as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let mut data = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut data, None, 0) };
    let result = bitmap.ok().and_then(|bitmap| {
        let object = HGDIOBJ(bitmap.0);
        let old = unsafe { SelectObject(dc, object) };
        let result = if old.is_invalid() {
            None
        } else if data.is_null() {
            let _ = unsafe { SelectObject(dc, old) };
            None
        } else {
            let length = (PROCESS_ICON_SIZE * PROCESS_ICON_SIZE * 4) as usize;
            let draw = |background| {
                // DIB 是顶向下连续的 32 位像素。GdiFlush 保证绘制结束后再读取。
                unsafe { std::ptr::write_bytes(data.cast::<u8>(), background, length) };
                unsafe { DrawIconEx(dc, 0, 0, icon, size, size, 0, None, DI_NORMAL) }.ok()?;
                let _ = unsafe { GdiFlush() };
                Some(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) }.to_vec())
            };
            let pixels = draw(0).zip(draw(255)).map(|(mut dark, light)| {
                restore_alpha(&mut dark, &light);
                dark
            });
            let _ = unsafe { SelectObject(dc, old) };
            pixels
        };
        let _ = unsafe { DeleteObject(object) };
        result
    });
    let _ = unsafe { DeleteDC(dc) };
    result
}

// 用黑白两次合成还原透明度，兼容只有掩码的旧式图标。GPUI 使用非预乘 BGRA。
fn restore_alpha(dark: &mut [u8], light: &[u8]) {
    for (dark, light) in dark.chunks_exact_mut(4).zip(light.chunks_exact(4)) {
        let difference = light[..3]
            .iter()
            .zip(&dark[..3])
            .map(|(&light, &dark)| light.saturating_sub(dark))
            .max()
            .unwrap_or_default();
        let alpha = 255 - difference;
        let scale = u16::from(alpha);
        for channel in &mut dark[..3] {
            *channel = (u16::from(*channel) * 255)
                .checked_div(scale)
                .unwrap_or_default()
                .min(255) as u8;
        }
        dark[3] = alpha;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_transparent_half_alpha_and_opaque_pixels() {
        let mut dark = [0, 0, 0, 0, 20, 60, 128, 0, 180, 45, 0, 0];
        let light = [255, 255, 255, 0, 147, 187, 255, 0, 180, 45, 0, 0];
        restore_alpha(&mut dark, &light);
        assert_eq!(dark, [0, 0, 0, 0, 39, 119, 255, 128, 180, 45, 0, 255]);
    }
}
