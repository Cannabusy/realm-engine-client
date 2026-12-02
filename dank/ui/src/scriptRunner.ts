import { invoke } from "@tauri-apps/api/core";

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
}

export interface ScriptWorldSnapshot {
  dllConnected: boolean;
  player: ScriptPlayerInfo | null;
  questObjectId: number | null;
  entities: ScriptEntityInfo[];
}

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

/**
 * Create a lightweight RealmEngine SDK shim wired directly to DankRealm's
 * Rust proxy snapshot + DLL A* pathfinder + chat/feature bridge.
 */
export function createRealmEngineShim(
  getSnap: () => ScriptWorldSnapshot,
  cb: ScriptRunCallbacks,
  signal: AbortSignal,
) {
  let lastMap = "";
  let lastTpAt = 0;
  const mapHandlers: Array<(name: string) => void> = [];
  const navHandlers: Array<(status: any) => void> = [];

  const emitMapIfChanged = (snap: ScriptWorldSnapshot) => {
    const map = snap.player?.mapName ?? "";
    if (map && map !== lastMap) {
      lastMap = map;
      for (const fn of mapHandlers) {
        try { fn(map); } catch {}
      }
    }
  };

  const RealmEngine = {
    self: {
      getX: () => getSnap().player?.x ?? 0,
      getY: () => getSnap().player?.y ?? 0,
      getHP: () => getSnap().player?.hp ?? 0,
      getMaxHP: () => getSnap().player?.maxHp ?? 0,
      getMP: () => getSnap().player?.mp ?? 0,
      getLevel: () => getSnap().player?.level ?? 1,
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
      getName: () => getSnap().player?.mapName ?? "",
      getSize: () => ({ width: 512, height: 512 }),
      isNexus: () => (getSnap().player?.mapName ?? "").toLowerCase() === "nexus",
      isRealm: () => {
        const m = (getSnap().player?.mapName ?? "").toLowerCase();
        return m.includes("realm") || m === "oryx's castle";
      },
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
        getOpenPortals: () => {
          const s = getSnap();
          const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
          return s.entities.filter((e) => e.isPortal).map((e) => ({ ...wrapEntity(e, px, py), playerCount: 0 }));
        },
        getBeacons: () => {
          const s = getSnap();
          const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
          return s.entities
            .filter((e) => !e.isPlayer && /beacon/i.test(e.name))
            .map((e) => wrapEntity(e, px, py));
        },
        getQuestTargetId: () => getSnap().questObjectId ?? null,
        getQuestObject: () => {
          const s = getSnap();
          if (s.questObjectId == null) return null;
          const e = s.entities.find((x) => x.objectId === s.questObjectId);
          return e ? wrapEntity(e, s.player?.x ?? 0, s.player?.y ?? 0) : null;
        },
        getTypeName: (typeId: number) => `0x${Number(typeId || 0).toString(16)}`,
        isDead: (obj: any) => {
          if (!obj) return true;
          const e = getSnap().entities.find((x) => x.objectId === (obj.objectId ?? obj.id));
          return !e || (e.maxHp > 0 && e.hp <= 0);
        },
      },
      tiles: {
        getAll: () => [],
        getNearby: () => [],
      },
    },
    enemies: {
      getAll: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities
          .filter((e) => !e.isPlayer && !e.isPortal && e.maxHp > 0)
          .map((e) => wrapEntity(e, px, py));
      },
    },
    players: {
      getAll: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities.filter((e) => e.isPlayer).map((e) => wrapEntity(e, px, py));
      },
    },
    dodge: {
      navigateToPosition: (xOrPos: number | { x: number; y: number }, y?: number) => {
        if (signal.aborted) return;
        const tx = typeof xOrPos === "object" && xOrPos !== null ? Number(xOrPos.x) : Number(xOrPos);
        const ty = typeof xOrPos === "object" && xOrPos !== null ? Number(xOrPos.y) : Number(y ?? 0);
        if (Number.isFinite(tx) && Number.isFinite(ty)) {
          invoke("walk_to_portal", { x: tx, y: ty }).catch(() => {});
        }
      },
      clearWaypoint: () => {
        invoke("clear_walk_target").catch(() => {});
      },
      onNavigationStatus: (fn: (s: any) => void) => {
        navHandlers.push(fn);
        return () => {
          const idx = navHandlers.indexOf(fn);
          if (idx >= 0) navHandlers.splice(idx, 1);
        };
      },
      setMode: (mode: number | string) => {
        const modeMap: Record<string, string> = {
          off: "0", "re-plus": "1", replus: "1", "re-sim": "2", quadtree: "3",
          zdodge: "4", "re++": "5", repp: "5", pjdodge: "6", unified: "7",
        };
        const resolved = typeof mode === "string" ? (modeMap[mode.toLowerCase()] ?? mode) : String(mode);
        invoke("set_plugin_setting", { plugin: "auto-dodge", key: "autoDodgeMode", value: resolved }).catch(() => {});
      },
      setSafeWalk: (enabled: boolean) => {
        invoke("set_plugin_setting", { plugin: "safe-walk", key: "enabled", value: !!enabled }).catch(() => {});
      },
      setAutopilot: (enabled: boolean) => {
        invoke("set_plugin_setting", { plugin: "auto-dodge", key: "udodgeAutopilot", value: !!enabled }).catch(() => {});
      },
      lockEnemy: (_id: number) => {},
      clearEnemyLock: () => {},
      setLockFollow: (enabled: boolean) => {
        invoke("set_plugin_setting", { plugin: "auto-dodge", key: "udodgeLockFollow", value: !!enabled }).catch(() => {});
      },
    },
    combat: {
      setAutoFire: (enabled: boolean) => {
        invoke("set_plugin_setting", { plugin: "auto-aim", key: "autoFireEnabled", value: !!enabled }).catch(() => {});
      },
      aimAt: () => {},
      stopAiming: () => {},
      setKillAura: () => {},
    },
    walking: {
      canTeleport: () => Date.now() - lastTpAt >= 10_000,
      teleportCooldownRemainingMs: () => Math.max(0, 10_000 - (Date.now() - lastTpAt)),
      teleportToPlayer: (name: string) => {
        if (!name || signal.aborted) return false;
        lastTpAt = Date.now();
        invoke("send_chat_command", { command: `/tp ${name}` }).catch(() => {});
        return true;
      },
      teleportToBeacon: (beacon: any) => {
        if (!beacon || signal.aborted) return false;
        invoke("walk_to_portal", { x: Number(beacon.x), y: Number(beacon.y) }).catch(() => {});
        return true;
      },
    },
    loot: {
      getBags: () => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities
          .filter((e) => !e.isPlayer && !e.isPortal && e.bagSlots.some((id) => id > 0))
          .map((e) => wrapEntity(e, px, py));
      },
      getNearbyBags: (radius = 24) => {
        const s = getSnap();
        const px = s.player?.x ?? 0, py = s.player?.y ?? 0;
        return s.entities
          .filter((e) => !e.isPlayer && !e.isPortal && e.bagSlots.some((id) => id > 0) && dist2d(px, py, e.x, e.y) <= radius)
          .map((e) => wrapEntity(e, px, py));
      },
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
    inventory: {
      getAll: () => [],
      swapSlots: () => false,
      useItem: () => false,
    },
    chat: {
      send: (cmd: string) => {
        if (!signal.aborted && cmd) invoke("send_chat_command", { command: String(cmd) }).catch(() => {});
      },
    },
    events: {
      onMapChanged: (fn: (name: string) => void) => {
        mapHandlers.push(fn);
        return () => {
          const idx = mapHandlers.indexOf(fn);
          if (idx >= 0) mapHandlers.splice(idx, 1);
        };
      },
    },
    ui: {
      status: (msg: string) => cb.onStatus(String(msg)),
    },
    log: {
      info: (msg: string) => cb.onLog(String(msg)),
      warn: (msg: string) => cb.onLog(`[WARN] ${String(msg)}`),
      error: (msg: string) => cb.onLog(`[ERR] ${String(msg)}`),
    },
    // DankRealm convenience extensions
    dank: {
      walkTo: (x: number, y: number) => invoke("walk_to_portal", { x: Number(x), y: Number(y) }),
      stopWalk: () => invoke("clear_walk_target"),
      command: (cmd: string) => invoke("send_chat_command", { command: String(cmd) }),
      follow: (name: string) => invoke("send_chat_command", { command: name ? `/follow ${name}` : "/follow" }),
      enterPortal: (nameOrId: string | number) =>
        invoke("send_chat_command", {
          command: typeof nameOrId === "number" ? `/enterid ${nameOrId}` : `/enter ${nameOrId}`,
        }),
      setSetting: (plugin: string, key: string, value: any) =>
        invoke("set_plugin_setting", { plugin, key, value }),
      sleep: (ms: number) => sleepAbortable(ms, signal),
    },
    _emitTickHooks: emitMapIfChanged,
  };

  return RealmEngine;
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

