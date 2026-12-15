//! 两个历史采集助手共用的格式过滤。仅在剪贴板已打开时查询，不影响普通粘贴。
use crate::clipboard_history_worker_protocol::SkipReason;

#[derive(Clone, Copy, Default)]
pub(crate) struct Formats {
    pub transient: bool,
    pub excluded: bool,
    pub files: bool,
    pub image: bool,
    pub unicode: bool,
    pub has_history_policy: bool,
}

impl Formats {
    pub fn skip_reason(self, read_policy: impl FnOnce() -> Option<u32>) -> Option<SkipReason> {
        if self.transient {
            Some(SkipReason::Transient)
        } else if self.excluded {
            Some(SkipReason::Excluded)
        } else if self.files {
            Some(SkipReason::Files)
        } else if self.image {
            Some(SkipReason::Image)
        } else if !self.unicode {
            Some(SkipReason::Unsupported)
        } else if self.has_history_policy && read_policy() != Some(1) {
            // 仅显式允许值 1 放行。标记存在却读不到或值异常时不读取正文。
            Some(SkipReason::Excluded)
        } else {
            None
        }
    }
}

fn history_dword(size: usize, read: impl FnOnce() -> Option<[u8; 4]>) -> Option<u32> {
    // GlobalSize 可能大于请求的分配大小。只读取开头的 DWORD，绝不复制填充区。
    if size < 4 {
        return None;
    }
    read().map(u32::from_le_bytes)
}

#[cfg(windows)]
pub(crate) struct RegisteredFormats {
    transient: u32,
    excluded: u32,
    png: u32,
    image_png: u32,
    history: u32,
}

#[cfg(windows)]
impl RegisteredFormats {
    pub fn register() -> Option<Self> {
        use windows::{core::w, Win32::System::DataExchange::RegisterClipboardFormatW};
        // CanUploadToCloudClipboard 只控制云上传，不参与本机历史采集。
        let formats = [
            w!("OmniTrigger.TransientClipboard.v1"),
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("PNG"),
            w!("image/png"),
            w!("CanIncludeInClipboardHistory"),
        ]
        .map(|name| unsafe { RegisterClipboardFormatW(name) });
        if formats.contains(&0) {
            return None;
        }
        let [transient, excluded, png, image_png, history] = formats;
        Some(Self {
            transient,
            excluded,
            png,
            image_png,
            history,
        })
    }

    pub fn available(&self) -> Formats {
        use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
        self.detect(|format| unsafe { IsClipboardFormatAvailable(format) }.is_ok())
    }

    fn detect(&self, available: impl Fn(u32) -> bool) -> Formats {
        Formats {
            transient: available(self.transient),
            excluded: available(self.excluded),
            files: available(15),
            image: [2, 3, 8, 14, 17, self.png, self.image_png]
                .into_iter()
                .any(&available),
            unicode: available(13),
            has_history_policy: available(self.history),
        }
    }

    pub fn read_policy(&self) -> Option<u32> {
        use windows::Win32::{
            Foundation::HGLOBAL,
            System::{
                DataExchange::GetClipboardData,
                Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            },
        };
        let memory = HGLOBAL(unsafe { GetClipboardData(self.history) }.ok()?.0);
        history_dword(unsafe { GlobalSize(memory) }, || {
            let pointer = unsafe { GlobalLock(memory) };
            if pointer.is_null() {
                return None;
            }
            // SAFETY: 已锁定至少 4 字节的全局内存，按字节复制，无对齐要求。
            let bytes = unsafe { pointer.cast::<[u8; 4]>().read() };
            let _ = unsafe { GlobalUnlock(memory) };
            Some(bytes)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn cloud_upload_policy_is_not_a_local_history_marker() {
        // 合成已注册的格式 ID，禁止云上传并不会排除本机历史。
        let formats = RegisteredFormats {
            transient: 0xc000,
            excluded: 0xc001,
            png: 0xc002,
            image_png: 0xc003,
            history: 0xc004,
        };
        let cloud_upload = 0xc005;
        let snapshot = formats.detect(|id| id == 13 || id == cloud_upload);
        assert_eq!(
            snapshot.skip_reason(|| panic!("unexpected policy read")),
            None
        );
        let snapshot = formats.detect(|id| id == 13 || id == cloud_upload || id == formats.history);
        assert_eq!(snapshot.skip_reason(|| Some(0)), Some(SkipReason::Excluded));
        assert_eq!(snapshot.skip_reason(|| Some(1)), None);
    }

    #[test]
    fn history_policy_accepts_allocator_padding_but_never_reads_a_short_block() {
        for size in 0..4 {
            assert_eq!(history_dword(size, || panic!("short block")), None);
        }
        assert_eq!(history_dword(4, || None), None);
        for size in [4, 8, 32, usize::MAX] {
            assert_eq!(history_dword(size, || Some([1, 0, 0, 0])), Some(1));
            assert_eq!(history_dword(size, || Some([0, 0, 0, 0])), Some(0));
            assert_eq!(history_dword(size, || Some([1, 1, 0, 0])), Some(257));
        }
    }
}
