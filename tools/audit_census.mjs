#!/usr/bin/env node
/**
 * Stage 0 — Machine-Generated Config & Feature Census
 * Extracts every tunable across all 4 layers (DLL, Proxy, UI, SDK)
 * and emits docs/audit/config_census.json as the FeatureRegistry seed.
 */
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const outDir = path.join(ROOT, "docs", "audit");
fs.mkdirSync(outDir, { recursive: true });

function read(rel) {
  return fs.readFileSync(path.join(ROOT, rel), "utf8");
}

// 1. Parse DLL keys from FeatureCommandRegistry.cpp
const dllSrc = read("internal/src/features/control/FeatureCommandRegistry.cpp");
const dllKeys = new Map();
const fhRe = /\bFH(?:_BOOL|_INT_BOOL|_INT|_FLOAT|_TEXT|_DEFERRED)?\s*\(\s*"([^"]+)"/g;
for (const m of dllSrc.matchAll(fhRe)) {
  const line = dllSrc.slice(0, m.index).split(/\r?\n/).length;
  dllKeys.set(m[1], { file: "internal/src/features/control/FeatureCommandRegistry.cpp", line });
}

// 2. Parse Proxy _ui_ & plugin handlers from dank/src/main.rs
const mainRs = read("dank/src/main.rs");
const proxyHandlers = new Map();
const setPluginBlockStart = mainRs.indexOf("pub fn apply_proxy_plugin_kv");
const setPluginBlockEnd = mainRs.indexOf("\nfn toggle_mask", setPluginBlockStart);
const proxyBlock = setPluginBlockStart >= 0 ? mainRs.slice(setPluginBlockStart, setPluginBlockEnd > 0 ? setPluginBlockEnd : undefined) : "";
for (const lineStr of proxyBlock.split(/\r?\n/)) {
  const armMatch = lineStr.match(/^\s*((?:"[^"]+"\s*\|\s*)*"[^"]+")\s*=>\s*(.*)$/);
  if (!armMatch) continue;
  const keys = [...armMatch[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
  const rhs = armMatch[2].trim();
  const isNoOp = rhs === "{}" || rhs.startsWith("{}");
  for (const k of keys) {
    proxyHandlers.set(k, { isNoOp, rhs });
  }
}
const mirrorStart = mainRs.indexOf("pub fn mirror_dll_feature_to_proxy");
const mirrorEnd = mainRs.indexOf("\n#[tauri::command]", mirrorStart);
const mirrorBlock = mirrorStart >= 0 ? mainRs.slice(mirrorStart, mirrorEnd > 0 ? mirrorEnd : undefined) : "";
for (const m of mirrorBlock.matchAll(/key\s*==\s*"([^"]+)"/g)) {
  if (!proxyHandlers.has(m[1])) {
    proxyHandlers.set(m[1], { isNoOp: false, rhs: "mirror_dll_feature_to_proxy" });
  }
}

// 3. Parse UI PLUGIN_DEFINITIONS from dank/ui/src/plugins.ts
const pluginsTs = read("dank/ui/src/plugins.ts");
const guidedSet = new Set([...(pluginsTs.match(/GUIDED_PLUGIN_IDS[\s\S]*?new Set\(\[([\s\S]*?)\]\)/)?.[1] ?? "").matchAll(/"([^"]+)"/g)].map((m) => m[1]));
const expertSet = new Set([...(pluginsTs.match(/EXPERT_PLUGIN_IDS[\s\S]*?new Set\(\[([\s\S]*?)\]\)/)?.[1] ?? "").matchAll(/"([^"]+)"/g)].map((m) => m[1]));

// Extract plugin blocks by splitting on top-level `  {` inside PLUGIN_DEFINITIONS
const defStart = pluginsTs.indexOf("export const PLUGIN_DEFINITIONS");
const defBody = pluginsTs.slice(defStart);
const pluginBlocks = defBody.split(/\n  \{\s*\n\s*id:\s*"/).slice(1);

const uiPlugins = [];
const uiSettings = [];

for (const block of pluginBlocks) {
  const id = block.slice(0, block.indexOf('"'));
  const name = block.match(/\bname:\s*"([^"]+)"/)?.[1] ?? id;
  const category = block.match(/\bcategory:\s*"([^"]+)"/)?.[1] ?? "Unknown";
  const implType = block.match(/\bimplType:\s*"([^"]+)"/)?.[1] ?? "unknown";
  const defaultEnabled = block.match(/\benabled:\s*(true|false)/)?.[1] === "true";
  const description = block.match(/\bdescription:\s*"([^"]*)"/)?.[1] ?? "";
  const tier = guidedSet.has(id) ? "guided" : expertSet.has(id) ? "expert" : "standard";
  uiPlugins.push({ id, name, category, implType, defaultEnabled, description, tier });

  const settingsPart = block.slice(block.indexOf("settings:"));
  for (const line of settingsPart.split(/\r?\n/)) {
    const km = line.match(/\{\s*key:\s*"([^"]+)"/);
    if (!km) continue;
    const key = km[1];
    const label = line.match(/\blabel:\s*"([^"]*)"/)?.[1] ?? "";
    const hint = line.match(/\bhint:\s*"([^"]*)"/)?.[1] ?? "";
    const type = line.match(/\btype:\s*"([^"]*)"/)?.[1] ?? "unknown";
    const defMatch = line.match(/\bdefault:\s*([^,}]+)/);
    const defaultVal = defMatch ? defMatch[1].trim() : undefined;
    const min = line.match(/\bmin:\s*(-?[\d.]+)/)?.[1];
    const max = line.match(/\bmax:\s*(-?[\d.]+)/)?.[1];
    const advanced = /\badvanced:\s*true/.test(line);
    const hidden = /\bhidden:\s*true/.test(line);
    const mode = line.match(/\bmode:\s*"([^"]+)"/)?.[1] ?? null;
    uiSettings.push({
      pluginId: id,
      category,
      pluginTier: tier,
      implType,
      key,
      label,
      hint,
      type,
      defaultVal,
      min: min !== undefined ? Number(min) : null,
      max: max !== undefined ? Number(max) : null,
      advanced,
      hidden,
      mode,
    });
  }
}

