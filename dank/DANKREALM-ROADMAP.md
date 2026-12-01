# DankRealm — Master Architecture & Rebuild Roadmap

> **Master handoff document** — drop this into a fresh chat alongside the three detailed audits (`BRIDGE-AUDIT.md`, `PROXY-PLUGIN-AUDIT.md`, `DLL-STATE-AUDIT.md`). Replaces the old `phase-1` through `phase-4` documents with a single, code-verified plan.
>
> **Updated Status (Phases 0–3 Implemented):**
> - **Phase 0 (NEWTICK DLL injection):** Complete (`resolved 143 / fallback 0 / suspect 0 / pending 0`).
> - **Phase 1 (Bridge & UI wiring):** Complete (`last_sent_features` replay on `hello`, 5s `heartbeat`, `select` enum indices, `BackpackTier >= 8 / >= 16`, `parse_reconnect`, `load_plugin_config` / `save_plugin_config` + favorites persistence).
> - **Phase 2 & 3 (Proxy rewriting & feeds):** Complete (`TCP_NODELAY`, Glow, Spoofing, Anti-Debuffs grouped Client Side No-DC vs Server Side DC-possible, Chat Filter, Anti-Lag with player/guild/pet size & hiding, Auto-Nexus `ESCAPE` + burst/prediction, `navMapInfo`/`udodgePacketShot`/`udodgeAoePacket` feeds, Auto-Follow via `walkTarget`, async `dankrealm.log`).
> - **Combat, Dodge, Loot & Safe-Zone Fixes:** Fixed `ShootRuntime::ResolveSWA()` and `CallShootWithAngle()` (`MethodInfo*` + `AutoFire` support for both `AutoAim` and `KillAura`), fixed `FH_INT_BOOL` (`f.Bool()`) unlocking all dodge/overlay debug toggles, fixed `KillAura` overlay live camera anchoring, gated combat/dodge/follow in safe zones (`inSafeZone`), implemented proxy-side `Auto Loot` (`INVENTORYSWAP` + `Big Loot Bags` + `Scale Bag Types` + `game-data.json` catalog), added `Damage Sniffer` live scroll log, and removed non-working `speed-hack` and `noclip`.
> - **Remaining / Stubbed:** `auto-ability` UI configs are wired/persisted, while execution remains stubbed in `CombatTAB.cpp`.

---

## Current State Summary

### What Works Today ✅
- **Tauri 2 + Rust + React 19 shell** builds and launches (`DankRealm.exe`), frameless transparent window with 5 strain themes, custom window controls (`capabilities/default.json`), and React `ErrorBoundary`.
- **Native Windows plumbing** in Rust (`exalt_finder.rs`, `game_hooker.rs`, `injector.rs`, `process.rs`): auto-detects RotMG Exalt (Steam VDF / registry / fallback), installs/verifies `winhttp.dll` shim, injects `realm-engine.dll` in-process via `CreateRemoteThread` + `LoadLibraryA` (no `injector.exe`).
- **TCP passthrough proxy (`127.0.0.1:2050`)**: zero-latency raw forwarding with panic-safe RC4 decrypt-copy parser (`proxy.rs`, `packet_parser.rs`) + `winhttp.dll` `rotmg_proxy_target_{PID}.txt` target resolution.
- **Local player parsing & Home dashboard**: extracts stats (HP/MP/ATK/DEF/SPD/DEX/VIT/WIS/Fame/Stars/Guild/Level/Equipment/Inventory/Backpack/Map/Death) from `CREATESUCCESS`, `UPDATE`, `NEWTICK`, `MAPINFO`, `DEATH`; renders class sprites (`players.png`) and item sprites (`renders.png`); preserves map name across character switches; reads local build version + mtime in Game Updater card.
- **Named-pipe IPC server (`\\.\pipe\lfg-dev-bridge`)**: protocol v3 `hello`, replies to DLL `heartbeat`, receives DLL `player` telemetry, implements `setFeature` (`valueType: "b"|"n"|"s"`), pushes `clientDefense` / `clientClassType` / `clientSpeed` on every `PlayerUpdate`.
- **Plugin UI & backend scaffolding**: 21 plugin definitions (179 settings) in `dank/ui/src/plugins.ts`; `save_plugin_config` / `load_plugin_config` (`%APPDATA%/DankRealm/plugin-config.json`) and `set_proxy_plugin` implemented in `main.rs`; dead-code Glow/Anti-Debuffs/Reconnect rewriters written in `packet_parser.rs:737-961`; `resolver.rs` SHA-256 `GameAssembly.dll` hashing & cache stub ready.

