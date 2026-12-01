# Dank Realm — Development Roadmap

> Formerly "Realm Engine." This document tracks the transition from
> inspection/testing to active development.

---

## Current State (Nov 2026)

The project has a working end-to-end pipeline:

- **C++ DLL** (`realm-engine.dll`): Injected into RotMG Exalt via winhttp.dll proxy.
  Resolves IL2CPP classes at runtime using `il2cpp_class_for_each` + BeeByte
  deobfuscation map. ImGui overlay with combat, movement, visuals tabs. IPC
  bridge to the Electron client via named pipe.

- **Electron Client**: Dashboard, proxy (MITM on port 2050), script host
  (user `.mjs` scripts via `@realmengine/sdk`), 26 bundled plugins, DLL
  injection management.

- **Metadata Pipeline** (`tools/meta-dumper/`): Python scripts that capture
  IL2CPP metadata from the running game's memory via `ReadProcessMemory`,
  build a fixed metadata file, and extract all type/method/field names
  (13,705 types, 190,443 methods, 63,056 fields, 1,962 BeeByte-obfuscated
  type names). Two-step: `dump-and-generate.py` → `meta-pipeline.py`.

- **Build System** (`build-all.bat`): Full pipeline — IL2CPP headers,
  realm-engine.dll, winhttp.dll, injector.exe, SDK, plugins, Electron
  packaging. Portable .exe output.

---

## Phase 1 — Dynamic Metadata Resolution (Next)

**Goal**: Game updates should not require rebuilding the app. The client
auto-detects version changes and resolves metadata at runtime.

### Tasks

1. **Port metadata capture to Node.js**
   - Use `koffi` FFI (already a dependency) for `kernel32.dll` calls
   - `ReadProcessMemory` to capture header, sections, file buffer
   - Port pointer scanning from `dump-and-generate.py`
   - New module: `client/src/native/MetadataResolver.ts`

2. **Version detection**
   - SHA-256 hash of `GameAssembly.dll` as the version key
   - Cache resolved metadata in `%LOCALAPPDATA%/Realmengine/il2cpp-meta/`
   - Only re-extract when hash changes

3. **Dynamic BeeByte map loading**
   - DLL reads `beebyte-map.json` at init instead of compiled `BeebyteName.h`
   - Falls back to compiled map if JSON is missing
   - New IPC message: `setNameMap` (client → DLL) for hot-reload
   - New IPC message: `resolverStatus` (DLL → client) for status bar

4. **Status bar integration**
   - Replace "Metadata unavailable" with IL2CPP resolution status
   - States: `resolving` → `resolved (13705 types)` or `failed (reason)`
   - Show whether using dynamic or compiled name map

### Architecture

```
App Start
  → ExaltFinder.find() locates game dir
  → Hash GameAssembly.dll
  → Cache hit? Use cached beebyte-map.json
  → Cache miss? Game is running?
      → Yes: ReadProcessMemory → capture metadata → extract names → cache
      → No: Wait for game launch, resolve then
  → Write beebyte-map.json to data dir
  → DLL loads JSON on init (or receives via IPC)
  → GameClasses::Resolve() uses dynamic map
  → Status bar: "IL2CPP resolved (13705 types, 1962 BeeByte)"
```

---

## Phase 2 — Tauri Migration

**Goal**: Replace Electron with a Rust/Tauri desktop app for better
performance, smaller binary, and native Windows integration.

### Why Tauri

- **Binary size**: ~5MB vs ~110MB portable exe
- **Memory**: ~30MB vs ~200MB+ Electron runtime
- **Startup**: Near-instant vs Chromium cold start
- **Native**: Direct Win32 API access from Rust (no FFI overhead for
  process operations, memory reading, DLL injection)
- **UI**: WebView2 (already on Windows 10+) for the dashboard, or
  full native UI with egui/iced for the overlay

### Migration Plan

1. **Rust backend**: Port the proxy (TCP relay), DLL injector, metadata
   resolver, and IPC bridge from Node.js/TypeScript to Rust
2. **Frontend**: Keep the existing dashboard HTML/JS, serve through Tauri's
   WebView2 — minimal UI changes initially