// 4. Parse FeatureRegistry (dank/src/feature_registry.rs)
const regRs = read("dank/src/feature_registry.rs");
const registryEntries = [];
const regRe = /FeatureSchemaEntry\s*\{\s*id:\s*"([^"]+)",\s*name:\s*"([^"]+)",\s*category:\s*"([^"]+)",\s*layer:\s*(\w+),\s*tier:\s*(\w+),\s*default_enabled:\s*(true|false),\s*description:\s*"([^"]*)"/g;
for (const m of regRs.matchAll(regRe)) {
  registryEntries.push({
    id: m[1],
    name: m[2],
    category: m[3],
    layer: m[4].toLowerCase(),
    tier: m[5].toLowerCase(),
    defaultEnabled: m[6] === "true",
    description: m[7],
  });
}

// 5. Parse SDK references (dank/ui/src/scriptRunner.ts)
const sdkTs = read("dank/ui/src/scriptRunner.ts");
const sdkPluginCalls = [...sdkTs.matchAll(/setPlugin\(\s*"([^"]+)"\s*,\s*"([^"]+)"/g)].map((m) => ({
  pluginId: m[1],
  key: m[2],
}));
const sdkSafetyKeys = [...(sdkTs.match(/export interface ScriptSafetyConfig\s*\{([\s\S]*?)\}/)?.[1] ?? "").matchAll(/^\s*(\w+)\s*:/gm)].map((m) => m[1]);

// 6. Assemble unified census entries
const allKeys = new Set([
  ...dllKeys.keys(),
  ...proxyHandlers.keys(),
  ...uiSettings.map((s) => s.key),
]);

const uiMap = new Map();
for (const s of uiSettings) {
  if (!uiMap.has(s.key)) uiMap.set(s.key, []);
  uiMap.get(s.key).push(s);
}

const entries = [];
for (const key of [...allKeys].sort()) {
  const inDll = dllKeys.has(key);
  const proxyInfo = proxyHandlers.get(key);
  const uiList = uiMap.get(key) ?? [];
  const firstUi = uiList[0];
  const sdkUsed = sdkPluginCalls.some((c) => c.key === key);

  const layer = inDll && proxyInfo ? "hybrid" : inDll ? "dll" : proxyInfo ? "proxy" : key.startsWith("_ui_") ? "ui-only" : "unknown";
  const writtenFrom = [];
  if (uiList.length > 0) writtenFrom.push("UI");
  if (sdkUsed) writtenFrom.push("SDK");
  const readIn = [];
  if (inDll) readIn.push("DLL");
  if (proxyInfo) readIn.push(proxyInfo.isNoOp ? "Proxy(NO-OP)" : "Proxy");

  entries.push({
    id: key,
    pluginId: firstUi?.pluginId ?? null,
    category: firstUi?.category ?? null,
    layer,
    written_from: writtenFrom,
    read_in: readIn,
    default: firstUi?.defaultVal ?? null,
    tier: firstUi ? (firstUi.advanced ? "expert" : firstUi.pluginTier) : "internal",
    hidden: firstUi?.hidden ?? false,
    mode_scoped: firstUi?.mode ?? null,
    has_description: Boolean(firstUi?.hint),
    has_warning: /warn|ban|risk|danger|unsafe|caution|always/i.test(firstUi?.hint ?? ""),
    min: firstUi?.min ?? null,
    max: firstUi?.max ?? null,
    ui_occurrences: uiList.length,
    proxy_noop: proxyInfo?.isNoOp ?? false,
    conflicts_with: [],
  });
}

const census = {
  generatedAt: new Date().toISOString(),
  counts: {
    totalTunables: entries.length,
    uiPlugins: uiPlugins.length,
    registryEntries: registryEntries.length,
    uiSettings: uiSettings.length,
    dllKeys: dllKeys.size,
    proxyKeys: proxyHandlers.size,
    sdkSafetyKeys: sdkSafetyKeys.length,
  },
  plugins: uiPlugins,
  registryEntries,
  sdkSafetyKeys,
  sdkPluginCalls,
  tunables: entries,
};

const outPath = path.join(outDir, "config_census.json");
fs.writeFileSync(outPath, JSON.stringify(census, null, 2));
console.log(`Generated ${outPath}`);
console.log(JSON.stringify(census.counts, null, 2));
