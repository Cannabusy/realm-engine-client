# DLL Offsets, Game State & Metadata Audit — DankRealm vs Electron Client

> Verified directly against `internal/src/core/runtime/RuntimeOffsets.cpp`, `BootGate.cpp`, `Il2CppResolver.cpp`, `BuildBindings.h`, `internal/src/bootstrap/main.cpp`, `internal/src/game/symbols/GameClasses.cpp`, `tools/meta-dumper/captured/type-dump.txt`, `client/src/state/GameWorldState.ts`, `PlayerData.ts`, `client/src/constants/StatType.ts`, `dank/src/main.rs`, `dank/src/resolver.rs`, `dank/src/packet_parser.rs`, and `dank/ui/src/App.tsx`.

---

## A. How the DLL Resolves IL2CPP Classes & Offsets

`internal/src/core/runtime/RuntimeOffsets.{h,cpp}` is a **table-driven, self-healing IL2CPP field-offset registry**:
1. Every offset variable starts at a compiled fallback hex value.
2. `EnsureAll()` runs on `dPresent` (and `BootGate::Tick()`). For each unresolved entry it calls `Resolver::FindClassLoose(className)` → `il2cpp_class_for_each(...)` (`Il2CppResolver.cpp:341-353`) and reads the live field offset via `il2cpp_field_get_offset`.
3. `EnsureAll()` has a hard **5-second give-up timer** (`kGiveUpMs = 5000ULL`, `RuntimeOffsets.cpp:673, 1218`) measured from the **very first call to `EnsureAll()`** (i.e., the first rendered frame after DLL injection).
4. Any class not returned by `il2cpp_class_for_each` within those 5 seconds is permanently marked `FallbackGaveUp` (`STALE (no class)` in **Test → OFFSET HEALTH**) and reported once via the `unresolvedClasses` IPC message (`IpcBridge.cpp:409-416`).
5. `BootGate` (`BootGate.cpp:25-51`) marks `HBEAKBIHANL`, `LKHPPBEGNOM`, `HJMBOMEHGDJ`, `KJMONHENJEN`, `CMFPKCJHKKB`, and `BGAIOPJMHLO` as **critical anchors**. When `HBEAKBIHANL` is stale, `BootGate` gates `ProjectileTracking` (bullet dodging) off; when generated bindings exist, any stale entry also holds `BindingsReady()` (`RuntimeOffsets.cpp:1237-1244`).

---

## B. Root Cause of the 25 Stale Offsets (Verified!)

### What the Screenshot Showed
In Austin's **Test → OFFSET HEALTH** screenshot, 25 rows showed **`STALE (no class)`** belonging to these classes:
1. **`CameraManager`** (2 offsets: `CM_Transform = 0x28`, `CM_UnityCam = 0x50`) — camera zoom, rotation, centering
2. **`EquipmentManager`** (1 offset: `EM_EquipSlots = 0x48`) — DLL equipment slot reading
3. **`CMFPKCJHKKB`** *(previously misread from screenshot as `QMFPKCJHKKB`)* — **`XmlTileProperties`** (`RuntimeOffsets.cpp:500-508`, 8 offsets: `TP_Speed 0x50`, `TP_Sink 0x58`, `TP_NoWalk 0x78`, `TP_MinDmg 0xB0`, `TP_MaxDmg 0xB8`, `TP_Push 0xC8`, `TP_Alpha 0xD0`, `TP_Sinking 0xD8`) — tile speed, walkability, sinking, ground damage
4. **`HBEAKBIHANL`** (`RuntimeOffsets.cpp:573-584`, projectile instance: `Hbeak_ProjRadius 0x1D4`, `ProjPropsPtr`, `Angle`, `InstanceDamage`, `SpawnAgeMs`, `SpeedMul`, `NoclipGuard`) — projectile tracking, dodge prediction, AutoNexus damage, projectile noclip

### Why They Were Stale: **Early Injection Timing, NOT Rotated Class Names!**