### What's Broken / Missing (Verified Root Causes) ❌

**Critical — Why Features Don't Work Today:**
1. **DLL injected too early → causes the 25 stale offsets!** (`dank/src/main.rs:154, 468-483`)
   - All 4 reported classes (`CameraManager`, `EquipmentManager`, `CMFPKCJHKKB` [XmlTileProperties — misread earlier as `QMFPKCJHKKB`], `HBEAKBIHANL` [Projectile]) **still exist verbatim** in the current game build (`tools/meta-dumper/captured/type-dump.txt`).
   - `il2cpp_class_for_each` only returns *initialized* classes (`RuntimeOffsets.cpp:888`), and `EnsureAll()` permanently gives up after `kGiveUpMs = 5000ms`. Electron injects on the **first `NEWTICK`** (when in-world). DankRealm injects **2–3s after process launch** (still on loading/char-select), so `EnsureAll()` times out and `BootGate` holds dodge features!
2. **UI plugin toggles & settings are broken/unwired** (`dank/ui/src/App.tsx`):
   - `togglePlugin` (`App.tsx:639`) only mutates React state — **never invokes Rust / DLL**.
   - `select` dropdowns (`App.tsx:757`) send display strings (`"Unified (RE++ x PJDodge)"`, `"Closest to mouse"`) instead of integer enum indices (`0..7`, `0..2`), which `FeatureCommandRegistry.cpp` parses via `atoi()` → **`0` (`Off`)**!
   - `App.tsx:659` checks `dodgeMode` instead of `autoDodgeMode`, hiding all Auto Dodge mode settings.
   - `load_plugin_config` / `save_plugin_config` and `set_proxy_plugin` (for `_ui_` keys) are implemented in `main.rs` but **never called** by `App.tsx`; `internalUnloadDll` button has no `onClick`.
3. **No feature cache / replay on DLL connect** (`dank/src/ipc_bridge.rs`):
   - Electron caches every `setFeature` call and calls `replayAllFeatureState()` immediately after `hello`. DankRealm sends nothing on connect, leaving the DLL at all-OFF defaults.

**Important — Required for Hybrid & Proxy-Side Features:**
4. **Missing proxy → DLL `setFeature` feeds**: `playerColliderSceneReset = 1` & `navMapInfo = "0,0"` on `HELLO`; `navMapInfo = "{w},{h}"` on `MAPINFO`; `enemyHiddenHelperTypes` from `objects.xml`; `udodgePacketShot` on `ENEMYSHOOT` (plus `"clear"` on `MAPINFO`); optional `udodgeAoePacket` / `udodgeServerAnchor*`.
5. **Inbound DLL → Client buses discarded** (`ipc_bridge.rs:291-295`): `threats` (for proxy Auto-Nexus), `aim` (for proxy Killaura `PLAYERSHOOT` origin rewrite), `navStatus` (for scripts), `hotkeyEvent` (in-game plugin toggles), and `unresolvedClasses` (UI warning) are currently dropped or stderr-logged only.
6. **Passthrough proxy blocks packet modification/injection**: Glow, Anti-Debuffs, Anti-Lag, Chat Filter, Spoofing, Killaura `PLAYERSHOOT` rewrite, and proxy-injected Auto-Nexus `ESCAPE` require selective packet rewriting (and fixing `stackCount` preservation in `packet_parser.rs:883,921`).
7. **Small verified bugs**:
   - `BackpackTier` (`App.tsx:400-401`, `packet_parser.rs:541-546`): uses `>= 1` / `>= 2` instead of `>= 8` / `>= 16` (`0` = none, `8` = backpack, `16` = backpack + extender).
   - `parse_reconnect` (`packet_parser.rs:1111`): never populates `self.pending_reconnect` (only dead-code `rewrite_reconnect` does).
   - `ipc_bridge.rs`: validates `version == 3` but not `protocol == "bridge-v3"`; doesn't send periodic client→DLL `heartbeat` pings.
   - `followEntityActive` / `followEntityName`: no C++ handler in `FeatureCommandRegistry.cpp` (no-op in both Electron and DankRealm).

