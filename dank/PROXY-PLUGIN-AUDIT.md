# Proxy & Plugin System Audit — DankRealm vs Electron Client

> Verified directly against `client/src/proxy/ClientConnection.ts`, `ReconnectHandler.ts`, `client/src/state/GameWorldState.ts`, `ProjectileTracker.ts`, `client/plugins/*.ts`, `dank/src/proxy.rs`, `dank/src/packet_parser.rs`, `dank/src/main.rs`, `dank/ui/src/plugins.ts`, and `dank/ui/src/App.tsx`.

---

## A. Proxy Architecture Comparison

Both clients listen on **`127.0.0.1:2050`** and rely on `winhttp.dll` (`client/winhttp-proxy/src/connect_hook.cpp`) to redirect the game's TCP connections to `127.0.0.1:2050` and write the original target IP to `%TEMP%\rotmg_proxy_target_{PID}.txt`.

### Electron (`ClientConnection.ts` — Full MITM Pipeline)
```text
Client → [Decrypt] → [Parse] → [Plugin Hooks: C→S] → [Modify / Suppress / Inject] → [Re-encrypt] → Server
Server → [Decrypt] → [Parse] → [Plugin Hooks: S→C] → [Modify / Suppress / Inject] → [Re-encrypt] → Client
```
Capabilities:
1. Full packet inspection, in-flight modification, injection (e.g., `ESCAPE` for Auto-Nexus), and suppression (e.g., `PLAYERHIT` for Anti-Debuffs, entities for Anti-Lag).
2. `GameWorldState` tracks all visible entities, tiles, and map dimensions from `MAPINFO` / `UPDATE` / `NEWTICK` / `GOTO` / `DEATH`.
3. `ProjectileTracker` tracks `ENEMYSHOOT` shots (for `auto-nexus` hit ledger + `udodgePacketShot` recovery feed to DLL).
4. `ReconnectHandler` rewrites `RECONNECT` to `127.0.0.1:2050`, restores keys on `HELLO`, and pushes `playerColliderSceneReset` + `navMapInfo` to the DLL.

### DankRealm (`proxy.rs` + `packet_parser.rs` — Passthrough + Parse Copy)
```text
Client → [Forward raw bytes immediately] → Server
         └→ [Copy] → [Decrypt copy] → [Advance client_recv_cipher]

Server → [Forward raw bytes immediately] → Client
         └→ [Copy] → [Decrypt copy] → [Parse local player] → [Update AppState + push DEF/SPD/Class to DLL]
```
Strengths & gaps:
1. ✅ **Zero-latency forwarding** — Raw TCP chunks go through untouched (`proxy.rs:106, 129`), wrapped in `catch_unwind` so a parser panic never stalls the game.
2. ✅ **Local player parsing works** — Extracts stats, equipment, inventory, backpack, map name, death, and pushes `clientDefense`, `clientClassType`, `clientSpeed` to the DLL on `PlayerUpdate`.
3. ✅ **Rewrite scaffolding already exists as dead code** — `packet_parser.rs:737-961` already has `rewrite_reconnect`, `rewrite_update`, `rewrite_newtick`, `apply_glow_rewrite`, and `apply_debuff_clear` (`#[allow(dead_code)]`).
4. ❌ **Passthrough cannot modify, inject, or suppress packets** — Glow, Anti-Debuffs, Anti-Lag, Chat Filter, Spoofing, Killaura `PLAYERSHOOT` rewrite, and proxy-injected Auto-Nexus `ESCAPE` are all blocked while passthrough is unconditional.
5. ❌ **No world/entity/projectile tracking** — `parse_update` and `parse_newtick` discard every object whose `object_id != self.player.object_id`.
6. ❌ **Client→Server packets are decrypted and discarded** — `drain_client_packets` (`packet_parser.rs:711-726`) advances `client_recv_cipher` without dispatching `HELLO`, `MOVE`, `PLAYERSHOOT`, or `PLAYERHIT`.

### Why Passthrough Was Adopted
An earlier dual-cipher rewrite pass caused **data starvation** (holding incomplete/queued bytes stalled the game stream). Passthrough fixed connection stability immediately, leaving the rewrite methods in `packet_parser.rs` disabled until selective buffering is wired safely.