Checking the live metadata dump captured from the current game build (`tools/meta-dumper/captured/type-dump.txt`) proves **all four class names still exist verbatim**:
- `class DecaGames.RotMG.Managers.CameraManager` (line 119003) — *not even obfuscated!*
- `class DecaGames.RotMG.Managers.Equipment.EquipmentManager` (line 134545) — *not even obfuscated!*
- `class CMFPKCJHKKB` (line 68095) — *exact match!*
- `class HBEAKBIHANL` (line 426) — *exact match!*

So why did `FindClassLoose()` report `"no class"`?
1. **`il2cpp_class_for_each` only reports ALREADY-INITIALIZED classes** (`RuntimeOffsets.cpp:888`: *"il2cpp_class_for_each reports initialised classes only"*). Unity/IL2CPP initializes gameplay classes lazily as you enter a world (CameraManager, EquipmentManager, tile properties, and projectile instances are not initialized on the login/char-select screen!).
2. **Electron injects the DLL on the first `NEWTICK` packet** (`client/src/index.ts:163-164`, `internal/src/bootstrap/main.cpp:86-88`, `internal/CLAUDE.md:10-11`) — guaranteeing the player is already in-world and gameplay IL2CPP classes are initialized *before* `EnsureAll()` starts its 5-second countdown.
3. **DankRealm injects way too early:**
   - `dank/src/main.rs:154`: `launch_game` sleeps 3 seconds after spawning `RotMG Exalt.exe` and injects immediately while the game is still booting / at char-select.
   - `dank/src/main.rs:468-483`: `spawn_game_watcher` injects 2 seconds after seeing `RotMG Exalt.exe` — again before the player enters the game.
4. Five seconds later on the title/char-select screen, `EnsureAll()` hits `kGiveUpMs = 5000ULL` and permanently locks those uninitialized classes as `FallbackGaveUp` (`STALE (no class)`) for the rest of the session!

### Fix (Phase 0)
1. **Trigger DLL injection on the first `NEWTICK` packet in `dank/src/proxy.rs`** (and remove premature 2s/3s post-spawn injection from `launch_game` and `spawn_game_watcher` in `dank/src/main.rs`).
2. Verify **Test → OFFSET HEALTH** in-game once injected after `NEWTICK` (all rows green; `HBEAKBIHANL` resolves as soon as any shot spawns or wait until in-world, and `BootGate` clears).
3. *(Optional DLL resilience improvement)*: Consider raising `kGiveUpMs` or allowing lazy retry after `LocalPlayer::GetPtr() != nullptr` for `HBEAKBIHANL` / `GJJCEFJMNMK` / `FHOHCELBPDO` if a player sits idle in Nexus with zero projectiles for >5s after injection.

### Actual Game-Patch Update Runbook (When a Future Game Patch *Does* Rotate Names)
*(Note: `tools/meta-dumper/update-headers.bat` and `internal/internal.sln` do **not** exist in this repo.)*
When a future RotMG Exalt patch genuinely rotates BeeByte names or shifts offsets, follow `internal/docs/UPDATING_AFTER_GAME_PATCH.md`:
1. **Capture live metadata (no static binary scan needed):**
   - Step 1: `python tools/meta-dumper/dump-and-generate.py` (while game is running — captures decrypted sections via `ReadProcessMemory`)
   - Step 2: `python tools/meta-dumper/meta-pipeline.py` (produces `captured/type-dump.txt`, `captured/beebyte-map.h`, `tools/global-metadata.decrypted.dat`)
2. **Or regenerate IL2CPP headers:** `powershell -ExecutionPolicy Bypass -File tools/gen-il2cpp-headers.ps1` (also invoked by `build-all.bat`).
3. **Update `RuntimeOffsets.cpp` fallbacks / `BeebyteName.h`** if any OFFSET HEALTH row stays yellow/red after `NEWTICK`-timed injection.
4. **Rebuild the DLL:**
   ```powershell
   msbuild internal\il2cpp-dll-injection.sln /p:Configuration=Release /p:Platform=x64 /m /v:minimal
   ```
   Output goes directly to `client/assets/realm-engine.dll`.

---

## C. Dynamic Metadata Resolution Status (Phase 4 — From Old Phase 1)

