/**
 * Plugin definitions — comprehensive port from the Electron client.
 *
 * Each plugin's settings are ported 1:1 from the original TypeScript plugin
 * files in client/plugins/. Keys that map to DLL feature keys (contract.ts)
 * are sent over the bridge; `_ui_` prefixed keys are stored locally.
 *
 * Plugin implementation types:
 *   DLL-only   — settings sent as setFeature to the DLL pipe
 *   Proxy-side — packet rewriting in the Rust proxy (glow, anti-debuffs, spoofing)
 *   Hybrid     — both DLL features + proxy packet hooks
 */

export interface PluginSetting {
  key: string;
  label: string;
  hint?: string;
  type: "boolean" | "number" | "range" | "select" | "text" | "button";
  default?: any;
  min?: number;
  max?: number;
  step?: number;
  options?: string[];
  advanced?: boolean;
  hidden?: boolean;
  mode?: string;
  section?: string;
  visibleWhen?: { key: string; value?: any | any[] };
}

export interface PluginDef {
  id: string;
  name: string;
  category: string;
  tier?: "guided" | "standard" | "expert";
  enabled: boolean;
  description?: string;
  implType?: "dll" | "proxy" | "hybrid";
  settings: PluginSetting[];
}

export const GUIDED_PLUGIN_IDS = new Set([
  "auto-aim", "auto-shoot", "auto-dodge", "auto-nexus", "auto-eat", "anti-debuffs", "auto-loot",
]);
export const EXPERT_PLUGIN_IDS = new Set([
  "hitless", "collider", "noclip", "spoofing", "socket", "admin", "damage-sniffer", "packet-logger", "ping-watcher",
]);

