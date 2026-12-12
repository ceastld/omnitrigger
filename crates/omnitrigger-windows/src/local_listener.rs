//! 只接受当前会话中唯一绑定到 IPv4 回环地址的监听者。
use std::{io, net::Ipv4Addr, path::PathBuf};
use windows::Win32::{
    Foundation::ERROR_INSUFFICIENT_BUFFER,
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::AF_INET,
    System::RemoteDesktop::ProcessIdToSessionId,
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

fn session(pid: u32) -> io::Result<u32> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(pid, &mut id) }.map_err(io::Error::other)?;
    Ok(id)
}

pub fn local_listener_owner(port: u16) -> io::Result<Option<(u32, PathBuf)>> {
    // 系统返回一个 DWORD 计数，后接 DWORD 对齐的变长表。
    let mut words = vec![0u32; 4096];
    for _ in 0..3 {
        let mut size = std::mem::size_of_val(words.as_slice()) as u32;
        let code = unsafe {
            GetExtendedTcpTable(
                Some(words.as_mut_ptr().cast()),
                &mut size,
                false,
                AF_INET.0.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER.0 && size <= 4 * 1024 * 1024 {
            words.resize((size as usize).div_ceil(4), 0);
            continue;
        }
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let count = words[0] as usize;
        if count > std::mem::size_of_val(&words[1..]) / std::mem::size_of::<MIB_TCPROW_OWNER_PID>()
        {
            return Err(io::Error::other("本机监听信息不完整。"));
        }
        // MIB_TCPROW_OWNER_PID 仅含六个 u32，已检查对齐及行数。
        let rows = unsafe {
            std::slice::from_raw_parts(words[1..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>(), count)
        };
        let mut found = None;
        for row in rows {
            let address = Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes());
            if u16::from_be(row.dwLocalPort as u16) != port
                || !(address.is_unspecified() || address == Ipv4Addr::LOCALHOST)
            {
                continue;
            }
            if address != Ipv4Addr::LOCALHOST || found.is_some() || row.dwOwningPid == 0 {
                return Err(io::Error::other("本机端口存在非回环或多个监听者。"));
            }
            found = Some(row.dwOwningPid);
        }
        let Some(pid) = found else { return Ok(None) };
        if session(pid)? != session(std::process::id())? {
            return Err(io::Error::other("监听程序位于另一 Windows 会话。"));
        }
        return Ok(Some((
            pid,
            crate::process_paths::process_image(pid).map_err(io::Error::other)?,
        )));
    }
    Err(io::Error::other("本机监听状态发生变化，请重试。"))
}

/// 在平台允许时让已核对身份的宿主展示窗口。失败不切换目标或模拟输入。
pub fn allow_host_foreground(pid: u32) {
    if pid != 0 && pid != u32::MAX {
        let _ = unsafe { AllowSetForegroundWindow(pid) };
    }
}

#[test]
fn identifies_loopback_owner_and_rejects_wildcard() {
    use std::net::TcpListener;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let (pid, path) = local_listener_owner(listener.local_addr().unwrap().port())
        .unwrap()
        .unwrap();
    assert_eq!(pid, std::process::id());
    assert_eq!(path, std::env::current_exe().unwrap());
    let wildcard = TcpListener::bind(("0.0.0.0", 0)).unwrap();
    assert!(local_listener_owner(wildcard.local_addr().unwrap().port()).is_err());
}
