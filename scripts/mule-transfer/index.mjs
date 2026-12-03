import { Dank } from '@dankrealm/sdk';

// Configure your mule account name & meetup server below, then Save & Run.
const TARGET_MULE_NAME = '';
const TARGET_SERVER = '';

export default async function muleTransfer(dank) {
  dank.ui.log('Mule Transfer Helper started.');
  if (!TARGET_MULE_NAME) {
    dank.ui.status('Set TARGET_MULE_NAME in index.mjs, Save, and Run');
    dank.ui.warn('TARGET_MULE_NAME is empty — edit index.mjs with your mule IGN.');
    return;
  }

  if (TARGET_SERVER) {
    dank.ui.log(`Connecting to ${TARGET_SERVER}...`);
    dank.nav.connect(TARGET_SERVER);
    await dank.sleep(2500);
  }

  dank.ui.status(`Following mule: ${TARGET_MULE_NAME}`);
  dank.nav.follow(TARGET_MULE_NAME);

  while (!dank.signal.aborted) {
    const mule = dank.world.players().find(
      (p) => p.name.toLowerCase() === TARGET_MULE_NAME.toLowerCase(),
    );
    if (mule) {
      if (mule.distance > 1.8) {
        dank.nav.walkTo(mule.x, mule.y);
      } else {
        dank.nav.stop();
      }
      dank.ui.status(`Beside ${mule.name} (${mule.distance.toFixed(1)}t) — ready to trade`);
    } else {
      dank.ui.status(`Waiting for ${TARGET_MULE_NAME} in ${dank.self.map || 'Nexus'}...`);
    }
    await dank.sleep(250);
  }

  dank.nav.stopFollow();
  dank.nav.stop();
}
