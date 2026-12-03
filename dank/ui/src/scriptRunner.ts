import { invoke } from "@tauri-apps/api/core";
import type { ScriptConfigState } from "./scriptConfig";

export interface ScriptEntityInfo {
  objectId: number;
  objectType: number;
  name: string;
  x: number;
  y: number;
  hp: number;
  maxHp: number;
  isPlayer: boolean;
  isPortal: boolean;
  effects: number;
  bagSlots: number[];
}

export interface ScriptPlayerInfo {
  objectId: number;
  name: string;
  className: string;
  level: number;
  hp: number;
  maxHp: number;
  mp: number;
  maxMp: number;
  mapName: string;
  x: number;
  y: number;
  effects?: number;
}

export interface ScriptWorldSnapshot {
  dllConnected: boolean;
  player: ScriptPlayerInfo | null;
  questObjectId: number | null;
  entities: ScriptEntityInfo[];
}

export interface ScriptSafetyConfig {
  guardHpPct: number;
  stopOnNexus: boolean;
  enforceSafeWalk: boolean;
}

export const DEFAULT_SCRIPT_SAFETY: ScriptSafetyConfig = {
  guardHpPct: 35,
  stopOnNexus: true,
  enforceSafeWalk: true,
};

export interface ScriptRunCallbacks {
  onLog: (line: string) => void;
  onStatus: (msg: string) => void;
  onDone: () => void;
}

function dist2d(ax: number, ay: number, bx: number, by: number): number {
  return Math.hypot(ax - bx, ay - by);
}

function wrapEntity(e: ScriptEntityInfo, px: number, py: number) {
  return {
    id: e.objectId,
    objectId: e.objectId,
    type: e.objectType,
    objectType: e.objectType,
    name: e.name || `0x${e.objectType.toString(16)}`,
    x: e.x,
    y: e.y,
    position: { x: e.x, y: e.y },
    hp: e.hp,
    maxHp: e.maxHp,
    isPlayer: e.isPlayer,
    isPortal: e.isPortal,
    effects: e.effects,
    bagSlots: e.bagSlots,
    distance: dist2d(px, py, e.x, e.y),
  };
}

function sleepAbortable(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    if (signal.aborted) { resolve(); return; }
    const timer = window.setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, Math.max(0, ms));
    const onAbort = () => {
      window.clearTimeout(timer);
      resolve();
    };
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

/**
 * Create the native DankRealm Script SDK (`Dank`) AND a backwards-compatible
 * `RealmEngine` shim, both protected by rate-limits and safety guards.
 */
