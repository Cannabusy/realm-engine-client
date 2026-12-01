#!/usr/bin/env python3
"""
dump-and-generate.py — RotMG Exalt metadata dumper.
Reads decrypted metadata directly from game memory via ReadProcessMemory
(same approach as TarkovMetaDumper — no DLL injection, no IL2CPP API calls).

Usage: Launch RotMG, get to nexus, then run this script.
"""

import ctypes, ctypes.wintypes as wt
import subprocess, struct, os, time
from pathlib import Path

SCRIPT_DIR = Path(__file__).parent.resolve()
PROJECT_ROOT = SCRIPT_DIR.parent.parent
TOOLS_DIR = PROJECT_ROOT / "tools"

# Known RVAs in GameAssembly.dll (.data section globals)
RVA_FILE_BUFFER  = 0x43B6378   # ptr to original encrypted file (~17.5MB)
RVA_HEADER_PTR   = 0x43B63E0   # ptr to processed header (648 bytes)
RVA_SECTION1_PTR = 0x43B62E0   # ptr to decrypted data section 1
RVA_SECTION2_PTR = 0x43B62E8   # ptr to decrypted data section 2

# Header offsets for section byte counts
HDR_SEC1_COUNT = 0xE8
HDR_SEC2_COUNT = 0x13C

FILEBUF_SIZE = 17498332  # known file size from previous capture

# ============================================================
# Win32 API setup
# ============================================================
k32 = ctypes.WinDLL('kernel32', use_last_error=True)

k32.OpenProcess.restype = ctypes.c_void_p
k32.OpenProcess.argtypes = [ctypes.c_ulong, ctypes.c_bool, ctypes.c_ulong]

k32.ReadProcessMemory.restype = ctypes.c_bool
k32.ReadProcessMemory.argtypes = [
    ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p,
    ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)
]

k32.CloseHandle.restype = ctypes.c_bool
k32.CloseHandle.argtypes = [ctypes.c_void_p]

class MODULEENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", ctypes.c_ulong),
        ("th32ModuleID", ctypes.c_ulong),
        ("th32ProcessID", ctypes.c_ulong),
        ("GlblcntUsage", ctypes.c_ulong),
        ("ProccntUsage", ctypes.c_ulong),
        ("modBaseAddr", ctypes.c_uint64),
        ("modBaseSize", ctypes.c_ulong),
        ("hModule", ctypes.c_void_p),
        ("szModule", ctypes.c_wchar * 256),
        ("szExePath", ctypes.c_wchar * 260),
    ]

k32.CreateToolhelp32Snapshot.restype = ctypes.c_void_p
k32.CreateToolhelp32Snapshot.argtypes = [ctypes.c_ulong, ctypes.c_ulong]
k32.Module32FirstW.restype = ctypes.c_bool
k32.Module32FirstW.argtypes = [ctypes.c_void_p, ctypes.POINTER(MODULEENTRY32W)]
k32.Module32NextW.restype = ctypes.c_bool
k32.Module32NextW.argtypes = [ctypes.c_void_p, ctypes.POINTER(MODULEENTRY32W)]

PROCESS_VM_READ = 0x0010
PROCESS_QUERY_INFORMATION = 0x0400
TH32CS_SNAPMODULE = 0x08

def read_mem(hProc, addr, size):
    buf = (ctypes.c_char * size)()
    nread = ctypes.c_size_t(0)
    if k32.ReadProcessMemory(hProc, ctypes.c_void_p(addr), buf, size, ctypes.byref(nread)):
        return bytes(buf[:nread.value])
    return None

def read_ptr(hProc, addr):
    d = read_mem(hProc, addr, 8)
    return struct.unpack('<Q', d)[0] if d and len(d) == 8 else 0

def find_pid():
    r = subprocess.run(['tasklist', '/FI', 'IMAGENAME eq RotMG Exalt.exe', '/FO', 'CSV', '/NH'],
                       capture_output=True, text=True)
    for line in r.stdout.strip().split('\n'):
        if 'RotMG' in line:
            parts = line.strip('"').split('","')
            if len(parts) >= 2:
                return int(parts[1])
    return None

def find_module(pid, name="GameAssembly.dll"):
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)
    if not snap or snap == 0xFFFFFFFFFFFFFFFF:
        return 0, 0
    me = MODULEENTRY32W()
    me.dwSize = ctypes.sizeof(MODULEENTRY32W)
    base, size = 0, 0
    if k32.Module32FirstW(snap, ctypes.byref(me)):
        while True:
            if name.lower() in me.szModule.lower():
                base = me.modBaseAddr
                size = me.modBaseSize
                break
            if not k32.Module32NextW(snap, ctypes.byref(me)):
                break
    k32.CloseHandle(snap)
    return base, size

