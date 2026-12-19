//! 只使用 Codex 注册的 Skydive 应用标识，不依赖安装版本、路径或执行别名。
pub(crate) const ID: &str = "skydive";

#[cfg(windows)]
pub(crate) use platform::{activate, check};

#[cfg(windows)]
mod platform {
    use windows::{
        core::{HSTRING, PCWSTR},
        Win32::{
            Foundation::RPC_E_CHANGED_MODE,
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{
                ApplicationActivationManager, IApplicationActivationManager, IShellItem,
                SHCreateItemFromParsingName, AO_NOERRORUI,
            },
        },
    };

    const APP_ID: &str = "OpenAI.Codex_2p2nqsd0c76g0!Skydive";

    fn with_com(work: impl FnOnce() -> windows::core::Result<()>) -> windows::core::Result<()> {
        // GPUI 所在线程可能已有 COM 单元，调用方保留其原有初始化计数。
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status == RPC_E_CHANGED_MODE {
            return work();
        }
        status.ok()?;
        let result = work();
        // SAFETY: work 返回前已释放全部 COM 接口，与成功初始化（含 S_FALSE）配对。
        unsafe { CoUninitialize() };
        result
    }

    fn lookup(id: &str) -> windows::core::Result<()> {
        let name = HSTRING::from(format!(r"shell:AppsFolder\{id}"));
        with_com(|| {
            // SAFETY: 在本线程的 COM 单元内解析完整标识，查询不会启动应用。
            let _: IShellItem = unsafe { SHCreateItemFromParsingName(&name, None)? };
            Ok(())
        })
    }

    pub(crate) fn check() -> Result<(), String> {
        lookup(APP_ID).map_err(|error| format!(
            "找不到 Skydive 入口，请确认 Windows 开始菜单中有 Skydive，安装或更新 Codex 后重试（{}）。", error.code()
        ))
    }

    pub(crate) fn activate() -> Result<(), String> {
        with_com(|| {
            // SAFETY: 在专用线程内创建和释放管理器，固定应用标识，不传入用户参数。
            unsafe {
                let manager: IApplicationActivationManager =
                    CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_INPROC_SERVER)?;
                manager.ActivateApplication(
                    &HSTRING::from(APP_ID),
                    PCWSTR::null(),
                    AO_NOERRORUI,
                )?;
            }
            Ok(())
        })
        .map_err(|error| format!("无法唤起 Skydive，请检查 Codex 安装后重试（{error}）。"))
    }

    #[test]
    fn missing_skydive_entry_is_not_a_registered_app() {
        assert!(lookup("OpenAI.Codex_2p2nqsd0c76g0!SkydiveMissing").is_err());
    }
}

#[cfg(not(windows))]
pub(crate) fn check() -> Result<(), String> {
    Err("Skydive 插件仅支持 Windows。".into())
}

#[cfg(not(windows))]
pub(crate) use check as activate;
