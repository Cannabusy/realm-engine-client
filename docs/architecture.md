# DankRealm Architecture

DankRealm pairs an **IL2CPP internal DLL (`dank-realm.dll`)** with a **Rust/Tauri MITM proxy & desktop dashboard (`DankRealm.exe`)**, connected over a local named-pipe bridge (`IpcBridge`).

---

## 1. High-Level Components

| Component | Path | Role |
| :--- | :--- | :--- |
| **Internal DLL** | `internal/src/` | DirectX 11 hook (`ImGui` lightweight overlay), IL2CPP runtime offset resolver (`Il2CppResolver`, `RuntimeOffsets`), Auto-Aim, Auto-Shoot, KillAura, 7 Auto-Dodge engines (`Unified` `UDodge` async worker with `24`-tile threat culling recommended), A* Walk-To pathfinder (`TestTAB.cpp`), Universal Projectile Predictions + Lethal Shot Highlight, AoE/Tile danger overlay, Endgame Callout + Counter/Invuln banner, Wall NoClip, Speed/Slow-Walk, Collider manipulation. |
| **MITM Proxy** | `dank/src/proxy.rs`, `dank/src/packet_parser.rs` | Local TCP proxy (`127.0.0.1:2050`) with independent `S→C` and `C→S` RC4 streams (`SERVER_KEY` / `CLIENT_KEY`). Rewrites `UPDATE`/`NEWTICK` stats, executes Priority Auto-Loot (with White-Bag / Needed-Pot Rescue Swap), Auto-Eat, Auto-Ability, Threat-Bus Auto-Nexus (`16ms` `ESCAPE`), Hitless, Trade Guard, Dungeon Reconnect (`/recon`), Chat Commands (`/con`, `/goto`, `/tp`, `/tp!`, `/pq`, `/loc`, `/recon`, `/follow`, `/orgbp`, `/enter`, `/enterid`), IP-Leak Guard, Safe-TP / Boots-on-Ground Guards, and Passive Unknown Packet Discovery. |
| **Desktop Dashboard & Runtime** | `dank/src/main.rs`, `dank/src/logger.rs`, `dank/ui/src/` | Tauri + React UI (`App.tsx`, `plugins.ts`, `scriptRunner.ts`) with `@dankrealm/sdk` script runtime, `walk_and_enter_portal` A* auto-entry, Passive Account/Stash Cache (`stash_cache.json`), and session R&D logs (`dankrealm.log`, `unknown_packets.log`). |

---

## 2. Verified Live Exalt Packet IDs (`packet_parser.rs`)

