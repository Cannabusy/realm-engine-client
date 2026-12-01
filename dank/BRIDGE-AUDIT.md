# Bridge Communication Audit — DankRealm vs Electron Client

> Verified directly against `internal/src/core/ipc/IpcBridge.cpp`, `IpcMessages.cpp`, `internal/src/features/control/FeatureCommandRegistry.cpp`, `client/src/bridge/contract.ts`, `InternalBridge.ts`, `DllAimBus.ts`, `DllThreatBus.ts`, `DllNavigationBus.ts`, `dank/src/ipc_bridge.rs`, `dank/src/main.rs`, and `dank/ui/src/App.tsx`.

---

## A. IPC Protocol Overview

Both clients act as the **named-pipe server** on `\\.\pipe\lfg-dev-bridge`; the injected C++ DLL (`realm-engine.dll`) connects as the **pipe client**.

### Wire Format
```text
[4 bytes: payload length (little-endian u32)] [UTF-8 JSON payload]
```
- Plaintext flat JSON objects dispatched by `"type"`. No per-message `seq`/`mac` signing and no mutual-auth challenge.
- Protocol version: `3`, protocol tag: `"bridge-v3"`.

### Protocol v3 Handshake (Actual Wire Flow)
1. Client creates named pipe server `\\.\pipe\lfg-dev-bridge`.
2. Injected DLL connects (`CreateFileA`) and immediately sends:
   ```json
   {"type":"hello","version":3,"protocol":"bridge-v3","features":["autoDodge","autoAim"]}
   ```
3. Server validates `version === 3` and `protocol === "bridge-v3"`. **The server does NOT send a `hello` reply back to the DLL.**
4. Immediately after validating `hello`, Electron:
   - Emits `authenticated` (triggers `HiddenHelperTypes` push, etc.)
   - Calls `replayAllFeatureState()` — replays every cached `setFeature` key/value to the DLL
   - Starts bidirectional 5-second `heartbeat` / `heartbeatResp` liveness checks (disconnects after 3 consecutive misses)
5. Normal bidirectional traffic begins.

> **Important architectural correction:** The DLL reads enemies, projectiles, tiles, and local player state **directly from IL2CPP game memory**. `threats`, `aim`, `navStatus`, and `player` flow **DLL → Client** (not Client → DLL). On the **Client → DLL** side, the C++ DLL only parses three message types: `heartbeat`, `heartbeatResp`, and `setFeature` (`IpcBridge.cpp:196-245`). There is no `aimData`, `threatData`, `navData`, `playerPos`, `questTarget`, `configUpdate`, `featureState`, or `log` message in the protocol.

---

## B. Complete Message Inventory (`contract.ts` & `IpcBridge.cpp`)