---

## Verified Architecture Diagram

> **Key architectural truth:** The C++ DLL reads enemies, projectiles, tiles, and local player state **directly from IL2CPP memory**. `threats`, `aim`, `navStatus`, and `player` flow **DLL → Client**. The **Client → DLL** command channel is strictly `setFeature` (`valueType: "b"|"n"|"s"`) + `heartbeat`/`heartbeatResp`.

```text
┌──────────────────────────────────────────────────────────────────────┐
│ DankRealm.exe (Tauri 2 + Rust + React 19)                            │
│                                                                      │
│  ┌──────────────────┐   Tauri cmds    ┌───────────────────────────┐  │
│  │ React 19 UI      │◄───────────────►│ AppState (main.rs)        │  │
│  │ - Home / Plugins │  save/load cfg  │ - last_sent_features map  │  │
│  │ - Accounts / Etc │  set_feature    │ - proxy_plugin_config     │  │
│  └──────────────────┘  set_proxy_...  │ - proxy_player / world    │  │
│                                       └─────┬──────────────┬──────┘  │
│                                             │              │         │
│  ┌──────────────────────────────────────────▼──┐   ┌───────▼──────┐  │
│  │ IPC Bridge (\\.\pipe\lfg-dev-bridge, v3)    │   │ TCP Proxy    │  │
│  │  Client → DLL:                              │   │ 127.0.0.1:   │  │
│  │   • setFeature (replay on hello + live)     │   │ 2050         │  │
│  │   • clientDef/Spd/Class, navMapInfo,        │◄──┤              │  │
│  │     colliderReset, hiddenHelpers, shotFeed  │   │ • Parse S↔C  │  │
│  │   • heartbeat / heartbeatResp               │   │ • Inject DLL │  │
│  │  DLL → Client:                              │   │   on 1st     │  │
│  │   • hello, heartbeat, player (200ms)        │   │   NEWTICK    │  │
│  │   • threats (→ Auto-Nexus)                  │──►│ • Selective  │  │
│  │   • aim     (→ Killaura PLAYERSHOOT)        │   │   rewrite    │  │
│  │   • navStatus, hotkeyEvent, unresolvedCls   │   │   (Phase 3)  │  │
│  └──────────────────────┬──────────────────────┘   └───────┬──────┘  │
│                         │                                  │         │
│  ┌──────────────────────┴──────────────────────────────────┴──────┐  │
│  │ Future: Dynamic Metadata Resolver (Phase 4) · ScriptHost (Ph5) │  │
│  └────────────────────────────────────────────────────────────────┘  │
└─────────────────────────┼──────────────────────────────────┼─────────┘
                          │ Named Pipe                       │ TCP (via winhttp.dll)
                          ▼                                  ▼
           ┌──────────────────────────────┐     ┌────────────────────┐
           │ realm-engine.dll (C++ IL2CPP)│     │ RotMG Exalt        │
           │ • Reads entities/proj/tiles  │     │ (Unity 6 / IL2CPP) │
           │   directly from game memory  │     └────────────────────┘
           │ • Auto-Aim, Auto-Fire,       │
           │   7x Auto-Dodge, Speed,      │
           │   NoClip, Collider, Camera,  │
           │   FPS, Socket, ImGui overlay │
           └──────────────────────────────┘
```

---

## Unified Rebuild Roadmap (Phases 0 – 6)

### Phase 0: Fix DLL Injection Timing & Verify Offsets (~0.5–1 day)
**Goal:** Eliminate the 25 `STALE (no class)` offsets so `BootGate` clears and every DLL memory feature resolves cleanly.

