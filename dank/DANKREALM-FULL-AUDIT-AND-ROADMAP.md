# DankRealm — Full Audit & Roadmap to Feature Parity (Self-Contained Edition)

> **Purpose:** Single-file, code-verified audit and roadmap combining `DANKREALM-ROADMAP.md`, `BRIDGE-AUDIT.md`, `PROXY-PLUGIN-AUDIT.md`, and `DLL-STATE-AUDIT.md` (and superseding the deleted `phase-1` through `phase-4` docs).
>
> **Updated Status (Phases 0–3 Implemented):**
> - **Phase 0 (NEWTICK DLL injection):** Complete (`resolved 143 / fallback 0 / suspect 0 / pending 0`).
> - **Phase 1 (Bridge & UI wiring):** Complete (`last_sent_features` replay on `hello`, 5s `heartbeat`, `select` enum indices, `BackpackTier >= 8 / >= 16`, `parse_reconnect`, `load_plugin_config` / `save_plugin_config` + favorites persistence).
> - **Phase 2 & 3 (Proxy rewriting & feeds):** Complete (`TCP_NODELAY`, Glow, Spoofing, Anti-Debuffs grouped Client Side No-DC vs Server Side DC-possible, Chat Filter, Anti-Lag with player/guild/pet size & hiding, Auto-Nexus `ESCAPE` + burst/prediction, `navMapInfo`/`udodgePacketShot`/`udodgeAoePacket` feeds, Auto-Follow via `walkTarget`, async `dankrealm.log`).
> - **Combat, Dodge, Loot, Auto-Eat & Auto-Ability (Completed & Tested):**
>   - Fixed `ShootRuntime::ResolveSWA()` and `CallShootWithAngle()` (`MethodInfo*` + `AutoFire` support for both `AutoAim` and `KillAura`), `FH_INT_BOOL` (`f.Bool()`) dodge/overlay debug toggles, `KillAura` live camera anchoring, and safe-zone gating (`inSafeZone`, including `Guild Hall *`).
>   - **Auto-Loot & Consumable Stacking:** Proxy-side `INVENTORYSWAP`, `Big Loot Bags` + `Scale Bag Types`, `game-data.json` catalog, quickslot stacking (`1_000_000..1_000_002`) without duplicate-slot rejects, and destination-aware slot scanning so full HP/inventory doesn't block MP/later slots.
>   - **Auto-Eat:** Keybind-independent native IL2CPP execution via `useSlotTargeted` IPC (`EquipmentManager.UseQuickslotItem` for quickslots `1_000_000..1_000_002`, `EquipmentManager.UseInventoryItem` with `LocalPlayer*` + item `objType` for inventory/backpack `4..27`).
>   - **Auto-Ability:** Keybind-independent `PKT_USEITEM (13)` with `useType = 1` for slot `1` (Priest/Paladin/Necro self & ally heal + enemy targeting).
>   - **UI & Packaging:** Renamed `realm-engine.dll` → `dank-realm.dll`, synced Home equipment/inventory/backpack/quickslots UI to game layout, removed duplicate inner `Enable` toggles, disabled re-launch/re-inject when game/DLL is already loaded, and embedded `dank-realm.dll` + `winhttp.dll` in release builds for standalone `DankRealm.exe` distribution.
> - **Next Phases (Upcoming):** Replace the in-game C++ ImGui overlay with Rust `egui` (`dank-egui-template`), add bidirectional DLL → standalone app toggle sync, and verify `BagLooter` walk-to-bag in-game.

---

