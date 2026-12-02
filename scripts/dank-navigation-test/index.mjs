import { RealmEngine } from '@realmengine/sdk';

// DankRealm A* Walk-To & Portal Entry verification script.
// Uses DLL RebuildWalkPath via navigateToPosition + proxy PortalInfo + /enterid.
export default class DankNavigationTest {
  constructor() {
    this.targetPortalId = null;
    this.lastWalkAt = 0;
    this.lastEnterAt = 0;
  }

  onStart() {
    RealmEngine.dodge.setSafeWalk(true);
    RealmEngine.ui.status('Scanning for nearest open portal...');
    RealmEngine.log.info('Dank Navigation Test started (A* Walk-To + SafeWalk + Portal Entry).');
  }

  onStop() {
    RealmEngine.dodge.clearWaypoint();
    RealmEngine.ui.status('Stopped');
    RealmEngine.log.info('Dank Navigation Test stopped.');
  }

  onLoop() {
    const now = Date.now();
    const px = RealmEngine.self.getX();
    const py = RealmEngine.self.getY();
    const map = RealmEngine.world.getName() || 'Unknown';

    const portals = RealmEngine.world.objects.getOpenPortals()
      .sort((a, b) => a.distance - b.distance);

    if (portals.length === 0) {
      RealmEngine.ui.status(`${map} (${px.toFixed(1)}, ${py.toFixed(1)}) — waiting for open portal`);
      return 250;
    }

    const portal = portals[0];
    if (this.targetPortalId !== portal.objectId) {
      this.targetPortalId = portal.objectId;
      RealmEngine.log.info(`Target portal: ${portal.name} (#${portal.objectId}) at (${portal.x.toFixed(1)}, ${portal.y.toFixed(1)})`);
    }

    if (portal.distance <= 1.2) {
      RealmEngine.dodge.clearWaypoint();
      if (now - this.lastEnterAt >= 2000) {
        this.lastEnterAt = now;
        RealmEngine.ui.status(`Entering ${portal.name}...`);
        RealmEngine.dank.enterPortal(portal.objectId);
      }
      return 250;
    }

    if (now - this.lastWalkAt >= 500) {
      this.lastWalkAt = now;
      RealmEngine.dodge.navigateToPosition(portal.x, portal.y);
    }
    RealmEngine.ui.status(`A* Walking to ${portal.name} (${portal.distance.toFixed(1)} tiles)`);
    return 150;
  }
}