---

## B. Packet Parsing Comparison

### Packets DankRealm Parses Today (`packet_parser.rs:969-979`)
| Packet | ID | Direction | What DankRealm Does | Status / Gaps |
|---|---|---|---|---|
| `MAPINFO` | 92 | S→C | Extracts `name`, `displayName` | ⚠️ Reads `_width`/`_height` and discards them — must send `navMapInfo` to DLL |
| `CREATESUCCESS` | 101 | S→C | Resets `PlayerState` (preserving `server` + `map_name`), stores `objectId`/`charId` | ✅ Working |
| `UPDATE` | 42 | S→C | Local player stats + position only | ⚠️ Ignores tiles, all other entities, and `drops` |
| `NEWTICK` | 10 | S→C | Local player stats + position (`int16` status count fixed) | ⚠️ Ignores all other entities; should also trigger first-time DLL injection |
| `RECONNECT` | 45 | S→C | Emits `ParsedEvent::Reconnect` | 🐛 **Bug:** `parse_reconnect` (`packet_parser.rs:1111`) never sets `self.pending_reconnect`, so `PENDING_RECONNECT` in `proxy.rs:235` is never set (realm hops currently rely on `winhttp.dll` `connect_hook.cpp`) |
| `DEATH` | 46 | S→C | Marks `alive = false`, `hp = 0` | ✅ Working |
| `TEXT` | 44 | S→C | Logs to stderr | ⚠️ Not yet filtered (Chat Filter) or surfaced to UI |
| `FAILURE` | 0 | S→C | Empty match arm (`TODO`) | ❌ Not parsed |

### Packets Needed for Feature Parity
| Packet | Direction | Why It Matters |
|---|---|---|
| `HELLO` | C→S | Trigger `playerColliderSceneReset = 1` and `navMapInfo = "0,0"` to DLL; restore key if rewriting `RECONNECT` |
| `ENEMYSHOOT` | S→C | Track server-stated bullet damage (for Auto-Nexus hit ledger) + send `udodgePacketShot` recovery feed to DLL |
| `PLAYERHIT` | C→S | Auto-Nexus hit ledger (deduct damage immediately before next server HP) + Anti-Debuffs suppression |
| `PLAYERSHOOT` | C→S | Hybrid Killaura origin rewrite using `DllAimBus` (`aim` messages from DLL) |
| `ESCAPE` | C→S (inject) | Proxy-side Auto-Nexus instant nexus packet injection |
| `AOE` | S→C | Send `udodgeAoePacket` to DLL for AoE packet dodging |
| `MOVE` / `GOTO` | C→S / S→C | Server anchor tracking (`udodgeServerAnchor*`, `udodgeMoveEnvelope*`) + entity teleport position correction |
| `DAMAGE` | S→C | Confirmed damage tracking (Auto-Nexus health evidence + Damage Sniffer) |
| `QUESTOBJECTID` | S→C | Quest target tracking (for scripts / UI) |
| `SHOWEFFECT` / `NOTIFICATION` / `ALLYSHOOT` | S→C | Anti-Lag stripping & script events |

---

## C. Plugin System Comparison

### Electron (`PluginManager.ts` + `PluginContext.ts` — 26 Plugins)
Full runtime plugin framework with `onEnable`/`onDisable`, `hookPacket` (C→S and S→C, with modify/suppress/inject), `on('clientConnected'|'clientDisconnected')`, `sendDllFeature`, `getDllThreats`, `getDllAim`, `GameWorldState`, and `GameDataLoader` (`objects.xml` / `tiles.xml`).

