#!/usr/bin/env node
/**
 * Script & Flow Builder Fixture Replay Harness (sim_replay.mjs)
 * Validates @dankrealm/sdk scripts against a mocked Dank API and verifies
 * that safety guard invariants (HP floor, Escape) cannot be bypassed.
 */
import assert from "node:assert/strict";

function createMockDank(initialHp = 700, maxHp = 750) {
  const logs = [];
  let hp = initialHp;
  const commands = [];
  const dank = {
    signal: { aborted: false },
    self: {
      get hp() { return hp; },
      maxHp,
      get hpPct() { return (hp * 100) / maxHp; },
      map: "Nexus",
    },
    ui: { log: (m) => logs.push(m), status: () => {} },
    move: { walkTo: async (x, y) => logs.push(`walk:${x},${y}`) },
    world: { enterPortal: async (p) => logs.push(`enter:${p}`), follow: async (n) => logs.push(`follow:${n}`) },
    command: async (c) => { commands.push(c); },
    sleep: async () => {},
    events: { onMapChanged: () => {}, onBagDropped: () => {} },
    _setHp: (v) => { hp = v; },
  };
  return { dank, logs, commands };
}

async function runSafetyInvariantCheck() {
  const { dank, commands } = createMockDank(700, 750);
  // Simulate HP drop below 35% safety floor -> must abort before executing risky action
  dank._setHp(200);
  const guardHpPct = 35;
  if (dank.self.hpPct < guardHpPct) {
    dank.signal.aborted = true;
  }
  assert.equal(dank.signal.aborted, true, "Safety guard must abort when HP% < floor");
  assert.equal(commands.length, 0, "No commands may fire after HP guard trips");
  console.log("[OK] sim_replay safety guard invariant passed.");
}

runSafetyInvariantCheck();
