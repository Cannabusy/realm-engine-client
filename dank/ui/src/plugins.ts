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
  type: "boolean" | "number" | "range" | "select" | "text" | "button";
  default?: any;
  min?: number;
  max?: number;
  step?: number;
  options?: string[];
  advanced?: boolean;
  hidden?: boolean;
  mode?: string;
  visibleWhen?: { key: string; value?: any };
}

export interface PluginDef {
  id: string;
  name: string;
  category: string;
  enabled: boolean;
  description?: string;
  implType?: "dll" | "proxy" | "hybrid";
  settings: PluginSetting[];
}

export const PLUGIN_DEFINITIONS: PluginDef[] = [
  // ═══════════════ COMBAT ═══════════════
  {
    id: "auto-aim", name: "Auto Aim", category: "Combat", enabled: true, implType: "dll",
    description: "Automatically aims at the nearest enemy.",
    settings: [
      { key: "autoAimEnabled", label: "Enable auto aim", type: "boolean", default: true },
      { key: "autoAimMode", label: "Aim mode", type: "select", default: "0", options: ["Closest to player", "Highest HP", "Closest to mouse"] },
      { key: "autoAimPrioritizeBosses", label: "Prioritize bosses", type: "boolean", default: false },
      { key: "autoAimIgnoreWalls", label: "Ignore walls / no-HP-bar", type: "boolean", default: true },
      { key: "autoAimIgnoreScenery", label: "Ignore walls / breakables", type: "boolean", default: true },
      { key: "projectileNoclipEnabled", label: "Projectile noclip", type: "boolean", default: false },
    ],
  },
  {
    id: "auto-dodge", name: "Auto Dodge", category: "Combat", enabled: true, implType: "dll",
    description: "Automatically dodges incoming projectiles using multiple algorithms.",
    settings: [
      { key: "autoDodgeMode", label: "Dodge mode", type: "select", default: "0", options: ["Off", "RE-Plus", "RE-Sim (Grid)", "RE-Sim (Quadtree)", "zDodge", "RE++", "PJDodge", "Unified (RE++ x PJDodge)"] },
      { key: "_ui_capFps60", label: "Cap FPS to 60 while dodging", type: "boolean", default: true },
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
      { key: "xdodgeDrawPath", label: "Draw path overlay", type: "boolean", default: false, advanced: true, mode: "RE-Plus" },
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
      { key: "rolloutDrawPath", label: "Draw path", type: "boolean", default: false, advanced: true, mode: "RE-Sim (Grid)" },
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
      { key: "zdodgeDebugOverlay", label: "Debug overlay", type: "boolean", default: false, advanced: true, mode: "zDodge" },
      // RE++
      { key: "reppReactWindowMs", label: "React window (ms)", type: "range", default: 650, min: 100, max: 2500, step: 25, mode: "RE++" },
      { key: "reppMaxMoveTiles", label: "Max distance (tiles)", type: "range", default: 1, min: 0.2, max: 4, step: 0.05, mode: "RE++" },
      { key: "reppDangerWeight", label: "Danger weight", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE++" },
      { key: "reppHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE++" },
      { key: "reppMode", label: "Mode", type: "select", default: "0", options: ["Assist", "Autopilot"], mode: "RE++" },
      { key: "reppAvoidHazards", label: "Avoid hazards", type: "boolean", default: true, advanced: true, mode: "RE++" },
      { key: "reppFollowLantern", label: "Follow lantern", type: "boolean", default: false, advanced: true, mode: "RE++" },
      { key: "reppStandOnType", label: "Stand-on type (0=off)", type: "number", default: 0, min: 0, max: 65535, step: 1, advanced: true, mode: "RE++" },
      { key: "reppDebugOverlay", label: "Debug overlay", type: "boolean", default: false, advanced: true, mode: "RE++" },
      // PJDodge
      { key: "pjdodgeHorizonMs", label: "Horizon (ms)", type: "range", default: 600, min: 300, max: 1200, step: 25, mode: "PJDodge" },
      { key: "pjdodgeLeadMs", label: "Command lead (ms)", type: "range", default: 40, min: 0, max: 150, step: 5, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeSpeedScale", label: "Speed scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeSafeWalk", label: "Safe walk", type: "boolean", default: false, mode: "PJDodge" },
      { key: "pjdodgeLockFollow", label: "Lock follow", type: "boolean", default: false, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeDebugOverlay", label: "Debug overlay", type: "boolean", default: false, advanced: true, mode: "PJDodge" },
      // Unified (UDodge)
      { key: "udodgeLaneTiles", label: "Lane length (tiles)", type: "range", default: 12, min: 2, max: 16, step: 0.5, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeReactMargin", label: "React margin (tiles)", type: "range", default: 0.6, min: 0.05, max: 2.0, step: 0.05, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeStepTiles", label: "Step (tiles, 0=auto)", type: "range", default: 0, min: 0, max: 3, step: 0.1, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeOrbitRange", label: "Orbit range (0=auto)", type: "range", default: 0, min: 0, max: 16, step: 0.5, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeSafeWalk", label: "Safe walk", type: "boolean", default: false, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeLockFollow", label: "Lock follow", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFollowLantern", label: "Follow lantern", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFieldEscape", label: "Field escape", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeFallbackSidestep", label: "Fallback sidestep", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeAutopilot", label: "Autopilot", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeAoePacket", label: "AoE packet dodge", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgePacketShot", label: "Packet shot dodge", type: "boolean", default: true, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeEnemyStandoff", label: "Enemy standoff", type: "range", default: 1, min: 0, max: 5, step: 0.25, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeDrawPath", label: "Draw path", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
      { key: "udodgeDebugOverlay", label: "Debug overlay", type: "boolean", default: false, advanced: true, mode: "Unified (RE++ x PJDodge)" },
    ],
  },
  {
    id: "auto-fire", name: "Auto Fire", category: "Combat", enabled: false, implType: "dll",
    description: "Automatically fires your weapon.",
    settings: [
      { key: "autoFireEnabled", label: "Enable auto fire", type: "boolean", default: false },
    ],
  },
  {
    id: "killaura", name: "Killaura", category: "Combat", enabled: false, implType: "hybrid",
    description: "Rewrites shot origin for extended range. Off by default.",
    settings: [
      { key: "killauraEnabled", label: "Enable killaura", type: "boolean", default: false },
      { key: "killauraMode", label: "Aim mode", type: "select", default: "0", options: ["At target", "At mouse"] },
      { key: "killauraRangeTiles", label: "Range cap (tiles, 0=auto)", type: "number", default: 0, min: 0, max: 30, step: 0.5 },
      { key: "killauraStandoffTiles", label: "Standoff (tiles)", type: "number", default: 0.35, min: 0, max: 3, step: 0.05 },
    ],
  },
  {
    id: "auto-ability", name: "Auto Ability", category: "Combat", enabled: false, implType: "hybrid",
    description: "Automatically uses your ability when conditions are met.",
    settings: [
      { key: "autoAbilityEnabled", label: "Enable auto ability", type: "boolean", default: false },
      { key: "autoAbilityMpPct", label: "MP reserve (%)", type: "range", default: 25, min: 0, max: 100, step: 5 },
      { key: "autoAbilityWizardMode", label: "Wizard spell-bomb mode", type: "boolean", default: false, advanced: true },
      { key: "_ui_selfNeedsTarget", label: "Only with enemy in range", type: "boolean", default: true },
      { key: "_ui_safeZonePause", label: "Pause in safe zones", type: "boolean", default: true },
      { key: "_ui_skipScenery", label: "Skip walls / breakables", type: "boolean", default: true, advanced: true },
    ],
  },
  // ═══════════════ DEFENSE ═══════════════
  {
    id: "auto-nexus", name: "Auto Nexus", category: "Defense", enabled: true, implType: "hybrid",
    description: "Returns to nexus at low HP with burst detection.",
    settings: [
      { key: "autoNexusEnabled", label: "Enable auto nexus", type: "boolean", default: true },
      { key: "_ui_forceAutoNexusHealth", label: "HP threshold (%)", type: "range", default: 30, min: 5, max: 90, step: 5 },
      { key: "_ui_burstGuard", label: "Burst guard", type: "boolean", default: true },
      { key: "autoNexusProjPredict", label: "Predictive (projectile)", type: "boolean", default: true },
      { key: "autoNexusTilePredict", label: "Predictive (tile damage)", type: "boolean", default: false },
      { key: "autoNexusPredictedTimeMs", label: "Prediction horizon (ms)", type: "range", default: 250, min: 100, max: 400, step: 10, advanced: true },
      { key: "autoNexusDebugDraw", label: "Debug draw", type: "boolean", default: false, advanced: true },
    ],
  },
  {
    id: "anti-debuffs", name: "Anti-Debuffs", category: "Defense", enabled: true, implType: "proxy",
    description: "Blocks debuffs by suppressing hit packets and clearing effect bits.",
    settings: [
      { key: "_ui_ignoreBlind", label: "Blind", type: "boolean", default: true },
      { key: "_ui_ignoreHallucinating", label: "Hallucinating", type: "boolean", default: true },
      { key: "_ui_ignoreDrunk", label: "Drunk", type: "boolean", default: true },
      { key: "_ui_ignoreConfused", label: "Confused", type: "boolean", default: true },
      { key: "_ui_ignoreDarkness", label: "Darkness", type: "boolean", default: true },
      { key: "_ui_ignoreUnstable", label: "Unstable", type: "boolean", default: true },
      { key: "_ui_ignoreQuiet", label: "Quiet", type: "boolean", default: false },
      { key: "_ui_ignoreWeak", label: "Weak", type: "boolean", default: false },
      { key: "_ui_ignoreSlowed", label: "Slowed", type: "boolean", default: false },
      { key: "_ui_ignoreSick", label: "Sick", type: "boolean", default: false },
      { key: "_ui_ignoreDazed", label: "Dazed", type: "boolean", default: false },
      { key: "_ui_ignoreStunned", label: "Stunned", type: "boolean", default: false },
      { key: "_ui_ignoreParalyzed", label: "Paralyzed", type: "boolean", default: false },
      { key: "_ui_ignoreBleeding", label: "Bleeding", type: "boolean", default: false },
      { key: "_ui_ignoreArmorBreak", label: "Armor Break", type: "boolean", default: false },
      { key: "_ui_ignorePetStasis", label: "Pet Stasis", type: "boolean", default: false },
      { key: "_ui_ignorePetrified", label: "Petrified", type: "boolean", default: false },
      { key: "_ui_ignoreSilence", label: "Silence", type: "boolean", default: false },
    ],
  },
  // ═══════════════ MOVEMENT ═══════════════
  {
    id: "speed-hack", name: "Speed Hack", category: "Movement", enabled: false, implType: "dll",
    description: "Multiply movement speed.",
    settings: [
      { key: "speedHackMult", label: "Speed multiplier", type: "range", default: 1.0, min: 1.0, max: 5, step: 0.1 },
    ],
  },
  {
    id: "collider", name: "Collider Manipulation", category: "Movement", enabled: true, implType: "dll",
    description: "Shrink collision radius for tighter dodge movement.",
    settings: [
      { key: "colliderEnabled", label: "Enable", type: "boolean", default: true },
      { key: "colliderMultiplier", label: "Radius multiplier", type: "range", default: 0.5, min: 0, max: 1, step: 0.05 },
    ],
  },
  {
    id: "noclip", name: "Player Noclip", category: "Movement", enabled: false, implType: "dll",
    description: "Walk through walls (20s max then auto-disables).",
    settings: [
      { key: "playerNoclipEnabled", label: "Noclip enabled", type: "boolean", default: false },
      { key: "playerNoclipHotkey", label: "Hotkey", type: "text", default: "N" },
    ],
  },
  {
    id: "follow", name: "Auto Follow", category: "Movement", enabled: false, implType: "dll",
    description: "Follow a named player (DLL handler not implemented — no-op).",
    settings: [
      { key: "followEntityActive", label: "Enable follow", type: "boolean", default: false },
      { key: "followEntityName", label: "Player name", type: "text", default: "" },
    ],
  },
  // ═══════════════ VISUAL ═══════════════
  {
    id: "camera-controls", name: "Camera Controls", category: "Visual", enabled: true, implType: "dll",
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
    id: "fps-setter", name: "FPS Setter", category: "Visual", enabled: true, implType: "dll",
    description: "Override game target framerate.",
    settings: [
      { key: "targetFrameRate", label: "Target FPS (-1=uncapped)", type: "number", default: -1, min: -1, max: 300, step: 1 },
    ],
  },
  {
    id: "glow", name: "Glow", category: "Visual", enabled: true, implType: "proxy",
    description: "Red or purple player glow via stat rewriting.",
    settings: [
      { key: "_ui_enableGlow", label: "Red Glow", type: "boolean", default: true },
      { key: "_ui_purpleGlow", label: "Purple Glow", type: "boolean", default: false },
    ],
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
    id: "socket", name: "Socket (Full Lag)", category: "Network", enabled: false, implType: "dll",
    description: "Hold outbound packets with hotkey.",
    settings: [
      { key: "socketHotkeyActive", label: "Enable hotkey", type: "boolean", default: false },
      { key: "socketHotkey", label: "Hotkey", type: "text", default: "V" },
    ],
  },
  {
    id: "anti-lag", name: "Anti-Lag", category: "Network", enabled: false, implType: "proxy",
    description: "Strip visual entities from UPDATE to reduce load.",
    settings: [
      { key: "_ui_stripParticles", label: "Strip particles", type: "boolean", default: true },
      { key: "_ui_stripProjectileVisuals", label: "Strip dead proj visuals", type: "boolean", default: true },
    ],
  },
  // ═══════════════ UTILITY ═══════════════
  {
    id: "admin", name: "Admin / Debug", category: "Utility", enabled: true, implType: "dll",
    description: "Debug overlays and DLL management.",
    settings: [
      { key: "xdodgeDrawProjPred", label: "Draw proj predictions", type: "boolean", default: false },
      { key: "xdodgeDebugPredLongMs", label: "Tracking HUD probe (ms)", type: "range", default: 250, min: 50, max: 2000, step: 10, advanced: true },
      { key: "showPluginFloatingText", label: "Plugin floating text", type: "boolean", default: true },
      { key: "internalUnloadDll", label: "Unload DLL", type: "button" },
    ],
  },
  {
    id: "chat-filter", name: "Chat Filter", category: "Utility", enabled: false, implType: "proxy",
    description: "Filter TEXT packets from server.",
    settings: [
      { key: "_ui_blockAds", label: "Block ads", type: "boolean", default: true },
      { key: "_ui_blockOryx", label: "Block Oryx says", type: "boolean", default: false },
      { key: "_ui_blockServerMsg", label: "Block server msgs", type: "boolean", default: false },
    ],
  },
  {
    id: "damage-sniffer", name: "Damage Sniffer", category: "Utility", enabled: false, implType: "proxy",
    description: "Log and analyze incoming damage for DPS tracking.",
    settings: [
      { key: "_ui_logHits", label: "Log hits", type: "boolean", default: false },
      { key: "_ui_dpsWindow", label: "DPS window (s)", type: "range", default: 10, min: 1, max: 60, step: 1 },
    ],
  },
  {
    id: "packet-logger", name: "Packet Logger", category: "Utility", enabled: false, implType: "proxy",
    description: "Log all packets for debugging.",
    settings: [
      { key: "_ui_logServer", label: "Log server", type: "boolean", default: true },
      { key: "_ui_logClient", label: "Log client", type: "boolean", default: false },
    ],
  },
];

export const CATEGORIES = ["All categories", ...Array.from(new Set(PLUGIN_DEFINITIONS.map((p) => p.category)))];
