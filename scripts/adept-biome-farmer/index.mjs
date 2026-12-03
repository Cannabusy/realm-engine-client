import { Dank } from '@dankrealm/sdk';

const RETREAT_HP_PCT = 60;
const RESUME_HP_PCT = 88;
const FIGHT_STANDOFF = 4.5;

// Autonomous @dankrealm/sdk biome & quest farmer with Resource-Aware Dodge,
// Boss Phase awareness (Counter hold-fire), Rare Bag sweep, and Beacon Retreat.
export default class AdeptBiomeFarmer {
  constructor() {
    this.retreating = false;
    this.holdingFire = false;
  }

  onStart(dank) {
    dank.config.setDodgeMode('unified');
    dank.config.setSafeWalk(true);
    dank.config.setAutoFire(true);
    dank.ui.status('Adept Biome Farmer active');
    dank.ui.log('Started Adept Biome Farmer (Unified Dodge + Resource Scaling + Boss Phases + Rare Bag Sweep).');
  }

  onStop(dank) {
    dank.nav.stop();
    if (this.holdingFire) dank.config.setAutoFire(true);
    dank.config.setPlugin('auto-dodge', 'udodgeHitScale', 1.0);
    dank.config.setPlugin('auto-dodge', 'udodgeEnemyStandoff', 1.0);
    dank.ui.status('Stopped');
  }

  onLoop(dank) {
    if (dank.world.isNexus()) {
      const realms = dank.world.portals().filter((p) => /realm|oryx/i.test(p.name));
      if (realms.length > 0) {
        const target = realms.sort((a, b) => a.distance - b.distance)[0];
        dank.nav.walkAndEnter(target);
        dank.ui.status(`Entering ${target.name} (${target.distance.toFixed(1)}t)`);
      } else {
        dank.ui.status('In Nexus — waiting for Realm portal');
      }
      return 250;
    }

    const budget = dank.tactical.autoScaleDodge();
    if (budget.hpPct < RETREAT_HP_PCT) this.retreating = true;
    if (this.retreating && budget.hpPct >= RESUME_HP_PCT) this.retreating = false;

    if (this.retreating) {
      const beacons = dank.world.beacons().sort((a, b) => a.distance - b.distance);
      if (beacons.length > 0) {
        const b = beacons[0];
        dank.nav.walkTo(b.x, b.y);
        dank.ui.status(`Retreating to ${b.name} (${budget.hpPct.toFixed(0)}% HP, ${b.distance.toFixed(1)}t)`);
        return 150;
      }
    }

    // Prioritize nearby rare bags (White/Red/Orange/Gold/Blue)
    const rareBags = dank.loot.rareBags().sort((a, b) => a.distance - b.distance);
    if (rareBags.length > 0 && rareBags[0].distance <= 20) {
      const bag = rareBags[0];
      if (bag.distance > 0.7) dank.nav.walkTo(bag.x, bag.y);
      dank.ui.status(`Sweeping rare bag (${bag.distance.toFixed(1)}t)`);
      return 120;
    }

    const boss = dank.world.questBossState();
    if (boss) {
      if (boss.phase === 'COUNTER_HOLD' && !this.holdingFire) {
        this.holdingFire = true;
        dank.config.setAutoFire(false);
      } else if (boss.phase !== 'COUNTER_HOLD' && this.holdingFire) {
        this.holdingFire = false;
        dank.config.setAutoFire(true);
      }
    }

    const enemies = dank.world.enemies().sort((a, b) => a.distance - b.distance);
    const target = boss || enemies[0];

    if (target) {
      if (target.distance > 35 && dank.nav.hopBeacon(target.x, target.y)) {
        dank.ui.status(`Hopping beacon toward ${target.name}...`);
        return 250;
      }
      if (target.distance > FIGHT_STANDOFF + 1.0) {
        const dx = dank.self.x - target.x;
        const dy = dank.self.y - target.y;
        const len = Math.hypot(dx, dy) || 1;
        dank.nav.walkTo(target.x + (dx / len) * FIGHT_STANDOFF, target.y + (dy / len) * FIGHT_STANDOFF);
      } else {
        dank.nav.stop();
      }
      const phaseTag = boss ? ` [${boss.phase}]` : '';
      dank.ui.status(`Farming: ${target.name}${phaseTag} (${target.distance.toFixed(1)}t · ${budget.hpPct.toFixed(0)}% HP)`);
    } else {
      dank.ui.status(`${dank.self.map} — scanning (${budget.hpPct.toFixed(0)}% HP)`);
    }

    return 150;
  }
}
