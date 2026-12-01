# Phase 2 — Tauri Migration (DankRealm.exe)

**Status**: Scaffolding
**Goal**: Replace the Electron client with a Rust/Tauri 2 desktop app —
`DankRealm.exe` (~5MB vs ~110MB), native Win32, no FFI layer. Themed after
the dank-api DankLoader client.

---

## Design reference

The dank-api `dank-loader-tauri` client is the template:
- **Stack**: Tauri 2 · Rust backend · React 19 + Tailwind + Vite UI
- **Theme**: multi-strain CSS vars (`--kush` neon green, `--haze`, `--resin`),
  Bungee/Chakra Petch/VT323 fonts, rounded glass panels, leaf animations
- **Window**: frameless, transparent, custom shell (`dank-win-shell`)
- **Backend pattern**: `#[tauri::command]` async handlers, `app.emit()` for
  progress/status events, `AppState` managed state, `windows-sys` for Win32

DankRealm reuses the theme and command/event architecture but a larger,
resizable window (it's a dashboard, not a loader).

---

## Build order (foundation first — get in-game, then fill features)

### 2.1 — Scaffold `native/dankrealm-tauri/`  ← FIRST WORKING BUILD
- [x] Cargo.toml (tauri 2, windows-sys, tokio, serde, sha2)
- [x] tauri.conf.json (frameless, dashboard-sized window)
- [x] build.rs
- [x] UI: index.css theme, index.html, main.tsx, App.tsx shell
- [x] native.ts bridge
- [ ] `cargo build` succeeds, window opens with themed shell

### 2.2 — Game launch + DLL injection (native Rust)
- [ ] `ExaltFinder` port: locate game dir (same search order)
- [ ] `GameHooker` port: install winhttp.dll proxy shim into game dir
- [ ] Injector: `CreateRemoteThread` + `LoadLibraryA` via `windows-sys`
      (replaces injector.exe — no separate process)
- [ ] `launch_title` command: start game → wait for PID → inject realm-engine.dll
- [ ] Emit `launch-progress` events to the UI (manifest→waiting→detected→ready)
- [ ] **Milestone: in-game with the ImGui overlay = debug the DLL bugs**

### 2.3 — IPC bridge (named pipe server in Rust)
- [ ] Named-pipe server (`\\.\pipe\lfg-dev-bridge`), length-prefixed JSON
- [ ] Handle hello/heartbeat/player/threats/aim/unresolvedClasses
- [ ] Send setFeature (feature toggles) to the DLL
- [ ] Re-use the exact wire contract from `contract.ts` (byte-compatible)

### 2.4 — MITM proxy (TCP relay in Rust)
- [ ] Listen 127.0.0.1:2050, relay to game server
- [ ] RC4 packet crypto port
- [ ] Packet factory / parsing (the big one — port incrementally)
- [ ] Decide: port the full packet layer, or keep a thin relay + DLL-driven
      features until scripts/plugins are reworked in Phase 3

### 2.5 — Dynamic resolver (native)
- [ ] Phase 1's capture logic in Rust using `windows` crate directly
      (OpenProcess / ReadProcessMemory — no koffi)
- [ ] Hash-based version detection + cache
- [ ] Write `beebyte-map.json`, signal the DLL

---

## What carries over vs gets rebuilt

| Component | Plan |
|---|---|
| C++ DLL (realm-engine.dll) | **Unchanged** — reused as-is, it's the engine |
| winhttp.dll proxy shim | **Unchanged** — reused prebuilt |
| ImGui overlay + features | **Unchanged** — all in the DLL |
| Electron main/proxy/bridge | **Rewritten** in Rust |
| Dashboard HTML/JS | **Ported** to React, themed after dank-api |
| 29 plugins / SDK | **Deferred to Phase 3** — rework, don't blind-port |
| injector.exe | **Absorbed** into the Rust backend |
| Python meta scripts | **Retired** once native resolver works |

---

## Acceptance for "working test build"
- `cargo build` → `DankRealm.exe` launches, themed window opens
- Click Launch → game starts, DLL injects, overlay appears in-game
- Status bar shows IL2CPP resolution + DLL connected
- Can toggle features in the overlay and observe behavior (bug testing)

## Known bugs to re-test in the rebuild
- Projectile desync when shooting with features toggled
- Random movement / WASD-stuck with all toggles on
- Targeting shows active but features no-op
- (Capture whether each reproduces — may be DLL-side, may be IPC timing)
