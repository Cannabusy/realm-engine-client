# DankRealm Script SDK (`@dankrealm/sdk`)

DankRealm's `ScriptsTab` runs both **`.txt` command scripts** and **ES Module `.mjs` / `.js` scripts** using the native `@dankrealm/sdk` (`Dank`) runtime (with backwards compatibility for `@realmengine/sdk`).

---

## 1. Built-In Safety Guards & Rate Limits

Configured directly in `ScriptsTab`:
- **Low-HP Stop % (`guardHpPct`, default `35%`):** Immediately aborts the script and clears `walkTargetActive` if player HP drops below threshold outside Nexus.
- **Stop on Nexus Escape (`stopOnNexus`, default `true`):** Halts the script if the player transitions back to `Nexus` from a Realm/Dungeon (e.g. after an Auto-Nexus escape).
- **Enforce SafeWalk (`enforceSafeWalk`, default `true`):** Enables `safe-walk` while a script is active.
- **Built-in Rate Limits:** `walkTo` (`250ms`), `enterPortal` / `walkAndEnter` (`1200–1500ms`), `tp` / `tpQuest` (`10,000ms`), `command` (`500ms`).

---

## 2. `Dank` API Reference

### `Dank.self`
- Properties: `x`, `y`, `hp`, `maxHp`, `hpPct`, `mp`, `maxMp`, `level`, `map`, `effects`
- Debuff checks: `isQuiet()`, `isSlowed()`, `isSick()`, `isParalyzed()`
- `distanceTo(x, y)` / `distanceTo({ x, y })`
- `survivalBudget()` -> `{ hpPct, sick, lowResources, recommendedStandoff, recommendedHitScale }`

### `Dank.world`
- `map()`, `isNexus()`, `isVault()`, `isRealm()`
- `portals()`, `beacons()`, `enemies()`, `players()`, `bags()`
- `quest()` -> active quest entity or `null`
- `questBossState()` -> `{ ...quest, hpPct, counterPresent, phase: 'DPS' | 'COUNTER_HOLD' | 'SURVIVE' }`
- `isDead(idOrObj)`

### `Dank.loot`
- `rareBags()` -> nearby Blue, Gold, Orange, Red, and White bags

### `Dank.nav`
- `walkTo(x, y)` / `walkTo({ x, y })` — drives DLL A* `walk_to_portal` (dodge-aware when `Unified` is active)
- `stop()` — clears `walkTargetActive`
- `walkAndEnter(portal)` — A* walks to `portal` and auto-enters with `/enterid`
- `enterPortal(nameOrId)` — sends `/enter` or `/enterid`
- `hopBeacon(targetX, targetY)` — walks to the closest Teleport Beacon saving >8 tiles
- `follow(name)`, `stopFollow()`, `tp(name)`, `tpQuest()`, `recon()`, `connect(server)`, `canTp()`

### `Dank.config` & `Dank.tactical`
- `setPlugin(pluginId, key, value)`
- `setDodgeMode(mode)` (`'unified'` -> `7`, `'re-plus'` -> `1`, etc.)
- `setSafeWalk(enabled)`
- `setAutoFire(enabled)`
- `Dank.tactical.autoScaleDodge()` — dynamically scales `udodgeHitScale` and `udodgeEnemyStandoff` based on `survivalBudget()`

### `Dank.ui`, `Dank.events` & Lifecycle
- `Dank.ui.status(msg)`, `Dank.ui.log(msg)`, `Dank.ui.warn(msg)`, `Dank.ui.error(msg)`
- `Dank.events.onMapChanged(cb)`, `onBagDropped(cb)`, `onPortalSpawned(cb)`, `onQuestChanged(cb)` (all return an unsubscribe function)
- `Dank.sleep(ms)` (abort-aware), `Dank.signal` (`AbortSignal`)
- Export either `export default async function(dank) { ... }` or `export default class { onStart(dank) {} onLoop(dank) { return 150; } onStop(dank) {} }`.