**Tasks:**
- [ ] Trigger `injector::inject()` from `dank/src/proxy.rs` on the **first `NEWTICK`** packet (matching `client/src/index.ts:163` and `internal/src/bootstrap/main.cpp:86-88`).
- [ ] Remove premature 2s/3s post-spawn injection from `launch_game` (`main.rs:154`) and `spawn_game_watcher` (`main.rs:468-483`); keep `launch_game` focused on installing `winhttp.dll` + launching `RotMG Exalt.exe` and tracking PID.
- [ ] Smoke-test in-game: open ImGui **Test → OFFSET HEALTH** — verify `CameraManager`, `EquipmentManager`, `CMFPKCJHKKB` (XmlTileProperties), and `HBEAKBIHANL` (Projectile) resolve green.
- [ ] *(Only if a future game patch rotates names)* Run `tools/meta-dumper/dump-and-generate.py` → `meta-pipeline.py` (or `tools/gen-il2cpp-headers.ps1`) and rebuild with `msbuild internal\il2cpp-dll-injection.sln /p:Configuration=Release /p:Platform=x64`.

**Unlocks:** Full DLL memory health (`CameraManager`, `EquipmentManager`, `XmlTileProperties`, `Projectile`).

---

### Phase 1: Wire UI Controls, Config Persistence & IPC Replay (~1–2 days)
**Goal:** Every toggle and setting in the DankRealm UI persists to disk, sends the exact wire value `FeatureCommandRegistry.cpp` expects, and replays automatically whenever the DLL connects.

**Tasks:**
- [ ] **Backend feature cache + replay (`main.rs`, `ipc_bridge.rs`)**:
  - Store `last_sent_features: HashMap<String, serde_json::Value>` in `AppState::Inner` (excluding one-shots `internalUnloadDll` and `scriptNavigationGoal`).
  - Update `set_feature` and `set_plugin_setting` to always upsert into `last_sent_features` (even before DLL connects), then send if connected.
  - Immediately after `hello` validates in `ipc_bridge.rs`, replay every cached entry via `send_feature_value()`.
  - Validate `protocol == "bridge-v3"` on `hello`, and add periodic 5s client→DLL `heartbeat` pings (disconnect after 3 misses).
- [ ] **Fix React UI wiring (`dank/ui/src/App.tsx` & `plugins.ts`)**:
  - Wire `togglePlugin` to send the plugin's primary enable/disable key (e.g. `autoAimEnabled`, `autoDodgeMode = 0`/saved mode, `speedHackMult = 1.0`/saved mult, etc.) and proxy plugin toggles.
  - Fix `select` controls (`App.tsx:757`) to emit the exact value `FeatureCommandRegistry.cpp` expects (integer index `0, 1, 2...` for `autoAimMode`, `autoDodgeMode`, `killauraMode`, `reppMode`, `xdodgeAutoLock`, `xdodgeFutureSample` — NOT display labels!).
  - Fix `App.tsx:659` (`dodgeMode` → `autoDodgeMode` matched against option label/value) so all 7 Auto Dodge mode panels render.
  - Forward `_ui_` proxy plugin keys to `invoke("set_proxy_plugin")` and wire `type === "button"` (`internalUnloadDll`).
  - Load saved plugin config on startup (`load_plugin_config`), seed `last_sent_features` + `proxy_plugin_config`, and debounce-save on changes (`save_plugin_config`).
  - Forward DLL `hotkeyEvent` messages to update UI/Rust toggle state; surface `unresolvedClasses` as a UI warning.
- [ ] **Quick verified bug fixes**:
  - Fix `BackpackTier` in `App.tsx:400-401` (`bpTier >= 8` / `bpTier >= 16`) and `packet_parser.rs:541-546` (use `.max(8)` / `.max(16)`, not `.max(1)` / `.max(2)`).
  - Fix `parse_reconnect` (`packet_parser.rs:1111`) to populate `self.pending_reconnect`.
  - Sync StatusBar version badge (`App.tsx:365`) with `tauri.conf.json`.

**Unlocks:** **ALL pure-DLL features work end-to-end** — Auto-Aim, Auto-Fire, Auto-Dodge (all 7 engines), Speed Hack, Collider, Player Noclip, Camera Controls, FPS Setter, Socket, and Skin/Pet/Title/Entrance Overrides!