### DankRealm (`dank/ui/src/plugins.ts` — 21 Definitions, 179 Settings)
Currently a **declarative UI schema** in React + two Rust commands (`set_plugin_setting` for DLL keys, `set_proxy_plugin` for Glow/Anti-Debuffs).
- **Missing from `plugins.ts` compared to Electron's 26 plugins:** `ip-connect`, `o3-helper`, `rollback`, `safe-walk`, `server-switch`, `spoof-push-tiles` (and `admin-autododge` is folded into `admin`).
- **Critical UI wiring bugs in `App.tsx`** (see `BRIDGE-AUDIT.md` Section D):
  - `togglePlugin` (`App.tsx:639`) never invokes Rust.
  - `select` dropdowns (`App.tsx:757`) send label text instead of numeric enum indices (`autoAimMode`, `autoDodgeMode`, `killauraMode`, `reppMode`, `xdodgeAutoLock`).
  - `App.tsx:659` checks `dodgeMode` instead of `autoDodgeMode`, hiding all mode-specific dodge settings.
  - `setValue` (`App.tsx:628`) skips `_ui_` keys instead of calling `set_proxy_plugin`.
  - `save_plugin_config` / `load_plugin_config` (`main.rs:355-374`) are never called from `App.tsx`.

---

## D. Feature-by-Feature Status (Verified Against Actual Architecture)

> **Key correction:** Pure-DLL combat & movement features (**Auto-Aim, Auto-Fire, Auto-Dodge, Speed Hack, Collider, Noclip, Camera Controls, FPS Setter, Socket**) compute everything **inside the C++ DLL from IL2CPP memory**. They do **NOT** require Rust entity tracking or Client→DLL aim/threat buses. They are currently broken because of **early DLL injection timing** (Phase 0) + **missing UI wiring / IPC replay** (Phase 1)!

### 1. Pure-DLL Features (Unlocked in Phases 0 + 1)
| Feature | Runs Where | Current Status | Actual Blocking Issue |
|---|---|---|---|
| **Auto-Aim** | DLL (`AutoAim.cpp`) | ❌ Broken | Early injection timing + `togglePlugin` unwired + `autoAimMode` sends string + no replay on connect (optional: `enemyHiddenHelperTypes` in Phase 2) |
| **Auto-Fire** | DLL (`AutoFire.cpp`) | ❌ Broken | `togglePlugin` unwired + no replay on connect |
| **Auto-Dodge** (all 7 modes) | DLL (`XDodge`/`Rollout`/`ZDodge`/`RePP`/`PJDodge`/`UDodge`) | ❌ Broken | Early injection timing (stale `CMFPKCJHKKB` / `HBEAKBIHANL`) + `autoDodgeMode` sends string `"..."` (= `0`/Off) + `dodgeMode` UI key bug + no replay (optional: `udodgePacketShot` / `navMapInfo` in Phase 2) |
| **Speed Hack** | DLL (`SpeedHack.cpp`) | ⚠️ Partial | `togglePlugin` unwired + no replay on connect |
| **Collider Manipulation** | DLL (`PlayerCollider.cpp`) | ⚠️ Partial | `togglePlugin` unwired + no replay + missing `playerColliderSceneReset` on `HELLO` |
| **Player Noclip** | DLL (`PlayerNoclip`) | ⚠️ Partial | `togglePlugin` unwired + no replay + `hotkeyEvent` not reflected back to UI |
| **Camera Controls** (Zoom/Angle/Center) | DLL (`CameraTAB`) | ❌ Broken | Early injection timing (`CameraManager` timed out before init) + `togglePlugin`/replay |
| **FPS Setter** | DLL (`FpsSetter.cpp`) | ⚠️ Partial | `togglePlugin` unwired + no replay on connect |
| **Socket (Full Lag)** | DLL | ⚠️ Partial | `togglePlugin` unwired + no replay + `hotkeyEvent` not wired |
| **Cosmetic Overrides** (Skin/Pet/Title/Entrance) | DLL (`Spoofing`) | ⚠️ Partial | `togglePlugin` unwired + no replay on connect |
| **Auto Follow** | — | ❌ No-op in BOTH clients | `followEntityActive`/`followEntityName` have **no C++ handler** in `FeatureCommandRegistry.cpp` (`contract.ts:152`) |

