import { Dank } from '@dankrealm/sdk';

const RETREAT_HP_PCT = 60;
const RESUME_HP_PCT = 88;
const FIGHT_STANDOFF = 4.5;

// Native @dankrealm/sdk biome & quest farmer with Beacon-Heal retreat.
export default class AdeptBiomeFarmer {
  constructor() {
    this.retreating = false;
  }

  onStart(dank) {
    dank.config.setDodgeMode('unified');
    dank.config.setSafeWalk(true);
    dank.config.setAutoFire(true);
    dank.ui.status('Adept Biome Farmer active');
    dank.ui.log('Started Adept Biome Farmer (Unified Dodge + SafeWalk + Beacon Retreat < 60% HP).');
  }

  onStop(dank) {
    dank.nav.stop();
    dank.ui.status('Stopped');
  }

  onLoop(dank) {
    if (dank.world.isNexus()) {
      const realms = dank.world.portals().filter((p) => /realm|oryx/i.test(p.name));
      if (realms.length > 0) {
        const target = realms.sort((a, b) => a.distance - b.distance)[0];
        if (target.distance <= 1.2) {
          dank.nav.stop();
          dank.nav.enterPortal(target.objectId);
          dank.ui.status(`Entering ${target.name}...`);
        } else {
          dank.nav.walkTo(target.x, target.y);
          dank.ui.status(`Walking to ${target.name} (${target.distance.toFixed(1)}t)`);
        }
      } else {
        dank.ui.status('In Nexus — waiting for Realm portal');
      }
      return 200;
    }

    const hpPct = dank.self.hpPct;
    if (hpPct < RETREAT_HP_PCT) this.retreating = true;
    if (this.retreating && hpPct >= RESUME_HP_PCT) this.retreating = false;

    if (this.retreating) {
      const beacons = dank.world.beacons().sort((a, b) => a.distance - b.distance);
      if (beacons.length > 0) {
        const b = beacons[0];
        dank.nav.walkTo(b.x, b.y);
        dank.ui.status(`Retreating to ${b.name} (${hpPct.toFixed(0)}% HP, ${b.distance.toFixed(1)}t)`);
        return 150;
      }
    }

    const quest = dank.world.quest();
    const enemies = dank.world.enemies().sort((a, b) => a.distance - b.distance);
    const target = quest || enemies[0];

    if (target) {
      if (target.distance > FIGHT_STANDOFF + 1.0) {
        const dx = dank.self.x - target.x;
        const dy = dank.self.y - target.y;
        const len = Math.hypot(dx, dy) || 1;
        dank.nav.walkTo(target.x + (dx / len) * FIGHT_STANDOFF, target.y + (dy / len) * FIGHT_STANDOFF);
      } else {
        dank.nav.stop();
      }
      dank.ui.status(`Farming: ${target.name} (${target.distance.toFixed(1)}t · ${hpPct.toFixed(0)}% HP)`);
    } else {
      dank.ui.status(`${dank.self.map} — scanning for quest/enemies (${hpPct.toFixed(0)}% HP)`);
    }

    return 150;
  }
}