---

### Phase 2: Proxy → DLL Context Feeds, World State & Inbound Buses (~2–3 days)
**Goal:** Give the DLL its missing server-side context feeds and decode the DLL's inbound `threats` / `aim` / `navStatus` buses for hybrid plugins.

**Tasks:**
- [ ] **Proxy → DLL `setFeature` feeds**:
  - Parse client→server `HELLO` in `drain_client_packets()` → send `playerColliderSceneReset = 1` and `navMapInfo = "0,0"`.
  - On `MAPINFO`: keep `width`/`height` and send `navMapInfo = "{width},{height}"` (and `udodgePacketShot = "clear"`).
  - Load `objects.xml` (from game data dir) in Rust → compute hidden-helper enemy types and send `enemyHiddenHelperTypes` (chunked ≤4095B with `+` prefix) on every DLL `hello`.
  - Parse `ENEMYSHOOT` → track active enemy projectiles (`ProjectileTracker` port) and push `udodgePacketShot` recovery strings to DLL for UDodge.
  - *(Optional UDodge polish)* Parse `AOE` / `MOVE` / `GOTO` → feed `udodgeAoePacket` and `udodgeServerAnchor*` / `udodgeMoveEnvelope*`.
- [ ] **World & Player State enrichment (`packet_parser.rs` / new `world_state.rs`)**:
  - Track `entities: HashMap<i32, TrackedEntity>` across `UPDATE` (`newObjs` + `drops`), `NEWTICK`, `GOTO`, `DEATH`.
  - Parse gear+exalt bonus stats (`46–53`), exalt wire slices (`105–112`), condition effects (`29`, `95`), quick slots (`116–118`), `QUESTOBJECTID`, and `DAMAGE`.
  - Ensure `clientDefense` / `clientSpeed` pushed to DLL include gear+exalt bonuses (matching `auto-aim.ts:120, 134`).
- [ ] **Decode inbound DLL → Client buses (`ipc_bridge.rs`)**:
  - Decode `threats` (schema v1: `1;<ground>;<threats>;<T>`) → store in shared `ThreatBus` with timestamp age gate (`≤100ms`).
  - Decode `aim` (schema v2: 15 `;`-separated tokens with `ox/oy/generation`) → store in shared `AimBus` with age gate (`≤80ms`).
  - Decode `navStatus` → store/emit for Phase 5 script navigation.
- [ ] **Auto-Nexus decision engine (Rust)**:
  - Port confirmed HP + burst guard + `ENEMYSHOOT`/`PLAYERHIT` hit ledger + `ThreatBus` forecast + safe-zone map check (triggers `ESCAPE` injection once Phase 3 lands).

**Unlocks:** Full UDodge packet-shot/nav/AoE parity, Auto-Aim hidden-helper filtering, Auto-Ability safe-zone & range gating, Auto-Nexus threat analysis, Damage Sniffer, enriched Character UI.

---

### Phase 3: Selective Packet Rewriting & Proxy-Side Plugins (~2–3 days)
**Goal:** Re-enable packet modification, injection, and suppression without data starvation.

**Tasks:**
- [ ] **Deadlock-free selective framing (`proxy.rs`, `packet_parser.rs`)**:
  - Enable `set_nodelay(true)` on both TCP streams; keep S→C and C→S cipher streams independent (no cross-direction lock on hot path).
  - Frame and immediately flush each complete packet; re-encrypt unchanged packets directly with `send_cipher` and only re-serialize when a hook marks a packet modified (or stay in zero-copy passthrough when no rewrite/inject/suppress feature is active).
  - Fix `read_and_rewrite_status` (`packet_parser.rs:883,921`) to preserve `stack_count` instead of writing `0`.
  - Wire `rewrite_reconnect` + `HELLO` key restoration if server-switching/IP-connect plugins are needed.