export const PLUGIN_DEFINITIONS: PluginDef[] = [
  // ═══════════════ COMBAT ═══════════════
  {
    id: "auto-aim", name: "Auto Aim", category: "Combat", enabled: true, implType: "dll",
    description: "Automatically aims at enemies using your weapon.",
    settings: [
      { key: "autoAimMode", label: "Aim mode", hint: "Target selection rule: closest to you, highest HP, or closest to your cursor.", type: "select", default: "2", options: ["Closest to player", "Highest HP", "Closest to mouse"] },
      { key: "autoAimPrioritizeBosses", label: "Boss priority", hint: "Locks onto quest/boss targets before regular enemies.", type: "boolean", default: true },
      { key: "autoAimIgnoreWalls", label: "Skip walls", hint: "Skips entities without health bars such as walls and pillars.", type: "boolean", default: true },
      { key: "autoAimIgnoreScenery", label: "Skip breakables", hint: "Skips non-shooting scenery and breakable objects.", type: "boolean", default: true },
      { key: "autoAimIgnoreCubes", label: "Skip Cubes", hint: "Skips Cube enemies to preserve the Friend of the Cubes fame bonus.", type: "boolean", default: false },
      { key: "autoAimShootInvulnerable", label: "Aim invuln", hint: "Allows aiming at enemies while they are invulnerable or in stasis.", type: "boolean", default: false },
      { key: "autoAimShootWhileStealthed", label: "Shoot stealthed", hint: "Keeps firing even while your character is invisible/stealthed.", type: "boolean", default: true },
      { key: "projectileNoclipEnabled", label: "Proj noclip", hint: "Allows shots to pass through obstacles client-side.", type: "boolean", default: false },
      { key: "autoAimShowTargetOverlay", label: "Target reticle", hint: "Draws a reticle and line on your current Auto-Aim target.", type: "boolean", default: true },
      { key: "autoAimMouseBoundingEnabled", label: "Mouse bounding", hint: "Only targets enemies within the configured radius of your mouse cursor.", type: "boolean", default: true, advanced: true },
      { key: "autoAimMouseBoundingRange", label: "Mouse bounding range", hint: "Maximum distance (in tiles) from your cursor to acquire a target.", type: "range", default: 4, min: 0.5, max: 25, step: 0.5, advanced: true },
      { key: "autoAimRangeLeadBias", label: "Extra lead range", hint: "Extra tiles added past weapon range when predicting moving targets.", type: "range", default: 1, min: 0, max: 5, step: 0.25, advanced: true },
    ],
  },
  {
    id: "auto-shoot", name: "Auto Shoot", category: "Combat", enabled: true, implType: "dll",
    description: "Automatically fires your weapon while a valid target is acquired.",
    settings: [],
  },
  {
    id: "auto-dodge", name: "Auto Dodge", category: "Combat", enabled: false, implType: "dll",
    description: "Automatically dodges incoming projectiles using multiple algorithms.",
    settings: [
      { key: "autoDodgeMode", label: "Dodge mode", hint: "Selects the active dodge solver. Unified (RE++ x PJDodge) runs async and is recommended.", type: "select", default: "7", options: ["Off", "RE-Plus", "RE-Sim (Grid)", "RE-Sim (Quadtree)", "zDodge", "RE++", "PJDodge", "Unified (RE++ x PJDodge)"] },
      { key: "_ui_capFps60", label: "Cap FPS to 60 while dodging", hint: "Optional 60 FPS cap (leave off for smooth high-refresh monitors).", type: "boolean", default: false },
      { key: "dodgeHitScale", label: "Dodge hitbox scale", hint: "Multiplies projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true },
      // RE-Plus
      { key: "xdodgeHitScale", label: "Hit scale", hint: "Multiplies RE-Plus projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeRebuildN", label: "Rebuild every N frames", hint: "Recomputes RE-Plus dodge plan every N frames. Lower values react faster at higher CPU cost.", type: "range", default: 3, min: 1, max: 10, step: 1, advanced: true, mode: "RE-Plus" },
      { key: "xdodgePlanStepMs", label: "Plan step (ms)", hint: "Time resolution (ms) for RE-Plus trajectory sampling. Smaller steps improve precision.", type: "range", default: 50, min: 10, max: 200, step: 5, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeDangerPenalty", label: "Danger sensitivity", hint: "Weights projectile danger vs. goal movement in RE-Plus scoring.", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE-Plus" },
      { key: "xdodgeDrawPath", label: "Draw path overlay", hint: "Draws the planned RE-Plus dodge path overlay in-game.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWasdYield", label: "WASD override", hint: "Yields RE-Plus auto-dodge control while you hold WASD keys.", type: "boolean", default: true, mode: "RE-Plus" },
      { key: "xdodgeLockFollow", label: "Follow lock", hint: "Keeps RE-Plus dodge centered near your followed target or anchor.", type: "boolean", default: false, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeAvoidEnemies", label: "Avoid enemies", hint: "Steers RE-Plus away from enemy contact damage and close-range threats.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeSmartGoal", label: "Smart goal", hint: "Biases RE-Plus toward tactical safe pockets instead of raw origin.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeLosGoal", label: "LoS goal", hint: "Prefers RE-Plus positions with clear line-of-sight to your target.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeGoalSticky", label: "Sticky goal", hint: "Applies hysteresis to RE-Plus goal selection to prevent jitter.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeSpeedMatch", label: "Speed matching", hint: "Matches RE-Plus movement pace to nearby projectiles or phases.", type: "boolean", default: false, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeBfsBias", label: "BFS bias", hint: "Tunes RE-Plus bfs bias weight during candidate path scoring.", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgePerpBias", label: "Perp bias", hint: "Tunes RE-Plus perp bias weight during candidate path scoring.", type: "range", default: 0.3, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeLateralPref", label: "Lateral preference", hint: "Tunes RE-Plus lateral preference weight during candidate path scoring.", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWallAvoid", label: "Wall avoidance", hint: "Tunes RE-Plus wall avoidance weight during candidate path scoring.", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeCcd", label: "CCD", hint: "Enables/pads continuous collision detection in RE-Plus for fast shots.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeCcdPad", label: "CCD pad", hint: "Enables/pads continuous collision detection in RE-Plus for fast shots.", type: "range", default: 0.1, min: 0, max: 1, step: 0.01, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeAstar", label: "A* pathfinder", hint: "Uses cached A* tile walkability inside RE-Plus pathing.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWalkCache", label: "Walk cache", hint: "Uses cached A* tile walkability inside RE-Plus pathing.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeAutoLock", label: "Auto-lock", hint: "Controls RE-Plus target-anchor or lantern tracking behavior.", type: "select", default: "0", options: ["Off", "Closest", "Aim target"], advanced: true, mode: "RE-Plus" },
      { key: "xdodgeCatalog", label: "Proj catalog", hint: "Enables RE-Plus proj catalog optimization pass.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWeighting", label: "Candidate weighting", hint: "Enables RE-Plus candidate weighting optimization pass.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeArbiter", label: "Arbiter", hint: "Enables RE-Plus arbiter optimization pass.", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      // RE-Sim (rollout)
      { key: "rolloutHorizonTicks", label: "Horizon (ticks)", hint: "Sets RE-Sim (Grid) horizon (ticks) search depth/resolution.", type: "range", default: 60, min: 10, max: 120, step: 5, mode: "RE-Sim (Grid)" },
      { key: "rolloutSampleStepMs", label: "Sample step (ms)", hint: "Time resolution (ms) for RE-Sim (Grid) trajectory sampling. Smaller steps improve precision.", type: "range", default: 50, min: 10, max: 200, step: 5, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutHeadings", label: "Headings", hint: "Sets RE-Sim (Grid) headings search depth/resolution.", type: "range", default: 16, min: 4, max: 32, step: 4, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutHitScale", label: "Hit scale", hint: "Multiplies RE-Sim (Grid) projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutIntentWeight", label: "Intent weight", hint: "Tunes RE-Sim (Grid) intent weight weight during candidate path scoring.", type: "range", default: 1, min: 0, max: 5, step: 0.1, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutRebuildN", label: "Rebuild every N", hint: "Recomputes RE-Sim (Grid) dodge plan every N frames. Lower values react faster at higher CPU cost.", type: "range", default: 3, min: 1, max: 10, step: 1, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutDrawPath", label: "Draw path", hint: "Draws the planned RE-Sim (Grid) dodge path overlay in-game.", type: "boolean", default: true, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutWasdYield", label: "WASD override", hint: "Yields RE-Sim (Grid) auto-dodge control while you hold WASD keys.", type: "boolean", default: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutAvoidEnemies", label: "Avoid enemies", hint: "Steers RE-Sim (Grid) away from enemy contact damage and close-range threats.", type: "boolean", default: true, advanced: true, mode: "RE-Sim (Grid)" },
      // zDodge
      { key: "zdodgeReactWindowMs", label: "React window (ms)", hint: "Configures react window (ms) for auto-dodge.", type: "range", default: 1200, min: 100, max: 2500, step: 25, mode: "zDodge" },
      { key: "zdodgeMaxMoveTiles", label: "Max distance (tiles)", hint: "Configures max distance (tiles) for auto-dodge.", type: "range", default: 0.55, min: 0.2, max: 4, step: 0.05, mode: "zDodge" },
      { key: "zdodgePlayerRadius", label: "Player radius", hint: "Configures player radius for auto-dodge.", type: "range", default: 0.05, min: 0, max: 1, step: 0.01, advanced: true, mode: "zDodge" },
      { key: "zdodgeProjectileHitScale", label: "Proj hit scale", hint: "Multiplies zDodge projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 0.9, min: 0, max: 3, step: 0.05, advanced: true, mode: "zDodge" },
      { key: "zdodgeSampleStepMs", label: "Sample step (ms)", hint: "Time resolution (ms) for zDodge trajectory sampling. Smaller steps improve precision.", type: "range", default: 100, min: 20, max: 500, step: 10, advanced: true, mode: "zDodge" },
      { key: "zdodgePerpWeight", label: "Perp weight", hint: "Configures perp weight for auto-dodge.", type: "range", default: 6, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeIntentWeight", label: "Intent weight", hint: "Tunes zDodge intent weight weight during candidate path scoring.", type: "range", default: 2.5, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeBackpedalPenalty", label: "Backpedal penalty", hint: "Configures backpedal penalty for auto-dodge.", type: "range", default: 3, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeEnemyAvoidanceRadius", label: "Enemy no-go", hint: "Configures Auto-Ability enemy no-go rule.", type: "range", default: 2, min: 0, max: 3, step: 0.05, advanced: true, mode: "zDodge" },
      { key: "zdodgeClearanceTiles", label: "Clearance", hint: "Configures clearance for auto-dodge.", type: "range", default: 1, min: 0, max: 5, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeClearanceWeight", label: "Clearance weight", hint: "Configures clearance weight for auto-dodge.", type: "range", default: 1, min: 0, max: 5, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeDamageThresholdPct", label: "Dmg threshold %", hint: "Configures dmg threshold % for auto-dodge.", type: "range", default: 5, min: 0, max: 100, step: 1, advanced: true, mode: "zDodge" },
      { key: "zdodgeDebugOverlay", label: "Debug overlay", hint: "Configures debug overlay for auto-dodge.", type: "boolean", default: true, mode: "zDodge" },
      // RE++
      { key: "reppReactWindowMs", label: "React window (ms)", hint: "Configures react window (ms) for auto-dodge.", type: "range", default: 650, min: 100, max: 2500, step: 25, mode: "RE++" },
      { key: "reppMaxMoveTiles", label: "Max distance (tiles)", hint: "Configures max distance (tiles) for auto-dodge.", type: "range", default: 1, min: 0.2, max: 4, step: 0.05, mode: "RE++" },
      { key: "reppDangerWeight", label: "Danger weight", hint: "Weights projectile danger vs. goal movement in RE++ scoring.", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE++" },
      { key: "reppHitScale", label: "Hit scale", hint: "Multiplies RE++ projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE++" },
      { key: "reppMode", label: "Mode", hint: "Configures mode for auto-dodge.", type: "select", default: "0", options: ["Assist", "Autopilot"], mode: "RE++" },
      { key: "reppAvoidHazards", label: "Avoid hazards", hint: "Configures avoid hazards for auto-dodge.", type: "boolean", default: true, advanced: true, mode: "RE++" },
      { key: "reppFollowLantern", label: "Follow lantern", hint: "Controls RE++ target-anchor or lantern tracking behavior.", type: "boolean", default: false, advanced: true, mode: "RE++" },
      { key: "reppStandOnType", label: "Stand-on type (0=off)", hint: "Configures stand-on type (0=off) for auto-dodge.", type: "number", default: 0, min: 0, max: 65535, step: 1, advanced: true, mode: "RE++" },
      { key: "reppDebugOverlay", label: "Debug overlay", hint: "Configures debug overlay for auto-dodge.", type: "boolean", default: true, mode: "RE++" },
      // PJDodge
      { key: "pjdodgeHorizonMs", label: "Horizon (ms)", hint: "Sets PJDodge horizon (ms) search depth/resolution.", type: "range", default: 600, min: 300, max: 1200, step: 25, mode: "PJDodge" },
      { key: "pjdodgeLeadMs", label: "Command lead (ms)", hint: "Configures command lead (ms) for auto-dodge.", type: "range", default: 40, min: 0, max: 150, step: 5, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeHitScale", label: "Hit scale", hint: "Multiplies PJDodge projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeSpeedScale", label: "Speed scale", hint: "Configures speed scale for auto-dodge.", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeLockFollow", label: "Lock follow", hint: "Keeps PJDodge dodge centered near your followed target or anchor.", type: "boolean", default: false, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeDebugOverlay", label: "Debug overlay", hint: "Configures debug overlay for auto-dodge.", type: "boolean", default: true, mode: "PJDodge" },
      // Unified (UDodge)
      { key: "udodgeLaneTiles", label: "Lane length (tiles)", hint: "Configures lane length (tiles) for auto-dodge.", type: "range", default: 12, min: 2, max: 16, step: 0.5, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeReactMargin", label: "React margin (tiles)", hint: "Configures react margin (tiles) for auto-dodge.", type: "range", default: 0.6, min: 0.05, max: 2.0, step: 0.05, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeHitScale", label: "Hit scale", hint: "Multiplies Unified (RE++ x PJDodge) projectile hitbox radius. Increase above 1.0 for wider safety margins.", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeStepTiles", label: "Step (tiles, 0=auto)", hint: "Configures step (tiles, 0=auto) for auto-dodge.", type: "range", default: 0, min: 0, max: 3, step: 0.1, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeOrbitRange", label: "Orbit range (0=auto)", hint: "Configures orbit range (0=auto) for auto-dodge.", type: "range", default: 0, min: 0, max: 16, step: 0.5, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeLockFollow", label: "Lock follow", hint: "Keeps Unified (RE++ x PJDodge) dodge centered near your followed target or anchor.", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFollowLantern", label: "Follow lantern", hint: "Controls Unified (RE++ x PJDodge) target-anchor or lantern tracking behavior.", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFieldEscape", label: "Field escape", hint: "Configures field escape for auto-dodge.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFallbackSidestep", label: "Fallback sidestep", hint: "Configures fallback sidestep for auto-dodge.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeAutopilot", label: "Autopilot", hint: "Configures autopilot for auto-dodge.", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeAoePacket", label: "AoE packet dodge", hint: "Dodges server AoE blast zones parsed directly from network packets.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgePacketShot", label: "Packet shot dodge", hint: "Includes enemy projectiles parsed from server packets in dodge planning.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeEnemyStandoff", label: "Enemy standoff", hint: "Configures Auto-Ability enemy standoff rule.", type: "range", default: 1, min: 0, max: 5, step: 0.25, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeDrawPath", label: "Draw path", hint: "Draws the planned Unified (RE++ x PJDodge) dodge path overlay in-game.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeDebugOverlay", label: "Debug overlay", hint: "Configures debug overlay for auto-dodge.", type: "boolean", default: false, mode: "Unified (RE++ x PJDodge)" },
    ],
  },
  {
    id: "auto-ability", name: "Auto Ability", category: "Combat", enabled: false, implType: "hybrid",
    description: "Automatically uses your ability with class-specific logic.",
    settings: [
      { key: "_ui_abilityClassPreset", label: "Class profile", hint: "Configures Auto-Ability class profile rule.", type: "select", default: "0", options: ["Auto (By Class)", "Healer (Priest/Paladin/Necro)", "Self-Buff (Rogue/Warrior/Bard/Ninja/Kensei)", "Targeted DPS", "Wizard (Spell-Bomb)", "Mystic (Orb)"] },
      { key: "autoAbilityMpPct", label: "Minimum MP Left (%)", hint: "Configures Auto-Ability minimum mp left (%) rule.", type: "range", default: 25, min: 0, max: 100, step: 5 },
      { key: "_ui_customAbilityCooldownMs", label: "Custom Ability Cooldown (ms)", hint: "Configures Auto-Ability custom ability cooldown (ms) rule.", type: "number", default: 1000, min: 0, max: 10000, step: 50 },
      { key: "_ui_minAutohealHpPct", label: "Minimum Autoheal HP (%)", hint: "Configures Auto-Ability minimum autoheal hp (%) rule.", type: "range", default: 80, min: 10, max: 100, step: 5, visibleWhen: { key: "_ui_abilityClassPreset", value: ["1"] } },
      { key: "_ui_healAllies", label: "Heal nearby allies (Priest)", hint: "Configures Auto-Ability heal nearby allies (priest) rule.", type: "boolean", default: true, visibleWhen: { key: "_ui_abilityClassPreset", value: ["1"] } },
      { key: "_ui_abilityBuffRefresh", label: "Refresh self-buffs on expiry", hint: "Configures Auto-Ability refresh self-buffs on expiry rule.", type: "boolean", default: true, visibleWhen: { key: "_ui_abilityClassPreset", value: ["1", "2"] } },
      { key: "autoAbilityWizardMode", label: "Wizard spell-bomb mode", hint: "Configures Auto-Ability wizard spell-bomb mode rule.", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["4"] } },
      { key: "_ui_offsetPenetratingBlast", label: "Offset Penetrating Blast Spell", hint: "Configures Auto-Ability offset penetrating blast spell rule.", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["4"] } },
      { key: "_ui_mysticOrbTargetSelf", label: "Mystic Orb Target Self", hint: "Configures Auto-Ability mystic orb target self rule.", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["5"] } },
      { key: "_ui_abilityTargetMode", label: "Target priority", hint: "Configures Auto-Ability target priority rule.", type: "select", default: "2", options: ["Target Weakest", "Target Strongest", "Target Closest"], visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_minEnemyHpPct", label: "Minimum Enemy HP (%)", hint: "Configures Auto-Ability minimum enemy hp (%) rule.", type: "range", default: 0, min: 0, max: 100, step: 5, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_minEnemyGroupSize", label: "Minimum Enemy Group Size", hint: "Reduces visual clutter and boosts FPS by adjusting minimum enemy group size.", type: "number", default: 0, min: 0, max: 20, step: 1, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_skipScenery", label: "Skip walls / breakables", hint: "Configures Auto-Ability skip walls / breakables rule.", type: "boolean", default: true, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_ignoreCubes", label: "Friend of the Cubes (skip Cubes)", hint: "Strips Friend of the Cubes (skip Cubes) status effect bits client-side. Use when Friend of the Cubes (skip Cubes) disrupts movement or DPS.", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_selfNeedsTarget", label: "Only with enemy in range", hint: "Configures only with enemy in range for auto-ability.", type: "boolean", default: true },
      { key: "_ui_autoDrinkMpAfterQuiet", label: "Auto drink MP after Quiet", hint: "Configures Auto-Ability auto drink mp after quiet rule.", type: "boolean", default: false },
      { key: "_ui_showAutoAbilityNotifs", label: "Show Auto Activation Notifications", hint: "Configures Auto-Ability show auto activation notifications rule.", type: "boolean", default: false },
      { key: "_ui_abilityMundaneSafe", label: "Mundane fame-bonus guard (block ability)", hint: "Configures Auto-Ability mundane fame-bonus guard (block ability) rule.", type: "boolean", default: false },
      { key: "_ui_safeZonePause", label: "Pause in safe zones", hint: "Configures pause in safe zones for auto-ability.", type: "boolean", default: true },
    ],
  },
  // ═══════════════ DEFENSE ═══════════════
  {
    id: "auto-nexus", name: "Auto Nexus", category: "Defense", enabled: true, implType: "hybrid",
    description: "Returns to nexus at low HP with burst detection.",
    settings: [
      { key: "_ui_forceAutoNexusHealth", label: "HP threshold (%)", hint: "Automatically escapes to Nexus if your HP drops below this percentage.", type: "range", default: 35, min: 5, max: 90, step: 5 },
      { key: "_ui_burstGuard", label: "Burst guard", hint: "Escapes early when incoming projectile or AoE burst damage would drop you below threshold.", type: "boolean", default: true },
      { key: "autoNexusProjPredict", label: "Predictive (projectile)", hint: "Forecasts incoming bullets before they hit so you nexus ahead of lethal bursts.", type: "boolean", default: true },
      { key: "autoNexusTilePredict", label: "Predictive (tile damage)", hint: "Accounts for damaging ground tiles (lava, etc.) in Auto-Nexus survival math.", type: "boolean", default: true },
      { key: "autoNexusPredictedTimeMs", label: "Prediction horizon (ms)", hint: "How far ahead (ms) Auto-Nexus checks for incoming hits.", type: "range", default: 250, min: 100, max: 400, step: 10, advanced: true },
      { key: "autoNexusDebugDraw", label: "Debug draw", hint: "Draws predicted lethal projectile paths on screen.", type: "boolean", default: false, advanced: true },
    ],
  },
  {
    id: "hitless", name: "Hitless", category: "Defense", enabled: false, implType: "proxy",
    description: "Drops outbound bullet hit packets (AoE and ground damage still apply server-side).",
    settings: [],
  },
  {
    id: "auto-eat", name: "Auto Eat", category: "Defense", enabled: true, implType: "proxy",
    description: "Automatically consumes HP/MP potions from inventory, backpack, and all 3 quickslots.",
    settings: [
      { key: "_ui_autoEatHpEnabled", label: "Auto drink HP potions", hint: "Drinks an HP potion when HP falls below the threshold.", type: "boolean", default: true },
      { key: "_ui_autoEatPreEat", label: "Conditional JIT eat", hint: "Drinks just-in-time on unavoidable/imminent burst damage with overheal & dodge-partition guards.", type: "boolean", default: true, visibleWhen: { key: "_ui_autoEatHpEnabled", value: true } },
      { key: "_ui_autoEatHpPct", label: "HP threshold (%)", hint: "HP percentage below which an HP potion is consumed.", type: "range", default: 60, min: 5, max: 95, step: 5 },
      { key: "_ui_autoEatMpEnabled", label: "Auto drink MP potions", hint: "Drinks an MP potion when MP falls below the threshold.", type: "boolean", default: false },
      { key: "_ui_autoEatMpPct", label: "MP threshold (%)", hint: "MP percentage below which an MP potion is consumed.", type: "range", default: 25, min: 5, max: 95, step: 5 },
      { key: "_ui_autoEatCooldownMs", label: "Drink cooldown (ms)", hint: "Minimum delay between automatic potion drinks.", type: "number", default: 500, min: 150, max: 3000, step: 50 },
      { key: "_ui_autoEatFromInventory", label: "Use from inventory & backpack", hint: "Allows drinking potions stored in your 8 inventory or backpack slots.", type: "boolean", default: true },
      { key: "_ui_autoEatFromQuickSlots", label: "Use from all 3 quickslots", hint: "Allows drinking potions from your 3 quick-access slots.", type: "boolean", default: true },
      { key: "_ui_autoEatSafeZonePause", label: "Pause in safe zones", hint: "Disables auto-drinking in Nexus, Vault, Guild Hall, etc.", type: "boolean", default: true },
      { key: "_ui_autoEatThirstySafe", label: "Thirsty fame-bonus guard (no pot drinking)", hint: "Prevents drinking potions from inventory to keep the Thirsty fame bonus.", type: "boolean", default: false },
      { key: "_ui_jitTickMarginMs", label: "JIT tick margin (ms)", hint: "Server-tick safety margin added to measured RTT for Conditional JIT Eat.", type: "range", default: 25, min: 5, max: 100, step: 5, advanced: true },
    ],
  },
  {
    id: "anti-debuffs", name: "Anti-Debuffs", category: "Defense", enabled: true, implType: "proxy",
    description: "Blocks debuffs by suppressing hit packets and clearing effect bits.",
    settings: [
      { key: "_ui_ignoreBlind", label: "Ignore Blindness", hint: "Strips Blindness status effect bits client-side. Use when Blindness disrupts movement or DPS.", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreHallucinating", label: "Ignore Hallucination", hint: "Strips Hallucination status effect bits client-side. Use when Hallucination disrupts movement or DPS.", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreDrunk", label: "Ignore Drunk", hint: "Strips Drunk status effect bits client-side. Use when Drunk disrupts movement or DPS.", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreConfused", label: "Ignore Confused", hint: "Strips Confused status effect bits client-side. Use when Confused disrupts movement or DPS.", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreUnstable", label: "Ignore Unstable", hint: "Strips Unstable status effect bits client-side. Use when Unstable disrupts movement or DPS.", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreDarkness", label: "Ignore Darkness", hint: "Strips Darkness status effect bits client-side. Use when Darkness disrupts movement or DPS.", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreQuiet", label: "Ignore Quiet", hint: "Strips Quiet status effect bits client-side. Use when Quiet disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreWeak", label: "Ignore Weak", hint: "Strips Weak status effect bits client-side. Use when Weak disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreSlowed", label: "Ignore Slowed", hint: "Strips Slowed status effect bits client-side. Use when Slowed disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreSick", label: "Ignore Sick", hint: "Strips Sick status effect bits client-side. Use when Sick disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreDazed", label: "Ignore Dazed", hint: "Strips Dazed status effect bits client-side. Use when Dazed disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreStunned", label: "Ignore Stunned", hint: "Strips Stunned status effect bits client-side. Use when Stunned disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreCurse", label: "Ignore Curse", hint: "Strips Curse status effect bits client-side. Use when Curse disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreParalyzed", label: "Ignore Paralyzed", hint: "Strips Paralyzed status effect bits client-side. Use when Paralyzed disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreBleeding", label: "Ignore Bleeding", hint: "Strips Bleeding status effect bits client-side. Use when Bleeding disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreArmorBreak", label: "Ignore Armor Break", hint: "Strips Armor Break status effect bits client-side. Use when Armor Break disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignorePetStasis", label: "Ignore Pet Stasis", hint: "Strips Pet Stasis status effect bits client-side. Use when Pet Stasis disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignorePetrified", label: "Ignore Petrified", hint: "Strips Petrified status effect bits client-side. Use when Petrified disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreSilence", label: "Ignore Silence", hint: "Strips Silence status effect bits client-side. Use when Silence disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreExposed", label: "Ignore Exposed", hint: "Strips Exposed status effect bits client-side. Use when Exposed disrupts movement or DPS.", type: "boolean", default: false, section: "Server Side (DC possible)" },
    ],
  },
  {
    id: "auto-loot", name: "Auto Loot", category: "Utility", enabled: false, implType: "proxy",
    description: "Automatically loots matching bags & consumables.",
    settings: [
      { key: "_ui_minWeaponTier", label: "Minimum Weapon Tier", hint: "Minimum equipment tier to auto-loot automatically. Lower tiers are ignored.", type: "number", default: 14, min: 0, max: 14, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_minAbilityTier", label: "Minimum Ability Tier", hint: "Minimum equipment tier to auto-loot automatically. Lower tiers are ignored.", type: "number", default: 7, min: 0, max: 7, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_minArmorTier", label: "Minimum Armor Tier", hint: "Minimum equipment tier to auto-loot automatically. Lower tiers are ignored.", type: "number", default: 14, min: 0, max: 15, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_minRingTier", label: "Minimum Ring Tier", hint: "Minimum equipment tier to auto-loot automatically. Lower tiers are ignored.", type: "number", default: 7, min: 0, max: 7, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_publicDelay", label: "Public Delay", hint: "Controls public delay behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_lootHpPots", label: "Loot HP Pots", hint: "Controls loot hp pots behavior during bag scanning and pickup.", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootMpPots", label: "Loot MP Pots", hint: "Controls loot mp pots behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_overfillHpPots", label: "Overfill HP Pots", hint: "Controls overfill hp pots behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_overfillMpPots", label: "Overfill MP Pots", hint: "Controls overfill mp pots behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_lootMarks", label: "Loot Marks", hint: "Controls loot marks behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_lootUts", label: "Loot UTs", hint: "Controls loot uts behavior during bag scanning and pickup.", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootSts", label: "Loot STs", hint: "Controls loot sts behavior during bag scanning and pickup.", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootStatPots", label: "Loot Stat Potions", hint: "Controls loot stat potions behavior during bag scanning and pickup.", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_onlyNeededStatPots", label: "Only loot needed stat pots", hint: "Skips stat potions for stats already maxed on your active character.", type: "boolean", default: false, visibleWhen: { key: "_ui_lootStatPots", value: true }, section: "Loot Filters & Options" },
      { key: "_ui_lootEggs", label: "Loot Eggs", hint: "Controls loot eggs behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_stackConsumables", label: "Stack Consumables into Quick Slots", hint: "Controls stack consumables into quick slots behavior during bag scanning and pickup.", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootWishlist", label: "Wishlist (comma-separated names or IDs)", hint: "Controls wishlist (comma-separated names or ids) behavior during bag scanning and pickup.", type: "text", default: "", section: "Loot Filters & Options" },
      { key: "_ui_lootBlacklist", label: "Blacklist (comma-separated names or IDs)", hint: "Controls blacklist (comma-separated names or ids) behavior during bag scanning and pickup.", type: "text", default: "", section: "Loot Filters & Options" },
      { key: "_ui_walkToBagLoot", label: "Walk to filtered loot bags", hint: "Controls walk to filtered loot bags behavior during bag scanning and pickup.", type: "boolean", default: false, section: "Walk-to-Bag Pathfinding" },
      { key: "_ui_walkToBagMaxDist", label: "Max walk distance (tiles)", hint: "Controls max walk distance (tiles) behavior during bag scanning and pickup.", type: "range", default: 12, min: 2, max: 30, step: 1, visibleWhen: { key: "_ui_walkToBagLoot", value: true }, section: "Walk-to-Bag Pathfinding" },
    ],
  },
  // ═══════════════ MOVEMENT ═══════════════
  {
    id: "collider", name: "Collider", category: "Movement", enabled: false, implType: "dll",
    description: "Shrink collision radius for tighter dodge movement.",
    settings: [
      { key: "colliderMultiplier", label: "Radius multiplier", hint: "Configures radius multiplier for collider.", type: "range", default: 0.5, min: 0, max: 1, step: 0.05 },
    ],
  },
  {
    id: "noclip", name: "Wall NoClip", category: "Movement", enabled: false, implType: "dll",
    description: "Walk through walls with a 16s grace window (ensure tiles are rendered first).",
    settings: [
      { key: "playerNoclipActive", label: "Active", hint: "Allows walking through solid wall colliders inside already-rendered chunks.", type: "boolean", default: true },
    ],
  },
  {
    id: "speed-hack", name: "Speed / Slow", category: "Movement", enabled: false, implType: "dll",
    description: "Scale movement speed (>1.0x speedhack) or hold Shift to slow-walk for tight micro-dodging.",
    settings: [
      { key: "speedHackMult", label: "Speed mult", hint: "Speed multiplier (1.0x-2.0x). Use Hold Shift to slow-walk. WARNING: >1.35x risks rubberbanding or DC.", type: "range", default: 1.0, min: 1.0, max: 2.0, step: 0.05 },
      { key: "_ui_holdSlowWalkEnabled", label: "Shift slow-walk", hint: "Temporarily applies slow-walk multiplier while holding Shift in-app or in-game.", type: "boolean", default: false },
      { key: "_ui_holdSlowWalkMult", label: "Slow-walk mult", hint: "Speed multiplier applied while holding Shift.", type: "range", default: 0.6, min: 0.25, max: 1.0, step: 0.05, visibleWhen: { key: "_ui_holdSlowWalkEnabled", value: true } },
    ],
  },
  {
    id: "safe-walk", name: "Safe Walk", category: "Movement", enabled: false, implType: "dll",
    description: "Treat damaging ground hazards (Lava, Evil Water, etc.) as impassable during dodge/navigation.",
    settings: [],
  },
  {
    id: "follow", name: "Auto Follow", category: "Movement", enabled: false, implType: "hybrid",
    description: "Follow a named player using the DLL A* navigator (or /follow <name> in chat).",
    settings: [
      { key: "followEntityName", label: "Target player", hint: "Exact or partial player name to follow. Leave blank or use /follow in chat to stop.", type: "text", default: "" },
      { key: "_ui_crowdFollowFallback", label: "Crowd fallback", hint: "Automatically switches Auto-Follow to the nearest player if your target nexuses or dies.", type: "boolean", default: false },
    ],
  },
  {
    id: "teleport", name: "Teleport", category: "Movement", enabled: true, implType: "proxy",
    description: "Safe /tp, /tp!, and /pq teleportation with HP & fame-bonus guards.",
    settings: [
      { key: "_ui_safeTpGuard", label: "Safe-TP guard", hint: "Blocks /tp <name> if the target player is below 35% HP (use /tp! <name> to force).", type: "boolean", default: true },
      { key: "_ui_bootsOnGroundGuard", label: "Boots guard", hint: "Blocks /tp and /pq to preserve the Boots on the Ground fame bonus.", type: "boolean", default: false },
    ],
  },
  {
    id: "character-tracker", name: "Character Tracker", category: "Utility", enabled: true, implType: "proxy",
    description: "Show live character stats, gear, and inventory on Home.",
    settings: [],
  },
  {
    id: "account-manager", name: "Account Manager", category: "Utility", enabled: true, implType: "proxy",
    description: "Passive multi-character & vault stash cache viewer.",
    settings: [],
  },
  {
    id: "auto-scripts", name: "Auto Scripts", category: "Utility", enabled: true, implType: "hybrid",
    description: "Show automation script card and runner on Home.",
    settings: [],
  },
  // ═══════════════ VISUAL ═══════════════
  {
    id: "camera-controls", name: "Camera", category: "Visual", enabled: false, implType: "dll",
    description: "Lock camera zoom, angle, and centering mode.",
    settings: [
      { key: "cameraZoomActive", label: "Lock zoom", hint: "Overrides in-game lock zoom setting.", type: "boolean", default: false },
      { key: "cameraZoomValue", label: "Zoom value", hint: "Overrides in-game zoom value setting.", type: "range", default: 8, min: 0.5, max: 20, step: 0.1 },
      { key: "cameraAngleActive", label: "Lock angle", hint: "Overrides in-game lock angle setting.", type: "boolean", default: false },
      { key: "cameraAngleValue", label: "Angle (degrees)", hint: "Overrides in-game angle (degrees) setting.", type: "number", default: 0 },
      { key: "cameraCenteringActive", label: "Force centering", hint: "Overrides in-game force centering setting.", type: "boolean", default: false },
      { key: "cameraCentered", label: "Center on player", hint: "Overrides in-game center on player setting.", type: "boolean", default: true },
    ],
  },
  {
    id: "fps-setter", name: "FPS Cap", category: "Visual", enabled: false, implType: "dll",
    description: "Override game target framerate.",
    settings: [
      { key: "targetFrameRate", label: "Target FPS (-1=uncapped)", hint: "Configures target fps (-1=uncapped) for fps-setter.", type: "number", default: -1, min: -1, max: 300, step: 1 },
    ],
  },
  {
    id: "glow", name: "Glow", category: "Visual", enabled: false, implType: "proxy",
    description: "Custom player glow color via stat rewriting.",
    settings: [
      { key: "_ui_glowColor", label: "Glow color", hint: "Configures glow color for glow.", type: "select", default: "0", options: ["Red", "Purple", "Aqua", "Green", "Yellow", "Orange", "Blue", "Pink"] },
    ],
  },
  {
    id: "big-loot-bags", name: "Big Bags", category: "Visual", enabled: false, implType: "proxy",
    description: "Scale loot bag sprite sizes by bag tier.",
    settings: [
      { key: "_ui_bagScale", label: "Bag scale (%)", hint: "Configures bag scale (%) for big-loot-bags.", type: "range", default: 175, min: 100, max: 300, step: 5 },
      { key: "_ui_bagScaleFilter", label: "Scale bag types", hint: "All Bags, Soulbound+ (Purple/Egg/Cyan/Blue/Red/White/Gold/Orange), Rare (Blue+), or White & Red Only.", type: "select", default: "0", options: ["All Bags", "Soulbound+", "Rare (Blue+)", "White & Red Only"] },
    ],
  },
  {
    id: "endgame-callouts", name: "Callouts", category: "Visual", enabled: false, implType: "dll",
    description: "Highlight O3 Sanctuary Monuments, Leucoryx Counters, and Treasurer Gemsbok on screen.",
    settings: [],
  },
  {
    id: "aoe-danger", name: "AoE Danger", category: "Visual", enabled: false, implType: "dll",
    description: "Highlight damaging ground tiles and enemy AoE blast zones with countdown rings.",
    settings: [],
  },
  {
    id: "spoofing", name: "Spoofing", category: "Visual", enabled: false, implType: "proxy",
    description: "Override display name, stars, guild, skin, pet, cosmetics.",
    settings: [
      { key: "_ui_spoofName", label: "Spoof name", hint: "Client-side visual/chat override for spoof name. WARNING: local display only.", type: "boolean", default: false },
      { key: "_ui_displayedName", label: "Name", hint: "Configures name for spoofing.", type: "text", default: "Streamer", visibleWhen: { key: "_ui_spoofName", value: true } },
      { key: "_ui_spoofStars", label: "Spoof stars", hint: "Client-side visual/chat override for spoof stars. WARNING: local display only.", type: "boolean", default: false },
      { key: "_ui_displayedStars", label: "Stars", hint: "Configures stars for spoofing.", type: "number", default: 0, min: 0, max: 90, step: 1, visibleWhen: { key: "_ui_spoofStars", value: true } },
      { key: "_ui_spoofGuild", label: "Spoof guild", hint: "Client-side visual/chat override for spoof guild. WARNING: local display only.", type: "boolean", default: false },
      { key: "_ui_displayedGuild", label: "Guild", hint: "Configures guild for spoofing.", type: "text", default: "", visibleWhen: { key: "_ui_spoofGuild", value: true } },
      { key: "skinOverrideEnabled", label: "Override skin", hint: "Client-side visual/chat override for override skin. WARNING: local display only.", type: "boolean", default: false },
      { key: "skinOverrideId", label: "Skin ID", hint: "Client-side visual/chat override for skin id. WARNING: local display only.", type: "text", default: "", visibleWhen: { key: "skinOverrideEnabled", value: true } },
      { key: "petSkinOverrideEnabled", label: "Override pet", hint: "Client-side visual/chat override for override pet. WARNING: local display only.", type: "boolean", default: false },
      { key: "petSkinOverrideId", label: "Pet skin ID", hint: "Client-side visual/chat override for pet skin id. WARNING: local display only.", type: "text", default: "", visibleWhen: { key: "petSkinOverrideEnabled", value: true } },
      { key: "titleOverrideEnabled", label: "Override title", hint: "Client-side visual/chat override for override title. WARNING: local display only.", type: "boolean", default: false },
      { key: "titleOverrideId", label: "Title ID", hint: "Client-side visual/chat override for title id. WARNING: local display only.", type: "text", default: "", visibleWhen: { key: "titleOverrideEnabled", value: true } },
      { key: "entranceOverrideEnabled", label: "Override entrance", hint: "Client-side visual/chat override for override entrance. WARNING: local display only.", type: "boolean", default: false },
      { key: "entranceOverrideId", label: "Entrance ID", hint: "Client-side visual/chat override for entrance id. WARNING: local display only.", type: "text", default: "", visibleWhen: { key: "entranceOverrideEnabled", value: true } },
    ],
  },
  // ═══════════════ NETWORK ═══════════════
  {
    id: "connect-tools", name: "Connect Tools", category: "Network", enabled: true, implType: "proxy",
    description: "Quick /con <server>, /goto <ip>, and IP-leak chat protection.",
    settings: [
      { key: "_ui_defaultServer", label: "Default server", hint: "Quick-connect target used by /con or dashboard connect.", type: "select", default: "0", options: ["USEast", "USEast2", "USWest", "USWest3", "USMidWest", "EUWest", "EUWest2", "EUEast", "EUNorth", "Asia", "Australia"] },
      { key: "_ui_blockIpLeak", label: "Block IPs in public chat", hint: "Prevents accidentally sending server IP addresses in public chat.", type: "boolean", default: true },
    ],
  },
  {
    id: "socket", name: "Lag Switch", category: "Network", enabled: false, implType: "dll",
    description: "Hold outbound packets with hotkey.",
    settings: [
      { key: "socketHotkeyActive", label: "Enable hotkey", hint: "Configures enable hotkey packet-hold behavior. WARNING: prolonged holds cause DC.", type: "boolean", default: false },
      { key: "socketHotkey", label: "Hotkey", hint: "Configures hotkey packet-hold behavior. WARNING: prolonged holds cause DC.", type: "text", default: "V" },
    ],
  },
  {
    id: "anti-lag", name: "Anti-Lag", category: "Network", enabled: false, implType: "proxy",
    description: "Hide other players, pets, particles, and visuals to reduce lag.",
    settings: [
      { key: "_ui_hideOtherPlayers", label: "Hide other characters", hint: "Suppresses other player sprites for higher FPS in crowded runs.", type: "boolean", default: false },
      { key: "_ui_showGuildPlayers", label: "Show guild characters", hint: "Keeps guildmates visible when hiding other characters.", type: "boolean", default: true },
      { key: "_ui_minStarsToShow", label: "Min stars to show (0=all)", hint: "Shows players at or above this star count even when hiding others.", type: "range", default: 0, min: 0, max: 85, step: 1 },
      { key: "_ui_allyPlayerSize", label: "Ally player size (0=hide)", hint: "Reduces visual clutter and boosts FPS by adjusting ally player size (0=hide).", type: "range", default: 100, min: 0, max: 150, step: 5 },
      { key: "_ui_localPlayerSize", label: "Local player size", hint: "Reduces visual clutter and boosts FPS by adjusting local player size.", type: "range", default: 100, min: 20, max: 150, step: 5 },
      { key: "_ui_petVisibility", label: "Pet visibility", hint: "Reduces visual clutter and boosts FPS by adjusting pet visibility.", type: "select", default: "0", options: ["Show All Pets", "Hide Ally Pets", "Hide All Pets"] },
      { key: "_ui_stripParticles", label: "Strip particles", hint: "Reduces visual clutter and boosts FPS by adjusting strip particles.", type: "boolean", default: true },
      { key: "_ui_stripTeleportFx", label: "Block teleport / nexus FX", hint: "Suppresses teleport, Nexus return, and common cosmetic particle/notification FX.", type: "boolean", default: true },
      { key: "_ui_muteOtherSounds", label: "Mute non-critical SFX", hint: "Blocks PLAYSOUND packets (teleport, ability, and ally sound effects) when Anti-Lag is enabled.", type: "boolean", default: false },
      { key: "_ui_keepTelegraphEffects", label: "Keep AoE / boss telegraphs", hint: "Preserves dangerous boss AoE telegraphs even while stripping particles.", type: "boolean", default: true },
      { key: "_ui_stripExpPopups", label: "Hide +EXP popups", hint: "Reduces visual clutter and boosts FPS by adjusting hide +exp popups.", type: "boolean", default: false },
      { key: "_ui_stripProjectileVisuals", label: "Strip ally projectiles", hint: "Reduces visual clutter and boosts FPS by adjusting strip ally projectiles.", type: "boolean", default: true },
    ],
  },
  // ═══════════════ UTILITY ═══════════════
  {
    id: "portal-tools", name: "Portal Tools", category: "Utility", enabled: false, implType: "proxy",
    description: "Big portal scaling, despawn timers, and rare portal auto-callouts.",
    settings: [
      { key: "_ui_bigPortals", label: "Scale portal sprites", hint: "Enlarges dungeon and realm portals in-game.", type: "boolean", default: true },
      { key: "_ui_portalScale", label: "Portal scale (%)", hint: "Configures portal scale (%) for portal-tools.", type: "range", default: 200, min: 100, max: 350, step: 5, visibleWhen: { key: "_ui_bigPortals", value: true } },
      { key: "_ui_autoCallPortals", label: "Auto-call rare portals", hint: "Automatically announces rare dropped portals in chat.", type: "boolean", default: false },
    ],
  },
  {
    id: "dungeon-tp", name: "Dungeon TP", category: "Utility", enabled: false, implType: "proxy",
    description: "Automatically teleport to matching dungeon callouts in chat.",
    settings: [
      { key: "_ui_autoTpFilter", label: "Keywords (comma-separated)", hint: "Matches dungeon callout messages before auto-teleporting.", type: "text", default: "shatters,o3,cult,void,fungal,nest" },
    ],
  },
  {
    id: "auto-recon", name: "Auto Recon", category: "Utility", enabled: false, implType: "proxy",
    description: "Automatically rejoin your last dungeon after Auto-Nexus (or use /recon).",
    settings: [],
  },
  {
    id: "trade-guard", name: "Trade Guard", category: "Utility", enabled: true, implType: "proxy",
    description: "Protects against rapid trade-offer swaps with a 1.5s accept cooldown (never auto-cancels).",
    settings: [
      { key: "_ui_tradeGuardMs", label: "Confirm cooldown (ms)", hint: "Blocks accidental trade accept for this duration after partner changes offer.", type: "range", default: 1500, min: 500, max: 4000, step: 250 },
    ],
  },
  {
    id: "chat-filter", name: "Chat Filter", category: "Utility", enabled: true, implType: "proxy",
    description: "Filter TEXT packets from server.",
    settings: [
      { key: "_ui_blockAds", label: "Block ads", hint: "Filters matching block ads lines from incoming chat.", type: "boolean", default: true },
      { key: "_ui_blockOryx", label: "Block Oryx says", hint: "Filters matching block oryx says lines from incoming chat.", type: "boolean", default: false },
      { key: "_ui_blockServerMsg", label: "Block server msgs", hint: "Filters matching block server msgs lines from incoming chat.", type: "boolean", default: false },
    ],
  },
  {
    id: "anti-afk", name: "Anti-AFK", category: "Utility", enabled: false, implType: "proxy",
    description: "Nudges your character slightly when idle to prevent server AFK kicks.",
    settings: [
      { key: "_ui_antiAfkIntervalSec", label: "Idle trigger (seconds)", hint: "Configures idle trigger (seconds) for anti-afk.", type: "range", default: 240, min: 60, max: 600, step: 30 },
    ],
  },
  // ═══════════════ DEBUG ═══════════════
  {
    id: "admin", name: "Admin", category: "Debug", enabled: false, implType: "dll",
    description: "Debug overlays, IL2CPP metadata dumping, and DLL management.",
    settings: [
      { key: "xdodgeDrawProjPred", label: "Draw proj predictions", hint: "Draws predicted projectile trajectories on the in-game overlay.", type: "boolean", default: false },
      { key: "xdodgeDebugPredLongMs", label: "Tracking HUD probe (ms)", hint: "Threshold (ms) for flagging slow dodge prediction frames on the debug HUD.", type: "range", default: 250, min: 50, max: 2000, step: 10, advanced: true },
      { key: "showPluginFloatingText", label: "Plugin floating text", hint: "Shows floating status notifications above your character in-game.", type: "boolean", default: true },
      { key: "internalDumpMetadata", label: "Dump Live Metadata", hint: "Writes live IL2CPP metadata to %LOCALAPPDATA%\\DankRealm\\live_metadata_dump.cs.", type: "button" },
      { key: "internalUnloadDll", label: "Unload DLL", hint: "Cleanly detaches dank-realm.dll from the running game process.", type: "button" },
    ],
  },
  {
    id: "damage-sniffer", name: "DPS Meter", category: "Debug", enabled: false, implType: "proxy",
    description: "Log and analyze incoming/outgoing damage, Soulbound progress, and Boss HP% phases.",
    settings: [
      { key: "_ui_logHits", label: "Log hits", hint: "Writes incoming hit damage events to the DankRealm log.", type: "boolean", default: false },
      { key: "_ui_dpsWindow", label: "DPS window (s)", hint: "Rolling window (seconds) used for DPS calculations.", type: "range", default: 10, min: 1, max: 60, step: 1 },
      { key: "_ui_bossPhaseAlerts", label: "Boss HP% phase alerts", hint: "Emits HUD/dashboard alerts when your active quest crosses 75%, 50%, and 25% HP.", type: "boolean", default: true },
    ],
  },
  {
    id: "packet-logger", name: "Packet Log", category: "Debug", enabled: false, implType: "proxy",
    description: "Log all packets and unknown packet IDs for R&D.",
    settings: [
      { key: "_ui_logServer", label: "Log server", hint: "Logs incoming S->C packet IDs and sizes.", type: "boolean", default: true },
      { key: "_ui_logClient", label: "Log client", hint: "Logs outgoing C->S packet IDs and sizes.", type: "boolean", default: false },
      { key: "_ui_packetDumpHex", label: "Dump decrypted hex & ASCII", hint: "Includes full decrypted payload hex/ASCII dumps (heavy I/O — enable only while inspecting packets).", type: "boolean", default: false },
      { key: "_ui_recordBehavior", label: "Record behavior corpus (JSONL)", hint: "Records schema-versioned (ctx, action, dt) JSONL events for offline profile distillation. Zero credentials logged.", type: "boolean", default: false },
    ],
  },
  {
    id: "ping-watcher", name: "Ping Watcher", category: "Debug", enabled: true, implType: "proxy",
    description: "Monitor live packet rate, DLL bridge status, and unresolved IL2CPP classes.",
    settings: [],
  },
];

export const CATEGORIES = [
  "All categories",
  "Combat",
  "Defense",
  "Utility",
  "Movement",
  "Visual",
  "Network",
  "Debug",
];
