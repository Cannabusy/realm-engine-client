# DankRealm Plugin & Config Audit Report (Stages 0–5)

Generated from machine census: [config_census.json](file:///C:/Users/canna/Desktop/Workspace/dank-realm/docs/audit/config_census.json) & [audit_findings.json](file:///C:/Users/canna/Desktop/Workspace/dank-realm/docs/audit/audit_findings.json).

## Census Summary
- **Total Tunables Inventoried:** `330` (`239` UI settings, `193` DLL `FeatureCommandRegistry` keys, `132` Proxy `apply_proxy_plugin_kv` arms, `3` SDK `ScriptSafetyConfig` keys)
- **Plugins:** `35` in `PLUGIN_DEFINITIONS` / `35` in `FeatureRegistry` (`0` parity mismatches, `0` unsafe defaults)
- **Automated Findings:** `5` unwired UI settings, `10` proxy NO-OP `{}` arms (4 UI-consumed, 6 needing audit/wire), `176` UI settings missing `hint` descriptions

---

## Stage 1 — Merge, Kill & Precedence Lists

### Merge / Twin-Voter List
| ID | Keys | Decision | Precedence |
| :--- | :--- | :--- | :--- |
| `MERGE-01` | `autoNexusThreshold` (DLL) + `_ui_forceAutoNexusHealth` (Proxy) | Keep as documented 2-voter twin (DLL 16ms Emergency Floor + Proxy Threat-Bus Prescience Floor) | Whichever voter fires first wins (`min safe HP%` -> `ESCAPE`) |
| `MERGE-02` | `dodgeHitScale` + `xdodgeHitScale`/`rdodgeHitScale`/`zdodgeHitScale`/`reppHitScale`/`pjdodgeHitScale`/`udodgeHitScale` | Hide inactive engine knobs via `mode`; consider collapsing into single Standard-tier `Movement Temperament` | Active engine's mode-scoped scale > global `dodgeHitScale` |
| `MERGE-03` | `safeWalkEnabled` + `scriptSafety.enforceSafeWalk` | Link: active script with `enforceSafeWalk: true` forces `safeWalkEnabled = true` for run duration | `ScriptSafety` (when running) > Manual UI toggle |

### Kill / Unwired List
- **5 UI keys with NO DLL or Proxy reader (`uiUnwired`):**
  - `followEntityName` (verify if `follow` uses `set_plugin_setting` or dedicated Tauri command; if dedicated, mark `hidden` or bridge in `FeatureCommandRegistry`)
  - `xdodgeFutureHorizon`, `xdodgeFutureSample`, `xdodgeFutureStride`, `xdodgeStayPenalty` (RE-Plus sliders in `plugins.ts` not wired in `FeatureCommandRegistry.cpp` — either wire or kill from UI)
- **10 Proxy NO-OP `{}` arms in `main.rs`:**
  - UI-consumed (valid, document as `layer: "ui"`): `_ui_autoCallPortals`, `_ui_autoTpFilter`, `_ui_holdSlowWalkEnabled`, `_ui_holdSlowWalkMult`
  - Audit/wire or kill: `_ui_blockIpLeak`, `_ui_capFps60`, `_ui_defaultServer`, `_ui_disableWhenAfk`, `_ui_dpsWindow`, `_ui_showQuests`

### Precedence / `conflicts_with` Table
1. `Counter/Invuln Classifier > autoAimShootInvulnerable`: shooting gate must consult one unified invuln/counter state.
2. `Hold-to-Slow-Walk (Shift) > speedHackMult`: slow-walk overrides speed multiplier while held; clamp max speed to server-safe bound.
3. `Auto-Dodge avoidable partition > _ui_autoEatPreEat`: JIT Pre-Eat fires only on unavoidable/immobilized lethal hits (`max(floor_ms, rtt_ms + 25ms)`).
4. `Auto-Nexus ESCAPE > _ui_autoEatPreEat`: If `ConnectionPhase == Escaping` or lethal threshold already breached, `ESCAPE` wins and JIT drink is suppressed so potion cooldown is preserved for post-`/recon` rejoin.
5. `autoDodgeMode` gates all mode-specific dodge settings (`mode` property hides inactive engines).

---

## Stages 2–3 — Guards, Persistence & Safety Posture
- **Defaults:** All `8` risky plugins (`hitless`, `glow`, `noclip`, `spoofing`, `socket`, `collider`, `speed-hack`, `auto-recon`) default **OFF** (`0` violations).
- **Missing Guards Identified:**
  - `speed-hack` (`speedHackMult`): needs explicit server-safe max speed clamp guard in DLL/UI (`<= 1.5x` or documented warning).
  - `auto-recon`: needs portal identity verification (`object_type -> expected dungeon`, `Δ₄`) before re-entering.
  - Per-category "Reset to Defaults" button missing in `PluginsTab` (currently global reset only in `SettingsTab`).
- **Persistence Symmetry:** `dankrealm-config.json` + `localStorage` persist plugin values, profiles, `dank_optimized_launch`, and `dank_map_auto_profile`; `last_recon.json` persists reconnect state atomically.

---

## Stage 4 — Naming, Description & Layout Standards
1. **Naming Grammar:** `{Feature} {Qualifier}` in Title/PascalCase on all UI labels; keep `_ui_` strictly internal.
2. **Description Template (<= 2 lines):** `[Action]. Use when [scenario]. [Warning if any].`
3. **Inline Warnings:** Every Expert/risky toggle (`hitless`, `noclip`, `socket`, `spoofing`, `speed-hack`) renders an inline red/amber warning badge, never tooltip-only.
4. **Progressive Disclosure:** `Guided` / `Standard` / `Expert` tiers + `Advanced` collapse in `PluginsTab` keep Guided tabs to `~5–8` visible controls.

---

## Stage 5 — Persona Walk-Through Findings
- **Persona A (Fresh Install / Guided):** Launching with game not running prompts Official vs Steam; `Guided` tier hides 28 non-essential plugins; friction point: user still needs `PluginsTab` hint explaining that `DankRealm.exe` auto-injects and proxies `127.0.0.1:2050` automatically.
- **Persona B (Mid-Fight Tuning / Standard):** Adjusting Auto-Nexus threshold or switching dodge engine mid-O3 requires alt-tabbing to `DankRealm.exe` unless bound to in-game ImGui overlay (`TAB`) or hot-config reload.
- **Persona C (Script Author / Expert):** `ScriptsTab` now has `Flow Builder` -> `@dankrealm/sdk` `.mjs` + `Safety Guards` (`guardHpPct`, `stopOnNexus`, `enforceSafeWalk`), but `scriptSafety` vs global `auto-nexus` precedence should be logged to `scriptLogs` on script start.

---

## Prioritized Remediation Register

| ID | Flag / Flow | Persona | Category | Proposed Fix | Effort | Breaking? |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `AUD-01` | `speedHackMult` | Standard | Missing Guard | Clamp max multiplier + add inline ban/DC warning | S | No |
| `AUD-02` | `xdodgeFuture*` / `xdodgeStayPenalty` | Expert | Dead / Unwired | Remove 4 unwired RE-Plus sliders or wire in `FeatureCommandRegistry.cpp` | S | No |
| `AUD-03` | `followEntityName` | Standard | Unwired | Verify `set_plugin_setting` -> `follow` pipe command or hide | S | No |
| `AUD-04` | `_ui_dpsWindow`, `_ui_showQuests`, `_ui_disableWhenAfk`, `_ui_capFps60`, `_ui_blockIpLeak`, `_ui_defaultServer` | Standard | Proxy NO-OP | Wire remaining active ones or remove dead UI toggles | M | No |
| `AUD-05` | `autoNexusThreshold` + `_ui_forceAutoNexusHealth` | Standard | Twin-Voter | Surface both clearly as `DLL Emergency %` & `Proxy Predictive %` | S | No |
| `AUD-06` | `176` settings missing `hint` | Guided/Standard | Missing Docs | Populate `hint` using `[Action]. Use when [scenario].` template | M | No |
| `AUD-07` | Per-category Reset | Standard | Missing Reset | Add `Reset Category` button per tab in `PluginsTab` | S | No |
| `AUD-08` | Script Guard Log | Expert | Confusing Flow | Print active `ScriptSafetyConfig` + global nexus floor on script start | XS | No |
