//! Native DLL injector — absorbs the C++ `injector.exe`.
//!
//! Ports `internal/tools/injector/injector.cpp` to pure Rust using windows-sys.
//! Technique: CreateRemoteThread + LoadLibraryA.
//!
//! The original injector was a separate process spawned by
//! `client/src/native/injector.ts`.  In the Tauri build this runs in-process,
//! eliminating the extra binary and the JSON-over-stdout protocol.

use std::io;
use std::path::Path;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        Diagnostics::Debug::WriteProcessMemory,
        Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE},
        Threading::{
            CreateRemoteThread, GetExitCodeThread, OpenProcess, WaitForSingleObject,
            PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION,
            PROCESS_VM_WRITE,
        },
        LibraryLoader::GetModuleHandleA,
    },
};

/// Inject a DLL into the target process.
///
/// # Errors
/// Returns an `io::Error` if any Win32 call fails.  The error message
/// mirrors the exit-code semantics of the original `injector.cpp`:
///   2 = OpenProcess, 3 = VirtualAllocEx, 4 = WriteProcessMemory,
///   5 = CreateRemoteThread, 6 = LoadLibrary returned NULL.
pub fn inject(pid: u32, dll_path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        inject_win32(pid, dll_path)
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, dll_path);
        Err(io::Error::new(io::ErrorKind::Unsupported, "Windows only"))
    }
}

#[cfg(windows)]
fn inject_win32(pid: u32, dll_path: &Path) -> io::Result<()> {
    use crate::process;

    // Ensure SeDebugPrivilege is enabled.
    let _ = process::enable_debug_privilege();

    let dll_str = dll_path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "DLL path not valid UTF-8"))?;
    let dll_bytes = dll_str.as_bytes();
    let alloc_size = dll_bytes.len() + 1; // include NUL terminator

    unsafe {
        // 1. Open the target process.
        let access = PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_WRITE;
        let proc_handle = OpenProcess(access, 0, pid);
        if proc_handle == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("OpenProcess failed for PID {pid} (exit code 2)"),
            ));
        }

        // Guard: ensure we always close the process handle.
        let result = inject_into_process(proc_handle, dll_bytes, alloc_size);
        CloseHandle(proc_handle);
        result
    }
}

#[cfg(windows)]
unsafe fn inject_into_process(
    proc_handle: HANDLE,
    dll_bytes: &[u8],
    alloc_size: usize,
) -> io::Result<()> {
    // 2. Allocate memory in the remote process.
    let remote_buf = VirtualAllocEx(
        proc_handle,
        std::ptr::null(),
        alloc_size,
        MEM_COMMIT | MEM_RESERVE,
        PAGE_READWRITE,
    );
    if remote_buf.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "VirtualAllocEx failed (exit code 3)",
        ));
    }

    // 3. Write the DLL path into the remote memory.
    let mut written: usize = 0;
    let ok = WriteProcessMemory(
        proc_handle,
        remote_buf,
        dll_bytes.as_ptr() as *const _,
        alloc_size,
        &mut written,
    );
    if ok == 0 || written != alloc_size {
        VirtualFreeEx(proc_handle, remote_buf, 0, MEM_RELEASE);
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "WriteProcessMemory failed (exit code 4)",
        ));
    }

    // 4. Resolve LoadLibraryA address in kernel32.dll.
    let kernel32 = b"kernel32.dll\0";
    let k32_handle = GetModuleHandleA(kernel32.as_ptr());
    if k32_handle == 0 {
        VirtualFreeEx(proc_handle, remote_buf, 0, MEM_RELEASE);
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "GetModuleHandle(kernel32) failed",
        ));
    }

    // GetProcAddress to find LoadLibraryA
    let load_lib_name = b"LoadLibraryA\0";
    let load_lib_addr = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
        k32_handle,
        load_lib_name.as_ptr(),
    );
    let load_lib_addr = match load_lib_addr {
        Some(addr) => addr as *const (),
        None => {
            VirtualFreeEx(proc_handle, remote_buf, 0, MEM_RELEASE);
            return Err(io::Error::new(
                io::ErrorKind::Other,
                "GetProcAddress(LoadLibraryA) failed",
            ));
        }
    };

    // 5. Create a remote thread to call LoadLibraryA(remote_buf).
    let thread = CreateRemoteThread(
        proc_handle,
        std::ptr::null(),
        0,
        Some(std::mem::transmute(load_lib_addr)),
        remote_buf,
        0,
        std::ptr::null_mut(),
    );
    if thread == 0 {
        VirtualFreeEx(proc_handle, remote_buf, 0, MEM_RELEASE);
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "CreateRemoteThread failed (exit code 5)",
        ));
    }

    // 6. Wait for the remote thread to finish.
    WaitForSingleObject(thread, 10_000); // 10s timeout

    // Check if LoadLibrary returned NULL (thread exit code 0 = failure).
    let mut exit_code: u32 = 0;
    GetExitCodeThread(thread, &mut exit_code);

    CloseHandle(thread);
    VirtualFreeEx(proc_handle, remote_buf, 0, MEM_RELEASE);

    if exit_code == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "LoadLibrary returned NULL — DLL failed to load (exit code 6)",
        ));
    }

    Ok(())
}
