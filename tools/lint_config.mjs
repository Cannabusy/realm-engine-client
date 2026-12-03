#!/usr/bin/env node
/**
 * Stage 6 — Permanent Config & FeatureRegistry Linter
 * Validates invariants across FeatureRegistry (Rust), PLUGIN_DEFINITIONS (TS),
 * and the machine-generated census (docs/audit/config_census.json).
 */
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const ROOT = path.resolve(import.meta.dirname, "..");

// Refresh census so lint always checks current source
execFileSync(process.execPath, [path.join(ROOT, "tools", "audit_census.mjs")], { stdio: "pipe" });

const census = JSON.parse(fs.readFileSync(path.join(ROOT, "docs", "audit", "config_census.json"), "utf8"));
const findings = JSON.parse(fs.readFileSync(path.join(ROOT, "docs", "audit", "audit_findings.json"), "utf8"));

const errors = [];
const warnings = [];

// 1. Registry <-> UI Plugin Parity & Description Length
const regMap = new Map(census.registryEntries.map((r) => [r.id, r]));
const uiPluginIds = new Set();

for (const p of census.plugins) {
  if (uiPluginIds.has(p.id)) {
    errors.push(`[DUPE-PLUGIN] Duplicate plugin id in PLUGIN_DEFINITIONS: ${p.id}`);
  }
  uiPluginIds.add(p.id);

  const reg = regMap.get(p.id);
  if (!reg) {
    errors.push(`[PARITY] Plugin "${p.id}" missing from feature_registry.rs`);
    continue;
  }
  if (reg.tier !== p.tier) errors.push(`[PARITY] "${p.id}" tier mismatch: UI=${p.tier} vs Registry=${reg.tier}`);
  if (reg.defaultEnabled !== p.defaultEnabled) errors.push(`[PARITY] "${p.id}" default mismatch: UI=${p.defaultEnabled} vs Registry=${reg.defaultEnabled}`);
  if (reg.category !== p.category) errors.push(`[PARITY] "${p.id}" category mismatch: UI=${p.category} vs Registry=${reg.category}`);
  if (!p.description || p.description.length > 160) {
    errors.push(`[DESC] "${p.id}" description missing or >160 chars`);
  }
}

for (const r of census.registryEntries) {
  if (!uiPluginIds.has(r.id)) {
    errors.push(`[PARITY] Registry entry "${r.id}" missing from PLUGIN_DEFINITIONS`);
  }
}

// 2. Defaults-Safe Check
const RISKY_MUST_DEFAULT_OFF = new Set([
  "hitless", "glow", "noclip", "spoofing", "socket", "collider", "speed-hack", "auto-recon",
]);
for (const p of census.plugins) {
  if (RISKY_MUST_DEFAULT_OFF.has(p.id) && p.defaultEnabled) {
    errors.push(`[UNSAFE-DEFAULT] Risky plugin "${p.id}" must default OFF`);
  }
}

// 3. Numeric Range Sanity
for (const t of census.tunables) {
  if (t.min !== null && t.max !== null) {
    if (t.min >= t.max) {
      errors.push(`[RANGE] "${t.id}" has invalid range min=${t.min} >= max=${t.max}`);
    }
    const defNum = Number(t.default);
    if (t.default !== null && !Number.isNaN(defNum) && (defNum < t.min || defNum > t.max)) {
      errors.push(`[RANGE] "${t.id}" default=${defNum} outside [${t.min}, ${t.max}]`);
    }
  }
}

// 4. Precedence Declared for Known Conflicts
for (const c of findings.conflictsTable ?? []) {
  if (!c.winner || !c.pair || c.pair.length < 2) {
    errors.push(`[PRECEDENCE] Invalid conflict entry: ${JSON.stringify(c)}`);
  }
}

// 5. Soft warnings for tracked audit debt (Stage 1-4)
if (findings.uiUnwired?.length) {
  warnings.push(`[DEBT] ${findings.uiUnwired.length} unwired UI keys: ${findings.uiUnwired.map((x) => x.id).join(", ")}`);
}
if (findings.summary?.missingHintsCount > 0) {
  warnings.push(`[DEBT] ${findings.summary.missingHintsCount} UI settings missing hint descriptions`);
}

console.log(`=== DankRealm Config Linter ===`);
console.log(`Plugins: ${census.plugins.length} | Tunables: ${census.tunables.length} | Errors: ${errors.length} | Warnings: ${warnings.length}`);
for (const w of warnings) console.log(`  WARN  ${w}`);
for (const e of errors) console.error(`  ERROR ${e}`);

if (errors.length > 0) {
  process.exit(1);
}
console.log("[OK] All hard config & FeatureRegistry invariants passed.");