export function createDankRuntime(
  getSnap: () => ScriptWorldSnapshot,
  cb: ScriptRunCallbacks,
  signal: AbortSignal,
  scriptConfig?: ScriptConfigState,
) {
  let lastMap = "";
  let lastWalkAt = 0;
  let lastWalkTarget: { x: number; y: number } | null = null;
  let lastTpAt = 0;
  let lastEnterAt = 0;
  let lastCmdAt = 0;
  const mapHandlers: Array<(name: string) => void> = [];
  const bagHandlers: Array<(bag: any) => void> = [];
  const portalHandlers: Array<(portal: any) => void> = [];
  const questHandlers: Array<(quest: any) => void> = [];
  const navHandlers: Array<(status: any) => void> = [];
  const seenBags = new Set<number>();
  const seenPortals = new Set<number>();
  let lastQuestId: number | null = null;

  const safeWalkTo = (x: number, y: number) => {
    if (signal.aborted || !Number.isFinite(x) || !Number.isFinite(y)) return;
    const now = Date.now();
    if (now - lastWalkAt < 250) return;
    if (lastWalkTarget && dist2d(lastWalkTarget.x, lastWalkTarget.y, x, y) < 0.35 && now - lastWalkAt < 1000) return;
    lastWalkAt = now;
    lastWalkTarget = { x, y };
    invoke("walk_to_portal", { x, y }).catch(() => {});
  };

  const safeCommand = (cmd: string) => {
    if (signal.aborted || !cmd) return;
    const now = Date.now();
    if (now - lastCmdAt < 500) return;
    lastCmdAt = now;
    invoke("send_chat_command", { command: cmd }).catch(() => {});
  };

  const emitMapIfChanged = (snap: ScriptWorldSnapshot) => {
    const map = snap.player?.mapName ?? "";
    if (map && map !== lastMap) {
      lastMap = map;
      lastWalkTarget = null;
      seenBags.clear();
      seenPortals.clear();
      lastQuestId = null;
      for (const fn of mapHandlers) {
        try { fn(map); } catch {}
      }
    }
    const px = snap.player?.x ?? 0, py = snap.player?.y ?? 0;
    if (bagHandlers.length > 0) {
      for (const e of snap.entities) {
        if (!e.isPlayer && !e.isPortal && e.bagSlots.some((id) => id > 0) && !seenBags.has(e.objectId)) {
          seenBags.add(e.objectId);
          const wrapped = wrapEntity(e, px, py);
          for (const fn of bagHandlers) { try { fn(wrapped); } catch {} }
        }
      }
    }
    if (portalHandlers.length > 0) {
      for (const e of snap.entities) {
        if (e.isPortal && !seenPortals.has(e.objectId)) {
          seenPortals.add(e.objectId);
          const wrapped = wrapEntity(e, px, py);
          for (const fn of portalHandlers) { try { fn(wrapped); } catch {} }
        }
      }
    }
    if (questHandlers.length > 0 && snap.questObjectId !== lastQuestId) {
      lastQuestId = snap.questObjectId;
      const q = snap.questObjectId != null ? snap.entities.find((x) => x.objectId === snap.questObjectId) : null;
      const wrapped = q ? wrapEntity(q, px, py) : null;
      for (const fn of questHandlers) { try { fn(wrapped); } catch {} }
    }
  };

  const Dank = {
    signal,
    self: {
      get x() { return getSnap().player?.x ?? 0; },
      get y() { return getSnap().player?.y ?? 0; },
      get hp() { return getSnap().player?.hp ?? 0; },
      get maxHp() { return getSnap().player?.maxHp ?? 0; },
      get hpPct() {
        const p = getSnap().player;
        return p && p.maxHp > 0 ? (p.hp / p.maxHp) * 100 : 100;
      },
      get mp() { return getSnap().player?.mp ?? 0; },
      get maxMp() { return getSnap().player?.maxMp ?? 0; },
      get level() { return getSnap().player?.level ?? 1; },
      get map() { return getSnap().player?.mapName ?? ""; },
      get effects() { return getSnap().player?.effects ?? 0; },
      isQuiet: () => ((getSnap().player?.effects ?? 0) & 0x0000_0002) !== 0,
      isSlowed: () => ((getSnap().player?.effects ?? 0) & 0x0000_0008) !== 0,
      isSick: () => ((getSnap().player?.effects ?? 0) & 0x0000_0010) !== 0,
      isParalyzed: () => ((getSnap().player?.effects ?? 0) & 0x0000_2000) !== 0,
      survivalBudget: () => {
        const p = getSnap().player;
        const hpPct = p && p.maxHp > 0 ? (p.hp / p.maxHp) * 100 : 100;
        const sick = ((p?.effects ?? 0) & 0x0000_0010) !== 0;
        const lowResources = hpPct < 55 || sick;
        return { hpPct, sick, lowResources, recommendedStandoff: lowResources ? 2.2 : 1.0, recommendedHitScale: lowResources ? 1.15 : 1.0 };
      },
      distanceTo: (xOrPos: number | { x: number; y: number }, y?: number) => {
        const p = getSnap().player;
        if (!p) return Infinity;
        if (typeof xOrPos === "object" && xOrPos !== null) {
          return dist2d(p.x, p.y, Number(xOrPos.x), Number(xOrPos.y));
        }
        return dist2d(p.x, p.y, Number(xOrPos), Number(y ?? 0));
      },
    },
    world: {
      map: () => getSnap().player?.mapName ?? "",
      isNexus: () => (getSnap().player?.mapName ?? "").toLowerCase() === "nexus",
      isVault: () => (getSnap().player?.mapName ?? "").toLowerCase() === "vault",
      isRealm: () => {
        const m = (getSnap().player?.mapName ?? "").toLowerCase();
        return m.includes("realm") || m === "oryx's castle";
      },
      portals: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities.filter((e) => e.isPortal).map((e) => ({ ...wrapEntity(e, px, py), playerCount: 0 }));
      },
      beacons: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities.filter((e) => !e.isPlayer && /beacon/i.test(e.name)).map((e) => wrapEntity(e, px, py));
      },
      enemies: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities.filter((e) => !e.isPlayer && !e.isPortal && e.maxHp > 0).map((e) => wrapEntity(e, px, py));
      },
      players: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities.filter((e) => e.isPlayer).map((e) => wrapEntity(e, px, py));
      },
      bags: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities
          .filter((e) => !e.isPlayer && !e.isPortal && e.bagSlots.some((id) => id > 0))
          .map((e) => wrapEntity(e, px, py));
      },
      quest: () => {
        const s = getSnap();
        if (s.questObjectId == null) return null;
        const e = s.entities.find((x) => x.objectId === s.questObjectId);
        return e ? wrapEntity(e, s.player?.x ?? 0, s.player?.y ?? 0) : null;
      },
      questBossState: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        const q = s.questObjectId != null ? s.entities.find((x) => x.objectId === s.questObjectId) : null;
        if (!q) return null;
        const hpPct = q.maxHp > 0 ? (q.hp / q.maxHp) * 100 : 100;
        const counterPresent = s.entities.some(
          (e) => (e.objectType === 0x660d || e.objectType === 0x660e) && dist2d(px, py, e.x, e.y) <= 20,
        );
        const phase = counterPresent ? "COUNTER_HOLD" : hpPct <= 30 ? "SURVIVE" : "DPS";
        return { ...wrapEntity(q, px, py), hpPct, counterPresent, phase };
      },
      isDead: (idOrObj: any) => {
        const id = typeof idOrObj === "object" && idOrObj !== null ? (idOrObj.objectId ?? idOrObj.id) : idOrObj;
        const e = getSnap().entities.find((x) => x.objectId === id);
        return !e || (e.maxHp > 0 && e.hp <= 0);
      },
    },
    nav: {
      walkTo: (xOrPos: number | { x: number; y: number }, y?: number) => {
        const tx = typeof xOrPos === "object" && xOrPos !== null ? Number(xOrPos.x) : Number(xOrPos);
        const ty = typeof xOrPos === "object" && xOrPos !== null ? Number(xOrPos.y) : Number(y ?? 0);
        safeWalkTo(tx, ty);
      },
      stop: () => {
        lastWalkTarget = null;
        invoke("clear_walk_target").catch(() => {});
      },
      follow: (name: string) => safeCommand(name ? `/follow ${name}` : "/follow"),
      stopFollow: () => safeCommand("/follow"),
      enterPortal: (nameOrId: string | number) => {
        if (signal.aborted) return false;
        const now = Date.now();
        if (now - lastEnterAt < 1200) return false;
        lastEnterAt = now;
        invoke("send_chat_command", {
          command: typeof nameOrId === "number" ? `/enterid ${nameOrId}` : `/enter ${nameOrId}`,
        }).catch(() => {});
        return true;
      },
      walkAndEnter: (portal: { objectId: number; x: number; y: number }) => {
        if (signal.aborted || !portal) return false;
        const now = Date.now();
        if (now - lastEnterAt < 1500) return false;
        lastEnterAt = now;
        invoke("walk_and_enter_portal", { objectId: portal.objectId, x: portal.x, y: portal.y }).catch(() => {});
        return true;
      },
      hopBeacon: (targetX: number, targetY: number) => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        const directDist = dist2d(px, py, targetX, targetY);
        const beacons = s.entities
          .filter((e) => !e.isPlayer && /beacon/i.test(e.name))
          .map((e) => ({ e, toTarget: dist2d(e.x, e.y, targetX, targetY), fromSelf: dist2d(px, py, e.x, e.y) }))
          .filter((b) => b.toTarget + 8 < directDist && b.fromSelf <= 24)
          .sort((a, b) => a.toTarget - b.toTarget);
        if (beacons.length === 0) return null;
        safeWalkTo(beacons[0].e.x, beacons[0].e.y);
        return wrapEntity(beacons[0].e, px, py);
      },
      tp: (name: string) => {
        if (!name || signal.aborted || Date.now() - lastTpAt < 10_000) return false;
        lastTpAt = Date.now();
        invoke("send_chat_command", { command: `/tp ${name}` }).catch(() => {});
        return true;
      },
      tpQuest: () => {
        if (signal.aborted || Date.now() - lastTpAt < 10_000) return false;
        lastTpAt = Date.now();
        invoke("send_chat_command", { command: "/pq" }).catch(() => {});
        return true;
      },
      recon: () => safeCommand("/recon"),
      connect: (server: string) => safeCommand(`/con ${server}`),
      canTp: () => Date.now() - lastTpAt >= 10_000,
    },
    config: {
      setPlugin: (plugin: string, key: string, value: any) =>
        invoke("set_plugin_setting", { plugin, key, value }).catch(() => {}),
      setDodgeMode: (mode: number | string) => {
        const modeMap: Record<string, string> = {
          off: "0", "re-plus": "1", replus: "1", "re-sim": "2", quadtree: "3",
          zdodge: "4", "re++": "5", repp: "5", pjdodge: "6", unified: "7",
        };
        const resolved = typeof mode === "string" ? (modeMap[mode.toLowerCase()] ?? mode) : String(mode);
        invoke("set_plugin_setting", { plugin: "auto-dodge", key: "autoDodgeMode", value: resolved }).catch(() => {});
      },
      setSafeWalk: (enabled: boolean) =>
        invoke("set_plugin_setting", { plugin: "safe-walk", key: "enabled", value: !!enabled }).catch(() => {}),
      setAutoFire: (enabled: boolean) =>
        invoke("set_plugin_setting", { plugin: "auto-aim", key: "autoFireEnabled", value: !!enabled }).catch(() => {}),
      values: scriptConfig?.values ?? {},
      get: <T = any>(key: string, fallback?: T): T =>
        scriptConfig && key in scriptConfig.values ? (scriptConfig.values[key] as T) : (fallback as T),
      runOrder: scriptConfig?.runOrder ?? [],
      equipment: scriptConfig?.equipment ?? [-1, -1, -1, -1],
      swapouts: scriptConfig?.swapouts ?? [-1, -1, -1, -1],
      stopBreak: scriptConfig?.stopBreak ?? null,
    },
    tactical: {
      autoScaleDodge: () => {
        const b = Dank.self.survivalBudget();
        invoke("set_plugin_setting", { plugin: "auto-dodge", key: "udodgeHitScale", value: b.recommendedHitScale }).catch(() => {});
        invoke("set_plugin_setting", { plugin: "auto-dodge", key: "udodgeEnemyStandoff", value: b.recommendedStandoff }).catch(() => {});
        return b;
      },
    },
    loot: {
      rareBags: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities
          .filter((e) => !e.isPlayer && !e.isPortal && [0x50b, 0x6be, 0x50c, 0x510, 0x50e, 0x6bc, 0x50f, 0x6bf, 0x6ac, 0x6c0].includes(e.objectType))
          .map((e) => wrapEntity(e, px, py));
      },
    },
    ui: {
      status: (msg: string) => cb.onStatus(String(msg)),
      log: (msg: string) => cb.onLog(String(msg)),
      warn: (msg: string) => cb.onLog(`[WARN] ${String(msg)}`),
      error: (msg: string) => cb.onLog(`[ERR] ${String(msg)}`),
    },
    sleep: (ms: number) => sleepAbortable(ms, signal),
    onMapChanged: (fn: (name: string) => void) => {
      mapHandlers.push(fn);
      return () => {
        const idx = mapHandlers.indexOf(fn);
        if (idx >= 0) mapHandlers.splice(idx, 1);
      };
    },
    events: {
      onMapChanged: (fn: (name: string) => void) => Dank.onMapChanged(fn),
      onBagDropped: (fn: (bag: any) => void) => {
        bagHandlers.push(fn);
        return () => { const i = bagHandlers.indexOf(fn); if (i >= 0) bagHandlers.splice(i, 1); };
      },
      onPortalSpawned: (fn: (portal: any) => void) => {
        portalHandlers.push(fn);
        return () => { const i = portalHandlers.indexOf(fn); if (i >= 0) portalHandlers.splice(i, 1); };
      },
      onQuestChanged: (fn: (quest: any) => void) => {
        questHandlers.push(fn);
        return () => { const i = questHandlers.indexOf(fn); if (i >= 0) questHandlers.splice(i, 1); };
      },
    },
  };

  // Backwards-compatible @realmengine/sdk adapter backed by Dank
  const RealmEngine = {
    self: {
      getX: () => Dank.self.x,
      getY: () => Dank.self.y,
      getHP: () => Dank.self.hp,
      getMaxHP: () => Dank.self.maxHp,
      getMP: () => Dank.self.mp,
      getLevel: () => Dank.self.level,
      distanceTo: Dank.self.distanceTo,
    },
    world: {
      getName: Dank.world.map,
      getSize: () => ({ width: 512, height: 512 }),
      isNexus: Dank.world.isNexus,
      isRealm: Dank.world.isRealm,
      objects: {
        getAll: () => {
          const s = getSnap();
          const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
          return s.entities.map((e) => wrapEntity(e, px, py));
        },
        getById: (id: number) => {
          const s = getSnap();
          const e = s.entities.find((x) => x.objectId === id);
          return e ? wrapEntity(e, s.player?.x ?? 0, s.player?.y ?? 0) : null;
        },
        getOpenPortals: Dank.world.portals,
        getBeacons: Dank.world.beacons,
        getQuestTargetId: () => getSnap().questObjectId ?? null,
        getQuestObject: Dank.world.quest,
        getTypeName: (typeId: number) => `0x${Number(typeId || 0).toString(16)}`,
        isDead: Dank.world.isDead,
      },
      tiles: { getAll: () => [], getNearby: () => [] },
    },
    enemies: { getAll: Dank.world.enemies },
    players: { getAll: Dank.world.players },
    dodge: {
      navigateToPosition: Dank.nav.walkTo,
      clearWaypoint: Dank.nav.stop,
      onNavigationStatus: (fn: (s: any) => void) => {
        navHandlers.push(fn);
        return () => {
          const idx = navHandlers.indexOf(fn);
          if (idx >= 0) navHandlers.splice(idx, 1);
        };
      },
      setMode: Dank.config.setDodgeMode,
      setSafeWalk: Dank.config.setSafeWalk,
      setAutopilot: (on: boolean) => Dank.config.setPlugin("auto-dodge", "udodgeAutopilot", !!on),
      lockEnemy: () => {},
      clearEnemyLock: () => {},
      setLockFollow: (on: boolean) => Dank.config.setPlugin("auto-dodge", "udodgeLockFollow", !!on),
    },
    combat: {
      setAutoFire: Dank.config.setAutoFire,
      aimAt: () => {},
      stopAiming: () => {},
      setKillAura: () => {},
    },
    walking: {
      canTeleport: Dank.nav.canTp,
      teleportCooldownRemainingMs: () => Math.max(0, 10_000 - (Date.now() - lastTpAt)),
      teleportToPlayer: Dank.nav.tp,
      teleportToBeacon: (b: any) => {
        if (!b) return false;
        Dank.nav.walkTo(Number(b.x), Number(b.y));
        return true;
      },
    },
    loot: {
      getBags: Dank.world.bags,
      getNearbyBags: (r = 24) => Dank.world.bags().filter((b) => b.distance <= r),
      getEquipmentSlot: () => -1,
      isEquipmentUpgrade: () => false,
      isST: () => false,
      isUT: () => false,
      isUsefulStatPot: () => false,
      pickup: () => false,
      pickupId: () => false,
      equipFromBag: () => false,
      useFromBag: () => false,
    },
    inventory: { getAll: () => [], swapSlots: () => false, useItem: () => false },
    chat: { send: safeCommand },
    events: { onMapChanged: Dank.onMapChanged },
    ui: { status: Dank.ui.status },
    log: { info: Dank.ui.log, warn: Dank.ui.warn, error: Dank.ui.error },
    config: Dank.config,
    dank: Dank,
  };

  return { Dank, RealmEngine, _emitTickHooks: emitMapIfChanged };
}

