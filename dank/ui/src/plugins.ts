/** Plugin definitions with all settings — ported from realm-engine-client/client/plugins/ */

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
  /** For auto-dodge: only show when dodgeMode matches this value */
  mode?: string;
}

export interface PluginDef {
  id: string;
  name: string;
  category: string;
  enabled: boolean;
  description?: string;
  settings: PluginSetting[];
}

export const PLUGIN_DEFINITIONS: PluginDef[] = [
  {
    id: "admin", name: "Admin", category: "Utility", enabled: true,
    description: "Administrative tools and debug features.",
    settings: [
      { key: "aoeackSpoof", label: "AOEACK Position Spoof", type: "boolean", default: false },
      { key: "playerhitRedirect", label: "Redirect PLAYERHIT to nearby player", type: "boolean", default: false },
      { key: "unloadDll", label: "Unload DLL", type: "button" },
      { key: "drawProjPred", label: "Draw predicted projectile paths (debug)", type: "boolean", default: false },
      { key: "debugPredLongMs", label: "Tracking HUD: long-horizon probe (ms)", type: "range", default: 250, min: 50, max: 2000, step: 10 },
    ],
  },
  {
    id: "anti-debuffs", name: "Anti-Debuffs", category: "Defense", enabled: true,
    description: "Automatically removes or blocks negative status effects.",
    settings: [
      { key: "ignoreBlind", label: "Ignore Blind (client)", type: "boolean", default: false },
      { key: "ignoreHallucinating", label: "Ignore Hallucinating (client)", type: "boolean", default: false },
      { key: "ignoreDrunk", label: "Ignore Drunk (client)", type: "boolean", default: false },
      { key: "ignoreConfused", label: "Ignore Confused (client)", type: "boolean", default: false },
      { key: "ignoreDarkness", label: "Ignore Darkness (client)", type: "boolean", default: false },
      { key: "ignoreUnstable", label: "Ignore Unstable (client)", type: "boolean", default: false },
      { key: "ignoreQuiet", label: "Block Quiet projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreWeak", label: "Block Weak projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreSlowed", label: "Block Slowed projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreSick", label: "Block Sick projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreDazed", label: "Block Dazed projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreStunned", label: "Block Stunned projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreParalyzed", label: "Block Paralyzed projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreBleeding", label: "Block Bleeding projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreArmorBreak", label: "Block Armor Break projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignorePetStasis", label: "Block Pet Stasis projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignorePetrified", label: "Block Petrified projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreSilence", label: "Block Silence projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreCurse", label: "Block Curse projectiles", type: "boolean", default: false, advanced: true },
      { key: "ignoreDrought", label: "Block Drought projectiles", type: "boolean", default: false, advanced: true },
    ],
  },
  {
    id: "anti-lag", name: "Anti-lag (size & effects)", category: "Visual", enabled: true,
    description: "Reduce visual clutter by scaling players and blocking effects.",
    settings: [
      { key: "enabled", label: "Enable size & pet scale", type: "boolean", default: false },
      { key: "playerSize", label: "Your player size (%)", type: "number", default: 100, min: 10, max: 500, step: 5 },
      { key: "allySize", label: "Other players / default scale (%)", type: "number", default: 100, min: 10, max: 500, step: 5 },
      { key: "applyToGuildMates", label: "Apply ally scale to guildmates", type: "boolean", default: false },
      { key: "petHide", label: "Pets on ground", type: "select", default: "show", options: ["Show (ally % or 100%)", "Hide all"] },
      { key: "blockShowEffect", label: "Block listed SHOWEFFECT types", type: "boolean", default: false },
      { key: "blockedShowEffects", label: "Blocked effect types (comma-sep)", type: "text", default: "Stream, Line, Burst" },
    ],
  },
  {
    id: "auto-ability", name: "Auto Ability", category: "Combat", enabled: false,
    description: "Automatically uses your ability when conditions are met.",
    settings: [
      { key: "mpReservePct", label: "MP reserve after cast (%)", type: "range", default: 25, min: 0, max: 100, step: 5 },
      { key: "abilityRange", label: "Aimed range (tiles)", type: "range", default: 12, min: 3, max: 30, step: 1 },
      { key: "targetIntervalMs", label: "Aimed cooldown (ms)", type: "number", default: 350, min: 100, max: 5000, step: 50 },
      { key: "selfIntervalMs", label: "Self-cast cooldown (ms)", type: "number", default: 500, min: 100, max: 5000, step: 50 },
      { key: "selfNeedsTarget", label: "Self-cast requires nearby enemy", type: "boolean", default: true },
      { key: "safeZonePause", label: "Pause in safe zones", type: "boolean", default: true },
      { key: "skipScenery", label: "Skip walls / breakables", type: "boolean", default: true },
      { key: "targetMinMaxHp", label: "Min target max HP (0 = any)", type: "number", default: 0, min: 0, max: 200000, step: 250, advanced: true },
      { key: "targetMaxStaleMs", label: "Target max age (ms; 0 = ignore)", type: "number", default: 2500, min: 0, max: 30000, step: 100, advanced: true },
      { key: "diagnostics", label: "Log cast / skip reasons", type: "boolean", default: false, advanced: true },
    ],
  },
  {
    id: "auto-aim", name: "Auto Aim", category: "Combat", enabled: true,
    description: "Automatically aims at the nearest enemy.",
    settings: [
      { key: "aimMode", label: "Aim mode", type: "select", default: "player", options: ["Player-relative", "Mouse-relative"] },
      { key: "prioritizeBosses", label: "Prioritize bosses", type: "boolean", default: false },
      { key: "ignoreWalls", label: "Ignore walls / no-HP-bar", type: "boolean", default: true },
      { key: "ignoreScenery", label: "Ignore walls / breakables", type: "boolean", default: true },
      { key: "projectileNoclip", label: "Projectile noclip", type: "boolean", default: false },
    ],
  },
  {
    id: "auto-dodge", name: "Auto Dodge", category: "Combat", enabled: true,
    description: "Automatically dodges incoming projectiles using multiple algorithms.",
    settings: [
      { key: "dodgeMode", label: "Dodge mode", type: "select", default: "xdodge", options: ["Off", "RE-Plus", "zDodge", "RE++", "PJDodge", "UDodge"] },
      { key: "capFps60", label: "Cap FPS to 60 while dodging", type: "boolean", default: true },
      // RE-Plus settings
      { key: "xdodgeDangerPenalty", label: "Danger sensitivity", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE-Plus" },
      { key: "xdodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeRebuildN", label: "Rebuild every N frames", type: "range", default: 3, min: 1, max: 10, step: 1, advanced: true, mode: "RE-Plus" },
      { key: "xdodgePlanStepMs", label: "Plan step (ms)", type: "range", default: 50, min: 10, max: 200, step: 5, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeStayPenalty", label: "Stay-in-place cost", type: "range", default: 0.5, min: 0, max: 2, step: 0.05, advanced: true, mode: "RE-Plus" },
      { key: "xdodgeFutureHorizon", label: "Future horizon (ms)", type: "range", default: 2500, min: 500, max: 5000, step: 100, advanced: true, mode: "RE-Plus" },
      // zDodge settings
      { key: "zdodgeReactWindowMs", label: "React window (ms)", type: "range", default: 1200, min: 100, max: 2500, step: 25, mode: "zDodge" },
      { key: "zdodgeMaxMoveTiles", label: "Max assist distance (tiles)", type: "range", default: 0.55, min: 0.2, max: 4, step: 0.05, mode: "zDodge" },
      { key: "zdodgePlayerRadius", label: "Player radius", type: "range", default: 0.05, min: 0, max: 1, step: 0.01, advanced: true, mode: "zDodge" },
      { key: "zdodgeProjectileHitScale", label: "Projectile hit scale", type: "range", default: 0.9, min: 0, max: 3, step: 0.05, advanced: true, mode: "zDodge" },
      { key: "zdodgePerpWeight", label: "Perpendicular weight", type: "range", default: 6, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeIntentWeight", label: "Intent weight", type: "range", default: 2.5, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeBackpedalPenalty", label: "Backpedal penalty", type: "range", default: 3, min: 0, max: 10, step: 0.1, advanced: true, mode: "zDodge" },
      { key: "zdodgeEnemyAvoidanceRadius", label: "Enemy no-go radius", type: "range", default: 2, min: 0, max: 3, step: 0.05, advanced: true, mode: "zDodge" },
      // RE++ settings
      { key: "reppReactWindowMs", label: "React window (ms)", type: "range", default: 650, min: 100, max: 2500, step: 25, mode: "RE++" },
      { key: "reppMaxMoveTiles", label: "Max assist distance (tiles)", type: "range", default: 1, min: 0.2, max: 4, step: 0.05, mode: "RE++" },
      { key: "reppDangerWeight", label: "Danger weight", type: "range", default: 2, min: 0, max: 5, step: 0.1, mode: "RE++" },
      { key: "reppHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 2, step: 0.05, advanced: true, mode: "RE++" },
      { key: "reppMode", label: "Mode", type: "select", default: "assist", options: ["Assist", "Autopilot"], mode: "RE++" },
      // PJDodge settings
      { key: "pjdodgeHorizonMs", label: "Prediction horizon (ms)", type: "range", default: 600, min: 300, max: 1200, step: 25, mode: "PJDodge" },
      { key: "pjdodgeLeadMs", label: "Command lead (ms)", type: "range", default: 40, min: 0, max: 150, step: 5, advanced: true, mode: "PJDodge" },
      { key: "pjdodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "PJDodge" },
      // UDodge settings
      { key: "udodgeDangerLen", label: "Danger lane length (tiles)", type: "range", default: 12, min: 2, max: 16, step: 0.5, mode: "UDodge" },
      { key: "udodgeReactMargin", label: "Reaction margin (tiles)", type: "range", default: 0.6, min: 0.05, max: 2.0, step: 0.05, mode: "UDodge" },
      { key: "udodgeHitScale", label: "Hit scale", type: "range", default: 1, min: 0.5, max: 1.5, step: 0.05, advanced: true, mode: "UDodge" },
      { key: "udodgeStepDist", label: "Step distance (tiles, 0 = auto)", type: "range", default: 0, min: 0, max: 3, step: 0.1, advanced: true, mode: "UDodge" },
    ],
  },
  {
    id: "auto-drink", name: "Auto Drink", category: "Combat", enabled: false,
    description: "Automatically drinks HP/MP potions based on thresholds.",
    settings: [
      { key: "enableHp", label: "Drink HP pots", type: "boolean", default: true },
      { key: "enableMp", label: "Drink MP pots", type: "boolean", default: true },
      { key: "hpThresholdPct", label: "HP threshold %", type: "range", default: 60, min: 10, max: 95, step: 5 },
      { key: "mpThresholdPct", label: "MP threshold %", type: "range", default: 40, min: 10, max: 95, step: 5 },
      { key: "hpPanicPct", label: "HP panic % (ignore cooldown)", type: "range", default: 25, min: 0, max: 90, step: 5 },
      { key: "maxBurst", label: "Max pots per pass", type: "range", default: 2, min: 1, max: 6, step: 1 },
      { key: "drinkCooldownMs", label: "Drink cooldown (ms)", type: "number", default: 350, min: 150, max: 2000, step: 50 },
      { key: "preferBelt", label: "Prefer potion belt", type: "boolean", default: false },
    ],
  },
  {
    id: "auto-follow", name: "Auto Follow", category: "Movement", enabled: false,
    description: "Follow the nearest ally or a named player.",
    settings: [
      { key: "followName", label: "Follow player name", type: "text", default: "" },
    ],
  },
  {
    id: "auto-loot", name: "Auto Loot", category: "Utility", enabled: true,
    description: "Automatically picks up loot bags based on tier and enchant filters.",
    settings: [
      { key: "pickupIntervalMs", label: "Pickup interval (ms)", type: "number", default: 200, min: 50, max: 2000, step: 50 },
      { key: "minEnchant", label: "Min enchant level", type: "select", default: "none", options: ["None", "Uncommon (>=1 enchant)"] },
      { key: "diagLogging", label: "Diagnostic Logging", type: "boolean", default: false, advanced: true },
    ],
  },
  {
    id: "auto-nexus", name: "Auto Nexus", category: "Defense", enabled: true,
    description: "Automatically returns to nexus at low HP with burst detection.",
    settings: [
      { key: "ForceAutoNexusHealth", label: "Nexus Health (%)", type: "range", default: 30, min: 0, max: 100, step: 1 },
      { key: "BurstGuard", label: "Burst guard (nexus earlier after big hits)", type: "boolean", default: true },
      { key: "PredictiveNexusForecast", label: "Predictive nexus (forecast)", type: "boolean", default: true },
      { key: "PredictiveNexusHorizonMs", label: "Forecast horizon (ms)", type: "range", default: 250, min: 100, max: 400, step: 10, advanced: true },
      { key: "PredictionMode", label: "Prediction mode", type: "select", default: "observe", options: ["Off", "Observe"], advanced: true },
      { key: "ShowChatMessageOnNexus", label: "Show chat message on nexus", type: "boolean", default: true, advanced: true },
      { key: "EscapeRetryCount", label: "Escape retries", type: "range", default: 4, min: 0, max: 10, step: 1, advanced: true },
      { key: "EscapeRetryIntervalMs", label: "Escape retry interval (ms)", type: "range", default: 400, min: 100, max: 2000, step: 50, advanced: true },
    ],
  },
  {
    id: "camera-controls", name: "Camera Controls", category: "Visual", enabled: true,
    description: "Lock camera zoom, angle, and centering mode.",
    settings: [
      { key: "lockZoom", label: "Lock zoom", type: "boolean", default: false },
      { key: "zoomValue", label: "Zoom value", type: "range", default: 1, min: 0.1, max: 5, step: 0.1 },
      { key: "lockAngle", label: "Lock angle", type: "boolean", default: false },
      { key: "angleValue", label: "Angle (degrees)", type: "number", default: 0, min: 0, max: 360, step: 1 },
      { key: "lockCentering", label: "Force centering mode", type: "boolean", default: false },
      { key: "centeredOnPlayer", label: "Center on player", type: "boolean", default: true },
    ],
  },
  {
    id: "chat-filter", name: "Chat Filter", category: "Utility", enabled: true,
    description: "Block spam messages and filter chat by player name.",
    settings: [
      { key: "enabled", label: "Chat filter enabled", type: "boolean", default: true },
      { key: "whitelist", label: "Always allow senders (one per line)", type: "text", default: "" },
      { key: "blacklist", label: "Always block senders (one per line)", type: "text", default: "" },
    ],
  },
  {
    id: "collider-manipulation", name: "Collider Manipulation", category: "Movement", enabled: true,
    description: "Adjust player collision radius for tighter movement.",
    settings: [
      { key: "multiplier", label: "Collision radius multiplier", type: "range", default: 0.5, min: 0, max: 2, step: 0.05 },
    ],
  },
  {
    id: "damage-sniffer", name: "Damage Sniffer", category: "Utility", enabled: false,
    description: "Track boss damage and show in-game notifications.",
    settings: [
      { key: "minBossHp", label: "Min Boss HP", type: "number", default: 50000, min: 0, max: 1000000, step: 1000 },
      { key: "minMiniBossHp", label: "Min MiniBoss HP", type: "number", default: 10000, min: 0, max: 500000, step: 1000 },
      { key: "showNotifications", label: "In-game alerts", type: "boolean", default: true },
    ],
  },
  {
    id: "fps-setter", name: "FPS Setter", category: "Visual", enabled: true,
    description: "Override the game's target framerate.",
    settings: [
      { key: "targetFps", label: "Target FPS (-1 = uncapped)", type: "number", default: -1, min: -1, max: 300, step: 1 },
    ],
  },
  {
    id: "glow", name: "Glow", category: "Visual", enabled: true,
    description: "Add colored glow effects to your player.",
    settings: [
      { key: "enableGlow", label: "Red player glow", type: "boolean", default: true },
      { key: "purpleGlow", label: "Purple glow", type: "boolean", default: false },
    ],
  },
  {
    id: "ip-connect", name: "IP Connect", category: "Network", enabled: false,
    description: "Connect to a specific game server by IP address.",
    settings: [
      { key: "ip", label: "IP Address", type: "text", default: "" },
      { key: "port", label: "Port", type: "number", default: 2050, min: 1, max: 65535, step: 1 },
      { key: "gameId", label: "Game ID", type: "number", default: -2, min: -10, max: 1000, step: 1 },
      { key: "connect", label: "Connect", type: "button" },
    ],
  },
  {
    id: "killaura", name: "Killaura", category: "Combat", enabled: true,
    description: "Automatically shoots at enemies within range.",
    settings: [
      { key: "aimMode", label: "Aim mode", type: "select", default: "target", options: ["Nearest target", "Mouse direction"] },
      { key: "rangeTiles", label: "Target range cap (tiles, 0 = auto)", type: "number", default: 0, min: 0, max: 30, step: 0.5 },
      { key: "standoffTiles", label: "Standoff (tiles)", type: "number", default: 0.35, min: 0, max: 5, step: 0.05 },
      { key: "rewriteOutbound", label: "Legacy shot-origin rewrite", type: "boolean", default: false },
      { key: "spoofPlayerPosition", label: "Also spoof player position", type: "boolean", default: true },
    ],
  },
  {
    id: "minimap", name: "Minimap", category: "Visual", enabled: true,
    description: "Enhanced minimap with custom markers.",
    settings: [],
  },
  {
    id: "o3-helper", name: "O3 Helper", category: "Combat", enabled: false,
    description: "Block hits during O3 shield raises and boss mechanics.",
    settings: [
      { key: "enabled", label: "Enable O3 Helper", type: "boolean", default: true },
      { key: "ignoreShield", label: "Block hits during shield raise", type: "boolean", default: true },
      { key: "ignoreCoins", label: "Block hits on coin guardians", type: "boolean", default: true },
      { key: "ignoreDammah", label: "Block hits on Dammah (while speaking)", type: "boolean", default: true },
    ],
  },
  {
    id: "player-noclip", name: "Player Noclip", category: "Movement", enabled: false,
    description: "Walk through walls and obstacles.",
    settings: [
      { key: "noclipEnabled", label: "Noclip enabled", type: "boolean", default: false },
      { key: "toggleNoclip", label: "Toggle Noclip", type: "button" },
    ],
  },
  {
    id: "safe-walk", name: "Safe Walk", category: "Movement", enabled: false,
    description: "Avoid walking on damaging tiles.",
    settings: [
      { key: "enabled", label: "Safe walk", type: "boolean", default: false },
      { key: "safeWalkInShatters", label: "Safe walk in Shatters / Shaitan", type: "boolean", default: false },
    ],
  },
  {
    id: "server-switch", name: "Server Switch", category: "Network", enabled: false,
    description: "Switch to a different game server.",
    settings: [
      { key: "server", label: "Server", type: "select", default: "USEast", options: ["USEast", "USEast2", "USWest", "USWest3", "USWest4", "USMidWest", "USMidWest2", "USSouth", "USSouth3", "USSouthWest", "USNorthWest", "EUEast", "EUSouthWest", "EUNorth", "EUWest", "EUWest2", "Asia", "Australia"] },
    ],
  },
  {
    id: "speed-hack", name: "Speed Hack", category: "Movement", enabled: false,
    description: "Multiply your movement speed.",
    settings: [
      { key: "speedMult", label: "Speed multiplier", type: "range", default: 1.0, min: 0.5, max: 5, step: 0.1 },
    ],
  },
  {
    id: "spoofing", name: "Spoofing", category: "Visual", enabled: false,
    description: "Override your local display name, stars, guild, skin, and cosmetics.",
    settings: [
      { key: "spoofName", label: "Spoof player name", type: "boolean", default: false },
      { key: "displayedName", label: "Displayed name", type: "text", default: "" },
      { key: "spoofStars", label: "Spoof rank (stars)", type: "boolean", default: false },
      { key: "displayedStars", label: "Displayed stars", type: "number", default: 90, min: 0, max: 90, step: 1 },
      { key: "spoofGuild", label: "Spoof guild name", type: "boolean", default: false },
      { key: "displayedGuild", label: "Displayed guild name", type: "text", default: "" },
      { key: "skinOverrideEnabled", label: "Override skin", type: "boolean", default: false },
      { key: "petOverrideEnabled", label: "Override pet sprite", type: "boolean", default: false },
      { key: "clothingOverrideEnabled", label: "Override clothing dye", type: "boolean", default: false },
      { key: "accessoryOverrideEnabled", label: "Override accessory dye", type: "boolean", default: false },
      { key: "graveOverrideEnabled", label: "Override gravestone", type: "boolean", default: false },
    ],
  },
  {
    id: "rollback", name: "Rollback", category: "Network", enabled: false,
    description: "Reconnect to the last known game instance.",
    settings: [
      { key: "lastGameId", label: "Last cached gameId", type: "text", default: "(none)" },
      { key: "rollback", label: "Rollback", type: "button" },
    ],
  },
  {
    id: "spoof-push-tiles", name: "Spoof Push Tiles", category: "Movement", enabled: false,
    description: "Replace push tiles with a different type to prevent knockback.",
    settings: [
      { key: "targetTileType", label: "Replace push tiles with type", type: "number", default: 0, min: 0, max: 65535, step: 1 },
    ],
  },
  {
    id: "socket", name: "Socket (Full Lag)", category: "Network", enabled: false,
    description: "Toggle full network lag simulation.",
    settings: [
      { key: "toggle", label: "Toggle Socket", type: "button" },
    ],
  },
];

export const CATEGORIES = ["All categories", ...Array.from(new Set(PLUGIN_DEFINITIONS.map((p) => p.category)))];
