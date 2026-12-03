//! Win32 process enumeration and management.
//!
//! Ports the process helpers from `client/src/native/process.ts` and the
//! `dank/process.rs.txt` reference to real Rust.  Provides snapshot-based
//! process listing, handle opening, and debug-privilege escalation.

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LUID},
    Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueA, LUID_AND_ATTRIBUTES,
        SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32First, Process32Next, PROCESSENTRY32,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_ALL_ACCESS,
        },
    },
};

use std::ffi::CStr;
use std::io;

/// A snapshot of a running process.
#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
#[allow(dead_code)]
    pub parent_pid: u32,
}

/// List all running processes via CreateToolhelp32Snapshot.
#[cfg(windows)]
pub fn list_processes() -> io::Result<Vec<ProcessInfo>> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }

        let mut entry: PROCESSENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32>() as u32;

        let mut results = Vec::new();

        if Process32First(snap, &mut entry) != 0 {
            loop {
                let name = CStr::from_ptr(entry.szExeFile.as_ptr() as *const i8)
                    .to_string_lossy()
                    .into_owned();

                results.push(ProcessInfo {
                    pid: entry.th32ProcessID,
                    name,
                    parent_pid: entry.th32ParentProcessID,
                });

                if Process32Next(snap, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snap);
        Ok(results)
    }
}

#[cfg(not(windows))]
pub fn list_processes() -> io::Result<Vec<ProcessInfo>> {
    Ok(Vec::new())
}

/// Find a process by executable name (case-insensitive).
pub fn find_by_name(name: &str) -> io::Result<Option<ProcessInfo>> {
    let lower = name.to_lowercase();
    let procs = list_processes()?;
    Ok(procs.into_iter().find(|p| p.name.to_lowercase() == lower))
}

/// Open a process handle with PROCESS_ALL_ACCESS.
#[allow(dead_code)]
#[cfg(windows)]
pub fn open_process(pid: u32) -> io::Result<HANDLE> {
    unsafe {
        let h = OpenProcess(PROCESS_ALL_ACCESS, 0, pid);
        if h == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(h)
        }
    }
}

#[cfg(not(windows))]
pub fn open_process(_pid: u32) -> io::Result<isize> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Windows only",
    ))
}

/// Enable SeDebugPrivilege for the current process (required for injection
/// into protected processes).
#[cfg(windows)]
pub fn enable_debug_privilege() -> io::Result<()> {
    unsafe {
        let mut token: HANDLE = 0;
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }

        let mut luid: LUID = std::mem::zeroed();
        let priv_name = b"SeDebugPrivilege\0";
        if LookupPrivilegeValueA(
            std::ptr::null(),
            priv_name.as_ptr(),
            &mut luid,
        ) == 0
        {
            CloseHandle(token);
            return Err(io::Error::last_os_error());
        }

        let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
        tp.PrivilegeCount = 1;
        tp.Privileges[0] = LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        };

        let ok = AdjustTokenPrivileges(
            token,
            0,
            &tp,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );

        CloseHandle(token);

        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
pub fn enable_debug_privilege() -> io::Result<()> {
    Ok(())
}

/// Poll for a process by name until it appears or the timeout is reached.
/// Returns the PID on success.
#[allow(dead_code)]
pub fn wait_for_process(name: &str, timeout: std::time::Duration) -> io::Result<u32> {
    let start = std::time::Instant::now();
    let poll_interval = std::time::Duration::from_millis(500);

    loop {
        if let Some(info) = find_by_name(name)? {
            return Ok(info.pid);
        }
        if start.elapsed() >= timeout {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("Process '{}' not found within {:?}", name, timeout),
            ));
        }
        std::thread::sleep(poll_interval);
    }
}