/**
 * Recursively bundle relative ES module imports in a `.mjs` / `.js` script
 * into executable CommonJS-like module factories in browser scope.
 */
async function loadModuleTree(
  relPath: string,
  scriptsDir: string | null,
  RealmEngine: any,
  cache: Map<string, any>,
): Promise<any> {
  const norm = relPath.replace(/\\/g, "/");
  if (cache.has(norm)) return cache.get(norm);

  const source = await invoke<string>("read_local_script", { name: norm, dir: scriptsDir });
  const importDecls: Array<{ binding: string; spec: string }> = [];

  let transformed = source
    .replace(/import\s+\{([^}]+)\}\s+from\s+['"]@realmengine\/sdk['"];?/g, "const {$1} = __SDK__;")
    .replace(/import\s+([A-Za-z_$][\w$]*)\s+from\s+['"](\.[^'"]+)['"];?/g, (_m, binding, spec) => {
      importDecls.push({ binding, spec });
      return `const ${binding} = __IMPORTS__[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+default\s+class\s+([A-Za-z_$][\w$]*)/g, "class $1")
    .replace(/export\s+default\s+function\s+([A-Za-z_$][\w$]*)/g, "function $1")
    .replace(/export\s+default\s+/g, "__EXPORTS__.default = ");

  // If `export default class Foo` was rewritten, bind `__EXPORTS__.default = Foo`
  const defaultClassMatch = source.match(/export\s+default\s+(?:class|function)\s+([A-Za-z_$][\w$]*)/);
  if (defaultClassMatch) {
    transformed += `\n__EXPORTS__.default = ${defaultClassMatch[1]};`;
  }
  transformed = transformed.replace(/export\s+(const|let|var|function|class)\s+([A-Za-z_$][\w$]*)/g, "$1 $2; __EXPORTS__.$2 = $2;");

  const importsObj: Record<string, any> = {};
  for (const dep of importDecls) {
    const depPath = resolveRelPath(norm, dep.spec);
    const depExports = await loadModuleTree(depPath, scriptsDir, RealmEngine, cache);
    importsObj[dep.spec] = depExports.default ?? depExports;
  }

  const exportsObj: Record<string, any> = {};
  const fn = new Function("__SDK__", "__IMPORTS__", "__EXPORTS__", transformed);
  fn({ RealmEngine }, importsObj, exportsObj);
  cache.set(norm, exportsObj);
  return exportsObj;
}

export async function runDankScript(
  entryPath: string,
  scriptsDir: string | null,
  signal: AbortSignal,
  cb: ScriptRunCallbacks,
): Promise<void> {
  await invoke("set_script_active", { active: true }).catch(() => {});
  let snap: ScriptWorldSnapshot = { dllConnected: false, player: null, questObjectId: null, entities: [] };
  const refreshSnap = async () => {
    try {
      snap = await invoke<ScriptWorldSnapshot>("get_script_snapshot");
    } catch {}
    return snap;
  };

  const RealmEngine = createRealmEngineShim(() => snap, cb, signal);

  try {
    await refreshSnap();
    const isJs = /\.(mjs|js)$/i.test(entryPath);

    if (!isJs) {
      const txt = await invoke<string>("read_local_script", { name: entryPath, dir: scriptsDir });
      const rawLines = txt.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("//") && !l.startsWith("#"));
      cb.onLog(`Running ${entryPath} (${rawLines.length} commands)`);
      for (const line of rawLines) {
        if (signal.aborted) break;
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
            if (snap.player && dist2d(snap.player.x, snap.player.y, x, y) <= 1.2) {
              cb.onLog(`Arrived at (${x}, ${y})`);
              break;
            }
            await sleepAbortable(150, signal);
          }
        } else if (lower.startsWith("wait ")) {
          const ms = Number(line.split(/\s+/)[1]) || 500;
          await sleepAbortable(ms, signal);
        } else if (lower.startsWith("follow ")) {
          const name = line.slice(7).trim();
          await invoke("send_chat_command", { command: `/follow ${name}` }).catch(() => {});
        } else if (lower === "stopfollow" || lower === "stop") {
          await invoke("clear_walk_target").catch(() => {});
          await invoke("send_chat_command", { command: "/follow" }).catch(() => {});
        } else if (lower.startsWith("log ")) {
          cb.onLog(line.slice(4));
        }
      }
      return;
    }

    // JS / .mjs @realmengine/sdk module execution
    const cache = new Map<string, any>();
    const mod = await loadModuleTree(entryPath, scriptsDir, RealmEngine, cache);
    const Entry = mod.default;

    if (typeof Entry === "function" && Entry.prototype && (typeof Entry.prototype.onLoop === "function" || typeof Entry.prototype.onTick === "function")) {
      const instance = new Entry();
      const tickFn = typeof instance.onLoop === "function" ? instance.onLoop.bind(instance) : instance.onTick.bind(instance);
      cb.onLog(`Started ${entryPath}`);
      if (typeof instance.onStart === "function") {
        await instance.onStart();
      }
      while (!signal.aborted) {
        await refreshSnap();
        RealmEngine._emitTickHooks(snap);
        let nextDelay = 100;
        try {
          const res = await tickFn(snap);
          if (res === false) break;
          if (typeof res === "number" && res > 0) nextDelay = Math.max(50, res);
        } catch (err: any) {
          cb.onLog(`[ERR] tick: ${err?.message ?? err}`);
          break;
        }
        await sleepAbortable(nextDelay, signal);
      }
      if (typeof instance.onStop === "function") {
        try { await instance.onStop(); } catch {}
      }
    } else if (typeof Entry === "function") {
      cb.onLog(`Running ${entryPath}()`);
      await Entry(RealmEngine, signal);
    } else {
      cb.onLog(`Loaded ${entryPath} (no default class or function exported)`);
    }
  } catch (err: any) {
    cb.onLog(`[ERR] ${err?.message ?? err}`);
  } finally {
    await invoke("clear_walk_target").catch(() => {});
    await invoke("set_script_active", { active: false }).catch(() => {});
    cb.onDone();
  }
}