# ============================================================
# Main
# ============================================================
def main():
    print("=" * 60)
    print("  RotMG Exalt — Memory Metadata Dumper")
    print("=" * 60)
    print()

    pid = find_pid()
    if not pid:
        print("  Game not running. Launch RotMG from the Exalt launcher,")
        print("  get to nexus or character select, then press Enter.")
        input()
        pid = find_pid()
    if not pid:
        print("  ERROR: RotMG not found")
        return
    print(f"  PID: {pid}")

    hProc = k32.OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, False, pid)
    if not hProc:
        print(f"  ERROR: OpenProcess failed — try running as Administrator")
        return

    ga_base, ga_size = find_module(pid, "GameAssembly.dll")
    if not ga_base:
        print("  ERROR: GameAssembly.dll not found")
        k32.CloseHandle(hProc)
        return
    print(f"  GameAssembly.dll: 0x{ga_base:X} ({ga_size} bytes)")

    # Read global pointers
    hdr_ptr  = read_ptr(hProc, ga_base + RVA_HEADER_PTR)
    fb_ptr   = read_ptr(hProc, ga_base + RVA_FILE_BUFFER)
    s1_ptr   = read_ptr(hProc, ga_base + RVA_SECTION1_PTR)
    s2_ptr   = read_ptr(hProc, ga_base + RVA_SECTION2_PTR)

    print(f"  Header ptr:   0x{hdr_ptr:X}")
    print(f"  FileBuf ptr:  0x{fb_ptr:X}")
    print(f"  Section1 ptr: 0x{s1_ptr:X}")
    print(f"  Section2 ptr: 0x{s2_ptr:X}")

    if not hdr_ptr or not fb_ptr:
        print("\n  ERROR: Pointers are null — game hasn't loaded metadata yet.")
        print("  Make sure you're past the loading screen.")
        k32.CloseHandle(hProc)
        return

    # Read header
    header = read_mem(hProc, hdr_ptr, 648)
    if not header:
        print("  ERROR: Failed to read header")
        k32.CloseHandle(hProc)
        return
    print(f"  Header: {len(header)} bytes OK")

    # Section sizes from header
    s1_count = struct.unpack_from('<I', header, HDR_SEC1_COUNT)[0]
    s2_count = struct.unpack_from('<I', header, HDR_SEC2_COUNT)[0]
    print(f"  Section1 count: {s1_count}")
    print(f"  Section2 count: {s2_count}")

    # Read file buffer in chunks
    print(f"  Reading file buffer ({FILEBUF_SIZE/1024/1024:.1f} MB)...")
    chunks = []
    CHUNK = 1024 * 1024
    for off in range(0, FILEBUF_SIZE, CHUNK):
        sz = min(CHUNK, FILEBUF_SIZE - off)
        c = read_mem(hProc, fb_ptr + off, sz)
        if not c:
            print(f"    Chunk at +0x{off:X} failed, got {sum(len(x) for x in chunks)} bytes")
            break
        chunks.append(c)
    filebuf = b''.join(chunks)
    print(f"  FileBuf: {len(filebuf)} bytes")

    # Read decrypted sections
    s1_data = read_mem(hProc, s1_ptr, s1_count) if s1_ptr and 0 < s1_count < 50_000_000 else None
    s2_data = read_mem(hProc, s2_ptr, s2_count) if s2_ptr and 0 < s2_count < 50_000_000 else None
    if s1_data: print(f"  Section1: {len(s1_data)} bytes")
    if s2_data: print(f"  Section2: {len(s2_data)} bytes")

    k32.CloseHandle(hProc)

    # Save
    out = SCRIPT_DIR / "captured"
    out.mkdir(exist_ok=True)
    (out / "header.bin").write_bytes(header)
    (out / "filebuf.bin").write_bytes(filebuf)
    if s1_data: (out / "section1.bin").write_bytes(s1_data)
    if s2_data: (out / "section2.bin").write_bytes(s2_data)

    # Verify — search for known strings
    print("\n  Verifying decrypted sections...")
    targets = [b'<Module>', b'Assembly-CSharp', b'System.Object', b'mscorlib', b'HBEAKBIHANL']
    for label, data in [("section1", s1_data), ("section2", s2_data), ("filebuf", filebuf)]:
        if not data: continue
        for t in targets:
            idx = data.find(t)
            if idx >= 0:
                print(f"    {label}: '{t.decode()}' at +0x{idx:X}")

    print(f"\n  Saved to {out}/")
    print(f"    header.bin:   {len(header)} bytes")
    print(f"    filebuf.bin:  {len(filebuf)} bytes")
    if s1_data: print(f"    section1.bin: {len(s1_data)} bytes")
    if s2_data: print(f"    section2.bin: {len(s2_data)} bytes")
    print("\n  Done!")

if __name__ == '__main__':
    try:
        main()
    except Exception:
        import traceback
        traceback.print_exc()
    input("\n  Press Enter to exit...")