| Packet | ID | Direction | Notes |
| :--- | :---: | :---: | :--- |
| `FAILURE` | `0` | `S→C` | Failure message |
| `TELEPORT` | `1` | `C→S` | `objectId:i32`, `name:string` |
| `REQUESTTRADE` | `5` | `C→S` | `name:string` |
| `PLAYERTEXT` | `9` | `C→S` | `text:string` (intercepted for proxy slash commands & IP-leak guard) |
| `NEWTICK` | `10` | `S→C` | `tickId:i32`, `tickTime:i32`, `statuses` (`int16` count) |
| `SHOWEFFECT` | `11` | `S→C` | Visual particles/telegraphs |
| `USEITEM` | `13` | `C→S` | Ability / consumable / quickslot usage |
| `TRADEACCEPTED` | `14` | `S→C` | Partner/self trade accept status (arms Trade Guard cooldown) |
| `GOTO` | `18` | `S→C` | Teleport/position sync |
| `TRADECHANGED` | `28` | `S→C` | Partner trade offer changed (arms Trade Guard cooldown) |
| `PLAYERSHOOT` | `30` | `C→S` | Outbound player shots |
| `PONG` | `31` | `C→S` | Keepalive |
| `TRADEDONE` | `34` | `S→C` | Trade result JSON (`s.trade_successful`, clears Trade Guard) |
| `ENEMYSHOOT` | `35` | `S→C` | Enemy projectile spawn |
| `ACCEPTTRADE` | `36` | `C→S` | Suppressed by Trade Guard if sent within cooldown of `TRADECHANGED` |
| `UPDATE` | `42` | `S→C` | Tiles, new objects, drops, rare bag spawn alerts |
| `TEXT` | `44` | `S→C` | Chat message (filtered for ads/Oryx, dungeon callouts, realm shake/closure alerts) |
| `RECONNECT` | `45` | `S→C` | Rewritten to `127.0.0.1:2050`; non-safe-zone targets cached for `/recon` |
| `DEATH` | `46` | `S→C` | Death notification |
| `USEPORTAL` | `47` | `C→S` | Portal enter (`objectId:i32`) |
| `ALLYSHOOT` | `49` | `S→C` | Ally projectile visuals (skipped in non-hex Packet Log to avoid spam) |
| `INVENTORYSWAP` | `55` | `C→S` | Loot pickup, rescue swaps & `/orgbp` backpack sorting |
| `CHANGETRADE` | `56` | `C→S` | Toggle trade offer slots |
| `MOVE` | `62` | `C→S` | Player movement ticks |
| `AOE` | `64` | `S→C` | AoE hazard (`pos`, `radius`, `damage`, `effect`, `duration`) |
| `GOTOACK` | `65` | `C→S` | Goto ack |
| `HELLO` | `74` | `C→S` | Map handshake |
| `DAMAGE` | `75` | `S→C` | Outgoing/incoming hit damage (Boss-Split DPS & Soulbound indicator) |
| `QUESTOBJID` | `82` | `S→C` | Active quest object ID (`/pq`, Boss HP% phase alerts, SDK `questBossState`) |
| `REALM_HERO_LEFT` | `84` | `S→C` | Remaining realm heroes/events count |
| `TRADESTART` | `86` | `S→C` | Initial trade items & partner name (arms Trade Guard) |
| `PLAYERHIT` | `90` | `C→S` | Client-reported bullet hit (suppressed when `Hitless` is enabled) |
| `MAPINFO` | `92` | `S→C` | Map dimensions & name (`inSafeZone` gating) |
| `CREATESUCCESS` | `101` | `S→C` | Local player `objectId` & `charId` |
| `ESCAPE` | `105` | `C→S` | Nexus escape |

---

## 3. R&D Diagnostics, Contracts & Local Storage

- **`FeatureRegistry` (`dank/src/feature_registry.rs`):** Canonical versioned schema (`SCHEMA_VERSION = 1`) with `FeatureLayer` (`Proxy` / `Dll` / `Hybrid`), `ExperienceTier` (`Guided` / `Standard` / `Expert`), and `WriteOwner` priority (`Script > Manual > Profile > Default`).
- **`ConnectionPhase` FSM (`dank/src/proxy.rs`):** Explicit lifecycle state machine (`Disconnected`, `Handshake`, `Nexus`, `Realm`, `Dungeon`, `PendingReconnect`, `Trade`, `Escaping`) exposed to `Debug` Health Monitor.
- **Atomic Hot State (`write_atomic`):** `last_recon.json` (survives restarts within 120s TTL) and `stash_cache.json` use temp+rename atomic writes.
- **Diagnostic Bundle (`export_diagnostic_bundle`):** 1-click export to `Documents\dankrealm\dankrealm_diag_bundle.json` (config, health, `unknown_packets.log`, recent logs — zero credentials).
- **`Documents\dankrealm\dankrealm.log` & `unknown_packets.log`**: Fresh diagnostic & first-seen unknown packet logs truncated on every startup.

---

## 4. Build Commands

- Full Release (`dank-realm.dll` + React UI + `DankRealm.exe`):
  ```powershell
  .\build.bat release --no-pause
  ```
- Proxy/UI Only (`--skip-dll`):
  ```powershell
  .\build.bat release --skip-dll --no-pause
  ```
