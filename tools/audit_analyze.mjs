#!/usr/bin/env node
/**
 * Stages 1-3 — Automated Redundancy, Guard, Symmetry & Safety-Posture Analysis
 * Consumes docs/audit/config_census.json and outputs docs/audit/audit_findings.json.
 */
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const censusPath = path.join(ROOT, "docs", "audit", "config_census.json");
const census = JSON.parse(fs.readFileSync(censusPath, "utf8"));

const tunables = census.tunables;
const byId = new Map(tunables.map((t) => [t.id, t]));

// 1. Proxy NO-OPs (written by UI, matched to `{}` in main.rs)
const proxyNoOps = tunables.filter((t) => t.proxy_noop);

// 2. UI keys that are neither in DLL nor Proxy (and not handled in App.tsx localStorage/special-case)
const uiUnwired = tunables.filter(
  (t) => t.written_from.includes("UI") && t.read_in.length === 0
);

// 3. DLL-only internal/test/unexposed keys (in DLL FeatureCommandRegistry, never written by UI or SDK)
const dllUnexposed = tunables.filter(
  (t) => t.read_in.includes("DLL") && t.written_from.length === 0
);

// 4. Missing descriptions (UI settings without hint)
const missingHints = tunables.filter(
  (t) => t.written_from.includes("UI") && !t.hidden && !t.has_description
);

// 5. Registry vs UI Plugin parity
const regById = new Map(census.registryEntries.map((r) => [r.id, r]));
const pluginParityIssues = [];
for (const p of census.plugins) {
  const reg = regById.get(p.id);
  if (!reg) {
    pluginParityIssues.push({ id: p.id, issue: "Missing from FeatureRegistry" });
    continue;
  }
  if (reg.tier !== p.tier) pluginParityIssues.push({ id: p.id, issue: `Tier mismatch: UI=${p.tier} vs Registry=${reg.tier}` });
  if (reg.defaultEnabled !== p.defaultEnabled) pluginParityIssues.push({ id: p.id, issue: `Default mismatch: UI=${p.defaultEnabled} vs Registry=${reg.defaultEnabled}` });
  if (reg.category !== p.category) pluginParityIssues.push({ id: p.id, issue: `Category mismatch: UI=${p.category} vs Registry=${reg.category}` });
}

// 6. Safety-posture check on defaults
const RISKY_MUST_DEFAULT_OFF = new Set([
  "hitless", "glow", "noclip", "spoofing", "socket", "collider", "speed-hack", "auto-recon"
]);
const unsafeDefaults = census.plugins
  .filter((p) => RISKY_MUST_DEFAULT_OFF.has(p.id) && p.defaultEnabled)
  .map((p) => p.id);

// 7. Known architectural dupes, overlaps, and precedence rules
const mergeList = [
  {
    id: "MERGE-01",
    keys: ["autoNexusThreshold", "_ui_forceAutoNexusHealth"],
    status: "Keep as documented 2-voter twin (DLL Emergency Floor vs Proxy Prescience Floor)",
    precedence: "Whichever voter fires first (min safe HP% wins; 16ms ESCAPE packet)",
  },
  {
    id: "MERGE-02",
    keys: ["dodgeHitScale", "xdodgeHitScale", "rdodgeHitScale", "zdodgeHitScale", "reppHitScale", "pjdodgeHitScale", "udodgeHitScale"],
    status: "Mode-scoped hit scales; hide inactive engines in Guided/Standard, consider shared global dodgeHitScale fallback",
    precedence: "Active engine's mode-scoped scale overrides global dodgeHitScale",
  },
  {
    id: "MERGE-03",
    keys: ["safeWalkEnabled", "scriptSafety.enforceSafeWalk"],
    status: "Both gate ground-hazard avoidance; scriptSafety.enforceSafeWalk should force safeWalkEnabled=true for script duration",
    precedence: "ScriptSafety (when script active) > Manual UI toggle",
  },
];

const conflictsTable = [
  {
    pair: ["autoAimShootInvulnerable", "O3 Counter / Stun Suppression (planned)"],
    winner: "Counter/Invuln Classifier > autoAimShootInvulnerable",
    note: "Shooting gate must consume one unified invuln/counter classifier.",
  },
  {
    pair: ["autoDodgeMode", "udodge* / xdodge* / zdodge* / rdodge* / repp* / pjdodge*"],
    winner: "autoDodgeMode selects active engine; inactive engine knobs are UI-hidden via mode filter",
    note: "Ensure mode filter hides all inactive engine params so zero no-op sliders appear.",
  },
  {
    pair: ["speedHackMult", "_ui_holdSlowWalkMult"],
    winner: "Hold-to-Slow-Walk (when Shift held) > speedHackMult",
    note: "Clamp combined speed multiplier to server-safe ceiling.",
  },
  {
    pair: ["_ui_autoEatPreEat", "Auto-Dodge Solver"],
    winner: "Auto-Dodge avoidable-damage partition > Pre-Eat",
    note: "Only trigger JIT Pre-Eat on unavoidable/immobilized lethal damage (<=95ms).",
  },
];

const findings = {
  generatedAt: new Date().toISOString(),
  summary: {
    proxyNoOpsCount: proxyNoOps.length,
    uiUnwiredCount: uiUnwired.length,
    dllUnexposedCount: dllUnexposed.length,
    missingHintsCount: missingHints.length,
    pluginParityIssuesCount: pluginParityIssues.length,
    unsafeDefaultsCount: unsafeDefaults.length,
  },
  proxyNoOps: proxyNoOps.map((t) => ({ id: t.id, pluginId: t.pluginId })),
  uiUnwired: uiUnwired.map((t) => ({ id: t.id, pluginId: t.pluginId })),
  dllUnexposedSample: dllUnexposed.map((t) => t.id),
  missingHintsCountByPlugin: Object.entries(
    missingHints.reduce((acc, t) => {
      acc[t.pluginId || "unknown"] = (acc[t.pluginId || "unknown"] || 0) + 1;
      return acc;
    }, {})
  ).sort((a, b) => b[1] - a[1]),
  pluginParityIssues,
  unsafeDefaults,
  mergeList,
  conflictsTable,
};

const outPath = path.join(ROOT, "docs", "audit", "audit_findings.json");
fs.writeFileSync(outPath, JSON.stringify(findings, null, 2));
console.log(`Generated ${outPath}`);
console.log(JSON.stringify(findings.summary, null, 2));
console.log("Proxy NO-OPs:", findings.proxyNoOps.map((x) => x.id));
console.log("UI Unwired:", findings.uiUnwired.map((x) => x.id));
console.log("Plugin Parity Issues:", findings.pluginParityIssues);
console.log("Unsafe Defaults:", findings.unsafeDefaults);
