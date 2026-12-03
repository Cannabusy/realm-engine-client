#!/usr/bin/env node
/**
 * Offline Behavior Corpus Distiller & Sequence Miner
 * Usage:
 *   node tools/distill_profile.mjs <corpus_dir_or_jsonl> [--profile <id>] [--out <profile.json>] [--emit-flow <flow.mjs>]
 */
import fs from "node:fs";
import path from "node:path";

function percentile(sorted, p) {
  if (sorted.length === 0) return 0;
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.floor((sorted.length - 1) * p)));
  return Number(sorted[idx].toFixed(2));
}

function summarize(arr, fallbackP50, fallbackP95) {
  if (arr.length === 0) return { p50: fallbackP50, p95: fallbackP95 };
  const s = [...arr].sort((a, b) => a - b);
  return { p50: percentile(s, 0.5), p95: percentile(s, 0.95) };
}

const args = process.argv.slice(2);
const inputPath = args[0] || path.join(process.env.LOCALAPPDATA || ".", "DankRealm", "behavior_corpus");
const profileIdIdx = args.indexOf("--profile");
const profileId = profileIdIdx >= 0 ? args[profileIdIdx + 1] : "distilled_v1";
const outIdx = args.indexOf("--out");
const outPath = outIdx >= 0 ? args[outIdx + 1] : null;
const flowIdx = args.indexOf("--emit-flow");
const flowPath = flowIdx >= 0 ? args[flowIdx + 1] : null;

const files = [];
if (fs.existsSync(inputPath)) {
  const st = fs.statSync(inputPath);
  if (st.isDirectory()) {
    for (const f of fs.readdirSync(inputPath)) {
      if (f.endsWith(".jsonl")) files.push(path.join(inputPath, f));
    }
  } else {
    files.push(inputPath);
  }
}

const reactionDt = [];
const eatHpPct = [];
const nexusHpPct = [];
const abilityDt = [];
const movePts = [];
const mapSequence = [];
let lastTriggerTs = 0;
let lastActionTs = 0;
let validEvents = 0;
let rejectedLines = 0;

const TRIGGER_ACTIONS = new Set(["ENEMYSHOOT_NEAR", "AOE_NEAR", "PLAYERHIT_S2C", "DEBUFF_APPLIED"]);

for (const file of files) {
  const raw = fs.readFileSync(file, "utf8");
  for (const line of raw.split(/\r?\n/)) {
    if (!line.trim()) continue;
    try {
      const ev = JSON.parse(line);
      if (ev.schemaVersion !== 1 || !ev.action || !ev.ctx || typeof ev.ctx.hp !== "number") {
        rejectedLines++;
        continue;
      }
      validEvents++;
      if (TRIGGER_ACTIONS.has(ev.action)) {
        lastTriggerTs = ev.tsMs || 0;
      } else {
        if (lastTriggerTs > 0 && ev.tsMs > lastTriggerTs) {
          const rdt = ev.tsMs - lastTriggerTs;
          if (rdt > 0 && rdt < 3000) reactionDt.push(rdt);
        }
        if (ev.action === "USEITEM") {
          if (lastActionTs > 0 && ev.tsMs > lastActionTs && ev.tsMs - lastActionTs < 5000) {
            abilityDt.push(ev.tsMs - lastActionTs);
          }
          lastActionTs = ev.tsMs || 0;
        }
      }
      if (ev.action === "MOVE_SAMPLE" && ev.detail) {
        const m = /x=([-\d.]+),y=([-\d.]+)/.exec(ev.detail);
        if (m) movePts.push({ x: Number(m[1]), y: Number(m[2]) });
      }
      if (ev.ctx.maxHp > 0) {
        const hpPct = (ev.ctx.hp * 100) / ev.ctx.maxHp;
        if (ev.action === "USEITEM") eatHpPct.push(hpPct);
        if (ev.action === "ESCAPE") nexusHpPct.push(hpPct);
      }
      if (ev.ctx.map && mapSequence[mapSequence.length - 1] !== ev.ctx.map) {
        mapSequence.push(ev.ctx.map);
      }
    } catch {
      rejectedLines++;
    }
  }
}

// Compute pathWobbleSigma from consecutive MOVE_SAMPLE bearing deltas (radians)
let wobbleSigma = 0.08;
if (movePts.length >= 4) {
  const deltas = [];
  let prevAng = null;
  for (let i = 1; i < movePts.length; i++) {
    const dx = movePts[i].x - movePts[i - 1].x;
    const dy = movePts[i].y - movePts[i - 1].y;
    if (dx * dx + dy * dy < 0.01) continue;
    const ang = Math.atan2(dy, dx);
    if (prevAng !== null) {
      let d = Math.abs(ang - prevAng);
      if (d > Math.PI) d = 2 * Math.PI - d;
      deltas.push(d);
    }
    prevAng = ang;
  }
  if (deltas.length >= 2) {
    const mean = deltas.reduce((a, b) => a + b, 0) / deltas.length;
    const variance = deltas.reduce((a, b) => a + (b - mean) ** 2, 0) / deltas.length;
    wobbleSigma = Number(Math.sqrt(variance).toFixed(4));
  }
}

const reaction = summarize(reactionDt, 145, 260);
const profile = {
  profileId,
  schemaVersion: 1,
  stats: { validEvents, rejectedLines, filesProcessed: files.length, moveSamples: movePts.length },
  reactionMs: reaction,
  eatHpPct: summarize(eatHpPct, 42, 55),
  nexusHpPct: summarize(nexusHpPct, 28, 35),
  abilityCadenceMs: summarize(abilityDt, 950, 1400),
  pathWobbleSigma: wobbleSigma,
  jitFloorActiveDodgeMs: Math.max(95, Number((reaction.p50 * 0.65).toFixed(1))),
  jitFloorImmobileMs: Math.max(160, Number((reaction.p95 * 0.65).toFixed(1))),
};

if (outPath) {
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, JSON.stringify(profile, null, 2));
  console.log(`Wrote profile to ${outPath}`);
} else {
  console.log(JSON.stringify(profile, null, 2));
}

if (flowPath) {
  const uniqueLoops = mapSequence.slice(0, 8);
  const steps = uniqueLoops.map((m) =>
    m.toLowerCase() === "nexus"
      ? `  await dank.command("/pq");`
      : `  // Observed map: ${m}\n  await dank.sleep(1000);`
  );
  const script = `import { Dank } from '@dankrealm/sdk';\n\n// Auto-mined from ${validEvents} behavior events\nexport default async function (dank) {\n${steps.join("\n")}\n}\n`;
  fs.mkdirSync(path.dirname(flowPath), { recursive: true });
  fs.writeFileSync(flowPath, script);
  console.log(`Wrote mined flow script to ${flowPath}`);
}
