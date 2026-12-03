# DankRealm Strategic Roadmap v3

## Shipped & Verified
- **Core Survival & Proxy:** MITM RC4 proxy, `ConnectionPhase` lifecycle FSM, atomic `last_recon.json` persistence, Threat-Bus Auto-Nexus (`16ms` `ESCAPE`), **Conditional JIT Eat** (`_ui_autoEatPreEat` with `<=95ms`/immobilized partition & overheal guard), Hitless (`hitless`), Auto Recon (`auto-recon` + `/recon`), Auto Eat, 20-flag Anti-Debuffs, Anti-AFK, Trade Guard (`14/28/34/36/86`), and `unknown_packets.log` + `[DEATH-REPLAY]` / `[ESCAPE-REPLAY]` + 1-click `dankrealm_diag_bundle.json` export.
- **UI & Schema:** `FeatureRegistry` (`feature_registry.rs`), `Guided` / `Standard` / `Expert` progressive disclosure tiers in `PluginsTab`.
- **Combat & Dodge:** Auto Aim, Auto Shoot (`auto-shoot`), Auto-Ability with danger-tier MP reserve & dynamic MP/CD learner, 7 Auto-Dodge engines (`Unified` `mode=7` default + `24`-tile broad-phase tracking), Universal `Draw proj predictions` + lethal magenta shot highlight (`TestTAB.cpp`), Endgame Callouts + `INVULN / COUNTER` HUD banner.
- **Loot & Progression:** Priority-ranked Auto-Loot + White-Bag / Needed-Pot Rescue Swap, Smart Stat-Pot Looter (`onlyNeededStatPots`), live `6/8` & `8/8` Pots-to-Max on `HomeTab`, Tinkerer `3x1` counter, `/orgbp` backpack organizer, Boss-Split DPS + Soulbound indicator + Boss HP% phase alerts, Realm Closure / Oryx Shake alerts, and Zero-Credential Passive Account/Stash Cache (`stash_cache.json`).
- **Portals, Navigation & `@dankrealm/sdk`:** `walk_and_enter_portal` A* auto-entry, Portal expiry countdowns, Auto-TP presets, **Triage-Ranked `/pq`** (`HP% / (1 + dist)`), Safe-TP & Boots-on-the-Ground guards (`teleport`), `portal-tools`, `dungeon-tp`, `connect-tools`, `ping-watcher`, Hold-to-Slow-Walk (`Shift`), Map-Based Profile Auto-Switcher, **RealmDeck Tracker** (`REALM DECK` in `HomeTab` with 1-click `/goto <ip>`), **No-Code Flow-Step Builder** (`ScriptsTab` -> `@dankrealm/sdk` `.mjs`), **Launch Args Profiler** (`-nolog -screen-quality Fastest` in `SettingsTab`), and `@dankrealm/sdk` (`Dank`) with `events` (`onBagDropped`, `onPortalSpawned`, `onQuestChanged`, `onMapChanged`), `questBossState`, `survivalBudget`, `tactical.autoScaleDodge`, and Safety Guards.

---

## Next Sprints (Roadmap v3)
1. **Tier 1 Economy & Remote Access:**
   - **Item Value DB (`A1` + `A7`):** Offline-cached RealmEye/oryxlab item valuation table for value-ranked Auto-Loot, value-based Rescue Swap, and session profit totals.
   - **Remote Web Dashboard (`A3`) & Bulk Vault Macros (`A4`):** Read-only/stop-script HTTP view from `DankRealm.exe` + Gift/Vault deposit SDK scripts.
2. **Tier 2 Dodge & Auto-Aim Hardening:**
   - **Corridor-Safe Multi-Beat Dodge (`B2.2`) + Dodge Telemetry HUD (`A14`):** Multi-phase lookahead preventing corner-traps + per-engine score telemetry in `Debug`.
   - **Target-Lock Hysteresis (`B1.1`) & Ability-Dodge Integration (`B2.4`):** Sticky target locking + defensive ability casting when movement lanes are boxed in.
   - **Latency-Aware Safety Degradation (`A11`) & Persistent `/recon` (`B6.1`):** Scale Auto-Nexus pad on RTT spikes and persist `last_dungeon_reconnect` across restarts.
3. **Three-Way Feature Audit Delta & Security:**
   - **RealmDeck External Observer & O3/Queue-Skip Signals:** Optional read-only realm-call / queue-skip indicator layered onto `RealmDeck` without compromising MITM isolation.
   - **Community Script/Plugin URL Manifest:** Signed/curated local import of `@dankrealm/sdk` script packs from URL manifests with sandboxed permissions.
   - **Local-Only Credential Guarantee & Steam Verification:** Device-token / multi-account switcher (`4.3`) stays strictly encrypted on-disk (`%LOCALAPPDATA%/DankRealm`, zero external auth relays), plus Steam launcher session token verification.