3. **Native features**: Process enumeration, memory reading, and DLL
   injection become first-class Rust code (no koffi/FFI layer)
4. **Build**: `cargo build --release` → single `DankRealm.exe` (~5MB)
   plus `realm-engine.dll` and `winhttp.dll` as embedded resources

### Key Crates

- `tauri` — app framework
- `windows` — Win32 API bindings (OpenProcess, ReadProcessMemory, etc.)
- `tokio` — async runtime for proxy/IPC
- `serde` / `serde_json` — config and IPC serialization
- `dll-syringe` or manual `CreateRemoteThread` — DLL injection

---

## Phase 3 — Script System Overhaul

**Goal**: Fix script loading issues, improve the SDK, add debugging tools.

### Known Issues

- Some plugins fail to load (TypeScript/Electron module resolution)
- Script hot-reload doesn't always pick up changes
- Error reporting is opaque (scripts fail silently)

### Planned

1. **Script debugger panel** in the dashboard
   - Live console output per script
   - Breakpoint-style pause/resume
   - Variable inspector via IPC
2. **SDK v2** — richer API surface
   - Direct entity queries (not just chat/party)
   - Map/tile access
   - Projectile data from the DLL's tracking system
3. **Script marketplace** — install community scripts from the dashboard

---

## Phase 4 — Standalone Rebrand

**Goal**: Ship as `DankRealm.exe` with its own identity.

- Custom app icon and splash
- Branding throughout the dashboard
- Auto-updater pointing to own distribution server
- Installer with desktop shortcut

---

## File Reference

| Path | Purpose |
|------|---------|
| `tools/meta-dumper/dump-and-generate.py` | Step 1: Capture metadata from running game |
| `tools/meta-dumper/meta-pipeline.py` | Step 2: Build fixed .dat + extract names |
| `tools/meta-dumper/extract-names.py` | Standalone name extraction from .dat |
| `tools/meta-dumper/build-final-metadata.py` | Build fixed metadata with correct v31 offsets |
| `tools/global-metadata.decrypted.dat` | Current fixed metadata (v29-repacked for tools) |
| `internal/src/game/symbols/BeebyteName.h` | Compiled BeeByte map (4000+ entries) |
| `internal/src/game/symbols/GameClasses.cpp` | Deobfuscation-aware class resolver |
| `internal/src/core/runtime/Il2CppResolver.cpp` | Runtime IL2CPP class/method resolution |
| `internal/src/core/ipc/IpcMessages.h` | DLL↔client IPC message builders |
| `client/src/bridge/contract.ts` | IPC wire contract (TS side) |
| `client/src/bridge/InternalBridge.ts` | Named pipe client for DLL comms |
| `client/src/hooker/ExaltFinder.ts` | Game installation auto-detection |
| `build-all.bat` | Full build pipeline |

---

## Technical Notes

### IL2CPP Metadata Format

RotMG Exalt uses Unity 6 (6000.0.58f2) with IL2CPP. The metadata:
- **Internal version**: 107 (Unity 6 numbering)
- **Struct compatibility**: v31 (methods are 36 bytes with `ReturnParameterToken`)
- **Tool compatibility**: v29 (repacked to 32-byte methods for Il2CppInspector)
- **Encryption**: XXTEA on header (custom variant), rolling XOR on two data sections
- **Obfuscation**: BeeByte name obfuscation on ~1,962 types and ~46,000+ methods

### Binary Protection

GameAssembly.dll obfuscates `CodeRegistration` / `MetadataRegistration`
structures, preventing Il2CppInspector from scanning them. The project
bypasses this entirely via runtime resolution (`il2cpp_class_for_each`)
rather than static analysis.

### Key Constants

- XXTEA key: `656cb0d31a6f476f`
- Section 1 XOR: `key[i] = (0x0D - i) & 0xFF` (stringLiteralData, 639,316 bytes)
- Section 2 XOR: `key[i] = (i + 0x5F) & 0xFF` (string table, 2,539,988 bytes)
- BASE offset: `0x1E4` (484) — header values + BASE = file offsets
- v29 header: 256 bytes (31 offset/size pairs + magic + version)