- [ ] **Wire proxy-side & hybrid plugins**:
  - **Glow** (Red/Purple — stats 59 & 99 on `UPDATE`/`NEWTICK` — rewriter already written!).
  - **Anti-Debuffs** (clear bits on stats 29 & 95 + suppress `PLAYERHIT` debuff hits).
  - **Auto-Nexus `ESCAPE` injection** (synthesize & send C→S `ESCAPE` from Phase 2 decision engine).
  - **Killaura `PLAYERSHOOT` rewrite** (optional origin rewrite from Phase 2 `AimBus` with serialize-identity self-check).
  - **Anti-Lag** (strip particles / `SHOWEFFECT` / `ALLYSHOOT`), **Chat Filter** (`TEXT` suppression), **Spoofing** (name/stars/guild), **Damage Sniffer**, **Packet Logger**.

**Unlocks:** Glow, Anti-Debuffs, Auto-Nexus (proxy `ESCAPE`), Killaura (outbound), Anti-Lag, Chat Filter, Spoofing, Damage Sniffer, Packet Logger.

---

### Phase 4: Dynamic Metadata Resolution (~3–5 days, from old Phase 1)
**Goal:** RotMG game patches never require rebuilding `realm-engine.dll`.

**Tasks:**
- [ ] **DLL dynamic BeeByte map (`internal/src/game/symbols/BeebyteDynamic.h`, `GameClasses.cpp`)**:
  - Read `beebyte-map.json` from `%LOCALAPPDATA%/DankRealm/il2cpp-meta/` at init; fall back to compiled `BeebyteName.h` if absent.
  - Add JSON emitter to `tools/meta-dumper/meta-pipeline.py` as an immediate test harness.
- [ ] **Native Rust metadata capture (`dank/src/resolver.rs`)**:
  - Build on existing SHA-256 `GameAssembly.dll` hashing + cache (`resolver.rs:32-79`).
  - Port `tools/meta-dumper/dump-and-generate.py` + `meta-pipeline.py` `ReadProcessMemory` capture to native `windows-sys` (capture decrypted header/sections from running game memory, extract string table → write cached `beebyte-map.json` when hash changes).
- [ ] **IPC hot-reload & StatusBar**:
  - Add `reloadNameMap` (Client → DLL) and `resolverStatus` (DLL → Client) IPC messages.
  - Show live `IL2CPP resolved (N types, M BeeByte)` in StatusBar.

**Unlocks:** Patch-proof DLL resolution without VS/MSBuild rebuilds.

---

### Phase 5: Script Engine, SDK v2, Accounts & UI Polish (~1–2 weeks, from old Phase 3)
**Goal:** Run user `.mjs` scripts natively on DankRealm, manage accounts, and finish dashboard parity.

**Tasks:**
- [ ] **Rust ScriptHost**: embed JS runtime (`rquickjs` or `deno_core`), port `@realmengine/sdk` surface (entity queries, tile/map access, DLL `threats`/`aim`/`navStatus`, packet hooks, `scriptNavigationGoal` / `scriptCombatTargetId` / `scriptEnemyLockId`).
- [ ] **Scripts Tab**: script browser, live console/debugger, hot-reload, pause/resume, error surfacing.
- [ ] **Accounts Tab**: implement `get_accounts`, `add_account`, `launch_account` (already declared in `native.ts`), multi-account launch support.
- [ ] **UI & UX Polish**: skin sprite rendering (`skin` stat 76 + atlas), exaltation & effective max HP/MP display, DLL/proxy log viewer panel, remove unused stubs in `native.ts`, decide on `followEntityActive`/`followEntityName` (implement in C++ or remove dead plugin).

**Unlocks:** User scripts (Farmer, etc.), Account management, full Electron dashboard parity.

---

### Phase 6: Standalone Release, Licensing & Electron Retirement (~1 week, from old Phase 4)
**Goal:** Ship `DankRealm.exe` as a finished standalone product and retire the Electron stack.

**Tasks:**
- [ ] **Branding**: final app icon/splash, replace remaining "Realm Engine" references with "Dank Realm".
- [ ] **Distribution**: NSIS installer + portable build via Tauri bundler (~5MB exe + bundled `realm-engine.dll` and `winhttp.dll`), code signing (reliable timestamp URL or offline sign), auto-updater pointing at distribution server.
- [ ] **Licensing**: integrate custom licensing / HWID + session auth (matching DankLoader model).
- [ ] **Retirement & cleanup**: create a final Electron git tag, archive/remove Electron `client/` runtime (keeping `internal/` C++ DLL, `client/winhttp-proxy/`, and canonical `packet-definitions.json` / `stat-types.json`), retire Python meta scripts & `Il2CppInspector` once native resolver is proven, update `README.md` / `SETUP.md` / `CONTRIBUTING.md`.

