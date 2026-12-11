use windows::{
    core::{HRESULT, PCWSTR, PWSTR},
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
            CRED_TYPE_GENERIC,
        },
    },
};

fn missing(error: &windows::core::Error) -> bool {
    error.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0)
}

pub(super) fn read(name: &str) -> Result<Option<String>, String> {
    let target: Vec<_> = name.encode_utf16().chain([0]).collect();
    let mut entry = std::ptr::null_mut();
    // Credential Manager owns the entry through the call to CredFree.
    unsafe {
        match CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut entry) {
            Ok(()) => {}
            Err(error) if missing(&error) => return Ok(None),
            Err(error) => return Err(format!("无法读取 Windows 凭据：{error}")),
        }
        let credential = &*entry;
        let result = if credential.CredentialBlobSize == 43 && !credential.CredentialBlob.is_null()
        {
            let bytes = std::slice::from_raw_parts(credential.CredentialBlob, 43);
            String::from_utf8(bytes.to_vec()).ok()
        } else {
            None
        };
        CredFree(entry.cast());
        Ok(result)
    }
}

pub(super) fn write(name: &str, token: &str) -> Result<(), String> {
    let mut target: Vec<_> = name.encode_utf16().chain([0]).collect();
    let mut token = token.as_bytes().to_vec();
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: token.len() as u32,
        CredentialBlob: token.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // The strings and token remain valid for the duration of CredWriteW.
    unsafe { CredWriteW(&entry, 0) }.map_err(|error| format!("无法保存 Windows 凭据：{error}"))
}

pub(super) fn remove(name: &str) -> Result<(), String> {
    let target: Vec<_> = name.encode_utf16().chain([0]).collect();
    match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(error) if missing(&error) => Ok(()),
        Err(error) => Err(format!("无法清除 Windows 凭据：{error}")),
    }
}