Long-term goal: **game patches never require rebuilding `realm-engine.dll`**.

### What Already Exists
- **Python prototype (`tools/meta-dumper/`)**: Working two-step `ReadProcessMemory` capture (`dump-and-generate.py` → `meta-pipeline.py`) that bypasses file-level XXTEA/XOR encryption by reading already-decrypted Unity 6 (v31/107) metadata from memory (13,705 types, 190,443 methods, 63,056 fields, 1,962 BeeByte types).
- **Rust stub (`dank/src/resolver.rs`)**: Already implements `hash_game_assembly()` (SHA-256 of `GameAssembly.dll`), `cache_dir()` (`%LOCALAPPDATA%/DankRealm/il2cpp-meta/`), `load_beebyte_map()`, `save_beebyte_map()`, and `is_cached()`.

### What Remains
1. **DLL dynamic BeeByte map loading** (`internal/src/game/symbols/BeebyteDynamic.h` + `GameClasses.cpp`): read `beebyte-map.json` from `%LOCALAPPDATA%/DankRealm/il2cpp-meta/` at init, falling back to compiled `BeebyteName.h`.
2. **Native Rust `ReadProcessMemory` capture** in `dank/src/resolver.rs` using `windows-sys` (port `dump-and-generate.py` + `meta-pipeline.py` string-table extraction; auto-trigger when `GameAssembly.dll` SHA-256 changes).
3. **IPC hot-reload & UI status**: add `reloadNameMap` (Client → DLL) and `resolverStatus` (DLL → Client) so the StatusBar shows live resolution counts instead of inferring `Metadata: ready` from `dllConnected`.

---

## D. Game State: Electron vs DankRealm

### 1. World State (`GameWorldState.ts` vs `dank/src/packet_parser.rs`)
| State Tracked | Electron (`GameWorldState.ts` + `ProjectileTracker.ts`) | DankRealm (`packet_parser.rs`) | Needed For |
|---|---|---|---|
| Local player stats & pos | ✅ | ✅ | Dashboard, `clientDefense`/`Speed`/`ClassType` |
| Map dimensions (`width`, `height`) | ✅ Sent as `navMapInfo` | ⚠️ Read & discarded (`_width`, `_height`) | DLL navigation / pathfinding (`navMapInfo`) |
| All visible entities (`UPDATE`/`NEWTICK`/`drops`) | ✅ `Map<objectId, TrackedEntity>` | ❌ Local player only | `ENEMYSHOOT` owner→`objectType` lookup, scripts, Auto-Ability range check, Damage Sniffer |
| Dead objects / `GOTO` teleports | ✅ | ❌ | Entity cleanup & position accuracy |
| Enemy projectiles (`ENEMYSHOOT`) | ✅ `ProjectileTracker.ts` | ❌ | Auto-Nexus hit ledger (server-authoritative bullet damage) + `udodgePacketShot` recovery feed |
| Tile map | ✅ | ❌ | Scripts / SDK v2 (DLL already reads tiles directly from IL2CPP memory) |
| Quest object ID (`QUESTOBJECTID`) | ✅ | ❌ | Scripts / UI |
| `objects.xml` / `tiles.xml` definitions | ✅ `GameDataLoader.ts` | ⚠️ Frontend has `game-data.json` (items/classes only); backend has no `objects.xml` loader | `enemyHiddenHelperTypes` push to DLL, `udodgePacketShot` speed/lifetime/laser lookup, Auto-Nexus damage lookup |