### 2. Hybrid Features (DLL + Proxy — Unlocked in Phases 2 + 3)
| Feature | DLL Role | Proxy Role | Blocking Issues |
|---|---|---|---|
| **Auto-Nexus** | Reads memory, runs `AutoNexus.cpp`, publishes `threats` (DLL→Client) | Confirmed HP + burst guard + `ENEMYSHOOT`/`PLAYERHIT` hit ledger + `DllThreatBus` forecast → injects `ESCAPE` | Early injection + UI/replay + decode inbound `threats` + track `ENEMYSHOOT`/`PLAYERHIT` + inject `ESCAPE` |
| **Killaura** | Picks target, solves origin `ox/oy`, publishes `aim` (DLL→Client) | Rewrites outbound `PLAYERSHOOT` origin from `DllAimBus` (note: `killaura.ts:63` currently keeps production angle-only) | UI/replay + decode inbound `aim` + C→S packet rewrite |
| **Auto-Ability** | Executes ability (`autoAbilityEnabled`, `autoAbilityMpPct`, `autoAbilityWizardMode`) | Safe-zone pause (`MAPINFO`), enemy-in-range check | Early injection (`EquipmentManager`) + UI/replay + safe-zone gating |

### 3. Proxy-Side Features (Unlocked in Phase 3)
| Feature | Packet Hook Needed | Blocking Issue |
|---|---|---|
| **Glow** (Red/Purple) | S→C rewrite `UPDATE` / `NEWTICK` (stats 59 & 99) | Passthrough mode (rewrite code already exists in `packet_parser.rs:790-950`!) + `_ui_` keys not calling `set_proxy_plugin` |
| **Anti-Debuffs** | S→C rewrite `UPDATE`/`NEWTICK` (clear bits on stats 29 & 95) + C→S suppress `PLAYERHIT` | Passthrough mode (stat-clearing code already exists in `packet_parser.rs:954`) + `_ui_` keys unwired |
| **Anti-Lag** | S→C rewrite `UPDATE` / suppress `SHOWEFFECT` / `ALLYSHOOT` | Passthrough mode |
| **Chat Filter** | S→C suppress/modify `TEXT` | Passthrough mode |
| **Spoofing** (Name/Stars/Guild) | S→C rewrite `UPDATE`/`NEWTICK` string/int stats | Passthrough mode |
| **Damage Sniffer / Packet Logger** | Passive S→C + C→S parse (`DAMAGE`, all packets) | Parse-only works without rewrite; just needs parser hooks + UI panel |

---

## E. Re-Enabling Packet Rewriting Safely (Phase 3 Architecture)

To re-enable packet modification, injection, and suppression without reintroducing the data-starvation freeze:

### Recommended Approach: Mode-Switched Selective Framing
Remember that RC4 is a **stream cipher**: if ANY packet's byte length changes (e.g., inserting a Glow stat into `UPDATE`, or injecting an `ESCAPE` packet, or dropping a `TEXT` packet), the server→client or client→server keystream offsets diverge — so the proxy **must** decrypt with `recv_cipher` and re-encrypt with `send_cipher` from that point onward on that direction.

Clean, deadlock-free design:
1. **Separate directions cleanly:** S→C and C→S each have their own `(recv_cipher, send_cipher)` pair.
2. **Fast passthrough when no rewrite/inject/suppress plugin is active** on that direction (zero buffering latency, advancing `recv_cipher` and `send_cipher` in lockstep on complete frames so switching rewrite ON mid-connection stays in sync — or buffering per complete packet frame only, flushing immediately as each complete packet arrives with `tcp_nodelay(true)`!).
3. **Why the previous attempt starved:** Holding TCP chunks waiting for multiple packets or sharing a contended mutex across both directions while doing blocking work stalls the stream. With:
   - `set_nodelay(true)` on both `client` and `server` sockets,
   - separate S→C and C→S framing loops (no cross-direction lock on the hot path),
   - draining & flushing **every complete packet immediately** (re-encrypting unchanged packets with `send_cipher` directly from decrypted bytes, only re-serializing packets whose hook sets `modified = true`),
   latency overhead is <0.2ms and never starves.
4. **Fix existing bug in `packet_parser.rs:883,921`:** `read_and_rewrite_status` currently drops `stack_count` and writes `0` back — preserve the original `stack_count` tuple field so item stack counts aren't zeroed on rewritten entities!
5. **Fix `parse_reconnect` (`packet_parser.rs:1111`):** Populate `self.pending_reconnect` on `RECONNECT` even in passthrough mode (and rewrite `RECONNECT` host/port to `127.0.0.1:2050` when rewrite mode is active, matching `ReconnectHandler.ts`).