## Table of Contents
1. [Architecture Overview (Verified)](#1-architecture-overview-verified)
2. [What Works Today](#2-what-works-today)
3. [Root Cause Analysis — Why Features Don't Work](#3-root-cause-analysis--why-features-dont-work)
4. [Gap Analysis by System](#4-gap-analysis-by-system)
5. [Unified Implementation Roadmap (Phases 0–6)](#5-unified-implementation-roadmap-phases-06)
6. [Feature Dependency Matrix](#6-feature-dependency-matrix)
7. [File Reference & Build Instructions](#7-file-reference--build-instructions)
8. [Protocol Appendices (Verified)](#8-protocol-appendices-verified)

---

## 1. Architecture Overview (Verified)

> **Critical correction vs earlier assumptions:** The C++ DLL (`realm-engine.dll`) reads enemies, projectiles, tiles, and local player state **directly from IL2CPP game memory**. `threats`, `aim`, `navStatus`, and `player` flow **DLL → Client** (not Client → DLL). On the **Client → DLL** direction, the DLL only parses `heartbeat`, `heartbeatResp`, and `setFeature` (`IpcBridge.cpp:196-245`).

### Electron Client (Working Reference)
```text
┌──────────────────────────────────────────────────────────────────────┐
│ Electron App (Node.js + React)                                       │
│                                                                      │
│  ┌───────────┐  ┌─────────────────┐  ┌────────────────────────────┐  │
│  │ React UI  │◄►│ PluginManager   │◄►│ InternalBridge (pipe srv)  │  │
│  │ 26 plugins│  │ PluginContext   │  │  C→D: setFeature + replay  │  │
│  │ settings  │  │ GameWorldState  │  │  D→C: player, threats,     │  │
│  └───────────┘  │ ProjectileTrack │  │       aim, navStatus,      │  │
│                 └────────┬────────┘  │       hotkeyEvent, unres.  │  │
│                          │           └─────────────┬──────────────┘  │
│                ┌─────────▼────────┐       \\.\pipe\lfg-dev-bridge    │
│                │ ClientConnection │                │                 │
│                │  Decrypt/Parse   │       ┌────────▼──────────────┐  │
│                │  Modify/Inject   │       │ realm-engine.dll      │  │
│                │  Re-encrypt      │       │ • Injected on 1st     │  │
│                │  Inject on 1st   │       │   NEWTICK (in-world)  │  │
│                │  NEWTICK         │       │ • IL2CPP reads/hooks  │  │
│                └─────────┬────────┘       │ • Combat/Dodge/Camera │  │
│                   TCP 127.0.0.1:2050      └───────────────────────┘  │
└──────────────────────────┼───────────────────────────────────────────┘
                           ▼ (redirected by winhttp.dll)
                      RotMG Exalt
```

### DankRealm (Current State — v0.2.2)
```text
┌──────────────────────────────────────────────────────────────────────┐
│ DankRealm.exe (Tauri 2 + Rust + React 19)                            │
│                                                                      │
│  ┌───────────┐  BUGS:                ┌────────────────────────────┐  │
│  │ React UI  │  • togglePlugin no-op │ ipc_bridge.rs (pipe srv)   │  │
│  │ 21 plugins│  • select sends text  │  • No feature cache/replay │  │
│  │ 179 cfg   │  • dodgeMode typo     │  • Discards threats/aim    │  │
│  │           │  • _ui_ keys skipped  │  • Logs hotkey/nav/unres.  │  │
│  │           │  • save/load unused   │  • Sends DEF/SPD/Class ok  │  │
│  └───────────┘                       └─────────────┬──────────────┘  │
│                ┌──────────────────┐       \\.\pipe\lfg-dev-bridge    │
│                │ proxy.rs         │                │                 │
│                │  PASSTHROUGH     │       ┌────────▼──────────────┐  │
│                │  Forward raw     │       │ realm-engine.dll      │  │
│                │  Parse copy      │       │ • Injected 2–3s after │  │
│                │  Local player    │       │   launch (TOO EARLY!) │  │
│                │  NO rewrite yet  │       │ • 25 offsets time out │  │
│                └─────────┬────────┘       │   before classes init │  │
│                   TCP 127.0.0.1:2050      └───────────────────────┘  │
└──────────────────────────┼───────────────────────────────────────────┘
                           ▼ (redirected by winhttp.dll)
                      RotMG Exalt
```

---

## 2. What Works Today

### Fully Working ✅
- **Zero-latency TCP passthrough proxy** on `127.0.0.1:2050` with panic-safe RC4 decryption (`proxy.rs`, `packet_parser.rs`) + `winhttp.dll` target IP forwarding.
- **Native Windows plumbing** (`exalt_finder.rs`, `game_hooker.rs`, `injector.rs`, `process.rs`) — auto-detects Exalt, installs `winhttp.dll`, injects DLL in-process via `CreateRemoteThread` + `LoadLibraryA`.
- **Home Character Dashboard** — HP/MP/ATK/DEF/SPD/DEX/VIT/WIS, level, class sprite (`players.png`), equipment & inventory sprites (`renders.png`), map name preserved across `CREATESUCCESS`, game build version + mtime check.
- **Named-pipe transport (`ipc_bridge.rs`)** — `\\.\pipe\lfg-dev-bridge` connects cleanly, validates `hello` v3, replies to DLL `heartbeat`, receives DLL `player` fallback, implements `setFeature` with `valueType: "b"|"n"|"s"`, pushes `clientDefense`/`clientClassType`/`clientSpeed` on `PlayerUpdate`.
- **UI shell & scaffolding** — Frameless transparent window, 5 strain themes, custom titlebar controls, `ErrorBoundary`, 21 plugin definitions (179 settings), Rust `save_plugin_config`/`load_plugin_config`/`set_proxy_plugin` commands, disabled Glow/Anti-Debuffs/Reconnect rewriters in `packet_parser.rs:737-961`, `resolver.rs` SHA-256 cache stub.

### Broken / Missing ❌
- **Premature DLL injection** (2–3s after game launch instead of first `NEWTICK`) → 25 `STALE (no class)` offsets.
- **UI plugin wiring** — `togglePlugin` doesn't call Rust, `select` sends label text instead of int index, `dodgeMode` key typo hides all Auto Dodge settings, `_ui_` proxy keys and config persistence are unwired.
- **No IPC replay on DLL connect** — DLL starts all-OFF regardless of UI state.
- **Missing proxy→DLL feeds** — `playerColliderSceneReset`, `navMapInfo`, `enemyHiddenHelperTypes`, `udodgePacketShot`, `udodgeAoePacket`, `udodgeServerAnchor*`.
- **Inbound DLL→Client buses discarded** — `threats`, `aim`, `navStatus`, `hotkeyEvent`, `unresolvedClasses`.
- **Proxy rewrite engine disabled** — blocks Glow, Anti-Debuffs, Anti-Lag, Chat Filter, Spoofing, Auto-Nexus `ESCAPE`, Killaura `PLAYERSHOOT`.
- **`BackpackTier` bug** (`App.tsx:400-401`, `packet_parser.rs:541-546`) & `parse_reconnect` bug (`packet_parser.rs:1111`).
- **Dynamic metadata capture**, **Script engine**, **Accounts tab**, **Packaging/licensing**.

---

## 3. Root Cause Analysis — Why Features Don't Work

### Root Cause 1: Early DLL Injection Timing (Causes the 25 Stale Offsets)
- In Austin's **Test → OFFSET HEALTH** screenshot, 25 rows showed `STALE (no class)` across `CameraManager` (2), `EquipmentManager` (1), `CMFPKCJHKKB` (8 — `XmlTileProperties`, misread earlier as `QMFPKCJHKKB`), and `HBEAKBIHANL` (Projectile).
- **Verified proof from `tools/meta-dumper/captured/type-dump.txt`:** ALL FOUR class names still exist verbatim in the current game build (`CameraManager` and `EquipmentManager` aren't even BeeByte-obfuscated!).
- **Actual cause:** `il2cpp_class_for_each` only returns *initialized* classes (`RuntimeOffsets.cpp:888`), and `EnsureAll()` permanently gives up after `kGiveUpMs = 5000ms` (`RuntimeOffsets.cpp:673, 1218`). Electron injects on the **first `NEWTICK`** (`client/src/index.ts:163`, `internal/src/bootstrap/main.cpp:86-88`). DankRealm injects 2–3s after launching `RotMG Exalt.exe` (`main.rs:154, 476`), so `EnsureAll()` times out on the loading/char-select screen and `BootGate` holds dodge features.

### Root Cause 2: Broken UI Wiring & No Feature Replay on Connect
- `App.tsx:639` (`togglePlugin`) only updates React state — never invokes Rust.
- `App.tsx:757` (`select`) sends display label strings (`"Unified (RE++ x PJDodge)"`, `"Closest to mouse"`), which `FeatureCommandRegistry.cpp` parses with `atoi()` → **`0` (`Off`)**!
- `App.tsx:659` reads `dodgeMode` instead of `autoDodgeMode`, hiding every mode-specific Auto Dodge setting.
- `ipc_bridge.rs` has no `last_sent_features` map and performs no `replayAllFeatureState()` after `hello`.
- `App.tsx` never invokes `load_plugin_config`, `save_plugin_config`, `set_proxy_plugin` (for `_ui_` keys), or `internalUnloadDll`.

### Root Cause 3: Missing Proxy→DLL Context Feeds & Discarded DLL→Client Buses
- Pure-DLL features work once Root Causes 1 & 2 are fixed.
- **Hybrid features** additionally depend on:
  - **Proxy → DLL (`setFeature`):** `playerColliderSceneReset`, `navMapInfo`, `enemyHiddenHelperTypes` (from `objects.xml`), `udodgePacketShot` (from `ENEMYSHOOT`), `udodgeAoePacket` / `udodgeServerAnchor*`.
  - **DLL → Client (currently dropped at `ipc_bridge.rs:294`):** `threats` (for Auto-Nexus forecast), `aim` (for Killaura `PLAYERSHOOT` origin rewrite), `navStatus` (for script nav), `hotkeyEvent` (for in-game toggles).

### Root Cause 4: Passthrough Proxy (Rewrite Engine Disabled)
- Passthrough fixed a data-starvation freeze, leaving `rewrite_update` / `rewrite_newtick` / `rewrite_reconnect` in `packet_parser.rs:737-961` as dead code. Proxy-side Glow, Anti-Debuffs, Anti-Lag, Chat Filter, Spoofing, Auto-Nexus `ESCAPE` injection, and Killaura `PLAYERSHOOT` rewrite require deadlock-free selective packet framing.

---

## 4. Gap Analysis by System

### 4A. IPC Bridge (`ipc_bridge.rs` vs `InternalBridge.ts`)
| Capability | Electron | DankRealm | Priority |
|---|---|---|---|
| Named pipe `\\.\pipe\lfg-dev-bridge`, length-prefixed JSON v3 | ✅ | ✅ | — |
| `hello` validation (`version === 3 && protocol === "bridge-v3"`) | ✅ | ⚠️ Version only | **P0** |
| Feature cache + `replayAllFeatureState()` on `hello` | ✅ | ❌ | **P0** |
| Bidirectional 5s `heartbeat` / `heartbeatResp` | ✅ | ⚠️ Reply-only | **P0** |
| `setFeature` (`b`\|`n`\|`s`) + `clientDefense`/`Speed`/`ClassType` | ✅ | ✅ | — |
| `player` (DLL→Client) | ✅ | ✅ | — |
| `threats` (DLL→Client, schema v1) → Auto-Nexus | ✅ | ❌ Discarded | **P1** |
| `aim` (DLL→Client, schema v2, 15 tokens) → Killaura | ✅ | ❌ Discarded | **P1** |
| `hotkeyEvent` (DLL→Client) → toggle sync | ✅ | ⚠️ Logged only | **P1** |
| `unresolvedClasses` (DLL→Client notification) → UI warning | ✅ | ⚠️ Logged only | **P1** |
| `navStatus` (DLL→Client) → script nav | ✅ | ⚠️ Logged only | **P2** |

### 4B. Proxy & World State (`proxy.rs` + `packet_parser.rs`)
| Capability | Electron | DankRealm | Priority |
|---|---|---|---|
| TCP relay on `127.0.0.1:2050` + RC4 cipher | ✅ | ✅ | — |
| Inject DLL on first `NEWTICK` | ✅ | ❌ Injects 2–3s post-launch | **P0** |
| `RECONNECT` `pending_reconnect` populated in `parse_reconnect` | ✅ | 🐛 Only set in dead code | **P0** |
| `HELLO` → `playerColliderSceneReset` + `navMapInfo("0,0")` | ✅ | ❌ C→S ignored | **P1** |
| `MAPINFO` → `navMapInfo("{w},{h}")` | ✅ | ❌ `_width`/`_height` discarded | **P1** |
| `objects.xml` → `enemyHiddenHelperTypes` + proj defs | ✅ | ❌ | **P1** |
| `ENEMYSHOOT` + `PLAYERHIT` tracking + `udodgePacketShot` | ✅ | ❌ | **P1** |
| All-entity tracking (`UPDATE` / `NEWTICK` / `GOTO` / `DEATH`) | ✅ | ❌ Local player only | **P1** |
| Gear/exalt bonus split (`46–53`, `105–112`) + conditions (`29`, `95`) | ✅ | ❌ | **P1** |
| Selective packet rewrite / inject / suppress | ✅ | ❌ Disabled (dead code exists) | **P1** |

### 4C. UI & Plugins (`App.tsx` + `plugins.ts`)
| Capability | Electron | DankRealm | Priority |
|---|---|---|---|
| `togglePlugin` invokes backend | ✅ | ❌ Local state only | **P0** |
| `select` sends numeric index matching `FeatureCommandRegistry.cpp` | ✅ | 🐛 Sends label text (`atoi`→`0`) | **P0** |
| Auto Dodge mode panel (`autoDodgeMode` vs `dodgeMode` typo) | ✅ | 🐛 Hidden by key typo | **P0** |
| `save_plugin_config` / `load_plugin_config` wired | ✅ | ❌ Backend exists, UI unused | **P0** |
| `_ui_` proxy plugin settings → `set_proxy_plugin` | ✅ | ❌ Skipped in `App.tsx:628` | **P0** |
| `BackpackTier` (`>= 8` / `>= 16`) | ✅ | 🐛 Checks `>= 1` / `>= 2` | **P0** |
| `internalUnloadDll` button wired | ✅ | ❌ No `onClick` | **P0** |
| Accounts tab / Script tab / Skin sprites / Log viewer | ✅ | ❌ Placeholder UI | **P2** |

---

## 5. Unified Implementation Roadmap (Phases 0–6)

- **Phase 0 (~0.5–1 day): Fix DLL Injection Timing & Verify Offsets**
  - Trigger `injector::inject()` on first `NEWTICK` in `proxy.rs`; remove premature 2–3s post-spawn injection in `main.rs:154, 468-483`.
  - Verify ImGui **Test → OFFSET HEALTH** shows `CameraManager`, `EquipmentManager`, `CMFPKCJHKKB`, `HBEAKBIHANL` green.
- **Phase 1 (~1–2 days): Wire UI Controls, Config Persistence & IPC Replay**
  - Add `last_sent_features` map in `AppState` + `replay_all_features()` on `hello` in `ipc_bridge.rs`; check `protocol == "bridge-v3"`; add 5s outbound `heartbeat`.
  - Fix `App.tsx`: `togglePlugin`, `select` numeric values, `autoDodgeMode` filter key, `_ui_` → `set_proxy_plugin`, `internalUnloadDll` button, `load_plugin_config`/`save_plugin_config`, `hotkeyEvent` sync, `BackpackTier` (`>= 8` / `>= 16`), `parse_reconnect` `pending_reconnect`.
  - **Result:** All pure-DLL features (Auto-Aim, Auto-Fire, 7x Auto-Dodge, Camera, Speed, NoClip, Collider, FPS, Socket, Cosmetics) work reliably!
- **Phase 2 (~2–3 days): Proxy→DLL Context Feeds, World State & Inbound Buses**
  - Parse `HELLO` (`playerColliderSceneReset`, `navMapInfo("0,0")`), send `navMapInfo` on `MAPINFO`, load `objects.xml` for `enemyHiddenHelperTypes`, track entities + `ENEMYSHOOT`/`PLAYERHIT` (`udodgePacketShot`, Auto-Nexus hit ledger), parse stats `29`/`95`/`46–53`/`105–112`.
  - Decode inbound **DLL → Client** `threats` (v1), `aim` (v2), and `navStatus`.
- **Phase 3 (~2–3 days): Selective Packet Rewriting & Proxy-Side Plugins**
  - Enable deadlock-free selective packet framing (`set_nodelay(true)`, independent S→C and C→S cipher pipelines, preserve `stack_count` in `read_and_rewrite_status`).
  - Ship Glow, Anti-Debuffs, Auto-Nexus `ESCAPE` injection, Killaura `PLAYERSHOOT` rewrite, Anti-Lag, Chat Filter, Spoofing, Damage Sniffer, Packet Logger.
- **Phase 4 (~3–5 days): Dynamic Metadata Resolution** *(from old Phase 1)*
  - DLL `BeebyteDynamic.h` loads `%LOCALAPPDATA%/DankRealm/il2cpp-meta/beebyte-map.json` (fallback: `BeebyteName.h`).
  - Native Rust `ReadProcessMemory` capture in `dank/src/resolver.rs` keyed by `GameAssembly.dll` SHA-256 + IPC `reloadNameMap`/`resolverStatus`.
- **Phase 5 (~1–2 weeks): Script Engine, SDK v2, Accounts & UI Polish** *(from old Phase 3)*
  - Embed JS runtime (`rquickjs` / `deno_core`), port `@realmengine/sdk` + script debugger/hot-reload, wire Accounts tab, skin sprites, exaltation UI, log viewer.
- **Phase 6 (~1 week): Standalone Release, Licensing & Electron Retirement** *(from old Phase 4)*
  - Final branding, NSIS installer + portable build via Tauri bundler (~5MB + bundled DLLs), code signing, auto-updater, custom licensing/HWID auth, final Electron git tag + retirement of Electron `client/` runtime.

---

## 6. Feature Dependency Matrix

| Feature | Ph 0 (Inject Timing) | Ph 1 (UI + Replay) | Ph 2 (Feeds + Buses) | Ph 3 (Rewrite) |
|---|:-:|:-:|:-:|:-:|
| FPS Setter / Socket | | ✅ | | |
| Speed Hack / NoClip / Camera / Cosmetics | ✅ | ✅ | | |
| Collider Manipulation | ✅ | ✅ | ⚡ *(scene reset)* | |
| Auto-Aim / Auto-Fire | ✅ | ✅ | ⚡ *(hidden helpers)* | |
| Auto-Dodge (all 7 modes) | ✅ | ✅ | ⚡ *(nav + shot/AoE)* | |
| Auto-Ability | ✅ | ✅ | ⚡ *(safe-zone/range)* | |
| Auto-Nexus | ✅ | ✅ | ✅ *(threats + ledger)* | ✅ *(`ESCAPE`)* |
| Killaura | ✅ | ✅ | ✅ *(aim bus)* | ✅ *(`PLAYERSHOOT`)* |
| Glow / Anti-Debuffs / Anti-Lag / Chat Filter / Spoofing | | ✅ *(`_ui_` wire)* | | ✅ |
| Damage Sniffer / Packet Logger | | ✅ | ✅ | |
| Auto Follow | — | — | — | ❌ *(no DLL handler)* |

---

## 7. File Reference & Build Instructions

### Key Files
- **DankRealm (modify):** `dank/src/{main.rs, ipc_bridge.rs, proxy.rs, packet_parser.rs, resolver.rs, exalt_finder.rs, game_hooker.rs, injector.rs, process.rs}`, `dank/ui/src/{App.tsx, plugins.ts, native.ts, index.css}`
- **Electron (read-only ref):** `client/src/bridge/{contract.ts, InternalBridge.ts, DllAimBus.ts, DllThreatBus.ts, DllNavigationBus.ts, HiddenHelperTypes.ts}`, `client/src/proxy/{ClientConnection.ts, ReconnectHandler.ts}`, `client/src/state/{GameWorldState.ts, PlayerData.ts, ProjectileTracker.ts}`, `client/src/constants/StatType.ts`, `client/plugins/*.ts`
- **C++ DLL & metadata tools:** `internal/CLAUDE.md`, `internal/docs/UPDATING_AFTER_GAME_PATCH.md`, `internal/src/core/ipc/{IpcBridge.cpp, IpcMessages.cpp}`, `internal/src/features/control/FeatureCommandRegistry.cpp`, `internal/src/core/runtime/{RuntimeOffsets.cpp, BootGate.cpp, Il2CppResolver.cpp}`, `internal/src/game/symbols/{BeebyteName.h, GameClasses.cpp}`, `tools/meta-dumper/{dump-and-generate.py, meta-pipeline.py}`

### Build DankRealm
```powershell
cd C:\Users\canna\Desktop\Workspace\realm-engine-client\dank\ui
npm run build
cd ..
cargo build
.\target\debug\DankRealm.exe
```
- Always run `cargo build` after `npm run build` (Tauri 2 embeds `ui/dist` at compile time). Delete `%LOCALAPPDATA%\games.tegridy.dankrealm` if WebView2 caches stale assets. Use `cargo clean && cargo build` if incremental compilation produces a corrupt Windows binary.

### Rebuild DLL (only if modifying C++ or after a breaking game patch)
```powershell
python C:\Users\canna\Desktop\Workspace\realm-engine-client\tools\meta-dumper\dump-and-generate.py
python C:\Users\canna\Desktop\Workspace\realm-engine-client\tools\meta-dumper\meta-pipeline.py
msbuild C:\Users\canna\Desktop\Workspace\realm-engine-client\internal\il2cpp-dll-injection.sln /p:Configuration=Release /p:Platform=x64 /m /v:minimal
```
*(Note: `tools/meta-dumper/update-headers.bat` and `internal/internal.sln` do not exist.)*

---

## 8. Protocol Appendices (Verified)

### Appendix A: RotMG TCP / RC4 Wire Format
- **Frame:** `[4B BE total length][1B packet ID][RC4 body]` (`body_len = total_len - 5`)
- **RC4 keys:** Client→Server `5a4d2016bc16dc64883194ffd9` · Server→Client `c91d9eec420160730d825604e0`
- **Cipher reset:** Fresh RC4 state per TCP connection
- **NEWTICK status count:** `int16` (NOT `compressedInt`)

### Appendix B: Verified Stat IDs (`StatType.ts` + `glow.ts`)
| ID | Stat | Notes |
|---|---|---|
| 0 / 1 | `MaxHP` / `HP` | Base |
| 3 / 4 | `MaxMP` / `MP` | Base |
| 8–11 / 12–19 | `Inventory0..3` / `4..11` | Equipment (0–3) / Inventory (4–11) |
| 20 / 21 / 22 / 26 / 27 / 28 | `ATK` / `DEF` / `SPD` / `VIT` / `WIS` / `DEX` | Base |
| **29** / **95** | **`Effects` / `Effects2`** | Two 32-bit condition bitmasks (note: `Effects2` is **95**, not 96) |
| 46–53 | Combined gear + exalt boosts | HP(46), MP(47), ATK(48), DEF(49), SPD(50), VIT(51), WIS(52), DEX(53) |
| **59** / **99** | **`STAT_GLOWING` / `STAT_SUPPORTER`** | Used by `client/plugins/glow.ts` (`RED=100`, `PURPLE=1`) |
| 75 / **130** | `HasBackpack` / **`BackpackTier`** | `BackpackTier`: `0` = none, `8` = backpack (1 tab), `16` = backpack + extender (2 tabs) |
| 76 | `Skin` | Visual skin ID |
| 105–112 | `WireExalt*` slices | ATK(105), DEF(106), SPD(107), VIT(108), DEX(109), WIS(110), MaxHP(111), MaxMP(112) |
| 116–118 | `QuickSlot0..2` | Quick slots |
| 131–146 | `Backpack0..15` | Tab 1 = `131–138`, Tab 2 (extender) = `139–146` |

### Appendix C: Verified IPC Message Types (`contract.ts` + `IpcBridge.cpp`)
| Type | Direction | Notes |
|---|---|---|
| `hello` | DLL → Client | `{version:3, protocol:"bridge-v3", features:[...]}` (no reply; triggers feature replay) |
| `heartbeat` / `heartbeatResp` | Bidirectional | 5s interval, 3 consecutive misses = disconnect |
| `player` | DLL → Client | `{alive, hp, maxHp, def, posX, posY}` every 200ms |
| `threats` | DLL → Client | `1;<ground>;<threats>;<T>` (schema v1 → Auto-Nexus) |
| `aim` | DLL → Client | 15 `;`-separated tokens (schema v2 → Killaura `PLAYERSHOOT`) |
| `navStatus` | DLL → Client | `{goalKind, goalId, generation, state, reason}` |
| `hotkeyEvent` | DLL → Client | `{pluginId, action, value}` |
| `unresolvedClasses` | DLL → Client | `{classes:"..."}` diagnostic alert only (no reply) |
| `setFeature` | Client → DLL | `{key, valueType:"b"\|"n"\|"s", value}` — **sole Client→DLL command message** |

---

## 9. Next Phases: Migrating In-Game ImGui DLL to Rust `egui`

> **Goal:** Eliminate C++ ImGui (`internal/vendor/imgui` + `internal/src/gui/*`) from `dank-realm.dll` and render all in-game overlays, debug visualizations, and optional quick-toggle HUD in Rust (`egui`), while keeping `dank-realm.dll` lean and focused on IL2CPP hooks/reads.

### Phase A: Overlay & Shared-State Transport (DLL → Rust)
1. **Define compact telemetry/draw stream over IPC (or shared memory ring buffer):**
   - Extend `IpcBridge` (`dank-realm.dll` → `DankRealm.exe`) with camera view/projection parameters (`worldToScreen` matrix or `camX, camY, camAngle, zoom, viewportW, viewportH`) + active debug primitives (dodge path points, projectile predictions, KillAura circle, BagLooter target, AutoNexus threshold ring).
   - Keep `dank-realm.dll` purely headless for UI — remove `ImGui_ImplDX11_*`, `ImGui_ImplWin32_*`, and `WndProc` input hooking once Phase B/C are live.
2. **Bidirectional toggle sync:**
   - Forward hotkey toggles (`hotkeyEvent`) and any in-overlay `egui` changes back into `AppState` (`last_sent_features` + `plugin-config.json` + React UI `emit`).

### Phase B: Rust `egui` Overlay Host (`dank-egui-template`)
1. **Create transparent click-through DX11/wgpu `egui` overlay crate** (e.g. `dank-overlay` or `egui-overlay` workspace member) anchored to the `RotMG Exalt` HWND (`GetWindowRect` / `GetClientRect` tracking, `WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOPMOST`).
2. **Hotkey-gated interactive mode:**
   - Default to click-through (`WS_EX_TRANSPARENT`) during gameplay so mouse/keyboard never snag.
   - Toggle interactive `egui` HUD on `Insert` / configurable hotkey to adjust live combat/dodge/visuals without alt-tabbing to `DankRealm.exe`.

### Phase C: Port ImGui Tabs & World Overlays to `egui`
1. **World-space overlays (Painter API):**
   - Port `AutoDodge` (`xDodge`, `uDodge`, `zDodge`, `RE++`) path + predicted projectile vectors, `AutoNexus` danger indicators, `KillAura` range ring, and `BagLooter` target marker to `egui::Painter` using the synced camera transform.
2. **Diagnostic & Tuning Panels:**
   - Port `PlayerTAB` (live stats/equipment/conditions), `OffsetsTAB` (`OFFSET HEALTH` / unresolved classes), and `CombatTAB` / `CameraTAB` live sliders to `egui` windows, reading/writing the single source of truth in `AppState`.

### Phase D: Decommission C++ ImGui & Final Footprint Cleanup
1. Remove `internal/vendor/imgui`, `internal/src/gui/*`, and `Present`/`WndProc` ImGui hooks from `il2cpp-dll-injection.vcxproj`.
2. Rebuild `dank-realm.dll` (smaller binary, faster compile, zero D3D11/ImGui state conflicts with Unity) and re-bundle into standalone `DankRealm.exe`.