### 2. Player Data & Verified Stat IDs (`PlayerData.ts` + `StatType.ts`)
| Field | Wire Stat ID(s) | Electron (`PlayerData.ts`) | DankRealm (`PlayerState`) |
|---|---|---|---|
| Base HP/MP/ATK/DEF/SPD/VIT/WIS/DEX | 0, 1, 3, 4, 20, 21, 22, 26, 27, 28 | ✅ | ✅ |
| Combined gear+exalt boosts | 46 (HP), 47 (MP), 48 (ATK), 49 (DEF), 50 (SPD), 51 (VIT), 52 (WIS), 53 (DEX) | ✅ Separates gear = `combined - exalt` | ❌ Not parsed (`clientDefense`/`clientSpeed` miss gear bonuses if server sends base separately — verify!) |
| Exaltation-only wire slices | 105 (ATK), 106 (DEF), 107 (SPD), 108 (VIT), 109 (DEX), 110 (WIS), 111 (MaxHP), 112 (MaxMP) | ✅ | ❌ Not parsed |
| Condition effects bitmasks | **29 (`Effects`), 95 (`Effects2`)** | ✅ `[u32; 2]` | ❌ Not stored in `PlayerState` (constants exist in rewrite dead code) |
| Glow / Supporter stats | **59 (`STAT_GLOWING`), 99 (`STAT_SUPPORTER`)** | ✅ Rewritten by `glow.ts` | ⚠️ In disabled rewrite code only |
| Quick slots & HP/MP stacks | 73, 74, 116–118 | ✅ | ❌ |
| Alive fame / Power level / Skin / Tex1-2 | 57, 124, 76, 32, 33 | ✅ | ⚠️ Skin stored (`76`) but UI only renders default class sprite |
| **`BackpackTier`** | **130** (`0` = none, `8` = backpack, `16` = backpack + extender), fallback stat `75` (`HasBackpack`), slots `131–146` (`Backpack0..15`) | ✅ Correctly uses `>= 8` and `>= 16` | 🐛 **Bug in two places** (see below) |

### 3. Verified `BackpackTier` Bug in DankRealm
- `dank/ui/src/App.tsx:400-401`:
  ```tsx
  const showBp1 = hasBp || bpSlotsExist || bpTier >= 1;
  const showBp2 = bp2SlotsExist || bpTier >= 2;
  ```
  Because the server sends `bpTier = 8` for a single backpack (and `16` for backpack + extender), `bpTier >= 2` evaluates to `true` for `8`, erroneously showing a 3rd tab!
- `dank/src/packet_parser.rs:541-546` also writes `self.backpack_tier = self.backpack_tier.max(1)` / `.max(2)` when backpack slot stats arrive, mixing `1`/`2` with raw `8`/`16`.
- **Fix:** Normalize `backpack_tier` to raw server semantics (`0` / `8` / `16`, using `.max(8)` / `.max(16)` if inferring from slot stats) and check `bpTier >= 8` for tab 1, `bpTier >= 16` for tab 2 in `App.tsx`.

---

## E. Summary of Root Causes (Verified)

| # | Root Cause | Real Impact | Fix Phase |
|---|---|---|---|
| 1 | **DLL injected 2–3s after launch instead of first `NEWTICK`** | `EnsureAll()` 5s timeout expires before `CameraManager`, `EquipmentManager`, `CMFPKCJHKKB`, `HBEAKBIHANL` initialize → 25 `STALE (no class)` rows & `BootGate` holds dodge | **Phase 0** |
| 2 | **UI `togglePlugin` unwired + `select` sends strings + `dodgeMode` key typo + no IPC replay on connect** | DLL features stay at compiled defaults (`Off`/`0`), Auto Dodge settings hidden, toggles/settings never sync or persist | **Phase 1** |
| 3 | **Missing proxy→DLL feeds (`navMapInfo`, `playerColliderSceneReset`, `enemyHiddenHelperTypes`, `udodgePacketShot`) & discarded DLL→Client buses (`threats`, `aim`, `navStatus`)** | Hybrid Auto-Nexus has no threat forecast/hit ledger; Auto-Aim targets hidden helpers; UDodge lacks packet-shot recovery & map bounds | **Phase 2** |
| 4 | **Passthrough proxy (rewrite engine disabled) + `_ui_` keys unwired** | Glow, Anti-Debuffs, Anti-Lag, Chat Filter, Spoofing, Killaura `PLAYERSHOOT` rewrite, and proxy-injected `ESCAPE` cannot modify/inject packets | **Phase 3** |
| 5 | **No dynamic BeeByte map loading yet** | Future game patches still require manual metadata dump + DLL rebuild | **Phase 4** |