---

## Feature Dependency Matrix

| Feature | Ph 0 (Inject Timing) | Ph 1 (UI + Replay) | Ph 2 (Feeds + Buses) | Ph 3 (Rewrite) |
|---|:-:|:-:|:-:|:-:|
| **FPS Setter** | | ✅ | | |
| **Socket (Full Lag)** | | ✅ | | |
| **Speed Hack** | ✅ | ✅ | | |
| **Collider Manipulation** | ✅ | ✅ | ⚡ *(scene reset)* | |
| **Player Noclip** | ✅ | ✅ | | |
| **Camera Zoom / Angle / Center** | ✅ | ✅ | | |
| **Cosmetic Overrides (DLL)** | ✅ | ✅ | | |
| **Auto-Aim** | ✅ | ✅ | ⚡ *(hidden helpers)* | |
| **Auto-Fire** | ✅ | ✅ | | |
| **Auto-Dodge (all 7 modes)** | ✅ | ✅ | ⚡ *(navMapInfo + shot/AoE feeds)* | |
| **Auto-Ability** | ✅ | ✅ | ⚡ *(safe-zone/range)* | |
| **Auto-Nexus** | ✅ | ✅ | ✅ *(threats + ledger)* | ✅ *(`ESCAPE` inject)* |
| **Killaura** | ✅ | ✅ | ✅ *(aim bus)* | ✅ *(`PLAYERSHOOT`)* |
| **Glow (Red / Purple)** | | ✅ *(`_ui_` wire)* | | ✅ |
| **Anti-Debuffs** | | ✅ *(`_ui_` wire)* | | ✅ |
| **Anti-Lag / Chat Filter / Spoofing** | | ✅ | | ✅ |
| **Damage Sniffer / Packet Logger** | | ✅ | ✅ | |
| **Auto Follow** | — | — | — | ❌ *(no C++ DLL handler)* |

*(✅ = required, ⚡ = works without it, enhanced with it)*

---

## Estimated Timeline

| Phase | Effort | Cumulative | Milestone Unlocked |
|---|---|---|---|
| **Phase 0** | 0.5–1 day | 1 day | All 25 stale offsets green (`NEWTICK`-timed injection) |
| **Phase 1** | 1–2 days | 2–3 days | **All pure-DLL features work from DankRealm UI** (Auto-Aim, Auto-Fire, 7x Auto-Dodge, Camera, Speed, NoClip, Collider, FPS, Socket) |
| **Phase 2** | 2–3 days | 4–6 days | Proxy→DLL feeds + inbound `threats`/`aim`/`navStatus` + world state |
| **Phase 3** | 2–3 days | 6–9 days | Glow, Anti-Debuffs, Auto-Nexus `ESCAPE`, Killaura, Anti-Lag, Chat Filter, Spoofing |
| **Phase 4** | 3–5 days | 10–14 days | Patch-proof dynamic IL2CPP metadata resolution |
| **Phase 5** | 1–2 weeks | 3–4 weeks | Rust ScriptHost, SDK v2, Accounts UI, full polish |
| **Phase 6** | ~1 week | 4–5 weeks | Standalone `DankRealm.exe` installer, licensing, Electron retired |

**Fastest visible win:** **Phases 0 + 1 (~2–3 days)** fixes injection timing + UI wiring/replay and immediately unlocks **every pure-DLL combat, dodge, movement, camera, and FPS feature**!

---

## Build & Test Quick Reference

### Build DankRealm
```powershell
cd C:\Users\canna\Desktop\Workspace\realm-engine-client\dank\ui
npm run build
cd ..
cargo build
.\target\debug\DankRealm.exe
```
- **Tauri 2 gotcha:** Frontend assets are embedded at compile time via `tauri::generate_context!()`. Always run `cargo build` after `npm run build`. If WebView2 serves stale UI, delete `%LOCALAPPDATA%\games.tegridy.dankrealm`.
- **Windows Rust incremental bug:** Run `cargo clean && cargo build` if signatures change and the binary misbehaves.

