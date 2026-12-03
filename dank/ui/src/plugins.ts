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
      { key: "autoAimPrioritizeBosses", label: "Prioritize bosses", hint: "Locks onto quest/boss targets before regular enemies.", type: "boolean", default: true },
      { key: "autoAimIgnoreWalls", label: "Ignore walls / no-HP-bar", hint: "Skips entities without health bars such as walls and pillars.", type: "boolean", default: true },
      { key: "autoAimIgnoreScenery", label: "Ignore walls / breakables", hint: "Skips non-shooting scenery and breakable objects.", type: "boolean", default: true },
      { key: "autoAimIgnoreCubes", label: "Friend of the Cubes (skip Cubes)", hint: "Skips Cube enemies to preserve the Friend of the Cubes fame bonus.", type: "boolean", default: false },
      { key: "autoAimShootInvulnerable", label: "Aim at invulnerable", hint: "Allows aiming at enemies while they are invulnerable or in stasis.", type: "boolean", default: false },
      { key: "autoAimShootWhileStealthed", label: "Shoot while stealthed", hint: "Keeps firing even while your character is invisible/stealthed.", type: "boolean", default: true },
      { key: "projectileNoclipEnabled", label: "Projectile noclip", hint: "Allows shots to pass through obstacles client-side.", type: "boolean", default: false },
      { key: "autoAimShowTargetOverlay", label: "Show target indicator", hint: "Draws a reticle and line on your current Auto-Aim target.", type: "boolean", default: true },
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
      { key: "dodgeHitScale", label: "Dodge hitbox scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true },
      // RE-Plus
      { key: "xdodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeRebuildN", label: "Rebuild every N frames", type: "range", default: 3, min: 1, max: 10, step: 1, advanced: true, mode: "RE-Plus" },
      { key: "xdodgePlanStepMs", label: "Plan step (ms)", type: "range", default: 50, min: 10, max: 200, step: 5, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeDangerPenalty", label: "Danger sensitivity", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE-Plus" },
      { key: "xdodgeStayPenalty", label: "Stay-in-place cost", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeFutureSample", label: "Extended look-ahead", type: "select", default: "1", options: ["On", "Off"], advanced: true, mode: "RE-Plus" },
      { key: "xdodgeFutureHorizon", label: "Future horizon (ms)", type: "range", default: 2500, min: 500, max: 5000, step: 100, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeFutureStride", label: "Future stride (ms)", type: "range", default: 50, min: 8, max: 200, step: 2, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeDrawPath", label: "Draw path overlay", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWasdYield", label: "WASD override", type: "boolean", default: true, mode: "RE-Plus" },
      { key: "xdodgeLockFollow", label: "Follow lock", type: "boolean", default: false, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeAvoidEnemies", label: "Avoid enemies", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeSmartGoal", label: "Smart goal", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeLosGoal", label: "LoS goal", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeGoalSticky", label: "Sticky goal", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeSpeedMatch", label: "Speed matching", type: "boolean", default: false, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeBfsBias", label: "BFS bias", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgePerpBias", label: "Perp bias", type: "range", default: 0.3, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeLateralPref", label: "Lateral preference", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWallAvoid", label: "Wall avoidance", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeCcd", label: "CCD", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeCcdPad", label: "CCD pad", type: "range", default: 0.1, min: 0, max: 1, step: 0.01, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeAstar", label: "A* pathfinder", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWalkCache", label: "Walk cache", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeAutoLock", label: "Auto-lock", type: "select", default: "0", options: ["Off", "Closest", "Aim target"], advanced: true, mode: "RE-Plus" },
      { key: "xdodgeCatalog", label: "Proj catalog", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeWeighting", label: "Candidate weighting", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeArbiter", label: "Arbiter", type: "boolean", default: true, advanced: true, mode: "RE-Plus" },
      // RE-Sim (rollout)
      { key: "rolloutHorizonTicks", label: "Horizon (ticks)", type: "range", default: 60, min: 10, max: 120, step: 5, mode: "RE-Sim (Grid)" },
      { key: "rolloutSampleStepMs", label: "Sample step (ms)", type: "range", default: 50, min: 10, max: 200, step: 5, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutHeadings", label: "Headings", type: "range", default: 16, min: 4, max: 32, step: 4, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutIntentWeight", label: "Intent weight", type: "range", default: 1, min: 0, max: 5, step: 0.1, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutRebuildN", label: "Rebuild every N", type: "range", default: 3, min: 1, max: 10, step: 1, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutDrawPath", label: "Draw path", type: "boolean", default: true, advanced: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutWasdYield", label: "WASD override", type: "boolean", default: true, mode: "RE-Sim (Grid)" },
      { key: "rolloutAvoidEnemies", label: "Avoid enemies", type: "boolean", default: true, advanced: true, mode: "RE-Sim (Grid)" },
      // zDodge
      { key: "zdodgeReactWindowMs", label: "React window (ms)", type: "range", default: 1200, min: 100, max: 2500, step: 25, mode: "zDodge" },
      { key: "zdodgeMaxMoveTiles", label: "Max distance (tiles)", type: "range", default: 0.55, min: 0.2, max: 4, step: 0.05, mode: "zDodge" },
      { key: "zdodgePlayerRadius", label: "Player radius", type: "range", default: 0.05, min: 0, max: 1, step: 0.01, advanced: true, mode: "zDodge" },
      { key: "zdodgeProjectileHitScale", label: "Proj hit scale", type: "range", default: 0.9, min: 0, max: 3, step: 0.05, advanced: true, mode: "zDodge" },
      { key: "zdodgeSampleStepMs", label: "Sample step (ms)", type: "range", default: 100, min: 20, max: 500, step: 10, advanced: true, mode: "zDodge" },
      { key: "zdodgePerpWeight", label: "Perp weight", type: "range", default: 6, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeIntentWeight", label: "Intent weight", type: "range", default: 2.5, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeBackpedalPenalty", label: "Backpedal penalty", type: "range", default: 3, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeEnemyAvoidanceRadius", label: "Enemy no-go", type: "range", default: 2, min: 0, max: 3, step: 0.05, advanced: true, mode: "zDodge" },
      { key: "zdodgeClearanceTiles", label: "Clearance", type: "range", default: 1, min: 0, max: 5, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeClearanceWeight", label: "Clearance weight", type: "range", default: 1, min: 0, max: 5, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeDamageThresholdPct", label: "Dmg threshold %", type: "range", default: 5, min: 0, max: 100, step: 1, advanced: true, mode: "zDodge" },
      { key: "zdodgeDebugOverlay", label: "Debug overlay", type: "boolean", default: true, mode: "zDodge" },
      // RE++
      { key: "reppReactWindowMs", label: "React window (ms)", type: "range", default: 650, min: 100, max: 2500, step: 25, mode: "RE++" },
      { key: "reppMaxMoveTiles", label: "Max distance (tiles)", type: "range", default: 1, min: 0.2, max: 4, step: 0.05, mode: "RE++" },
      { key: "reppDangerWeight", label: "Danger weight", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE++" },
      { key: "reppHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE++" },
      { key: "reppMode", label: "Mode", type: "select", default: "0", options: ["Assist", "Autopilot"], mode: "RE++" },
      { key: "reppAvoidHazards", label: "Avoid hazards", type: "boolean", default: true, advanced: true, mode: "RE++" },
      { key: "reppFollowLantern", label: "Follow lantern", type: "boolean", default: false, advanced: true, mode: "RE++" },
      { key: "reppStandOnType", label: "Stand-on type (0=off)", type: "number", default: 0, min: 0, max: 65535, step: 1, advanced: true, mode: "RE++" },
      { key: "reppDebugOverlay", label: "Debug overlay", type: "boolean", default: true, mode: "RE++" },
      // PJDodge
      { key: "pjdodgeHorizonMs", label: "Horizon (ms)", type: "range", default: 600, min: 300, max: 1200, step: 25, mode: "PJDodge" },
      { key: "pjdodgeLeadMs", label: "Command lead (ms)", type: "range", default: 40, min: 0, max: 150, step: 5, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeSpeedScale", label: "Speed scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeLockFollow", label: "Lock follow", type: "boolean", default: false, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeDebugOverlay", label: "Debug overlay", type: "boolean", default: true, mode: "PJDodge" },
      // Unified (UDodge)
      { key: "udodgeLaneTiles", label: "Lane length (tiles)", type: "range", default: 12, min: 2, max: 16, step: 0.5, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeReactMargin", label: "React margin (tiles)", type: "range", default: 0.6, min: 0.05, max: 2.0, step: 0.05, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeStepTiles", label: "Step (tiles, 0=auto)", type: "range", default: 0, min: 0, max: 3, step: 0.1, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeOrbitRange", label: "Orbit range (0=auto)", type: "range", default: 0, min: 0, max: 16, step: 0.5, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeLockFollow", label: "Lock follow", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFollowLantern", label: "Follow lantern", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFieldEscape", label: "Field escape", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFallbackSidestep", label: "Fallback sidestep", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeAutopilot", label: "Autopilot", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeAoePacket", label: "AoE packet dodge", hint: "Dodges server AoE blast zones parsed directly from network packets.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgePacketShot", label: "Packet shot dodge", hint: "Includes enemy projectiles parsed from server packets in dodge planning.", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeEnemyStandoff", label: "Enemy standoff", type: "range", default: 1, min: 0, max: 5, step: 0.25, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeDrawPath", label: "Draw path", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeDebugOverlay", label: "Debug overlay", type: "boolean", default: false, mode: "Unified (RE++ x PJDodge)" },
    ],
  },
  {
    id: "auto-ability", name: "Auto Ability", category: "Combat", enabled: false, implType: "hybrid",
    description: "Automatically uses your ability with class-specific logic.",
    settings: [
      { key: "_ui_abilityClassPreset", label: "Class profile", type: "select", default: "0", options: ["Auto (By Class)", "Healer (Priest/Paladin/Necro)", "Self-Buff (Rogue/Warrior/Bard/Ninja/Kensei)", "Targeted DPS", "Wizard (Spell-Bomb)", "Mystic (Orb)"] },
      { key: "autoAbilityMpPct", label: "Minimum MP Left (%)", type: "range", default: 25, min: 0, max: 100, step: 5 },
      { key: "_ui_customAbilityCooldownMs", label: "Custom Ability Cooldown (ms)", type: "number", default: 1000, min: 0, max: 10000, step: 50 },
      { key: "_ui_minAutohealHpPct", label: "Minimum Autoheal HP (%)", type: "range", default: 80, min: 10, max: 100, step: 5, visibleWhen: { key: "_ui_abilityClassPreset", value: ["1"] } },
      { key: "_ui_healAllies", label: "Heal nearby allies (Priest)", type: "boolean", default: true, visibleWhen: { key: "_ui_abilityClassPreset", value: ["1"] } },
      { key: "_ui_abilityBuffRefresh", label: "Refresh self-buffs on expiry", type: "boolean", default: true, visibleWhen: { key: "_ui_abilityClassPreset", value: ["1", "2"] } },
      { key: "autoAbilityWizardMode", label: "Wizard spell-bomb mode", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["4"] } },
      { key: "_ui_offsetPenetratingBlast", label: "Offset Penetrating Blast Spell", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["4"] } },
      { key: "_ui_mysticOrbTargetSelf", label: "Mystic Orb Target Self", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["5"] } },
      { key: "_ui_abilityTargetMode", label: "Target priority", type: "select", default: "2", options: ["Target Weakest", "Target Strongest", "Target Closest"], visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_minEnemyHpPct", label: "Minimum Enemy HP (%)", type: "range", default: 0, min: 0, max: 100, step: 5, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_minEnemyGroupSize", label: "Minimum Enemy Group Size", type: "number", default: 0, min: 0, max: 20, step: 1, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_skipScenery", label: "Skip walls / breakables", type: "boolean", default: true, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_ignoreCubes", label: "Friend of the Cubes (skip Cubes)", type: "boolean", default: false, visibleWhen: { key: "_ui_abilityClassPreset", value: ["3", "4", "5"] } },
      { key: "_ui_selfNeedsTarget", label: "Only with enemy in range", type: "boolean", default: true },
      { key: "_ui_autoDrinkMpAfterQuiet", label: "Auto drink MP after Quiet", type: "boolean", default: false },
      { key: "_ui_showAutoAbilityNotifs", label: "Show Auto Activation Notifications", type: "boolean", default: false },
      { key: "_ui_abilityMundaneSafe", label: "Mundane fame-bonus guard (block ability)", type: "boolean", default: false },
      { key: "_ui_safeZonePause", label: "Pause in safe zones", type: "boolean", default: true },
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
    ],
  },
  {
    id: "anti-debuffs", name: "Anti-Debuffs", category: "Defense", enabled: true, implType: "proxy",
    description: "Blocks debuffs by suppressing hit packets and clearing effect bits.",
    settings: [
      { key: "_ui_ignoreBlind", label: "Ignore Blindness", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreHallucinating", label: "Ignore Hallucination", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreDrunk", label: "Ignore Drunk", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreConfused", label: "Ignore Confused", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreUnstable", label: "Ignore Unstable", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreDarkness", label: "Ignore Darkness", type: "boolean", default: true, section: "Client Side (No DC)" },
      { key: "_ui_ignoreQuiet", label: "Ignore Quiet", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreWeak", label: "Ignore Weak", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreSlowed", label: "Ignore Slowed", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreSick", label: "Ignore Sick", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreDazed", label: "Ignore Dazed", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreStunned", label: "Ignore Stunned", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreCurse", label: "Ignore Curse", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreParalyzed", label: "Ignore Paralyzed", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreBleeding", label: "Ignore Bleeding", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreArmorBreak", label: "Ignore Armor Break", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignorePetStasis", label: "Ignore Pet Stasis", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignorePetrified", label: "Ignore Petrified", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreSilence", label: "Ignore Silence", type: "boolean", default: false, section: "Server Side (DC possible)" },
      { key: "_ui_ignoreExposed", label: "Ignore Exposed", type: "boolean", default: false, section: "Server Side (DC possible)" },
    ],
  },
  {
    id: "auto-loot", name: "Auto Loot", category: "Utility", enabled: false, implType: "proxy",
    description: "Automatically loots matching bags & consumables.",
    settings: [
      { key: "_ui_minWeaponTier", label: "Minimum Weapon Tier", type: "number", default: 14, min: 0, max: 14, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_minAbilityTier", label: "Minimum Ability Tier", type: "number", default: 7, min: 0, max: 7, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_minArmorTier", label: "Minimum Armor Tier", type: "number", default: 14, min: 0, max: 15, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_minRingTier", label: "Minimum Ring Tier", type: "number", default: 7, min: 0, max: 7, step: 1, section: "Minimum Item Tiers" },
      { key: "_ui_showQuests", label: "Show Quests", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_disableWhenAfk", label: "Disable when AFK", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_publicDelay", label: "Public Delay", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_lootHpPots", label: "Loot HP Pots", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootMpPots", label: "Loot MP Pots", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_overfillHpPots", label: "Overfill HP Pots", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_overfillMpPots", label: "Overfill MP Pots", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_lootMarks", label: "Loot Marks", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_lootUts", label: "Loot UTs", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootSts", label: "Loot STs", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootStatPots", label: "Loot Stat Potions", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_onlyNeededStatPots", label: "Only loot needed stat pots", hint: "Skips stat potions for stats already maxed on your active character.", type: "boolean", default: false, visibleWhen: { key: "_ui_lootStatPots", value: true }, section: "Loot Filters & Options" },
      { key: "_ui_lootEggs", label: "Loot Eggs", type: "boolean", default: false, section: "Loot Filters & Options" },
      { key: "_ui_stackConsumables", label: "Stack Consumables into Quick Slots", type: "boolean", default: true, section: "Loot Filters & Options" },
      { key: "_ui_lootWishlist", label: "Wishlist (comma-separated names or IDs)", type: "text", default: "", section: "Loot Filters & Options" },
      { key: "_ui_lootBlacklist", label: "Blacklist (comma-separated names or IDs)", type: "text", default: "", section: "Loot Filters & Options" },
      { key: "_ui_walkToBagLoot", label: "Walk to filtered loot bags", type: "boolean", default: false, section: "Walk-to-Bag Pathfinding" },
      { key: "_ui_walkToBagMaxDist", label: "Max walk distance (tiles)", type: "range", default: 12, min: 2, max: 30, step: 1, visibleWhen: { key: "_ui_walkToBagLoot", value: true }, section: "Walk-to-Bag Pathfinding" },
    ],
  },
  // ═══════════════ MOVEMENT ═══════════════
  {
    id: "collider", name: "Collider", category: "Movement", enabled: false, implType: "dll",
    description: "Shrink collision radius for tighter dodge movement.",
    settings: [
      { key: "colliderMultiplier", label: "Radius multiplier", type: "range", default: 0.5, min: 0, max: 1, step: 0.05 },
    ],
  },
  {
    id: "noclip", name: "Wall NoClip", category: "Movement", enabled: false, implType: "dll",
    description: "Walk through walls with a 16s grace window (ensure tiles are rendered first).",
    settings: [
      { key: "playerNoclipActive", label: "Active (walk through walls)", hint: "Allows walking through solid wall colliders inside already-rendered chunks.", type: "boolean", default: true },
    ],
  },
  {
    id: "speed-hack", name: "Speed / Slow", category: "Movement", enabled: false, implType: "dll",
    description: "Scale movement/time speed (< 1.0 for slow-walk micro-dodging, > 1.0 for speedhack).",
    settings: [
      { key: "speedHackMult", label: "Speed multiplier", hint: "1.0 is normal speed; < 1.0 slows movement for tight bullet-hell micro-dodging.", type: "range", default: 1.0, min: 0.25, max: 2.0, step: 0.05 },
      { key: "_ui_holdSlowWalkEnabled", label: "Hold Shift to slow-walk", hint: "Temporarily applies slow-walk multiplier while holding Shift in-app or in-game.", type: "boolean", default: false },
      { key: "_ui_holdSlowWalkMult", label: "Hold slow-walk speed", hint: "Speed multiplier applied while holding Shift.", type: "range", default: 0.6, min: 0.25, max: 1.0, step: 0.05, visibleWhen: { key: "_ui_holdSlowWalkEnabled", value: true } },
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
      { key: "followEntityName", label: "Player name", hint: "Exact or partial player name to follow. Leave blank or use /follow in chat to stop.", type: "text", default: "" },
      { key: "_ui_crowdFollowFallback", label: "Crowd fallback if target leaves", hint: "Automatically switches Auto-Follow to the nearest player if your target nexuses or dies.", type: "boolean", default: false },
    ],
  },
  {
    id: "teleport", name: "Teleport", category: "Movement", enabled: true, implType: "proxy",
    description: "Safe /tp, /tp!, and /pq teleportation with HP & fame-bonus guards.",
    settings: [
      { key: "_ui_safeTpGuard", label: "Safe-TP guard (<35% HP warn)", hint: "Blocks /tp <name> if the target player is below 35% HP (use /tp! <name> to force).", type: "boolean", default: true },
      { key: "_ui_bootsOnGroundGuard", label: "Boots on the Ground guard", hint: "Blocks /tp and /pq to preserve the Boots on the Ground fame bonus.", type: "boolean", default: false },
    ],
  },
  // ═══════════════ VISUAL ═══════════════
  {
    id: "camera-controls", name: "Camera", category: "Visual", enabled: false, implType: "dll",
    description: "Lock camera zoom, angle, and centering mode.",
    settings: [
      { key: "cameraZoomActive", label: "Lock zoom", type: "boolean", default: false },
      { key: "cameraZoomValue", label: "Zoom value", type: "range", default: 8, min: 0.5, max: 20, step: 0.1 },
      { key: "cameraAngleActive", label: "Lock angle", type: "boolean", default: false },
      { key: "cameraAngleValue", label: "Angle (degrees)", type: "number", default: 0 },
      { key: "cameraCenteringActive", label: "Force centering", type: "boolean", default: false },
      { key: "cameraCentered", label: "Center on player", type: "boolean", default: true },
    ],
  },
  {
    id: "fps-setter", name: "FPS Cap", category: "Visual", enabled: false, implType: "dll",
    description: "Override game target framerate.",
    settings: [
      { key: "targetFrameRate", label: "Target FPS (-1=uncapped)", type: "number", default: -1, min: -1, max: 300, step: 1 },
    ],
  },
  {
    id: "glow", name: "Glow", category: "Visual", enabled: false, implType: "proxy",
    description: "Custom player glow color via stat rewriting.",
    settings: [
      { key: "_ui_glowColor", label: "Glow color", type: "select", default: "0", options: ["Red", "Purple", "Aqua", "Green", "Yellow", "Orange", "Blue", "Pink"] },
    ],
  },
  {
    id: "big-loot-bags", name: "Big Bags", category: "Visual", enabled: false, implType: "proxy",
    description: "Scale loot bag sprite sizes by bag tier.",
    settings: [
      { key: "_ui_bagScale", label: "Bag scale (%)", type: "range", default: 175, min: 100, max: 300, step: 5 },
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
      { key: "_ui_spoofName", label: "Spoof name", type: "boolean", default: false },
      { key: "_ui_displayedName", label: "Name", type: "text", default: "Streamer", visibleWhen: { key: "_ui_spoofName", value: true } },
      { key: "_ui_spoofStars", label: "Spoof stars", type: "boolean", default: false },
      { key: "_ui_displayedStars", label: "Stars", type: "number", default: 0, min: 0, max: 90, step: 1, visibleWhen: { key: "_ui_spoofStars", value: true } },
      { key: "_ui_spoofGuild", label: "Spoof guild", type: "boolean", default: false },
      { key: "_ui_displayedGuild", label: "Guild", type: "text", default: "", visibleWhen: { key: "_ui_spoofGuild", value: true } },
      { key: "skinOverrideEnabled", label: "Override skin", type: "boolean", default: false },
      { key: "skinOverrideId", label: "Skin ID", type: "text", default: "", visibleWhen: { key: "skinOverrideEnabled", value: true } },
      { key: "petSkinOverrideEnabled", label: "Override pet", type: "boolean", default: false },
      { key: "petSkinOverrideId", label: "Pet skin ID", type: "text", default: "", visibleWhen: { key: "petSkinOverrideEnabled", value: true } },
      { key: "titleOverrideEnabled", label: "Override title", type: "boolean", default: false },
      { key: "titleOverrideId", label: "Title ID", type: "text", default: "", visibleWhen: { key: "titleOverrideEnabled", value: true } },
      { key: "entranceOverrideEnabled", label: "Override entrance", type: "boolean", default: false },
      { key: "entranceOverrideId", label: "Entrance ID", type: "text", default: "", visibleWhen: { key: "entranceOverrideEnabled", value: true } },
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
      { key: "socketHotkeyActive", label: "Enable hotkey", type: "boolean", default: false },
      { key: "socketHotkey", label: "Hotkey", type: "text", default: "V" },
    ],
  },
  {
    id: "anti-lag", name: "Anti-Lag", category: "Network", enabled: false, implType: "proxy",
    description: "Hide other players, pets, particles, and visuals to reduce lag.",
    settings: [
      { key: "_ui_hideOtherPlayers", label: "Hide other characters", hint: "Suppresses other player sprites for higher FPS in crowded runs.", type: "boolean", default: false },
      { key: "_ui_showGuildPlayers", label: "Show guild characters", hint: "Keeps guildmates visible when hiding other characters.", type: "boolean", default: true },
      { key: "_ui_minStarsToShow", label: "Min stars to show (0=all)", hint: "Shows players at or above this star count even when hiding others.", type: "range", default: 0, min: 0, max: 85, step: 1 },
      { key: "_ui_allyPlayerSize", label: "Ally player size (0=hide)", type: "range", default: 100, min: 0, max: 150, step: 5 },
      { key: "_ui_localPlayerSize", label: "Local player size", type: "range", default: 100, min: 20, max: 150, step: 5 },
      { key: "_ui_petVisibility", label: "Pet visibility", type: "select", default: "0", options: ["Show All Pets", "Hide Ally Pets", "Hide All Pets"] },
      { key: "_ui_stripParticles", label: "Strip particles", type: "boolean", default: true },
      { key: "_ui_keepTelegraphEffects", label: "Keep AoE / boss telegraphs", hint: "Preserves dangerous boss AoE telegraphs even while stripping particles.", type: "boolean", default: true },
      { key: "_ui_stripExpPopups", label: "Hide +EXP popups", type: "boolean", default: false },
      { key: "_ui_stripProjectileVisuals", label: "Strip ally projectiles", type: "boolean", default: true },
    ],
  },
  // ═══════════════ UTILITY ═══════════════
  {
    id: "portal-tools", name: "Portal Tools", category: "Utility", enabled: false, implType: "proxy",
    description: "Big portal scaling, despawn timers, and rare portal auto-callouts.",
    settings: [
      { key: "_ui_bigPortals", label: "Scale portal sprites", hint: "Enlarges dungeon and realm portals in-game.", type: "boolean", default: true },
      { key: "_ui_portalScale", label: "Portal scale (%)", type: "range", default: 200, min: 100, max: 350, step: 5, visibleWhen: { key: "_ui_bigPortals", value: true } },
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
      { key: "_ui_blockAds", label: "Block ads", type: "boolean", default: true },
      { key: "_ui_blockOryx", label: "Block Oryx says", type: "boolean", default: false },
      { key: "_ui_blockServerMsg", label: "Block server msgs", type: "boolean", default: false },
    ],
  },
  {
    id: "anti-afk", name: "Anti-AFK", category: "Utility", enabled: false, implType: "proxy",
    description: "Nudges your character slightly when idle to prevent server AFK kicks.",
    settings: [
      { key: "_ui_antiAfkIntervalSec", label: "Idle trigger (seconds)", type: "range", default: 240, min: 60, max: 600, step: 30 },
    ],
  },
  // ═══════════════ DEBUG ═══════════════
  {
    id: "admin", name: "Admin", category: "Debug", enabled: false, implType: "dll",
    description: "Debug overlays, IL2CPP metadata dumping, and DLL management.",
    settings: [
      { key: "xdodgeDrawProjPred", label: "Draw proj predictions", hint: "Draws predicted projectile trajectories on the in-game overlay.", type: "boolean", default: true },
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
