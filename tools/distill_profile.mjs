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
const mapSequence = [];
let validEvents = 0;
let rejectedLines = 0;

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
      if (ev.dtMs > 0 && ev.dtMs < 5000) {
        if (ev.ctx.committedDmg > 0) reactionDt.push(ev.dtMs);
        if (ev.action === "USEITEM") abilityDt.push(ev.dtMs);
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

const reaction = summarize(reactionDt, 145, 260);
const profile = {
  profileId,
  schemaVersion: 1,
  stats: { validEvents, rejectedLines, filesProcessed: files.length },
  reactionMs: reaction,
  eatHpPct: summarize(eatHpPct, 42, 55),
  nexusHpPct: summarize(nexusHpPct, 28, 35),
  abilityCadenceMs: summarize(abilityDt, 950, 1400),
  pathWobbleSigma: 0.08,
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