### Rebuild `realm-engine.dll` (only when modifying C++ or after a breaking game patch)
```powershell
# Optional after a game patch:
python C:\Users\canna\Desktop\Workspace\realm-engine-client\tools\meta-dumper\dump-and-generate.py
python C:\Users\canna\Desktop\Workspace\realm-engine-client\tools\meta-dumper\meta-pipeline.py
# Build Release|x64 (outputs directly to client\assets\realm-engine.dll):
msbuild C:\Users\canna\Desktop\Workspace\realm-engine-client\internal\il2cpp-dll-injection.sln /p:Configuration=Release /p:Platform=x64 /m /v:minimal
```

---

## File References

### DankRealm Source (Modify These)
- `dank/src/main.rs` — Tauri commands, `AppState`, startup, game watcher
- `dank/src/ipc_bridge.rs` — Named-pipe server (`\\.\pipe\lfg-dev-bridge`, protocol v3)
- `dank/src/proxy.rs` — TCP proxy on `127.0.0.1:2050`, event routing, `PENDING_RECONNECT`
- `dank/src/packet_parser.rs` — RC4 cipher, packet parsing, `PlayerState`, disabled rewrite engine
- `dank/src/resolver.rs` — `GameAssembly.dll` SHA-256 hashing & metadata cache stub (Phase 4)
- `dank/src/exalt_finder.rs` · `game_hooker.rs` · `injector.rs` · `process.rs` — Native Windows helpers
- `dank/ui/src/App.tsx` — React 19 dashboard UI
- `dank/ui/src/plugins.ts` — 21 plugin definitions / 179 settings
- `dank/ui/src/native.ts` — Typed Tauri invoke wrappers

### Electron Reference (Read-Only)
- `client/src/bridge/contract.ts` — Canonical IPC wire contract + `DLL_FEATURE_KEYS`
- `client/src/bridge/InternalBridge.ts` — Pipe server, `replayAllFeatureState`, heartbeats
- `client/src/bridge/DllAimBus.ts` · `DllThreatBus.ts` · `DllNavigationBus.ts` · `HiddenHelperTypes.ts` — Bus decoders & feeds
- `client/src/proxy/ClientConnection.ts` · `ReconnectHandler.ts` — Full MITM rewrite + reconnect flow
- `client/src/state/GameWorldState.ts` · `PlayerData.ts` · `ProjectileTracker.ts` — World/player/projectile state
- `client/src/constants/StatType.ts` · `client/data/packet-definitions.json` · `client/data/stat-types.json` — Wire protocol definitions
- `client/plugins/*.ts` — 26 reference plugin implementations

### C++ DLL & Metadata Tooling
- `internal/CLAUDE.md` — DLL architecture guide
- `internal/docs/UPDATING_AFTER_GAME_PATCH.md` — Official game-patch update runbook
- `internal/src/core/ipc/IpcBridge.cpp` · `IpcMessages.cpp` — C++ pipe client & encoders
- `internal/src/features/control/FeatureCommandRegistry.cpp` — All `setFeature` key handlers
- `internal/src/core/runtime/RuntimeOffsets.cpp` · `BootGate.cpp` · `Il2CppResolver.cpp` — Offset resolution & gating
- `internal/src/game/symbols/BeebyteName.h` · `GameClasses.cpp` — BeeByte deobfuscation map
- `tools/meta-dumper/dump-and-generate.py` · `meta-pipeline.py` — Runtime IL2CPP metadata capture

### Detailed Companion Audits
- `dank/BRIDGE-AUDIT.md` — Verified IPC wire protocol, message directions, UI wiring bugs
- `dank/PROXY-PLUGIN-AUDIT.md` — Proxy architecture, packet gaps, feature matrix, selective rewrite design
- `dank/DLL-STATE-AUDIT.md` — Offset resolution root cause, `BackpackTier` / `StatType` details, dynamic resolver plan