function resolveRelPath(baseRel: string, relImport: string): string {
  const baseParts = baseRel.replace(/\\/g, "/").split("/");
  baseParts.pop();
  for (const part of relImport.replace(/\\/g, "/").split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") baseParts.pop();
    else baseParts.push(part);
  }
  return baseParts.join("/");
}

async function loadModuleTree(
  relPath: string,
  scriptsDir: string | null,
  Dank: any,
  RealmEngine: any,
  cache: Map<string, any>,
  overrideSource?: string,
): Promise<any> {
  const norm = relPath.replace(/\\/g, "/");
  if (!overrideSource && cache.has(norm)) return cache.get(norm);

  const source = overrideSource ?? (await invoke<string>("read_local_script", { name: norm, dir: scriptsDir }));
  const importDecls: Array<{ binding: string; spec: string }> = [];

  let transformed = source
    .replace(/import\s+\{([^}]+)\}\s+from\s+['"]@dankrealm\/sdk['"];?/g, "const {$1} = __DANK_SDK__;")
    .replace(/import\s+\{([^}]+)\}\s+from\s+['"]@realmengine\/sdk['"];?/g, "const {$1} = __RE_SDK__;")
    .replace(/import\s+([A-Za-z_$][\w$]*)\s+from\s+['"](\.[^'"]+)['"];?/g, (_m, binding, spec) => {
      importDecls.push({ binding, spec });
      return `const ${binding} = __IMPORTS__[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+default\s+(?:async\s+)?class\s+([A-Za-z_$][\w$]*)/g, "class $1")
    .replace(/export\s+default\s+(async\s+)?function\s+([A-Za-z_$][\w$]*)/g, "$1function $2")
    .replace(/export\s+default\s+/g, "__EXPORTS__.default = ");

  const defaultNamedMatch = source.match(/export\s+default\s+(?:async\s+)?(?:class|function)\s+([A-Za-z_$][\w$]*)/);
  if (defaultNamedMatch) {
    transformed += `\n__EXPORTS__.default = ${defaultNamedMatch[1]};`;
  }
  transformed = transformed.replace(/export\s+(const|let|var|function|class)\s+([A-Za-z_$][\w$]*)/g, "$1 $2; __EXPORTS__.$2 = $2;");

  const importsObj: Record<string, any> = {};
  for (const dep of importDecls) {
    const depPath = resolveRelPath(norm, dep.spec);
    const depExports = await loadModuleTree(depPath, scriptsDir, Dank, RealmEngine, cache);
    importsObj[dep.spec] = depExports.default ?? depExports;
  }

  const exportsObj: Record<string, any> = {};
  const fn = new Function("__DANK_SDK__", "__RE_SDK__", "__IMPORTS__", "__EXPORTS__", transformed);
  fn({ Dank }, { RealmEngine }, importsObj, exportsObj);
  cache.set(norm, exportsObj);
  return exportsObj;
}

export async function runDankScript(
  entryPath: string,
  scriptsDir: string | null,
  signal: AbortSignal,
  cb: ScriptRunCallbacks,
  safety: ScriptSafetyConfig = DEFAULT_SCRIPT_SAFETY,
  inlineContent?: string,
  scriptConfig?: ScriptConfigState,
): Promise<void> {
  const sb = scriptConfig?.stopBreak;
  const effSafety: ScriptSafetyConfig = sb
    ? {
        guardHpPct: sb.stopOnLowHp ? sb.lowHpPct : 0,
        stopOnNexus: sb.stopOnNexus,
        enforceSafeWalk: Boolean(scriptConfig?.values?.enforceSafeWalk ?? safety.enforceSafeWalk),
      }
    : safety;
  const startedAtMs = Date.now();
  await invoke("set_script_active", { active: true }).catch(() => {});
  cb.onLog(
    `[guards] lowHpStop=${effSafety.guardHpPct}% stopOnNexus=${effSafety.stopOnNexus} enforceSafeWalk=${effSafety.enforceSafeWalk}`
  );
  if (effSafety.enforceSafeWalk) {
    invoke("set_plugin_setting", { plugin: "safe-walk", key: "enabled", value: true }).catch(() => {});
  }

  let snap: ScriptWorldSnapshot = { dllConnected: false, player: null, questObjectId: null, entities: [] };
  let wasOutsideNexus = false;

  const checkSafetyGuards = (): string | null => {
    if (sb?.stopAfterEnabled && sb.stopAfterUnit === "Minutes" && sb.stopAfterAmount > 0) {
      const elapsedMin = (Date.now() - startedAtMs) / 60000;
      if (elapsedMin >= sb.stopAfterAmount) {
        return `Stop Condition: Reached ${sb.stopAfterAmount} minute(s) — halting script.`;
      }
    }
    const p = snap.player;
    if (!p) return null;
    const isNexus = p.mapName.toLowerCase() === "nexus";
    if (!isNexus && p.mapName) wasOutsideNexus = true;
    if (effSafety.stopOnNexus && wasOutsideNexus && isNexus) {
      return `Safety Guard: Returned to Nexus — halting script.`;
    }
    if (effSafety.guardHpPct > 0 && p.maxHp > 0 && !isNexus) {
      const pct = (p.hp / p.maxHp) * 100;
      if (pct < effSafety.guardHpPct) {
        return `Safety Guard: HP ${pct.toFixed(0)}% < ${effSafety.guardHpPct}% — halting script.`;
      }
    }
    return null;
  };

  const refreshSnap = async () => {
    try {
      snap = await invoke<ScriptWorldSnapshot>("get_script_snapshot");
    } catch {}
    return snap;
  };

  const { Dank, RealmEngine, _emitTickHooks } = createDankRuntime(() => snap, cb, signal, scriptConfig);

  try {
    await refreshSnap();
    const isJs = /\.(mjs|js)$/i.test(entryPath);

    if (!isJs) {
      const txt = inlineContent ?? (await invoke<string>("read_local_script", { name: entryPath, dir: scriptsDir }));
      const rawLines = txt.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("//") && !l.startsWith("#"));
      cb.onLog(`Running ${entryPath} (${rawLines.length} commands)`);
      for (const line of rawLines) {
        if (signal.aborted) break;
        await refreshSnap();
        const guardMsg = checkSafetyGuards();
        if (guardMsg) { cb.onLog(guardMsg); cb.onStatus(guardMsg); break; }

        const lower = line.toLowerCase();
        if (line.startsWith("/")) {
          cb.onLog(`> ${line}`);
          await invoke("send_chat_command", { command: line }).catch(() => {});
        } else if (lower.startsWith("walk ")) {
          const [, sx, sy] = line.split(/\s+/);
          const x = Number(sx), y = Number(sy);
          if (Number.isFinite(x) && Number.isFinite(y)) {
            cb.onLog(`Walk A* -> (${x}, ${y})`);
            await invoke("walk_to_portal", { x, y }).catch(() => {});
          }
        } else if (lower.startsWith("wait_arrive ")) {
          const [, sx, sy, st] = line.split(/\s+/);
          const x = Number(sx), y = Number(sy), timeoutMs = Number(st) || 15000;
          const deadline = Date.now() + timeoutMs;
          cb.onLog(`Waiting for arrival near (${x}, ${y})...`);
          while (!signal.aborted && Date.now() < deadline) {
            await refreshSnap();
            const g = checkSafetyGuards();
            if (g) { cb.onLog(g); cb.onStatus(g); return; }
            if (snap.player && dist2d(snap.player.x, snap.player.y, x, y) <= 1.2) {
              cb.onLog(`Arrived at (${x}, ${y})`);
              break;
            }
            await sleepAbortable(150, signal);
          }
        } else if (lower.startsWith("wait ")) {
          await sleepAbortable(Number(line.split(/\s+/)[1]) || 500, signal);
        } else if (lower.startsWith("follow ")) {
          await invoke("send_chat_command", { command: `/follow ${line.slice(7).trim()}` }).catch(() => {});
        } else if (lower === "stopfollow" || lower === "stop") {
          await invoke("clear_walk_target").catch(() => {});
          await invoke("send_chat_command", { command: "/follow" }).catch(() => {});
        } else if (lower.startsWith("log ")) {
          cb.onLog(line.slice(4));
        }
      }
      return;
    }

    const cache = new Map<string, any>();
    const mod = await loadModuleTree(entryPath, scriptsDir, Dank, RealmEngine, cache, inlineContent);
    const Entry = mod.default;

    if (typeof Entry === "function" && Entry.prototype && (typeof Entry.prototype.onLoop === "function" || typeof Entry.prototype.onTick === "function")) {
      const instance = new Entry();
      const tickFn = typeof instance.onLoop === "function" ? instance.onLoop.bind(instance) : instance.onTick.bind(instance);
      cb.onLog(`Started ${entryPath}`);
      if (typeof instance.onStart === "function") {
        await instance.onStart(Dank);
      }
      while (!signal.aborted) {
        await refreshSnap();
        const guardMsg = checkSafetyGuards();
        if (guardMsg) { cb.onLog(guardMsg); cb.onStatus(guardMsg); break; }
        _emitTickHooks(snap);
        let nextDelay = 100;
        try {
          const res = await tickFn(Dank, snap);
          if (res === false) break;
          if (typeof res === "number" && res > 0) nextDelay = Math.max(50, res);
        } catch (err: any) {
          cb.onLog(`[ERR] tick: ${err?.message ?? err}`);
          break;
        }
        await sleepAbortable(nextDelay, signal);
      }
      if (typeof instance.onStop === "function") {
        try { await instance.onStop(Dank); } catch {}
      }
    } else if (typeof Entry === "function") {
      cb.onLog(`Running ${entryPath}()`);
      await Entry(Dank, signal);
    } else {
      cb.onLog(`Loaded ${entryPath} (export a default function(Dank) or class with onLoop(Dank))`);
    }
  } catch (err: any) {
    cb.onLog(`[ERR] ${err?.message ?? err}`);
  } finally {
    await invoke("clear_walk_target").catch(() => {});
    await invoke("set_script_active", { active: false }).catch(() => {});
    cb.onDone();
  }
}
