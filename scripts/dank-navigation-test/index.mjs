import { Dank } from '@dankrealm/sdk';

// DankRealm native A* Walk-To & Portal Entry verification script.
export default class DankNavigationTest {
  constructor() {
    this.targetPortalId = null;
  }

  onStart(dank) {
    dank.config.setSafeWalk(true);
    dank.ui.status('Scanning for nearest open portal...');
    dank.ui.log('Dank Navigation Test started (A* Walk-To + SafeWalk + Portal Entry).');
  }

  onStop(dank) {
    dank.nav.stop();
    dank.ui.status('Stopped');
    dank.ui.log('Dank Navigation Test stopped.');
  }

  onLoop(dank) {
    const portals = dank.world.portals().sort((a, b) => a.distance - b.distance);
    if (portals.length === 0) {
      dank.ui.status(`${dank.self.map || 'Map'} (${dank.self.x.toFixed(1)}, ${dank.self.y.toFixed(1)}) — waiting for open portal`);
      return 250;
    }

    const portal = portals[0];
    if (this.targetPortalId !== portal.objectId) {
      this.targetPortalId = portal.objectId;
      dank.ui.log(`Target portal: ${portal.name} (#${portal.objectId}) at (${portal.x.toFixed(1)}, ${portal.y.toFixed(1)})`);
    }

    if (portal.distance <= 1.2) {
      dank.nav.stop();
      dank.ui.status(`Entering ${portal.name}...`);
      dank.nav.enterPortal(portal.objectId);
      return 300;
    }

    dank.nav.walkTo(portal.x, portal.y);
    dank.ui.status(`A* Walking to ${portal.name} (${portal.distance.toFixed(1)} tiles)`);
    return 150;
  }
}