| Message `type` | Direction | Payload / Purpose | Electron (`InternalBridge.ts`) | DankRealm (`ipc_bridge.rs`) |
|---|---|---|---|---|
| `hello` | DLL → Client | `{type, version:3, protocol:"bridge-v3", features:[...]}` — initiates session | ✅ Validates `version` + `protocol`, emits `authenticated`, replays features, starts heartbeat | ⚠️ Validates `version` only (skips `protocol` check); no replay; no outbound heartbeat |
| `heartbeat` | Bidirectional | `{"type":"heartbeat"}` — liveness ping (5s interval, 3 misses = disconnect) | ✅ Replies with `heartbeatResp` AND sends periodic `heartbeat` every 5s | ⚠️ Replies to DLL `heartbeat`, but never initiates client→DLL pings |
| `heartbeatResp` | Bidirectional | `{"type":"heartbeatResp"}` — liveness ack | ✅ Resets `missCount` | ❌ Ignored (since client doesn't send pings) |
| `player` | DLL → Client | `{alive, hp, maxHp, def, posX, posY}` every 200ms | ✅ Caches `lastDllDefense`, emits `message` | ✅ Stored in `AppState.player_data` (UI fallback when proxy inactive) |
| `threats` | DLL → Client | Compact versioned string `1;<ground>;<threats>;<T>` (schema v1) | ✅ Decoded by `DllThreatBus.ts` → consumed by proxy `auto-nexus` | ❌ Discarded (`_ => {}` at `ipc_bridge.rs:294`) |
| `aim` | DLL → Client | Compact 15-token string `2;<armed>;<mode>;<targetId>;<tx>;<ty>;<px>;<py>;<standoff>;<maxOffset>;<stamp>;<originValid>;<ox>;<oy>;<generation>` (schema v2) | ✅ Decoded by `DllAimBus.ts` → consumed by proxy `killaura` (`PLAYERSHOOT` origin rewrite) | ❌ Discarded (`_ => {}` at `ipc_bridge.rs:294`) |
| `navStatus` | DLL → Client | `{goalKind, goalId, generation, state, reason}` | ✅ Decoded by `DllNavigationBus.ts` → consumed by script navigation | ⚠️ Logged only (`ipc_bridge.rs:291`) |
| `hotkeyEvent` | DLL → Client | `{pluginId, action, value}` (in-game hotkeys: socket, noclip, plugin toggles) | ✅ Emitted to `DevServer` / `PluginManager` to toggle plugins & sync UI | ⚠️ Logged only (`ipc_bridge.rs:291`) |
| `unresolvedClasses` | DLL → Client | `{type:"unresolvedClasses", classes:"A,B,C"}` — diagnostic alert sent once after `RuntimeOffsets` 5s timeout | ✅ Emits `unresolvedClasses` to UI/WS for user warning (**does NOT send a reply back to DLL**) | ⚠️ Logged only (`ipc_bridge.rs:291`) |
| `setFeature` | Client → DLL | `{"type":"setFeature","key":"...","valueType":"b"\|"n"\|"s","value":...}` — **the sole command channel** for all toggles, numeric settings, and proxy→DLL feeds | ✅ Sent via `DllFeatureBus` → `InternalBridge.setFeature()`, cached in `lastSentFeatures`, replayed on reconnect | ⚠️ `send_set_feature` & `send_feature_value` implemented, **but NOT cached/replayed on connect** and **UI wiring is broken** (see Section D) |

---

## C. Client → DLL `setFeature` Contract (`FeatureCommandRegistry.cpp`)

Every toggle, slider, dropdown, and proxy-sourced telemetry feed uses `setFeature` with `valueType`:
- `"b"` — boolean (`true` / `false`)
- `"n"` — number (integer or float parsed via `atoi` / `atof`)
- `"s"` — string (`char[4096]`)

Unknown keys are **silently ignored** by design (`FeatureCommandRegistry.cpp:9-10`).

### 1. User-Controlled Plugin Keys (~150 keys in `contract.ts` `DLL_FEATURE_KEYS`)
All DLL combat, dodge, movement, camera, FPS, socket, and cosmetic override settings are individual `setFeature` keys (e.g., `autoAimEnabled`, `autoAimMode`, `autoDodgeMode`, `xdodgeDangerPenalty`, `udodgeLaneTiles`, `speedHackMult`, `colliderEnabled`, `colliderMultiplier`, `playerNoclipEnabled`, `cameraZoomActive`, `cameraZoomValue`, `targetFrameRate`, `socketHotkeyActive`, `skinOverrideEnabled`, `internalUnloadDll`).

> **Known broken in Electron & DLL alike (`contract.ts:152`):** `followEntityActive` and `followEntityName` have **no handler** in `FeatureCommandRegistry.cpp`. Auto Follow is currently a no-op in both clients.

### 2. Proxy-Generated Feeds Sent Over `setFeature`
Beyond UI settings, Electron's proxy/plugins continuously push a specific set of server-authoritative facts into the DLL via `setFeature`:

| `setFeature` Key | Value Type & Format | Trigger in Electron | DankRealm Status |
|---|---|---|---|
| `clientDefense` | `"n"` (total DEF) | Every `NEWTICK` (`auto-aim.ts:129`) | ✅ Sent in `proxy.rs:208` |
| `clientClassType` | `"n"` (class objectType) | Every `NEWTICK` (`auto-aim.ts:130`) | ✅ Sent in `proxy.rs:209` |
| `clientSpeed` | `"n"` (total SPD, clamped 0..200) | Every `NEWTICK` (`auto-aim.ts:136`) | ✅ Sent in `proxy.rs:211` |
| `playerColliderSceneReset` | `"n"` (`1`) | Every `HELLO` (`ReconnectHandler.ts:76`) | ❌ Not sent |
| `navMapInfo` | `"s"` (`"width,height"` or `"0,0"`) | `HELLO` (`"0,0"`) + `MAPINFO` (`GameWorldState.ts:255`) | ❌ Not sent |
| `enemyHiddenHelperTypes` | `"s"` (comma-separated decimal objectTypes, chunked ≤4095B with `+` prefix) | On DLL `authenticated` + `objects.xml` reload (`HiddenHelperTypes.ts`) | ❌ Not sent |
| `udodgePacketShot` | `"s"` (`"ownerId,bulletId,x,y,angle,speed,lifetimeMs,collHalf,laserDist"` or `"clear"`) | Every `ENEMYSHOOT` + `MAPINFO` clear (`ProjectileTracker.ts:117,146`) | ❌ Not sent |
| `udodgeAoePacket` | `"s"` (AoE packet payload) | `AOE` packet (`auto-dodge.ts`) | ❌ Not sent |
| `udodgeMoveEnvelope` / `udodgeMoveEnvelopeArmed` / `udodgeServerAnchorValid` / `udodgeServerAnchorX` / `udodgeServerAnchorY` / `udodgeServerPositionError` | `"n"` | `MOVE` / `GOTO` / `MAPINFO` (`auto-dodge.ts:56-75`) | ❌ Not sent |
| `showPluginFloatingText` | `"s"` (`"<Plugin>: Enabled\|Disabled"`) | Plugin toggle (`PluginManager.ts:232`) | ❌ Not sent |
| `pluginToggleHotkeys` | `"s"` | Hotkey registration (`DevServer.ts`) | ❌ Not sent |

---

## D. Critical Bugs in DankRealm's Current Bridge & UI Wiring

Even though `ipc_bridge.rs` already speaks the right `setFeature` wire format (`send_feature_value`), **almost nothing from the UI reaches the DLL correctly today** due to five concrete bugs:

1. **No feature cache or replay on DLL connect (`ipc_bridge.rs` + `main.rs`)**
   - `InternalBridge.ts` caches every `setFeature` call in `lastSentFeatures` (excluding one-shots `internalUnloadDll` and `scriptNavigationGoal`) and calls `replayAllFeatureState()` immediately after `hello`.
   - DankRealm has no `last_sent_features` map. When the DLL connects, it starts with every feature at its compiled default (`false` / `0`), completely out of sync with the UI.
   - *(Note: there is NO `featureState` response message from the DLL — sync works because the client is the source of truth and replays its full state on every connect, plus applies `hotkeyEvent` messages sent back by the DLL.)*

2. **UI sidebar plugin toggle NEVER calls the backend (`dank/ui/src/App.tsx:639-641`)**
   ```tsx
   const togglePlugin = useCallback((id: string) => {
     setPlugins((prev) => prev.map((p) => (p.id === id ? { ...p, enabled: !p.enabled } : p)));
   }, []);
   ```
   Toggling a plugin ON/OFF in the sidebar only flips React state — it never calls `set_feature`, `set_plugin_setting`, or `set_proxy_plugin`.

3. **Dropdown (`select`) controls send display label strings instead of numeric indices (`App.tsx:754-761` & `plugins.ts`)**
   - `FeatureCommandRegistry.cpp` parses `autoAimMode`, `autoDodgeMode`, `killauraMode`, `reppMode`, `xdodgeAutoLock`, etc. with `f.Int()` (`atoi(value)`).
   - `App.tsx` renders `<option key={o} value={o}>{o}</option>`, sending e.g. `"Unified (RE++ x PJDodge)"` or `"Closest to mouse"`.
   - `atoi("Unified (RE++ x PJDodge)")` evaluates to **`0`** (`Off` / `Closest to player`), so **Auto Dodge mode selection and Auto Aim mode selection silently fail**!

4. **Auto Dodge mode settings never render (`App.tsx:659`)**
   - `App.tsx:659` reads `values[\`${active.id}.dodgeMode\`]`, but the key in `plugins.ts:57` is `autoDodgeMode`. `dodgeMode` is always `""`, so every mode-specific setting for all 7 dodge engines is hidden.

5. **Persistence, `_ui_` proxy keys, and button actions are unwired in `App.tsx`**
   - `save_plugin_config` and `load_plugin_config` exist in `main.rs:355-374` (`%APPDATA%/DankRealm/plugin-config.json`), but `App.tsx` never calls either of them!
   - `set_proxy_plugin` exists in `main.rs:232-281`, but `App.tsx:628` skips all `_ui_` keys instead of invoking `set_proxy_plugin` for proxy/hybrid plugins.
   - `type === "button"` (`internalUnloadDll` at `App.tsx:770-776`) has no `onClick` handler.

---

## E. Gap Summary (Prioritized)

### P0 — Unlocks All Pure-DLL Features Immediately (Phase 1)
1. Add `last_sent_features: HashMap<String, serde_json::Value>` to `AppState` and replay all entries in `ipc_bridge.rs` immediately after `hello` (excluding `internalUnloadDll` and `scriptNavigationGoal`).
2. Fix `App.tsx`: wire `togglePlugin`, fix `select` controls to emit numeric indices (or option values matching `FeatureCommandRegistry.cpp`), fix `dodgeMode` → `autoDodgeMode`, wire `load_plugin_config` / `save_plugin_config`, wire `_ui_` proxy plugin calls to `set_proxy_plugin`, and wire `internalUnloadDll` button click.
3. Validate `protocol == "bridge-v3"` on `hello` and add client→DLL 5-second `heartbeat` liveness checks.

### P1 — Unlocks Proxy→DLL Context & Hybrid Features (Phase 2)
4. Send `playerColliderSceneReset = 1` + `navMapInfo = "0,0"` on `HELLO`, and `navMapInfo = "{w},{h}"` on `MAPINFO`.
5. Send `enemyHiddenHelperTypes` from `objects.xml` on DLL connect.
6. Decode inbound **DLL → Client** `threats` (schema v1) and `aim` (schema v2) payloads for proxy-side Auto-Nexus and Killaura.
7. Forward `hotkeyEvent` messages to update plugin state in Rust + React UI, and surface `unresolvedClasses` as a UI warning banner.

### P2 — UDodge Packet Recovery & Script Navigation (Phase 2 / Phase 5)
8. Send `udodgePacketShot` on `ENEMYSHOOT` (with `"clear"` on `MAPINFO`) + `udodgeAoePacket` / `udodgeServerAnchor*` for UDodge.
9. Decode `navStatus` for script navigation (`DllNavigationBus` equivalent).