4. **Autopilot Policy & Loot/Safety Refinements (Beginner's Guide Δ₁–Δ₆):**
   - **Default Planner Utility:** `danger-dominant until geared, then value-dominant` (progresses `Lv20 -> Snake Pit (SPD) -> needed stat dungeons -> Shatters -> Nest -> Cults/Voids -> Fungal/Crystal -> O3`, gating on class-suitability `Δ₅`).
   - **Auto-Equip BIS (`Δ₁`):** Slot-aware upgrade swaps from drops (`INVENTORYSWAP` + item DB, `preferHP` ring rule).
   - **Danger-Gated Looting (`Δ₂`):** Looter consults the same threat partition as JIT Pre-Eat, deferring unsafe pickups until post-phase clear.
   - **Crowd-Density Predicates (`Δ₃`) & Portal Identity Check (`Δ₄`):** Use `UPDATE` player density as a safety/endgame-run signal; verify `object_type -> expected dungeon` inside `walkAndEnter` and `auto-recon`.
   - **Feed-Power Metadata (`Δ₆`):** Record item feed-power in `stash_cache.json` for future pet-goal optionality.
5. **Plugin & Config Audit (Stages 0–6) & Learned-Statistics Profile Pipeline:**
   - Machine-generated census ([config_census.json](file:///C:/Users/canna/Desktop/Workspace/dank-realm/docs/audit/config_census.json)), automated findings ([AUDIT_REPORT.md](file:///C:/Users/canna/Desktop/Workspace/dank-realm/docs/audit/AUDIT_REPORT.md)), CI config linter (`tools/lint_config.mjs`), `cargo test` unit suite (`perf_smoke_newtick_storm` + invariant tests), and GitHub Actions CI (`.github/workflows/ci.yml`).
   - **Performance & Latency Budgets:** `TCP_NODELAY` on both proxy legs, lock-free `p50`/`p99` µs latency histogram + `PONG`/`HELLO->MAPINFO` through-proxy RTT EMA telemetry (`get_debug_health`), sequence-accounting counters, target `p50 < 30µs` / `p99 < 200µs`, and `16ms` DLL compute budgets (`quadtree <= 200µs`, `dodge <= 500µs`, `aim <= 200µs`) with lock-free SPSC ThreatBus.
   - **Intelligence Layer & Ack-Confirmed Loot (`intelligence.rs`):** **[Shipped]** `EffectivePolicy::resolve` (`Class -> WeaponArchetype -> Dungeon -> BossPhase -> Map -> Manual -> Script`) with generation-counter invalidation & `format_readout()` in `get_debug_health` / diag bundle, unified weighted `score_target` (with death-reset `w_switch`) & `score_bag` evaluators, `GateTicket`-enforced `LootTransactionGate` (`locked_slots`, ±20% jittered RTT spacing, `k=2` per-bag demotion, `Escaping` suppression), **Δ₁ BIS Evaluator** (`is_bis_upgrade` with HP-ring preference), **Δ₂ Danger-Gated Looting** (`maybe_queue_auto_loot`), `humanized_aim_offset`, and `net_predicted_damage_with_pet_heal`. **[Designed / Next]** Dodge Portfolio (`null-move` + `ability-dodge` + lookahead-1) and Hierarchical JPS Pathing.
   - **Autopilot Overseer, FMEA & Economy DB (`overseer.rs`, `docs/failure_matrix.md`, `assets/prices.json`):** **[Shipped]** `OverseerState` (`Rest -> Idle -> Farm -> Loot -> Vault -> Mule -> Reconnect -> SafeMode`) with 3-strike circuit breakers, 60s `FlightRecorder` ring attached to `dankrealm_diag_bundle.json`, `flight_state.json` checkpointing, `Vaulting`/`Rest` FSM phases, `trigger_kill_switch`, offline Item Value DB (`assets/prices.json` + `tools/fetch_prices.mjs`), and `tools/sim_replay.mjs` safety-guard harness. **[Designed / Next]** `VaultRun` chest readback loop, `schemas/features.schema.json` codegen, and DPAPI secret custody.
   - **Behavior Corpus & Deterministic Sampler (`behavior_profile.rs` + `tools/distill_profile.mjs`):** Schema-v1 JSONL recorder (`_ui_recordBehavior`, zero credentials; share distilled `player_profiles/*.json` only, never raw `behavior_corpus/`), offline distribution distiller, sequence-mined `@dankrealm/sdk` flow generator, and `SeededSampler` (SplitMix64) for reproducible human-like timing.
6. **Next-Month Top 6 & Core Reworks:**
   - **A1 (DBM Boss Cadence Bars):** Observed boss attack/phase timers in HUD + predictive dodge pre-positioning before burst windows.
   - **A2 (Sound-Tier Loot Attention):** PoE-style distinct audio/visual attention tiers for White/Red/Wishlist vs. stat-pot/tiered drops (shipped baseline two-tone chime).
   - **A4 (Nexus Market Watcher):** Parse `WTS`/`WTB` chat in Nexus/Bazaar (shipped live `NEXUS MARKET` feed with 1-click `/tell`), paired with `A1` Item Value DB for deal arbitrage.
   - **A5 (Wingman / Adaptive Assist Tier):** Configurable partial-assist mode (Auto-Nexus ON, Auto-Dodge on idle input, Aim Assist scaled by danger tier).
   - **B4 (Cross-Session Observer RealmDeck):** Fleet/observer sessions share live realm closure & hero counts across realms.
   - **D1 (Corpus Dodge Preference Calibration):** Calibrate candidate move preferences from observed human choices in `behavior_corpus/`.
   - **Reworks:** Predicate composition in Flow Builder (`AND`/`OR` world gates), post-armor Effective DPS in `Damage Sniffer`, and weapon-archetype AI (`Staff`/`Wand`/`Bow`) in `Auto-Aim`.
7. **Live-Capture / In-Game Verification Queue:**
   - **Show Full Map (`NoFog`)** (`MiniMapManager::MarkDiscovered` / `DPEKMAGGJCD`).
   - **Lost Halls Real-Pot Tracker**, **Vault Chest Auto-Organizer**, **`INVDROP` Auto-Drop Junk**, and **Dungeon Modifier / Daily Mission / Exaltation / Enchantment** live hooks.
