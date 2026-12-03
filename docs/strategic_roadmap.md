# DankRealm Roadmap v2 — Current Status

## Shipped & Verified
- **Core Survival & Proxy:** MITM RC4 proxy, Threat-Bus Auto-Nexus (`16ms` `ESCAPE`), Hitless (`hitless`), Auto Recon (`auto-recon` + `/recon`), Auto Eat, 20-flag Anti-Debuffs, Anti-AFK, Trade Guard (`14/28/34/36/86`), and `unknown_packets.log` R&D session tracking.
- **Combat & Dodge:** Auto Aim, Auto Shoot (`auto-shoot`), 18-class Auto-Ability, 7 Auto-Dodge engines (`Unified` `mode=7` default + `24`-tile broad-phase tracking in `UDodgeSensors.cpp`), Universal `Draw proj predictions` + lethal magenta shot overlay (`TestTAB.cpp`), Endgame Callouts + `INVULN / COUNTER` HUD banner.
- **Loot & Progression:** Priority-ranked Auto-Loot + White-Bag / Needed-Pot Rescue Swap (`packet_parser.rs`), Smart Stat-Pot Looter (`onlyNeededStatPots`), live `6/8` & `8/8` Pots-to-Max on `HomeTab`, Tinkerer `3x1` counter, `/orgbp` backpack organizer, Boss-Split DPS + Soulbound indicator + Boss HP% phase alerts, Realm Closure / Oryx Shake alerts, and Zero-Credential Passive Account/Stash Cache (`stash_cache.json`).
- **Portals, Navigation & SDK:** `walk_and_enter_portal` A* auto-entry, Portal expiry countdowns, Auto-TP presets, Safe-TP & Boots-on-the-Ground guards (`teleport`), `portal-tools`, `dungeon-tp`, `connect-tools`, `ping-watcher`, Hold-to-Slow-Walk (`Shift`), Map-Based Profile Auto-Switcher, and native `@dankrealm/sdk` (`Dank`) with Boss Phase, Resource Scaling, and Safety Guards.

---

## Remaining Live-Capture / In-Game Verification Items
1. **Show Full Map (`NoFog`):** Verify `MiniMapManager::MarkDiscovered` / `DPEKMAGGJCD` (`rotmg_metadata_dump.cs`) live in-game.
2. **Lost Halls Real-Pot Tracker:** Capture live Lost Halls room/entity IDs for real-pot & Cult/MBC callouts.
3. **Vault Chest Auto-Organizer & Full Gift/Vault Chest Parsing:** Capture live Vault/Gift chest `object_type` & `STAT_*` slot layout from `UPDATE`.
4. **Auto-Drop Junk (`INVDROP`) & Enchantment Drop Alert:** Verify `C->S INVDROP` (`id=121` candidate) and enchantment stat IDs in `unknown_packets.log`.
5. **Dungeon Modifier (`DungeonModifierSlot`), Daily Mission (`TrackedMissionsPopup`) & Exaltation (`ExaltationClassStatsSlot`) Live Panels.**
