import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const pluginsPath = path.join(ROOT, "dank", "ui", "src", "plugins.ts");
let src = fs.readFileSync(pluginsPath, "utf8");

function buildHint(key, label, mode, pluginId) {
  const engine = mode ? `${mode} ` : "";
  if (key.startsWith("_ui_ignore")) {
    const debuff = label.replace(/^Ignore\s+/i, "");
    return `Strips ${debuff} status effect bits client-side. Use when ${debuff} disrupts movement or DPS.`;
  }
  if (/HitScale$/i.test(key)) return `Multiplies ${engine}projectile hitbox radius. Increase above 1.0 for wider safety margins.`;
  if (/RebuildN$/i.test(key)) return `Recomputes ${engine}dodge plan every N frames. Lower values react faster at higher CPU cost.`;
  if (/PlanStepMs$|SampleStepMs$|StepMs$/i.test(key)) return `Time resolution (ms) for ${engine}trajectory sampling. Smaller steps improve precision.`;
  if (/Danger|Threat|Risk/i.test(key)) return `Weights projectile danger vs. goal movement in ${engine}scoring.`;
  if (/DrawPath$/i.test(key)) return `Draws the planned ${engine}dodge path overlay in-game.`;
  if (/WasdYield$/i.test(key)) return `Yields ${engine}auto-dodge control while you hold WASD keys.`;
  if (/LockFollow$/i.test(key)) return `Keeps ${engine}dodge centered near your followed target or anchor.`;
  if (/AvoidEnemies$/i.test(key)) return `Steers ${engine}away from enemy contact damage and close-range threats.`;
  if (/SmartGoal$/i.test(key)) return `Biases ${engine}toward tactical safe pockets instead of raw origin.`;
  if (/LosGoal$/i.test(key)) return `Prefers ${engine}positions with clear line-of-sight to your target.`;
  if (/GoalSticky$/i.test(key)) return `Applies hysteresis to ${engine}goal selection to prevent jitter.`;
  if (/SpeedMatch$/i.test(key)) return `Matches ${engine}movement pace to nearby projectiles or phases.`;
  if (/BfsBias$|PerpBias$|LateralPref$|WallAvoid$|IntentWeight$/i.test(key)) return `Tunes ${engine}${label.toLowerCase()} weight during candidate path scoring.`;
  if (/Ccd$|CcdPad$/i.test(key)) return `Enables/pads continuous collision detection in ${engine}for fast shots.`;
  if (/Astar$|WalkCache$/i.test(key)) return `Uses cached A* tile walkability inside ${engine}pathing.`;
  if (/AutoLock$|FollowLantern$/i.test(key)) return `Controls ${engine}target-anchor or lantern tracking behavior.`;
  if (/Catalog$|Weighting$|Arbiter$|CommitDwell$|UseMultiTick$/i.test(key)) return `Enables ${engine}${label.toLowerCase()} optimization pass.`;
  if (/HorizonTicks$|HorizonMs$|Headings$|GridRadius$|Substeps$/i.test(key)) return `Sets ${engine}${label.toLowerCase()} search depth/resolution.`;
  if (/MinWeaponTier|MinAbilityTier|MinArmorTier|MinRingTier/i.test(key)) return `Minimum equipment tier to auto-loot automatically. Lower tiers are ignored.`;
  if (/loot|Overfill|StackConsumables|PublicDelay|WalkToBag/i.test(key)) return `Controls ${label.toLowerCase()} behavior during bag scanning and pickup.`;
  if (/spoof|Override/i.test(key)) return `Client-side visual/chat override for ${label.toLowerCase()}. WARNING: local display only.`;
  if (/camera/i.test(key)) return `Overrides in-game ${label.toLowerCase()} setting.`;
  if (/antiLag|strip|hide|showGuild|minStars|Size$|petVisibility/i.test(key)) return `Reduces visual clutter and boosts FPS by adjusting ${label.toLowerCase()}.`;
  if (/block|chatFilter/i.test(key)) return `Filters matching ${label.toLowerCase()} lines from incoming chat.`;
  if (/socket/i.test(key)) return `Configures ${label.toLowerCase()} packet-hold behavior. WARNING: prolonged holds cause DC.`;
  if (/ability|Heal|Enemy|Cooldown|Quiet|Buff|Mundane|Cube|Scenery|Blast|Mystic/i.test(key)) return `Configures Auto-Ability ${label.toLowerCase()} rule.`;
  return `Configures ${label.toLowerCase()} for ${pluginId}.`;
}

let currentPlugin = "unknown";
const lines = src.split(/\r?\n/);
let added = 0;

for (let i = 0; i < lines.length; i++) {
  const pm = lines[i].match(/^\s*id:\s*"([^"]+)"/);
  if (pm) currentPlugin = pm[1];
  const km = lines[i].match(/\{\s*key:\s*"([^"]+)"/);
  if (!km || /\bhint:\s*"/.test(lines[i])) continue;
  const key = km[1];
  const label = lines[i].match(/\blabel:\s*"([^"]*)"/)?.[1] ?? key;
  const mode = lines[i].match(/\bmode:\s*"([^"]+)"/)?.[1] ?? null;
  const hint = buildHint(key, label, mode, currentPlugin).replace(/"/g, '\\"');
  lines[i] = lines[i].replace(/(label:\s*"[^"]*",)/, `$1 hint: "${hint}",`);
  added++;
}

fs.writeFileSync(pluginsPath, lines.join("\n"));
console.log(`Added ${added} hints to plugins.ts`);
