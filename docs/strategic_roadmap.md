# DankRealm Strategic Roadmap v3

## Shipped & Verified
- **Core Survival & Proxy:** MITM RC4 proxy, `ConnectionPhase` lifecycle FSM, atomic `last_recon.json` persistence, Threat-Bus Auto-Nexus (`16ms` `ESCAPE`), **Conditional JIT Eat** (`_ui_autoEatPreEat` with `<=95ms`/immobilized partition & overheal guard), Hitless (`hitless`), Auto Recon (`auto-recon` + `/recon`), Auto Eat, 20-flag Anti-Debuffs, Anti-AFK, Trade Guard (`14/28/34/36/86`), and `unknown_packets.log` + `[DEATH-REPLAY]` / `[ESCAPE-REPLAY]` + 1-click `dankrealm_diag_bundle.json` export.
- **UI & Schema:** `FeatureRegistry` (`feature_registry.rs`), `Guided` / `Standard` / `Expert` progressive disclosure tiers in `PluginsTab`.
- **Combat & Dodge:** Auto Aim, Auto Shoot (`auto-shoot`), Auto-Ability with danger-tier MP reserve & dynamic MP/CD learner, 7 Auto-Dodge engines (`Unified` `mode=7` default + `24`-tile broad-phase tracking), Universal `Draw proj predictions` + lethal magenta shot highlight (`TestTAB.cpp`), Endgame Callouts + `INVULN / COUNTER` HUD banner.
- **Loot & Progression:** Priority-ranked Auto-Loot + White-Bag / Needed-Pot Rescue Swap, Smart Stat-Pot Looter (`onlyNeededStatPots`), live `6/8` & `8/8` Pots-to-Max on `HomeTab`, Tinkerer `3x1` counter, `/orgbp` backpack organizer, Boss-Split DPS + Soulbound indicator + Boss HP% phase alerts, Realm Closure / Oryx Shake alerts, and Zero-Credential Passive Account/Stash Cache (`stash_cache.json`).
- **Portals, Navigation & `@dankrealm/sdk`:** `walk_and_enter_portal` A* auto-entry, Portal expiry countdowns, Auto-TP presets, **Triage-Ranked `/pq`** (`HP% / (1 + dist)`), Safe-TP & Boots-on-the-Ground guards (`teleport`), `portal-tools`, `dungeon-tp`, `connect-tools`, `ping-watcher`, Hold-to-Slow-Walk (`Shift`), Map-Based Profile Auto-Switcher, and `@dankrealm/sdk` (`Dank`) with `events` (`onBagDropped`, `onPortalSpawned`, `onQuestChanged`, `onMapChanged`), `questBossState`, `survivalBudget`, `tactical.autoScaleDodge`, and Safety Guards.

---

## Next Sprints (Roadmap v3)
1. **Tier 1 Economy & Remote Access:**
   - **Item Value DB (`A1` + `A7`):** Offline-cached RealmEye/oryxlab item valuation table for value-ranked Auto-Loot, value-based Rescue Swap, and session profit totals.
   - **Remote Web Dashboard (`A3`) & Bulk Vault Macros (`A4`):** Read-only/stop-script HTTP view from `DankRealm.exe` + Gift/Vault deposit SDK scripts.
2. **Tier 2 Dodge & Auto-Aim Hardening:**
   - **Corridor-Safe Multi-Beat Dodge (`B2.2`) + Dodge Telemetry HUD (`A14`):** Multi-phase lookahead preventing corner-traps + per-engine score telemetry in `Debug`.
   - **Target-Lock Hysteresis (`B1.1`) & Ability-Dodge Integration (`B2.4`):** Sticky target locking + defensive ability casting when movement lanes are boxed in.
   - **Latency-Aware Safety Degradation (`A11`) & Persistent `/recon` (`B6.1`):** Scale Auto-Nexus pad on RTT spikes and persist `last_dungeon_reconnect` across restarts.
3. **Live-Capture / In-Game Verification Queue:**
   - **Show Full Map (`NoFog`)** (`MiniMapManager::MarkDiscovered` / `DPEKMAGGJCD`).
   - **Lost Halls Real-Pot Tracker**, **Vault Chest Auto-Organizer**, **`INVDROP` Auto-Drop Junk**, and **Dungeon Modifier / Daily Mission / Exaltation / Enchantment** live hooks.
