#!/usr/bin/env node
/**
 * Item Value DB (A1 + A7) — Validates & refreshes assets/prices.json.
 * Prints staleness status and liquidity-weighted top items.
 */
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const pricesPath = path.join(ROOT, "assets", "prices.json");
const db = JSON.parse(fs.readFileSync(pricesPath, "utf8"));

const fetchedMs = Date.parse(db.fetchedAt || "");
const ageHours = Number.isFinite(fetchedMs) ? (Date.now() - fetchedMs) / 3_600_000 : Infinity;
const stale = ageHours > 48;

console.log(`=== DankRealm Item Value DB ===`);
console.log(`Schema: v${db.schemaVersion} | Items: ${Object.keys(db.items || {}).length} | Age: ${ageHours.toFixed(1)}h | Stale: ${stale}`);
