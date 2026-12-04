import { memo, useState, useEffect, useCallback, useMemo, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

/* ═══════════════════════════════════════════════════════════════════════════
   TYPES
   ═══════════════════════════════════════════════════════════════════════════ */

// Player data — the DLL sends a MINIMAL set via IPC:
//   {"type":"player","alive":true,"hp":682,"maxHp":725,"def":42,"posX":129.7,"posY":123.4}
// Full data (name, class, equipment, etc.) comes from the proxy packet parser (Phase 3).
// All fields optional to handle both sources.
interface PlayerData {
  alive?: boolean;
  name?: string;
  className?: string;
  level?: number;
  hp?: number;
  maxHp?: number;
  mp?: number;
  maxMp?: number;
  atk?: number;
  def?: number;
  spd?: number;
  dex?: number;
  vit?: number;
  wis?: number;
  maxHpBoost?: number;
  maxMpBoost?: number;
  atkBoost?: number;
  defBoost?: number;
  spdBoost?: number;
  dexBoost?: number;
  vitBoost?: number;
  wisBoost?: number;
  skin?: number;
  fame?: number;
  stars?: number;
  guild?: string;
  map?: string;
  x?: number;
  y?: number;
  posX?: number;
  posY?: number;
  server?: string;
  gameId?: number;
  objectId?: number;
  objectType?: number;
  equipment?: number[];
  inventory?: number[];
  quickSlots?: [number, number][];
}

interface AccountInfo {
  id: string;
  label: string;
  email?: string;
  method: string;
  server?: string;
  lastPlayed?: string;
  fame?: number;
}

interface GameUpdaterState {
  status: string;
  build: string;
  lastChecked: string;
  lastUpdated: string;
}

/** Proxy-parsed player state from the Rust backend (packet_parser::ProxyPlayer). */
interface ProxyPlayer {
  objectId: number;
  charId: number;
  name: string;
  className: string;
  level: number;
  hp: number;
  maxHp: number;
  mp: number;
  maxMp: number;
  atk: number;
  def: number;
  spd: number;
  dex: number;
  vit: number;
  wis: number;
  maxHpBoost?: number;
  maxMpBoost?: number;
  atkBoost?: number;
  defBoost?: number;
  spdBoost?: number;
  dexBoost?: number;
  vitBoost?: number;
  wisBoost?: number;
  fame: number;
  stars: number;
  guild: string;
  mapName: string;
  x: number;
  y: number;
  equipment: number[];
  inventory: number[];
  hasBackpack: boolean;
  backpackTier: number;
  backpack: number[];
  quickSlots?: [number, number][];
  skin: number;
  alive: boolean;
  objectType: number;
  server: string;
}

/** Game data loaded from game-data.json — item ID→[name, spriteX, spriteY, tier] and class type→name. */
interface GameData {
  items: Record<string, [string, number, number, number]>;
  classes: Record<string, string>;
  classSpriteIndex?: Record<string, number>;
  skins?: Record<string, [string, number, boolean, string, number]>;
}

function renderCharSprite(
  gameData: GameData | null,
  skinId?: number,
  objectType?: number,
  sizePx = 40,
) {
  const skinEntry =
    (skinId ? gameData?.skins?.[String(skinId)] : undefined) ??
    (objectType ? gameData?.skins?.[String(objectType)] : undefined);
  if (skinEntry) {
    const [, idx, is16, sheet] = skinEntry;
    const tile = is16 ? 16 : 8;
    const rowH = tile * 3;
    const sheetW = tile * 7;
    const scale = sizePx / tile;
    return (
      <div
        style={{
          width: sizePx,
          height: sizePx,
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
          overflow: "hidden",
          flexShrink: 0,
        }}
      >
        <div
          style={{
            width: tile,
            height: tile,
            backgroundImage: `url(/skins/${sheet}.png)`,
            backgroundPosition: `0px -${idx * rowH}px`,
            backgroundSize: `${sheetW}px auto`,
            imageRendering: "pixelated",
            transform: `scale(${scale})`,
            transformOrigin: "center",
          }}
        />
      </div>
    );
  }
  const idx =
    (skinId ? gameData?.classSpriteIndex?.[String(skinId)] : undefined) ??
    (objectType ? gameData?.classSpriteIndex?.[String(objectType)] : undefined);
  if (idx !== undefined) {
    return (
      <div
        className="char-sprite"
        style={{
          backgroundImage: "url(/skins/players.png)",
          backgroundPosition: `0px -${idx * 24}px`,
          transform: `scale(${sizePx / 8})`,
        }}
      />
    );
  }
  return null;
}

interface AppStatus {
  gameRunning: boolean;
  gamePid?: number;
  dllInjected: boolean;
  dllConnected: boolean;
  gameDir?: string;
  playerData?: PlayerData;
  proxyPlayer?: ProxyPlayer;
  unresolvedClasses?: string[];
  hotkeyEvents?: Array<{ pluginId?: string; action?: string; value?: boolean }>;
  metadataStatus: "loading" | "available" | "unavailable" | "resolved";
  pluginsStatus: "loading" | "loaded" | "failed";
}

type TabId = "home" | "plugins" | "accounts" | "scripts" | "settings";

/* ═══════════════════════════════════════════════════════════════════════════
   DEFAULT STATE
   ═══════════════════════════════════════════════════════════════════════════ */

const DEFAULT_STATUS: AppStatus = {
  gameRunning: false,
  dllInjected: false,
  dllConnected: false,
  metadataStatus: "loading",
  pluginsStatus: "loading",
};

const DEFAULT_UPDATER: GameUpdaterState = {
  status: "Checking for updates…",
  build: "--",
  lastChecked: "never",
  lastUpdated: "--",
};

/* ═══════════════════════════════════════════════════════════════════════════
   HELPERS — item lookup, map name formatting, game version check
   ═══════════════════════════════════════════════════════════════════════════ */

/** Look up an item from game data. Returns [name, spriteX, spriteY, tier] or null. */
function itemLookup(gameData: GameData | null, id: number): [string, number, number, number] | null {
  if (id <= 0 || !gameData) return null;
  return gameData.items[String(id)] ?? null;
}

/** Resolve an item ID to its display name. */
function itemName(gameData: GameData | null, id: number): string {
  if (id <= 0) return "";
  const entry = itemLookup(gameData, id);
  return entry ? entry[0] : `0x${id.toString(16)}`;
}

/** Resolve class object type to name from game data, falling back to Rust parser's className. */
function resolveClassName(gameData: GameData | null, objectType: number, fallback: string): string {
  if (gameData && objectType > 0) {
    const name = gameData.classes[String(objectType)];
    if (name) return name;
  }
  return fallback || "Unknown";
}

/** Render an inventory/equipment slot with sprite icon and name. */
function ItemSlot({ id, gameData, label, slotNum, badge, titleOverride }: { id: number; gameData: GameData | null; label?: string; slotNum?: number; badge?: string; titleOverride?: string }) {
  const entry = itemLookup(gameData, id);
  const name = titleOverride || (entry ? entry[0] : (id > 0 ? `0x${id.toString(16)}` : ""));

  return (
    <div className="equip-slot" style={{ position: "relative" }} title={label ? `${label}: ${name}` : name}>
      {entry ? (
        <div
          className="slot-icon"
          style={{
            backgroundImage: "url(/renders.png)",
            backgroundPosition: `-${entry[1]}px -${entry[2]}px`,
          }}
        />
      ) : id > 0 ? (
        <span className="slot-name">{name}</span>
      ) : slotNum !== undefined ? (
        <span style={{ fontSize: 12, fontWeight: 700, color: "rgba(255,255,255,0.14)", userSelect: "none", pointerEvents: "none" }}>
          {slotNum}
        </span>
      ) : null}
      {badge && (
        <span
          style={{
            position: "absolute",
            right: 2,
            bottom: 1,
            fontSize: 10,
            fontWeight: 800,
            color: "#fde047",
            textShadow: "0 1px 2px #000, 0 0 3px #000",
            lineHeight: 1,
            pointerEvents: "none",
          }}
        >
          {badge}
        </span>
      )}
    </div>
  );
}

/** Format map names — strip RotMG {s.xxx} template keys to human readable. */
function formatMapName(raw: string): string {
  if (!raw) return "--";
  // {s.nexus} → Nexus, {s.vault} → Vault, etc.
  const match = raw.match(/^\{s\.(.+)\}$/);
  if (match) {
    return match[1]
      .split(/[._-]/)
      .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
      .join(" ");
  }
  return raw;
}

/** Check game version via Rust backend command. */
async function fetchGameBuild(): Promise<{ buildId: string; lastUpdated: string }> {
  try {
    const result = await invoke<any>("check_game_version");
    if (typeof result === "object" && result.version) {
      const updated = result.lastModifiedMs
        ? new Date(result.lastModifiedMs).toLocaleString()
        : "--";
      return { buildId: result.version, lastUpdated: updated };
    }
    return { buildId: String(result), lastUpdated: "--" };
  } catch {
    return { buildId: "--", lastUpdated: "--" };
  }
}

/* ═══════════════════════════════════════════════════════════════════════════
   PLUGIN DATA — imported from plugins.ts (ported from Electron client)
   ═══════════════════════════════════════════════════════════════════════════ */

import { PLUGIN_DEFINITIONS, CATEGORIES, GUIDED_PLUGIN_IDS, EXPERT_PLUGIN_IDS, type PluginDef, type PluginSetting } from "./plugins";
import { runDankScript, DEFAULT_SCRIPT_SAFETY, type ScriptSafetyConfig } from "./scriptRunner";
import {
  resolveScriptCapabilities,
  resolveScriptTabs,
  buildDefaultScriptConfig,
  loadScriptConfig,
  saveScriptConfig,
  ROTMG_RUN_TASKS,
  DEFAULT_STOP_BREAK,
  type ScriptConfigState,
  type ScriptConfigTabDef,
  type ScriptConfigField,
} from "./scriptConfig";

const CLASS_MAX_CAPS: Record<number, [number, number, number, number, number, number, number, number]> = {
  768: [720, 252, 55, 25, 65, 75, 40, 50], // Rogue
  775: [700, 252, 75, 25, 55, 50, 40, 50], // Archer
  782: [670, 385, 75, 25, 50, 75, 40, 60], // Wizard
  784: [670, 385, 55, 25, 55, 60, 40, 75], // Priest
  797: [770, 252, 75, 25, 50, 50, 75, 50], // Warrior
  798: [770, 252, 50, 40, 50, 50, 75, 50], // Knight
  799: [770, 252, 55, 30, 55, 55, 60, 75], // Paladin
  800: [720, 305, 65, 25, 65, 75, 40, 60], // Assassin
  801: [670, 385, 75, 25, 50, 60, 40, 75], // Necromancer
  802: [700, 305, 65, 25, 55, 60, 40, 50], // Huntress
  803: [670, 385, 65, 25, 60, 65, 40, 75], // Mystic
  804: [720, 252, 65, 25, 75, 75, 40, 60], // Trickster
  805: [670, 385, 70, 25, 60, 60, 75, 60], // Sorcerer
  806: [720, 252, 70, 25, 60, 70, 60, 70], // Ninja
  817: [770, 252, 75, 30, 55, 55, 60, 60], // Samurai
  818: [670, 385, 55, 25, 55, 70, 45, 75], // Bard
  819: [670, 385, 60, 25, 60, 75, 40, 75], // Summoner
  820: [745, 252, 65, 25, 60, 65, 60, 50], // Kensei
};

function computePotsSummary(p?: {
  objectType?: number;
  maxHp?: number; maxMp?: number; atk?: number; def?: number; spd?: number; dex?: number; vit?: number; wis?: number;
  maxHpBoost?: number; maxMpBoost?: number; atkBoost?: number; defBoost?: number; spdBoost?: number; dexBoost?: number; vitBoost?: number; wisBoost?: number;
}) {
  const caps = p?.objectType ? CLASS_MAX_CAPS[p.objectType] : undefined;
  if (!caps || !p) return null;
  const labels = ["LIFE", "MANA", "ATK", "DEF", "SPD", "DEX", "VIT", "WIS"] as const;
  const cur = [
    (p.maxHp ?? 0) - (p.maxHpBoost ?? 0),
    (p.maxMp ?? 0) - (p.maxMpBoost ?? 0),
    (p.atk ?? 0) - (p.atkBoost ?? 0),
    (p.def ?? 0) - (p.defBoost ?? 0),
    (p.spd ?? 0) - (p.spdBoost ?? 0),
    (p.dex ?? 0) - (p.dexBoost ?? 0),
    (p.vit ?? 0) - (p.vitBoost ?? 0),
    (p.wis ?? 0) - (p.wisBoost ?? 0),
  ];
  const pots = labels.map((label, i) => {
    const diff = Math.max(0, caps[i] - cur[i]);
    const count = i < 2 ? Math.ceil(diff / 5) : diff;
    return { label, count };
  });
  const maxed = pots.filter((x) => x.count === 0).length;
  return { maxed, remaining: pots.filter((x) => x.count > 0) };
}

let lastChimeAtMs = 0;
function playSoftChime(freq = 740) {
  const now = Date.now();
  if (now - lastChimeAtMs < 400) return;
  lastChimeAtMs = now;
  try {
    const Ctx = window.AudioContext || (window as any).webkitAudioContext;
    if (!Ctx) return;
    const ctx = new Ctx();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.value = freq;
    gain.gain.setValueAtTime(0.06, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + 0.22);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.24);
    setTimeout(() => { ctx.close().catch(() => {}); }, 300);
  } catch {}
}

/* ═══════════════════════════════════════════════════════════════════════════
   SVG ICONS
   ═══════════════════════════════════════════════════════════════════════════ */

const Icons = {
  home: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
      <path opacity="0.35" d="M4 10.5V20a1 1 0 0 0 1 1h5v-6h4v6h5a1 1 0 0 0 1-1v-9.5l-8-7-8 7z" />
      <path d="M12.71 2.29a1 1 0 0 0-1.42 0l-9 8a1 1 0 1 0 1.32 1.5L12 4.34l8.39 7.45a1 1 0 0 0 1.32-1.5l-9-8z" />
    </svg>
  ),
  plugins: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
      <rect x="3" y="3" width="8" height="8" rx="2" />
      <rect x="13" y="3" width="8" height="8" rx="2" opacity="0.4" />
      <rect x="3" y="13" width="8" height="8" rx="2" opacity="0.4" />
      <rect x="13" y="13" width="8" height="8" rx="2" />
    </svg>
  ),
  accounts: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
      <circle cx="9" cy="8" r="4" />
      <path d="M2 20c0-3.5 3.1-6 7-6s7 2.5 7 6v1H2v-1z" />
      <circle cx="17" cy="9" r="3" opacity="0.4" />
      <path d="M16.5 14.2c2.9.4 5.5 2.3 5.5 5.3v1.5h-4v-1c0-2-.6-3.9-1.5-5.8z" opacity="0.4" />
    </svg>
  ),
  scripts: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
      <path opacity="0.35" d="M14.5 3.2a1 1 0 0 1 .7 1.2l-4.2 16a1 1 0 1 1-1.9-.5l4.2-16a1 1 0 0 1 1.2-.7z" />
      <path d="M8.7 6.3a1 1 0 0 1 0 1.4L4.4 12l4.3 4.3a1 1 0 1 1-1.4 1.4l-5-5a1 1 0 0 1 0-1.4l5-5a1 1 0 0 1 1.4 0zm6.6 0a1 1 0 0 1 1.4 0l5 5a1 1 0 0 1 0 1.4l-5 5a1 1 0 0 1-1.4-1.4l4.3-4.3-4.3-4.3a1 1 0 0 1 0-1.4z" />
    </svg>
  ),
  settings: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
      <path opacity="0.4" d="M19.4 13a7.9 7.9 0 0 0 .1-1 7.9 7.9 0 0 0-.1-1l2.1-1.6a.5.5 0 0 0 .1-.6l-2-3.5a.5.5 0 0 0-.6-.2l-2.5 1a7.4 7.4 0 0 0-1.7-1l-.4-2.6a.5.5 0 0 0-.5-.4h-4a.5.5 0 0 0-.5.4l-.4 2.6a7.4 7.4 0 0 0-1.7 1l-2.5-1a.5.5 0 0 0-.6.2l-2 3.5a.5.5 0 0 0 .1.6L4.6 11a7.9 7.9 0 0 0-.1 1c0 .3 0 .7.1 1l-2.1 1.6a.5.5 0 0 0-.1.6l2 3.5a.5.5 0 0 0 .6.2l2.5-1a7.4 7.4 0 0 0 1.7 1l.4 2.6a.5.5 0 0 0 .5.4h4a.5.5 0 0 0 .5-.4l.4-2.6a7.4 7.4 0 0 0 1.7-1l2.5 1a.5.5 0 0 0 .6-.2l2-3.5a.5.5 0 0 0-.1-.6L19.4 13z" />
      <circle cx="12" cy="12" r="3.5" />
    </svg>
  ),
  star: (
    <svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor">
      <path d="M8 1.3l2 4.1 4.5.6-3.3 3.2.8 4.5L8 11.5l-4 2.2.8-4.5L1.5 6l4.5-.6z" />
    </svg>
  ),
  starOutline: (
    <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.2">
      <path d="M8 1.3l2 4.1 4.5.6-3.3 3.2.8 4.5L8 11.5l-4 2.2.8-4.5L1.5 6l4.5-.6z" />
    </svg>
  ),
  leaf: (
    <svg width="20" height="20" viewBox="-55 -105 110 115" fill="var(--kush)">
      <g>{[[0,96,13],[28,80,12],[-28,80,12],[58,60,10],[-58,60,10],[96,34,7],[-96,34,7]].map(([a,l,w])=><path key={a} transform={`rotate(${a})`} d={`M0 0 C ${w} ${-l*0.3} ${w*0.9} ${-l*0.75} 0 ${-l} C ${-w*0.9} ${-l*0.75} ${-w} ${-l*0.3} 0 0Z`}/>)}</g>
      <path d="M0 0 L0 10" stroke="var(--kush)" strokeWidth="4" strokeLinecap="round" />
    </svg>
  ),
};

const TABS: { id: TabId; label: string; icon: React.ReactNode }[] = [
  { id: "home", label: "Home", icon: Icons.home },
  { id: "plugins", label: "Plugins", icon: Icons.plugins },
  { id: "accounts", label: "Accounts", icon: Icons.accounts },
  { id: "scripts", label: "Scripts", icon: Icons.scripts },
];

/* ═══════════════════════════════════════════════════════════════════════════
   TITLEBAR
   ═══════════════════════════════════════════════════════════════════════════ */

function TitleBar({
  onRequestExit,
  mapName,
  onOpenPalette,
}: {
  onRequestExit: () => void;
  mapName?: string;
  onOpenPalette: () => void;
}) {
  const win = getCurrentWindow();
  const phaseLabel = mapName ? formatMapName(mapName).toUpperCase() : "IDLE";
  return (
    <header className="titlebar">
      <div className="titlebar-drag" data-tauri-drag-region style={{ position: "relative" }}>
        <span className="titlebar-leaf-corner" title="DankRealm">{Icons.leaf}</span>
        <div
          className="titlebar-left"
          style={{ position: "absolute", left: "50%", transform: "translateX(-50%)", display: "flex", alignItems: "center", gap: 10 }}
        >
          <h1 className="titlebar-title">DANK REALM</h1>
          <span
            style={{
              fontSize: 10.5,
              fontWeight: 700,
              padding: "2px 8px",
              borderRadius: 999,
              background: mapName ? "rgba(140, 255, 58, 0.12)" : "rgba(255,255,255,0.06)",
              color: mapName ? "var(--kush)" : "var(--mute)",
              border: "1px solid var(--line)",
              letterSpacing: "0.06em",
            }}
            title="Current game map / phase"
          >
            {phaseLabel}
          </span>
        </div>
      </div>
      <div className="titlebar-controls">
        <button
          className="win-btn"
          style={{ width: "auto", padding: "0 8px", fontSize: 10.5, color: "var(--mute)" }}
          onClick={onOpenPalette}
          title="Open Command Palette (Ctrl+K)"
        >
          Ctrl+K
        </button>
        <button className="win-btn" onClick={() => win.minimize()} title="Minimize">
          <svg viewBox="0 0 12 12" width="12" height="12"><rect y="5" width="12" height="1.5" fill="currentColor" /></svg>
        </button>
        <button className="win-btn" onClick={() => win.toggleMaximize()} title="Maximize">
          <svg viewBox="0 0 12 12" width="12" height="12"><rect x="1" y="1" width="10" height="10" rx="1" fill="none" stroke="currentColor" strokeWidth="1.5" /></svg>
        </button>
        <button className="win-btn win-btn-close" onClick={onRequestExit} title="Exit DankRealm">
          <svg viewBox="0 0 12 12" width="12" height="12"><path d="M2 2L10 10M10 2L2 10" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" /></svg>
        </button>
      </div>
    </header>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   SIDEBAR
   ═══════════════════════════════════════════════════════════════════════════ */

export function Sidebar({
  active, onSelect, showAccounts = true, showScripts = true,
}: {
  active: TabId;
  onSelect: (id: TabId) => void;
  showAccounts?: boolean;
  showScripts?: boolean;
}) {
  const visibleTabs = TABS.filter((t) => (t.id !== "accounts" || showAccounts) && (t.id !== "scripts" || showScripts));
  return (
    <nav className="sidebar-nav">
      {visibleTabs.map((t) => (
        <button key={t.id} className={`nav-item${active === t.id ? " active" : ""}`} onClick={() => onSelect(t.id)} title={t.label}>
          {t.icon}
        </button>
      ))}
      <div className="nav-spacer" />
      <button className={`nav-item${active === "settings" ? " active" : ""}`} onClick={() => onSelect("settings")} title="Settings">
        {Icons.settings}
      </button>
    </nav>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   TOP BAR
   ═══════════════════════════════════════════════════════════════════════════ */

export function TopBar({
  status,
  onLaunch,
  realmHeroesLeft,
  pingStats,
}: {
  status: AppStatus;
  onLaunch: () => void;
  realmHeroesLeft: number | null;
  pingStats: { rttMs: number; p50Us: number; pps: number } | null;
}) {
  const [copiedLogs, setCopiedLogs] = useState(false);
  const label = status.gameRunning ? (status.dllInjected ? "Connected" : "Injecting…") : "Launch Exalt";
  const handleCopyLogs = async () => {
    try {
      const logs = await invoke<string>("get_logs");
      await navigator.clipboard.writeText(logs || "(no logs yet)");
      setCopiedLogs(true);
      setTimeout(() => setCopiedLogs(false), 1500);
    } catch (e) {
      console.error("Failed to copy logs:", e);
    }
  };
  return (
    <div className="topbar">
      <div className="topbar-left">
        <button
          className="launch-split-main btn-kush"
          onClick={onLaunch}
          disabled={status.gameRunning}
          style={status.gameRunning ? { opacity: 0.75, cursor: "not-allowed" } : undefined}
          title={status.gameRunning ? "Game is already running" : "Launch RotMG Exalt"}
        >
          <span className="launch-glyph">&#9654;</span>
          <span className="launch-text">{label}</span>
        </button>
        <button className="topbar-quick-btn" onClick={handleCopyLogs} title="Copy recent diagnostic logs to clipboard">
          {copiedLogs ? "Copied!" : "Copy Logs"}
        </button>
        {pingStats && (
          <span
            style={{ fontSize: 11, padding: "4px 8px", borderRadius: 6, background: "rgba(255,255,255,0.04)", color: pingStats.rttMs > 200 ? "#facc15" : "#9aa5b5", border: "1px solid var(--line)", fontFamily: "var(--f-data)" }}
            title="Live through-proxy RTT, proxy transform p50 (µs), and packet rate"
          >
            {pingStats.rttMs}ms · {pingStats.p50Us}µs · {pingStats.pps}/s
          </span>
        )}
        {realmHeroesLeft !== null && (
          <span style={{ fontSize: 11.5, fontWeight: 700, padding: "4px 9px", borderRadius: 6, background: "rgba(250, 204, 21, 0.14)", color: "#facc15", border: "1px solid rgba(250, 204, 21, 0.35)" }}>
            Heroes Left: {realmHeroesLeft}
          </span>
        )}
      </div>

    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   STATUS BAR
   ═══════════════════════════════════════════════════════════════════════════ */

function StatusBar({ status }: { status: AppStatus }) {
  const dot = (ok: boolean, warn?: boolean) => `status-dot ${ok ? "ok" : warn ? "warn" : "err"}`;
  const proxyActive = !!status.proxyPlayer?.alive;
  const unresolvedCount = status.unresolvedClasses?.length ?? 0;
  // Metadata and plugins are managed by the DLL — if bridge connected, they're available
  const metaOk = status.dllConnected && unresolvedCount === 0;
  const pluginsOk = status.dllConnected;
  return (
    <div className="status-bar">
      <div className="status-item"><span className={dot(proxyActive, status.gameRunning && !proxyActive)} /><span>Proxy: {proxyActive ? "parsing" : status.gameRunning ? "relay" : "idle"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(status.dllInjected)} /><span>DLL: {status.dllInjected ? "injected" : "not injected"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(status.dllConnected)} /><span>Bridge: {status.dllConnected ? "connected" : "disconnected"}</span></div>
      <div className="status-sep" />
      <div className="status-item" title={unresolvedCount > 0 ? `Unresolved: ${status.unresolvedClasses?.join(", ")}` : undefined}>
        <span className={dot(metaOk, unresolvedCount > 0 || (!metaOk && status.gameRunning))} />
        <span>Metadata: {unresolvedCount > 0 ? `${unresolvedCount} stale` : metaOk ? "ready" : "waiting"}</span>
      </div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(pluginsOk, !pluginsOk && status.gameRunning)} /><span>Plugins: {pluginsOk ? "active" : "waiting"}</span></div>

    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   TOGGLE SWITCH
   ═══════════════════════════════════════════════════════════════════════════ */

function Toggle({ checked, onChange }: { checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <button className={`toggle-switch${checked ? " active" : ""}`} onClick={(e) => { e.stopPropagation(); onChange(!checked); }} role="switch" aria-checked={checked}>
      <span className="toggle-knob" />
    </button>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   HOME TAB
   ═══════════════════════════════════════════════════════════════════════════ */

/** Tabbed inventory panel — main bag + backpack tabs matching the game's layout. */
function InventoryPanel({ player, gameData }: { player?: PlayerData; gameData: GameData | null }) {
  const [activeTab, setActiveTab] = useState(0);
  const bp = (player as any)?.backpack as number[] | undefined;
  const hasBp = !!(player as any)?.hasBackpack;
  const bpTier = (player as any)?.backpackTier ?? 0;

  // Reset active tab when character changes (e.g. switching from 3-tab to 2-tab char)
  const charId = (player as any)?.objectId ?? -1;
  useEffect(() => { setActiveTab(0); }, [charId]);

  // BackpackTier: 0 = none, 8 = backpack, 16 = backpack + extender
  const bpSlotsExist = bp && bp.some((id: number) => id !== -1 && id !== 0);
  const bp2SlotsExist = bp && bp.length > 8 && bp.slice(8).some((id: number) => id !== -1 && id !== 0);
  const showBp1 = hasBp || bpSlotsExist || bpTier >= 8;
  const showBp2 = bp2SlotsExist || bpTier >= 16;

  // Clamp activeTab if the selected tab is no longer available
  useEffect(() => {
    if (activeTab === 2 && !showBp2) setActiveTab(showBp1 ? 1 : 0);
    else if (activeTab === 1 && !showBp1) setActiveTab(0);
  }, [activeTab, showBp1, showBp2]);

  // Bag/backpack tab icons (matching game's tab style)
  const bagIcon = <svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor"><path d="M4 4h8v1H4zM3 6h10v8H3z"/><rect x="6" y="2" width="4" height="3" rx="1" fill="none" stroke="currentColor" strokeWidth="1"/></svg>;
  const bpIcon = <svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor"><path d="M2 5h12v9H2z"/><path d="M5 3h6v3H5z" fill="none" stroke="currentColor" strokeWidth="1"/><rect x="6" y="7" width="4" height="2" rx="0.5" fill="var(--panel-1)"/></svg>;

  return (
    <>
      <div className="inv-tabs">
        <button className={`inv-tab${activeTab === 0 ? " active" : ""}`} onClick={() => setActiveTab(0)} title="Inventory">{bagIcon}</button>
        {showBp1 && <button className={`inv-tab${activeTab === 1 ? " active" : ""}`} onClick={() => setActiveTab(1)} title="Backpack">{bpIcon}</button>}
        {showBp2 && <button className={`inv-tab${activeTab === 2 ? " active" : ""}`} onClick={() => setActiveTab(2)} title="Backpack 2">{bpIcon}</button>}
      </div>
      <div className="equip-grid inv">
        {activeTab === 0 && [0,1,2,3,4,5,6,7].map((i) => (
          <ItemSlot key={`inv-${i}`} id={player?.inventory?.[i] ?? -1} gameData={gameData} slotNum={i + 1} />
        ))}
        {activeTab === 1 && Array.from({ length: 8 }, (_, i) => (
          <ItemSlot key={`bp-${i}`} id={bp?.[i] ?? -1} gameData={gameData} slotNum={i + 1} />
        ))}
        {activeTab === 2 && Array.from({ length: 8 }, (_, i) => (
          <ItemSlot key={`bp2-${i}`} id={bp?.[i + 8] ?? -1} gameData={gameData} slotNum={i + 9} />
        ))}
      </div>
      <div className="quickslots-grid">
        {[0, 1, 2].map((qi) => {
          const qs = player?.quickSlots?.[qi];
          const qid = qs?.[0] ?? -1;
          const qty = qs?.[1] ?? 0;
          const entry = itemLookup(gameData, qid);
          const qname = entry ? entry[0] : (qid > 0 ? `0x${qid.toString(16)}` : "Empty Quickslot");
          return (
            <div
              key={`qs-${qi}`}
              className="quickslot-cell"
              title={`Quickslot ${qi + 1}: ${qname}${qty > 0 ? ` (${qty}/6)` : ""}`}
            >
              {entry ? (
                <>
                  <div
                    className="slot-icon"
                    style={{
                      width: 40,
                      height: 40,
                      margin: "-9px",
                      backgroundImage: "url(/renders.png)",
                      backgroundPosition: `-${entry[1]}px -${entry[2]}px`,
                      transform: "scale(0.55)",
                      transformOrigin: "center",
                      flexShrink: 0,
                    }}
                  />
                  <span style={{ fontSize: 11, fontWeight: 700, fontFamily: "var(--f-data)", color: qty >= 6 ? "#22c55e" : "#e5e7eb" }}>
                    {qty}<span style={{ color: "#9ca3af", fontWeight: 500 }}>/6</span>
                  </span>
                </>
              ) : null}
            </div>
          );
        })}
      </div>
    </>
  );
}

function GameUpdaterCard({ updater }: { updater: GameUpdaterState }) {
  const [checking, setChecking] = useState(false);
  const [localUpdater, setLocalUpdater] = useState(updater);

  // Sync with parent updater state
  useEffect(() => { setLocalUpdater(updater); }, [updater]);

  const handleCheck = async () => {
    setChecking(true);
    setLocalUpdater((u) => ({ ...u, status: "Checking…" }));
    const { buildId, lastUpdated } = await fetchGameBuild();
    setLocalUpdater({
      status: buildId === "error" ? "Check failed" : "Up to date",
      build: buildId,
      lastChecked: new Date().toLocaleTimeString(),
      lastUpdated,
    });
    setChecking(false);
  };

  return (
    <div className="card">
      <div className="card-label">GAME UPDATER</div>
      <div className="script-name">{localUpdater.status}</div>
      <div className="stats-grid">
        <div className="stat-cell"><span className="stat-label">GAME BUILD</span><span className="stat-value">{localUpdater.build}</span></div>
        <div className="stat-cell"><span className="stat-label">LAST CHECKED</span><span className="stat-value">{localUpdater.lastChecked}</span></div>
      </div>
      <div style={{ fontSize: "0.75rem", color: "var(--mute)", marginTop: 6 }}>
        <span style={{ fontWeight: 600, letterSpacing: "0.08em" }}>LAST UPDATED</span>{" "}
        <span>{localUpdater.lastUpdated}</span>
      </div>
      <div className="script-btns" style={{ marginTop: 8 }}>
        <button className="btn-ghost-dank btn-sm" onClick={handleCheck} disabled={checking}>
          {checking ? "Checking…" : "Check for updates"}
        </button>
      </div>

    </div>
  );
}

interface PortalInfo {
  objectId: number;
  objectType: number;
  name: string;
  x: number;
  y: number;
  distance: number;
}

interface RealmDeckEntry {
  key: string;
  serverIp: string;
  realmName: string;
  heroesLeft?: number;
  oryxShaking: boolean;
  closed: boolean;
  lastEvent: string;
  updatedAtMs: number;
}

interface ScriptPackageInfo {
  id: string;
  name: string;
  developer: string;
  version: string;
  entry: string;
  isPackage: boolean;
  files: string[];
  configSchema?: any;
}

function PortalCountdown({ seenAt, name, nowMs }: { seenAt: number; name: string; nowMs: number }) {
  const ageSec = Math.floor((nowMs - seenAt) / 1000);
  const ttl = /shatters/i.test(name) ? 70 : /wine cellar|oryx/i.test(name) ? 120 : 30;
  const rem = Math.max(0, ttl - ageSec);
  const color = rem <= 5 ? "#f87171" : rem <= ttl * 0.5 ? "#facc15" : "#4ade80";
  return <span style={{ color, fontWeight: rem <= 5 ? 700 : 600 }}>{rem}s</span>;
}

export function HomeTab({
  player, updater, accounts, gameData, portals, realmDeck, marketDeals,
  callouts, autoTpEnabled, setAutoTpEnabled, autoTpFilter, setAutoTpFilter,
  selectedScript, scriptRunning, onRunScript, onStopScript, onOpenScripts,
  whiteBagCount, soulboundDmg, realmAlert, lootNotifs,
  bossPhaseAlert, realmTimeline, tinkererPots, autoCallPortals, setAutoCallPortals,
  plugins, favorites, onTogglePlugin, defaultServer, onChangeDefaultServer, serverPingRollup, onClearCallouts,
}: {
  player?: PlayerData;
  updater: GameUpdaterState;
  accounts: AccountInfo[];
  gameData: GameData | null;
  portals: PortalInfo[];
  realmDeck: RealmDeckEntry[];
  marketDeals: { seller: string; kind: string; text: string; ts: number }[];
  callouts: { caller: string; text: string; ts: number }[];
  autoTpEnabled: boolean;
  setAutoTpEnabled: (v: boolean) => void;
  autoTpFilter: string;
  setAutoTpFilter: (v: string) => void;
  selectedScript: ScriptPackageInfo | null;
  scriptRunning: boolean;
  onRunScript: () => void;
  onStopScript: () => void;
  onOpenScripts: () => void;
  whiteBagCount: number;
  soulboundDmg: { boss: string; dmg: number; damaging?: boolean; berserk?: boolean } | null;
  realmAlert: { kind: string; text: string; ts: number } | null;
  lootNotifs: { bagLabel: string; items: string[]; mapName: string; ts: number }[];
  bossPhaseAlert: { bossName: string; pct: number; threshold: number; ts: number } | null;
  realmTimeline: { text: string; ts: number }[];
  tinkererPots: Record<string, number>;
  autoCallPortals: boolean;
  setAutoCallPortals: (v: boolean) => void;
  plugins: PluginDef[];
  favorites: Set<string>;
  onTogglePlugin: (id: string) => void;
  defaultServer: string;
  onChangeDefaultServer: (idx: string) => void;
  serverPingRollup?: { p50: number; p95: number; jitter: number; count: number } | null;
  onClearCallouts?: () => void;
}) {
  const showCharacter = plugins.find((p) => p.id === "character-tracker")?.enabled ?? true;
  const showAccounts = plugins.find((p) => p.id === "account-manager")?.enabled ?? true;
  const showScripts = plugins.find((p) => p.id === "auto-scripts")?.enabled ?? true;
  const showCallouts = plugins.find((p) => p.id === "dungeon-tp")?.enabled ?? false;
  const showPortals = plugins.find((p) => p.id === "portal-tools")?.enabled ?? false;
  const showRealmDeck = plugins.find((p) => p.id === "connect-tools")?.enabled ?? true;
  const showMarket = plugins.find((p) => p.id === "trade-guard")?.enabled ?? true;
  const showNotifs = showCharacter || showCallouts || showPortals || (plugins.find((p) => p.id === "auto-loot")?.enabled ?? false);
  const favPlugins = plugins.filter((p) => favorites.has(p.id));
  const [accountSearch, setAccountSearch] = useState("");
  const [accountSort, setAccountSort] = useState("newest");
  const [portalSearch, setPortalSearch] = useState("");
  const [cmdInput, setCmdInput] = useState("");
  const [retryPortalId, setRetryPortalId] = useState<number | null>(null);
  const portalSeenRef = useRef<Map<number, number>>(new Map());
  const [portalNowMs, setPortalNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (portals.length === 0) return;
    setPortalNowMs(Date.now());
    const t = setInterval(() => setPortalNowMs(Date.now()), 1000);
    return () => clearInterval(t);
  }, [portals.length > 0]);

  useEffect(() => {
    const seen = portalSeenRef.current;
    const now = Date.now();
    const activeIds = new Set(portals.map((p) => p.objectId));
    for (const p of portals) {
      if (!seen.has(p.objectId)) seen.set(p.objectId, now);
    }
    for (const id of Array.from(seen.keys())) {
      if (!activeIds.has(id)) seen.delete(id);
    }
    if (retryPortalId && !activeIds.has(retryPortalId)) setRetryPortalId(null);
  }, [portals, retryPortalId]);

  const potsSummary = useMemo(() => computePotsSummary(player), [player]);

  const COMMAND_HINTS = [
    "/loc", "/recon", "/pq", "/orgbp", "/tp ", "/enter ", "/con USEast", "/con USWest3", "/con EUWest",
    "/con EUEast", "/con USMidWest", "/con Australia", "/con Asia", "/goto ", "/follow ",
  ];
  const cmdMatches = cmdInput.trim().startsWith("/")
    ? COMMAND_HINTS.filter((c) => c.toLowerCase().startsWith(cmdInput.trim().toLowerCase()) && c.toLowerCase() !== cmdInput.trim().toLowerCase()).slice(0, 5)
    : [];

  const filteredAccounts = useMemo(() => {
    let list = [...accounts];
    if (accountSearch) list = list.filter((a) => a.label.toLowerCase().includes(accountSearch.toLowerCase()));
    if (accountSort === "alphabetical") list.sort((a, b) => a.label.localeCompare(b.label));
    if (accountSort === "fame") list.sort((a, b) => (b.fame ?? 0) - (a.fame ?? 0));
    return list;
  }, [accounts, accountSearch, accountSort]);

  // Resolve class name from game data or fallback
  const className = player?.alive
    ? resolveClassName(gameData, player.objectType ?? 0, player.className ?? "")
    : "";

  // Equipment slot labels (what slot type each is)
  const equipLabels = ["Weapon", "Ability", "Armor", "Ring"];

  return (
    <div className="home-tab animate-fade-in">
      <div className="home-grid">
        {/* LEFT COLUMN */}
        <div className="home-left">
          {favPlugins.length > 0 && (
            <div className="card">
              <div className="card-hdr">
                <span className="card-label">FAVORITES ({favPlugins.length})</span>
                <span style={{ fontSize: 10.5, color: "var(--mute)" }}>Quick Toggle</span>
              </div>
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                {favPlugins.map((fp) => (
                  <button
                    key={fp.id}
                    className={fp.enabled ? "btn-kush btn-xs" : "btn-ghost-dank btn-xs"}
                    onClick={() => onTogglePlugin(fp.id)}
                    title={fp.description}
                  >
                    {fp.name}
                  </button>
                ))}
              </div>
            </div>
          )}

          {/* Character card — gated by Character Tracker plugin */}
          {showCharacter && (
          <div className="card">
            <div className="card-label">CHARACTER</div>
            <div className="char-top">
              <div className="char-portrait" title={player?.skin ? `${className} (Skin #${player.skin})` : className}>
                {player?.alive && player.objectType && renderCharSprite(gameData, player.skin, player.objectType, 40) ? (
                  renderCharSprite(gameData, player.skin, player.objectType, 40)
                ) : (
                  <span>{player?.alive ? (className?.charAt(0) ?? "?") : "?"}</span>
                )}
              </div>
              <div className="char-info">
                <div className="char-name">{player?.alive ? (player.name ?? "In Game") : "No character data"}</div>
                <div className="char-class">{player?.alive ? (className ? `${className} · Lv${player.level}` : `DEF ${player.def ?? 0} · Pos (${(player.posX ?? player.x ?? 0).toFixed(1)}, ${(player.posY ?? player.y ?? 0).toFixed(1)})`) : "Waiting for game connection"}</div>
                <div className="char-bars">
                  <div className="bar-row">
                    <span className="bar-label">HP</span>
                    <div className="bar-track"><div className="bar-fill hp" style={{ width: player?.alive && player.maxHp ? `${(player.hp! / player.maxHp) * 100}%` : "0%" }} /></div>
                    <span className="bar-text">{player?.alive && player.hp != null ? `${player.hp} / ${player.maxHp ?? "--"}` : "-- / --"}</span>
                  </div>
                  <div className="bar-row">
                    <span className="bar-label">MP</span>
                    <div className="bar-track"><div className="bar-fill mp" style={{ width: player?.alive && player.maxMp ? `${(player.mp! / player.maxMp) * 100}%` : "0%" }} /></div>
                    <span className="bar-text">{player?.alive && player.mp != null ? `${player.mp} / ${player.maxMp ?? "--"}` : "-- / --"}</span>
                  </div>
                </div>
                <div className="char-meta-row">
                  <span>Map: <strong>{formatMapName(player?.map ?? "")}</strong></span>
                  <span>Fame: <strong>{player?.fame ?? "--"}</strong></span>
                  <span>Guild: <strong>{player?.guild ?? "--"}</strong></span>
                </div>
              </div>
            </div>
            {player?.alive && (
              <div className="stats-grid-mini">
                {(["atk", "def", "spd", "dex", "vit", "wis"] as const).map((s) => (
                  <div key={s} className="mini-stat"><span className="mini-stat-icon">{s.toUpperCase()}</span><span className="mini-stat-val">{player[s] ?? "--"}</span></div>
                ))}
              </div>
            )}
            {player?.alive && potsSummary && (
              <div style={{ marginTop: 6, padding: "5px 8px", borderRadius: 6, background: "rgba(116,255,33,0.06)", border: "1px solid rgba(116,255,33,0.16)", fontSize: 11, display: "flex", flexWrap: "wrap", gap: 6, alignItems: "center" }}>
                <strong style={{ color: "var(--kush)" }}>{potsSummary.maxed}/8 MAX</strong>
                {potsSummary.remaining.length === 0 ? (
                  <span style={{ color: "#4ade80" }}>Character fully 8/8!</span>
                ) : (
                  potsSummary.remaining.map((r) => (
                    <span key={r.label} style={{ color: "#cbd5e1" }}>{r.label}:{r.count}</span>
                  ))
                )}
              </div>
            )}
            <div className="equip-label">Equipment</div>
            <div className="equip-grid">
              {[0, 1, 2, 3].map((i) => (
                <ItemSlot key={i} id={player?.equipment?.[i] ?? -1} gameData={gameData} label={equipLabels[i]} />
              ))}
            </div>
            <InventoryPanel player={player} gameData={gameData} />
          </div>
          )}

          {/* Script card — gated by Auto Scripts plugin */}
          {showScripts && (
          <div className="card">
            <div className="card-hdr">
              <span className="card-label">SCRIPT</span>
              {selectedScript && (
                <span style={{ fontSize: 11, fontWeight: 700, color: scriptRunning ? "#4ade80" : "var(--mute)" }}>
                  {scriptRunning ? "RUNNING" : `v${selectedScript.version}`}
                </span>
              )}
            </div>
            <div className="script-name">{selectedScript ? selectedScript.name : "No script selected"}</div>
            <div className="script-btns">
              <button className="btn-kush btn-sm" onClick={onRunScript} disabled={!selectedScript}>Run</button>
              <button className="btn-ghost-dank btn-sm btn-stop" onClick={onStopScript} disabled={!scriptRunning}>Stop</button>
              <button className="btn-ghost-dank btn-sm" onClick={onOpenScripts}>Browse</button>
            </div>
            <div className="stats-grid">
              <div className="stat-cell">
                <span className="stat-label">BOSS DMG</span>
                <span className="stat-value" style={{ color: (soulboundDmg?.dmg ?? 0) >= 1000 ? "#4ade80" : undefined }}>
                  {soulboundDmg ? `${soulboundDmg.dmg}${(soulboundDmg.dmg >= 1000) ? " SB" : ""}` : "0"}
                </span>
              </div>
              <div className="stat-cell"><span className="stat-label">WHITE BAGS</span><span className="stat-value">{whiteBagCount}</span></div>
              <div className="stat-cell"><span className="stat-label">BUFFS</span><span className="stat-value" style={{ fontSize: 11 }}>{[soulboundDmg?.damaging ? "DMG" : "", soulboundDmg?.berserk ? "BSK" : ""].filter(Boolean).join("+") || "--"}</span></div>
              <div className="stat-cell"><span className="stat-label">FAME</span><span className="stat-value">{player?.fame ?? 0}</span></div>
            </div>
            {bossPhaseAlert && (
              <div style={{ marginTop: 6, padding: "5px 8px", borderRadius: 6, background: "rgba(95,212,255,0.1)", border: "1px solid rgba(95,212,255,0.3)", fontSize: 11, color: "#7dd3fc" }}>
                <strong>{bossPhaseAlert.bossName}:</strong> {bossPhaseAlert.pct}% HP ({bossPhaseAlert.threshold}% phase)
              </div>
            )}
            {Object.values(tinkererPots).some((c) => c >= 3) && (
              <div style={{ marginTop: 6, padding: "5px 8px", borderRadius: 6, background: "rgba(116,255,33,0.08)", border: "1px solid rgba(116,255,33,0.22)", fontSize: 11, color: "#cbd5e1", display: "flex", flexWrap: "wrap", gap: 6 }}>
                <strong style={{ color: "var(--kush)" }}>TINKERER 3x1:</strong>
                {Object.entries(tinkererPots).filter(([, c]) => c >= 3).map(([pot, c]) => (
                  <span key={pot}>{pot} ({Math.floor(c / 3)}x)</span>
                ))}
              </div>
            )}
            {realmAlert && (
              <div style={{ marginTop: 8, padding: "6px 9px", borderRadius: 6, background: "rgba(250,204,21,0.12)", border: "1px solid rgba(250,204,21,0.35)", fontSize: 11.5, color: "#fde047" }}>
                <strong>{realmAlert.kind === "realm_closed" ? "REALM CLOSED" : "ORYX SHAKE"}:</strong> {realmAlert.text}
              </div>
            )}
            {lootNotifs.length > 0 && (
              <div style={{ marginTop: 6, fontSize: 11, color: "#cbd5e1" }}>
                Last drop: <strong style={{ color: "#4ade80" }}>{lootNotifs[0].bagLabel}</strong> {lootNotifs[0].items.join(", ") || lootNotifs[0].mapName}
              </div>
            )}
          </div>
          )}
        </div>

        {/* RIGHT COLUMN */}
        <div className="home-right">
          <GameUpdaterCard updater={updater} />

          <div className="card">
            <div className="card-hdr">
              <span className="card-label">PROXY COMMANDS</span>
              <select
                className="sort-select"
                style={{ fontSize: 11, padding: "2px 6px" }}
                value={defaultServer}
                onChange={(e) => onChangeDefaultServer(e.target.value)}
                title="Default server for /con"
              >
                {["USEast", "USEast2", "USWest", "USWest3", "USMidWest", "EUWest", "EUWest2", "EUEast", "EUNorth", "Asia", "Australia"].map((srv, idx) => (
                  <option key={srv} value={String(idx)}>Default: {srv}</option>
                ))}
              </select>
            </div>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                type="text"
                className="search-input"
                placeholder="/con USEast, /tp name, /pq, /loc, /recon…"
                value={cmdInput}
                onChange={(e) => setCmdInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Tab" && cmdMatches.length > 0) {
                    e.preventDefault();
                    setCmdInput(cmdMatches[0]);
                  } else if (e.key === "Enter" && cmdInput.trim()) {
                    invoke("send_chat_command", { command: cmdInput.trim() }).catch(() => {});
                    setCmdInput("");
                  }
                }}
              />
              <button
                className="btn-kush btn-xs"
                style={{ borderRadius: 9999, padding: "5px 14px", height: "auto", flexShrink: 0 }}
                title="Execute proxy or chat command"
                onClick={() => {
                  if (!cmdInput.trim()) return;
                  invoke("send_chat_command", { command: cmdInput.trim() }).catch(() => {});
                  setCmdInput("");
                }}
              >
                Run
              </button>
            </div>
            {cmdMatches.length > 0 && (
              <div style={{ display: "flex", flexWrap: "wrap", gap: 4, marginTop: 6 }}>
                {cmdMatches.map((m) => (
                  <button key={m} className="btn-ghost-dank btn-xs" onClick={() => setCmdInput(m)}>
                    {m}
                  </button>
                ))}
              </div>
            )}
            <div style={{ display: "flex", flexWrap: "wrap", gap: 6, marginTop: 8 }}>
              <button className="btn-ghost-dank btn-xs btn-stop" title="Immediately send ESCAPE packet to Nexus" onClick={() => invoke("trigger_escape_now").catch(() => {})}>Panic Nexus</button>
              <button className="btn-ghost-dank btn-xs" title="Reconnect to last dungeon / realm" onClick={() => invoke("send_chat_command", { command: "/recon" }).catch(() => {})}>Recon</button>
              <button className="btn-ghost-dank btn-xs" title="Organize backpack & inventory potions" onClick={() => invoke("send_chat_command", { command: "/orgbp" }).catch(() => {})}>Sort BP</button>
              <button className="btn-ghost-dank btn-xs" title="Reset camera rotation to 0°" onClick={() => invoke("set_plugin_setting", { plugin: "camera-controls", key: "cameraAngleValue", value: 0 }).catch(() => {})}>Cam 0°</button>
            </div>
            {serverPingRollup && serverPingRollup.count > 0 && (
              <div style={{ marginTop: 8, paddingTop: 6, borderTop: "1px solid var(--line)", display: "flex", justifyContent: "space-between", fontSize: 11, color: "var(--mute)" }}>
                <span>Saved Server Ping ({serverPingRollup.count}s)</span>
                <span style={{ color: "var(--frost)", fontVariantNumeric: "tabular-nums" }}>
                  p50 {serverPingRollup.p50}ms · p95 {serverPingRollup.p95}ms · jitter {serverPingRollup.jitter}ms
                </span>
              </div>
            )}
            {realmTimeline.length > 0 && (
              <div style={{ marginTop: 8, fontSize: 11, color: "#9aa5b5", borderTop: "1px solid rgba(255,255,255,0.06)", paddingTop: 6 }}>
                {realmTimeline.slice(0, 3).map((ev, i) => (
                  <div key={i} style={{ display: "flex", justifyContent: "space-between", gap: 8 }}>
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{ev.text}</span>
                    <span style={{ color: "var(--mute)" }}>{new Date(ev.ts).toLocaleTimeString()}</span>
                  </div>
                ))}
              </div>
            )}
          </div>

          {showNotifs && (realmAlert || bossPhaseAlert || lootNotifs.length > 0) && (
            <div className="card">
              <div className="card-hdr">
                <span className="card-label">NOTIFICATION CENTER</span>
                <span style={{ fontSize: 11, color: "var(--mute)" }}>
                  {lootNotifs.length} loot · {realmTimeline.length} events
                </span>
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 11.5 }}>
                {bossPhaseAlert && (
                  <div style={{ color: "#facc15" }}>
                    Boss Phase: {bossPhaseAlert.bossName} ({bossPhaseAlert.pct}%)
                  </div>
                )}
                {realmAlert && (
                  <div style={{ color: "#4ade80" }}>{realmAlert.text}</div>
                )}
                {lootNotifs.slice(0, 3).map((ln, idx) => (
                  <div key={idx} style={{ display: "flex", justifyContent: "space-between", color: "#cbd5e1", gap: 8 }}>
                    <span style={{ whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                      [{ln.bagLabel}] {ln.items.join(", ") || ln.mapName}
                    </span>
                    <span style={{ color: "var(--mute)", flexShrink: 0 }}>{new Date(ln.ts).toLocaleTimeString()}</span>
                  </div>
                ))}
              </div>
            </div>
          )}

          {showCallouts && (
          <div className="card">
            <div className="card-hdr">
              <span className="card-label">DUNGEON CALLOUTS ({callouts.length})</span>
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                {callouts.length > 0 && onClearCallouts && (
                  <button className="btn-ghost-dank btn-xs" onClick={onClearCallouts} title="Clear cached callouts">Clear</button>
                )}
                <button className="btn-ghost-dank btn-xs" onClick={() => invoke("send_chat_command", { command: "/pq" }).catch(() => {})} title="Teleport to healthiest player closest to quest">/pq</button>
                <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: 11, color: "#9aa5b5", cursor: "pointer" }}>
                  <input type="checkbox" checked={autoTpEnabled} onChange={(e) => setAutoTpEnabled(e.target.checked)} />
                  Auto-TP
                </label>
              </div>
            </div>
            {autoTpEnabled && (
              <>
                <div style={{ display: "flex", gap: 4, marginBottom: 6, flexWrap: "wrap" }}>
                  <button className="btn-ghost-dank btn-xs" onClick={() => setAutoTpFilter("snake,sprite,udl,abyss,sewers,pup")}>Early/Mid</button>
                  <button className="btn-ghost-dank btn-xs" onClick={() => setAutoTpFilter("shatters,o3,cult,void,fungal,nest")}>Late/Exalt</button>
                  <button className="btn-ghost-dank btn-xs" onClick={() => setAutoTpFilter("o1,o2,realm,event,oryx")}>Missions</button>
                </div>
                <input
                  type="text"
                  className="search-input"
                  placeholder="Auto-TP keywords (comma-separated)…"
                  value={autoTpFilter}
                  onChange={(e) => setAutoTpFilter(e.target.value)}
                  style={{ marginBottom: 6 }}
                />
              </>
            )}
            <div className="accounts-roster dank-scroll" style={{ maxHeight: 130 }}>
              {callouts.length === 0 ? (
                <div className="empty-text">Listening for dungeon callouts… (Shift+Click to TP)</div>
              ) : (
                callouts.map((c, idx) => (
                  <div
                    key={`${c.ts}-${idx}`}
                    className="account-row"
                    style={{ gap: 6, cursor: "pointer" }}
                    title="Shift+Click to teleport to caller"
                    onClick={(e) => {
                      if (e.shiftKey) {
                        invoke("send_chat_command", { command: `/tp ${c.caller}` }).catch(() => {});
                      }
                    }}
                  >
                    <span className="account-label" style={{ color: "#4ade80", minWidth: 70 }}>{c.caller}</span>
                    <span style={{ fontSize: 11.5, color: "#d1d5db", flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{c.text}</span>
                    <button
                      className="btn-ghost-dank btn-xs"
                      onClick={(e) => {
                        e.stopPropagation();
                        invoke("send_chat_command", { command: `/tp ${c.caller}` }).catch(() => {});
                      }}
                    >
                      TP
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>
          )}

          {showPortals && portals.length > 0 && (
            <div className="card">
              <div className="card-hdr">
                <span className="card-label">LIVE PORTALS ({portals.length})</span>
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: 11, color: "#9aa5b5", cursor: "pointer" }} title="Auto-call rare dropped portals in chat">
                    <input type="checkbox" checked={autoCallPortals} onChange={(e) => setAutoCallPortals(e.target.checked)} />
                    Auto-Call
                  </label>
                  <button className="btn-ghost-dank btn-xs" onClick={() => invoke("set_plugin_setting", { plugin: "follow", key: "walkTargetActive", value: false }).catch(() => {})}>
                    Stop Walk
                  </button>
                </div>
              </div>
              <input type="search" className="search-input" placeholder="Filter portals…" value={portalSearch} onChange={(e) => setPortalSearch(e.target.value)} />
              <div className="accounts-roster dank-scroll" style={{ maxHeight: 170 }}>
                {portals
                  .filter((p) => !portalSearch || p.name.toLowerCase().includes(portalSearch.toLowerCase()))
                  .slice(0, 30)
                  .map((p) => {
                    const seenAt = portalSeenRef.current.get(p.objectId) ?? Date.now();
                    const isKeyPop = /shatters|oryx|sanctuary|cult|void|fungal|nest|kogbold|moonlight|tomb|ocean/i.test(p.name);
                    const isRetrying = retryPortalId === p.objectId;
                    return (
                      <div key={p.objectId} className="account-row" style={{ gap: 6, borderColor: isKeyPop ? "rgba(116,255,33,0.3)" : undefined }}>
                        <span className="account-label" style={{ color: isKeyPop ? "var(--kush)" : undefined }} title={`(${p.x.toFixed(1)}, ${p.y.toFixed(1)})`}>{p.name}</span>
                        <span className="account-method" style={{ marginLeft: "auto" }}>{Math.round(p.distance)}t · <PortalCountdown seenAt={seenAt} name={p.name} nowMs={portalNowMs} /></span>
                        <button
                          className="btn-ghost-dank btn-xs"
                          onClick={() => invoke("walk_to_portal", { x: p.x, y: p.y }).catch(() => {})}
                        >
                          Walk
                        </button>
                        <button
                          className={isRetrying ? "btn-ghost-dank btn-xs btn-stop" : "btn-ghost-dank btn-xs"}
                          onClick={() => {
                            if (isRetrying) {
                              setRetryPortalId(null);
                              invoke("auto_enter_portal", { objectId: null }).catch(() => {});
                            } else {
                              setRetryPortalId(p.objectId);
                              invoke("auto_enter_portal", { objectId: p.objectId }).catch(() => {});
                            }
                          }}
                          title="Retry entering busy/full portal every 350ms"
                        >
                          {isRetrying ? "Stop" : "Retry"}
                        </button>
                        <button
                          className="btn-kush btn-xs"
                          onClick={() => invoke("walk_and_enter_portal", { objectId: p.objectId, x: p.x, y: p.y }).catch(() => {})}
                          title="Walk to portal via A* and enter automatically"
                        >
                          Enter
                        </button>
                      </div>
                    );
                  })}
              </div>
            </div>
          )}

          {showRealmDeck && realmDeck.length > 0 && (
            <div className="card">
              <div className="card-hdr">
                <span className="card-label">REALM DECK ({realmDeck.length})</span>
                <span style={{ fontSize: 10.5, color: "var(--mute)" }}>Observed realms</span>
              </div>
              <div className="accounts-roster dank-scroll" style={{ maxHeight: 150 }}>
                {realmDeck.map((r) => (
                  <div key={r.key} className="account-row" style={{ gap: 6, borderColor: r.oryxShaking || r.closed ? "rgba(250,204,21,0.35)" : undefined }}>
                    <span className="account-label" style={{ color: r.closed ? "#fde047" : undefined }} title={r.lastEvent}>
                      {r.realmName || r.serverIp}
                    </span>
                    <span className="account-method" style={{ marginLeft: "auto" }}>
                      {r.closed ? "CLOSED" : r.oryxShaking ? "SHAKE" : r.heroesLeft !== undefined ? `${r.heroesLeft} left` : "LIVE"}
                    </span>
                    <button
                      className="btn-kush btn-xs"
                      onClick={() => invoke("send_proxy_command", { command: `/goto ${r.serverIp}` }).catch(() => {})}
                      title={`Direct connect to ${r.serverIp}`}
                    >
                      Connect
                    </button>
                  </div>
                ))}
              </div>
            </div>
          )}

          {showMarket && marketDeals.length > 0 && (
            <div className="card">
              <div className="card-hdr">
                <span className="card-label">NEXUS MARKET ({marketDeals.length})</span>
                <span style={{ fontSize: 10.5, color: "var(--mute)" }}>WTS / WTB</span>
              </div>
              <div className="accounts-roster dank-scroll" style={{ maxHeight: 130 }}>
                {marketDeals.map((d, idx) => (
                  <div key={`${d.ts}-${idx}`} className="account-row" style={{ gap: 6 }}>
                    <span className="account-label" style={{ color: d.kind === "WTS" ? "#4ade80" : "#60a5fa", minWidth: 68 }}>{d.seller}</span>
                    <span style={{ fontSize: 11, color: "#d1d5db", flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }} title={d.text}>{d.text}</span>
                    <button
                      className="btn-ghost-dank btn-xs"
                      onClick={() => {
                        const now = Date.now();
                        if (now - ((window as any).__dankLastTellMs || 0) < 1500) return;
                        (window as any).__dankLastTellMs = now;
                        setCmdInput(`/tell ${d.seller} `);
                      }}
                      title={`Whisper ${d.seller} (1.5s dedup)`}
                    >
                      Tell
                    </button>
                  </div>
                ))}
              </div>
            </div>
          )}

          {showAccounts && (
          <div className="card card-grow">
            <div className="card-hdr">
              <span className="card-label">YOUR ACCOUNTS</span>
              <select className="sort-select" value={accountSort} onChange={(e) => setAccountSort(e.target.value)}>
                <option value="newest">Newest</option>
                <option value="oldest">Oldest</option>
                <option value="alphabetical">A{"–"}Z</option>
                <option value="fame">Fame</option>
              </select>
            </div>
            <input type="search" className="search-input" placeholder="Search accounts…" value={accountSearch} onChange={(e) => setAccountSearch(e.target.value)} />
            <div className="accounts-roster dank-scroll">
              {filteredAccounts.length === 0 && <div className="empty-text">No accounts configured yet.</div>}
              {filteredAccounts.map((a) => (
                <div key={a.id} className="account-row">
                  <span className="account-label">{a.label}</span>
                  <span className="account-method">{a.method}</span>
                </div>
              ))}
            </div>
          </div>
          )}
        </div>
      </div>

    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   PLUGINS TAB — matches Realm Engine screenshot 3
   ═══════════════════════════════════════════════════════════════════════════ */

function PluginsTab({
  plugins,
  values,
  favorites,
  player,
  onToggleFavorite,
  onTogglePlugin,
  onSetValue,
}: {
  plugins: PluginDef[];
  values: Record<string, any>;
  favorites: Set<string>;
  player?: PlayerData;
  onToggleFavorite: (id: string) => void;
  onTogglePlugin: (id: string) => void;
  onSetValue: (pluginId: string, key: string, val: any) => void;
}) {
  const [selected, setSelected] = useState<string>(PLUGIN_DEFINITIONS[0]?.id ?? "");
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState("All categories");
  const [tier, setTier] = useState<"guided" | "standard" | "expert">(() => {
    const saved = localStorage.getItem("dank_ui_tier");
    return saved === "guided" || saved === "standard" || saved === "expert" ? saved : "expert";
  });

  useEffect(() => {
    try { localStorage.setItem("dank_ui_tier", tier); } catch {}
  }, [tier]);
  const [damageHits, setDamageHits] = useState<{ source: string; damage: number; kill: boolean; ts: number }[]>([]);
  const [outgoingHits, setOutgoingHits] = useState<{ targetId: number; targetName: string; damage: number; kill: boolean; isBoss: boolean; ts: number }[]>([]);
  const [lootHistory, setLootHistory] = useState<{ itemId: number; itemName: string; slot: number; ts: number }[]>([]);
  const [hoverBindTarget, setHoverBindTarget] = useState<{ target: string; label: string } | null>(null);
  const [capturingTarget, setCapturingTarget] = useState<{ target: string; label: string } | null>(null);
  const [pendingBind, setPendingBind] = useState<{ target: string; label: string; key: string; conflict?: string } | null>(null);
  const [keybinds, setKeybinds] = useState<Record<string, string>>(() => {
    try { return JSON.parse(localStorage.getItem("dank_ui_keybinds") || "{}"); } catch { return {}; }
  });

  useEffect(() => {
    try { localStorage.setItem("dank_ui_keybinds", JSON.stringify(keybinds)); } catch {}
  }, [keybinds]);

  useEffect(() => {
    const FEATURE_TO_TARGET: Record<string, string> = {
      autoAimEnabled: "plugin:auto-aim",
      autoFireEnabled: "plugin:auto-aim",
      killauraEnabled: "plugin:killaura",
      autoAbilityEnabled: "plugin:auto-ability",
      autoNexusEnabled: "plugin:auto-nexus",
      _ui_autoEatEnabled: "plugin:auto-eat",
      _ui_autoLootEnabled: "plugin:auto-loot",
      colliderEnabled: "plugin:collider",
      playerNoclipEnabled: "plugin:noclip",
      udodgeSafeWalk: "plugin:safe-walk",
      followEntityActive: "plugin:follow",
      _ui_bigLootBags: "plugin:big-loot-bags",
      _ui_bigPortals: "plugin:big-portals",
      socketHotkeyActive: "plugin:socket",
      _ui_antiLagEnabled: "plugin:anti-lag",
      _ui_chatFilterEnabled: "plugin:chat-filter",
      _ui_damageSnifferEnabled: "plugin:damage-sniffer",
      _ui_packetLoggerEnabled: "plugin:packet-logger",
      _ui_antiAfk: "plugin:anti-afk",
      _ui_enableGlow: "plugin:glow",
      _ui_purpleGlow: "plugin:glow",
    };
    const unlistenKb = listen<{ key: string; keyName: string | null }>("overlay-keybind-changed", (ev) => {
      const { key, keyName } = ev.payload;
      let target: string | null = FEATURE_TO_TARGET[key] ?? null;
      if (!target) {
        for (const p of PLUGIN_DEFINITIONS) {
          if (p.settings.some((s) => s.key === key)) {
            target = `setting:${p.id}.${key}`;
            break;
          }
        }
      }
      if (!target) return;
      setKeybinds((prev) => {
        const next = { ...prev };
        if (!keyName) {
          delete next[target!];
        } else {
          for (const [tk, tv] of Object.entries(next)) {
            if (tv === keyName) delete next[tk];
          }
          next[target!] = keyName;
        }
        return next;
      });
    });
    return () => { unlistenKb.then((fn) => fn()); };
  }, []);

  const syncTargetKeybind = useCallback((target: string, keyName: string | null) => {
    const MAP: Record<string, string> = {
      "plugin:auto-aim": "autoAimEnabled",
      "plugin:killaura": "killauraEnabled",
      "plugin:auto-ability": "autoAbilityEnabled",
      "plugin:auto-nexus": "autoNexusEnabled",
      "plugin:auto-eat": "_ui_autoEatEnabled",
      "plugin:auto-loot": "_ui_autoLootEnabled",
      "plugin:collider": "colliderEnabled",
      "plugin:noclip": "playerNoclipEnabled",
      "plugin:safe-walk": "udodgeSafeWalk",
      "plugin:follow": "followEntityActive",
      "plugin:big-loot-bags": "_ui_bigLootBags",
      "plugin:big-portals": "_ui_bigPortals",
      "plugin:socket": "socketHotkeyActive",
      "plugin:anti-lag": "_ui_antiLagEnabled",
      "plugin:chat-filter": "_ui_chatFilterEnabled",
      "plugin:damage-sniffer": "_ui_damageSnifferEnabled",
      "plugin:packet-logger": "_ui_packetLoggerEnabled",
      "plugin:anti-afk": "_ui_antiAfk",
    };
    let fk = MAP[target];
    if (!fk && target.startsWith("setting:")) {
      const rest = target.slice(8);
      const dot = rest.indexOf(".");
      if (dot > 0) fk = rest.slice(dot + 1);
    }
    if (fk) {
      invoke("sync_ui_keybind", { featureKey: fk, keyName }).catch(() => {});
    }
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (pendingBind || capturingTarget) {
          e.preventDefault();
          setPendingBind(null);
          setCapturingTarget(null);
        }
        return;
      }
      if (pendingBind) {
        if (e.key === "Enter") {
          e.preventDefault();
          setKeybinds((prev) => {
            const next = { ...prev };
            for (const [tk, tv] of Object.entries(next)) {
              if (tv === pendingBind.key) delete next[tk];
            }
            next[pendingBind.target] = pendingBind.key;
            return next;
          });
          syncTargetKeybind(pendingBind.target, pendingBind.key);
          setPendingBind(null);
        }
        return;
      }
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      const k = e.key.length === 1 ? e.key.toUpperCase() : e.key;
      const bindable = /^[A-Z0-9]$/.test(k) || /^F([1-9]|1[0-2])$/.test(k);
      const activeTarget = capturingTarget ?? hoverBindTarget;
      if (activeTarget) {
        if (e.key === "Backspace" || e.key === "Delete") {
          e.preventDefault();
          setKeybinds((prev) => {
            const next = { ...prev };
            delete next[activeTarget.target];
            return next;
          });
          syncTargetKeybind(activeTarget.target, null);
          setCapturingTarget(null);
          return;
        }
        if (bindable) {
          e.preventDefault();
          const conflict = Object.entries(keybinds).find(([tk, tv]) => tv === k && tk !== activeTarget.target)?.[0];
          setPendingBind({ target: activeTarget.target, label: activeTarget.label, key: k, conflict });
          setCapturingTarget(null);
          return;
        }
      }
      if (!bindable) return;
      for (const [target, bound] of Object.entries(keybinds)) {
        if (bound !== k) continue;
        if (target.startsWith("plugin:")) {
          onTogglePlugin(target.slice(7));
        } else if (target.startsWith("setting:")) {
          const rest = target.slice(8);
          const dot = rest.indexOf(".");
          if (dot > 0) {
            const pid = rest.slice(0, dot);
            const skey = rest.slice(dot + 1);
            onSetValue(pid, skey, !values[`${pid}.${skey}`]);
          }
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [hoverBindTarget, capturingTarget, pendingBind, keybinds, onTogglePlugin, onSetValue, values]);

  useEffect(() => {
    const u1 = listen<{ source: string; damage: number; kill: boolean; ts: number }>("damage-sniffer-hit", (ev) => {
      setDamageHits((prev) => [ev.payload, ...prev].slice(0, 120));
    });
    const u2 = listen<{ targetId: number; targetName: string; damage: number; kill: boolean; isBoss: boolean; ts: number }>("damage-sniffer-outgoing", (ev) => {
      setOutgoingHits((prev) => [ev.payload, ...prev].slice(0, 300));
    });
    const u3 = listen<{ itemId: number; itemName: string; slot: number; ts: number }>("auto-loot-pickup", (ev) => {
      setLootHistory((prev) => [ev.payload, ...prev].slice(0, 100));
    });
    return () => {
      u1.then((fn) => fn());
      u2.then((fn) => fn());
      u3.then((fn) => fn());
    };
  }, []);

  const toggleFav = onToggleFavorite;

  const filtered = useMemo(() => {
    let list = plugins;
    if (tier === "guided") list = list.filter((p) => GUIDED_PLUGIN_IDS.has(p.id));
    else if (tier === "standard") list = list.filter((p) => !EXPERT_PLUGIN_IDS.has(p.id));
    const q = search.trim().toLowerCase();
    if (q) {
      list = list.filter(
        (p) =>
          p.name.toLowerCase().includes(q) ||
          (p.description ?? "").toLowerCase().includes(q) ||
          p.settings.some((s) => s.label.toLowerCase().includes(q) || s.key.toLowerCase().includes(q)),
      );
    }
    if (category !== "All categories") list = list.filter((p) => p.category === category);
    return [...list].sort((a, b) => {
      const af = favorites.has(a.id) ? 0 : 1;
      const bf = favorites.has(b.id) ? 0 : 1;
      return af - bf || a.name.localeCompare(b.name);
    });
  }, [plugins, search, category, favorites, tier]);

  const [showAdvanced, setShowAdvanced] = useState(false);
  const active = plugins.find((p) => p.id === selected);
  const [debugHealth, setDebugHealth] = useState<{ packetsPerSec: number; dllConnected: boolean; connectionPhase?: string; unresolvedClasses: string[]; reconnectCmd: string | null } | null>(null);
  const [diagMsg, setDiagMsg] = useState("");

  useEffect(() => {
    if (active?.category !== "Debug") return;
    const poll = () => invoke<any>("get_debug_health").then(setDebugHealth).catch(() => {});
    poll();
    const t = setInterval(poll, 1500);
    return () => clearInterval(t);
  }, [active?.category]);

  // Filter settings by autoDodgeMode, class-gated Auto-Ability profile, and visibleWhen
  const { basicSettings, advancedSettings } = useMemo(() => {
    if (!active) return { basicSettings: [], advancedSettings: [] };
    const dodgeIdx = Number(values[`${active.id}.autoDodgeMode`] ?? 0);
    const dodgeSetting = active.settings.find((s) => s.key === "autoDodgeMode");
    const dodgeModeLabel = dodgeSetting?.options?.[dodgeIdx] ?? "";
    const resolvedAbilityPreset = (() => {
      const raw = String(values["auto-ability._ui_abilityClassPreset"] ?? "0");
      if (raw !== "0") return raw;
      const cls = (player?.className ?? "").trim();
      if (cls === "Priest" || cls === "Paladin" || cls === "Necromancer") return "1";
      if (cls === "Rogue" || cls === "Warrior" || cls === "Bard" || cls === "Ninja" || cls === "Kensei") return "2";
      if (cls === "Wizard") return "4";
      if (cls === "Mystic") return "5";
      return "3";
    })();
    const matched = active.settings.filter((s) => {
      if (s.hidden) return false;
      if (s.mode && s.mode !== dodgeModeLabel) return false;
      if (s.visibleWhen) {
        const depVal = (active.id === "auto-ability" && s.visibleWhen.key === "_ui_abilityClassPreset")
          ? resolvedAbilityPreset
          : values[`${active.id}.${s.visibleWhen.key}`];
        if (s.visibleWhen.value !== undefined) {
          if (Array.isArray(s.visibleWhen.value)) {
            if (!s.visibleWhen.value.includes(depVal)) return false;
          } else if (depVal !== s.visibleWhen.value) {
            return false;
          }
        }
      }
      return true;
    });
    return {
      basicSettings: matched.filter((s) => !s.advanced),
      advancedSettings: matched.filter((s) => !!s.advanced),
    };
  }, [active, values, player?.className]);

  const renderSettingsGroup = (list: typeof basicSettings) => {
    const blocks: React.ReactNode[] = [];
    let i = 0;
    while (i < list.length) {
      const s = list[i];
      const prevSection = i > 0 ? list[i - 1].section : undefined;
      if (s.section && s.section !== prevSection) {
        blocks.push(
          <div key={`sec-${s.section}-${i}`} style={{ fontSize: 11, fontWeight: 700, textTransform: "uppercase", letterSpacing: "0.06em", color: "var(--accent, #8b5cf6)", marginTop: i === 0 ? 2 : 10, marginBottom: 4 }}>
            {s.section}
          </div>
        );
      }
      // Pack 4+ consecutive booleans in the same section into a compact 2-column grid
      let runEnd = i;
      while (
        runEnd < list.length &&
        list[runEnd].type === "boolean" &&
        list[runEnd].section === s.section
      ) {
        runEnd++;
      }
      if (runEnd - i >= 4) {
        const chunk = list.slice(i, runEnd);
        blocks.push(
          <div key={`grid-${i}`} className="setting-bool-grid">
            {chunk.map((bs) => (
              <PluginSettingRow
                key={bs.key}
                setting={bs}
                pluginId={active!.id}
                value={values[`${active!.id}.${bs.key}`]}
                player={player}
                onChange={onSetValue}
                boundKey={keybinds[`setting:${active!.id}.${bs.key}`]}
                onHoverBind={(t, lbl) => setHoverBindTarget(t && lbl ? { target: t, label: lbl } : null)}
              />
            ))}
          </div>
        );
        i = runEnd;
      } else {
        blocks.push(
          <PluginSettingRow
            key={s.key}
            setting={s}
            pluginId={active!.id}
            value={values[`${active!.id}.${s.key}`]}
            player={player}
            onChange={onSetValue}
            boundKey={keybinds[`setting:${active!.id}.${s.key}`]}
            onHoverBind={(t, lbl) => setHoverBindTarget(t && lbl ? { target: t, label: lbl } : null)}
          />
        );
        i++;
      }
    }
    return blocks;
  };

  return (
    <div className="plugins-tab animate-fade-in">
      <aside className="plugin-sidebar">
        <div className="plugin-toolbar">
          <input type="search" className="search-input" placeholder="Search plugins…" value={search} onChange={(e) => setSearch(e.target.value)} />
          <select className="sort-select" value={category} onChange={(e) => setCategory(e.target.value)}>
            {CATEGORIES.map((c) => <option key={c} value={c}>{c}</option>)}
          </select>
          <div style={{ display: "flex", gap: 4 }}>
            {(["guided", "standard", "expert"] as const).map((t) => (
              <button
                key={t}
                className={tier === t ? "btn-kush btn-xs" : "btn-ghost-dank btn-xs"}
                style={{ flex: 1, textTransform: "capitalize" }}
                onClick={() => setTier(t)}
                title={t === "guided" ? "Essential 7 plugins" : t === "standard" ? "Standard gameplay plugins" : "All plugins & debug internals"}
              >
                {t}
              </button>
            ))}
          </div>
        </div>
        <div className="plugin-list dank-scroll">
          {filtered.map((p) => (
            <div
              key={p.id}
              className={`plugin-item${selected === p.id ? " selected" : ""}`}
              onClick={() => setSelected(p.id)}
              onMouseEnter={() => setHoverBindTarget({ target: `plugin:${p.id}`, label: p.name })}
              onMouseLeave={() => setHoverBindTarget((cur) => (cur?.target === `plugin:${p.id}` ? null : cur))}
            >
              <button className={`plugin-fav${favorites.has(p.id) ? " faved" : ""}`} onClick={(e) => { e.stopPropagation(); toggleFav(p.id); }} title="Favorite">
                {favorites.has(p.id) ? Icons.star : Icons.starOutline}
              </button>
              <span className="plugin-name">{p.name}</span>
              {(() => {
                const modCount = p.settings.filter((s) => s.default !== undefined && values[`${p.id}.${s.key}`] !== s.default).length;
                return modCount > 0 ? (
                  <span style={{ fontSize: 10, color: "#f59e0b", marginRight: 6 }} title={`${modCount} setting(s) modified from default`}>● {modCount}</span>
                ) : null;
              })()}
              {keybinds[`plugin:${p.id}`] && (
                <span style={{ fontSize: 10, color: "#5fd4ff", marginRight: 6, fontFamily: "monospace" }}>[{keybinds[`plugin:${p.id}`]}]</span>
              )}
              <Toggle checked={p.enabled} onChange={() => onTogglePlugin(p.id)} />
            </div>
          ))}
        </div>
      </aside>

      <main className="plugin-detail dank-scroll">
        {active ? (
          <>
            <div className="plugin-detail-header">
              <div>
                <h2 className="plugin-detail-title">{active.name}</h2>
                <span className="plugin-category-badge">{active.category}</span>
              </div>
              <div
                className="plugin-hotkey-row"
                onMouseEnter={() => setHoverBindTarget({ target: `plugin:${active.id}`, label: active.name })}
                onMouseLeave={() => setHoverBindTarget((cur) => (cur?.target === `plugin:${active.id}` ? null : cur))}
                title="Click Set or hover + press A-Z / F1-F12 to bind"
              >
                <span className="plugin-hotkey-label">HOTKEY</span>
                <button
                  className="btn-ghost-dank btn-sm"
                  onClick={(e) => {
                    e.currentTarget.blur();
                    setCapturingTarget({ target: `plugin:${active.id}`, label: active.name });
                  }}
                >
                  {capturingTarget?.target === `plugin:${active.id}` ? "Press key… (Esc)" : (keybinds[`plugin:${active.id}`] ?? "Set")}
                </button>
                {active.settings.length > 0 && (
                  <button
                    className="btn-ghost-dank btn-sm"
                    onClick={() => {
                      for (const s of active.settings) {
                        if (s.default !== undefined) onSetValue(active.id, s.key, s.default);
                      }
                    }}
                    title="Reset this plugin's settings to defaults"
                  >
                    Reset
                  </button>
                )}
              </div>
            </div>
            {active.description && <p className="plugin-desc">{active.description}</p>}
            {["hitless", "noclip", "socket", "spoofing", "speed-hack"].includes(active.id) && (
              <div style={{ fontSize: 11.5, color: "#fca5a5", marginBottom: 8, padding: "5px 9px", borderRadius: 6, background: "rgba(239,68,68,0.1)", border: "1px solid rgba(239,68,68,0.28)" }}>
                <strong>Caution:</strong> High-risk/expert plugin — misconfiguration can cause disconnects, rubberbanding, or account risk.
                {active.id === "speed-hack" && " (2.0x is the validated ceiling; sustained max speed may rubberband on strict dungeon servers.)"}
              </div>
            )}
            {active.id === "auto-ability" && String(values["auto-ability._ui_abilityClassPreset"] ?? "0") === "0" && (
              <div style={{ fontSize: 11.5, color: "#9aa5b5", marginBottom: 8, padding: "5px 9px", borderRadius: 6, background: "rgba(95,212,255,0.08)", border: "1px solid rgba(95,212,255,0.18)" }}>
                Active Class Profile: <strong style={{ color: "#5fd4ff" }}>{player?.className && player.className !== "Unknown" ? player.className : "Default (Targeted DPS)"}</strong>
              </div>
            )}
            {(basicSettings.length > 0 || advancedSettings.length > 0) && (
              <div className="plugin-settings">
                {renderSettingsGroup(basicSettings)}
                {advancedSettings.length > 0 && (
                  <div style={{ marginTop: 10 }}>
                    <button
                      className="btn-ghost-dank btn-sm"
                      style={{ width: "100%", justifyContent: "space-between", display: "flex", alignItems: "center" }}
                      onClick={() => setShowAdvanced((prev) => !prev)}
                    >
                      <span>{showAdvanced ? "Hide Advanced Tuning" : `Show Advanced Tuning (${advancedSettings.length})`}</span>
                      <span>{showAdvanced ? "▲" : "▼"}</span>
                    </button>
                    {showAdvanced && (
                      <div style={{ marginTop: 8 }}>
                        {renderSettingsGroup(advancedSettings)}
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}
            {active.category === "Debug" && debugHealth && (
              <div style={{ marginTop: 12, padding: 10, borderRadius: 8, background: "rgba(0,0,0,0.28)", border: "1px solid var(--line)", display: "flex", flexDirection: "column", gap: 6 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: 11, fontWeight: 700, letterSpacing: "0.06em", color: "var(--kush)" }}>LIVE PACKET & OFFSET HEALTH</span>
                  <div style={{ display: "flex", gap: 6 }}>
                    <button
                      className="btn-ghost-dank btn-xs"
                      onClick={() => invoke<string>("export_diagnostic_bundle").then((p) => setDiagMsg(`Exported to ${p}`)).catch(() => setDiagMsg("Export failed"))}
                      title="Export config, health, unknown packets, and logs (no credentials)"
                    >
                      Export Diag
                    </button>
                    {debugHealth.reconnectCmd && (
                      <button
                        className="btn-ghost-dank btn-xs"
                        onClick={() => navigator.clipboard?.writeText(debugHealth.reconnectCmd!)}
                      >
                        Copy {debugHealth.reconnectCmd}
                      </button>
                    )}
                    <button
                      className="btn-ghost-dank btn-xs btn-stop"
                      onClick={() => invoke("trigger_escape_now").catch(() => {})}
                      title="Send immediate proxy PKT_ESCAPE"
                    >
                      Panic Nexus
                    </button>
                  </div>
                </div>
                <div style={{ display: "flex", flexWrap: "wrap", gap: 14, fontSize: 12, color: "#cbd5e1" }}>
                  <span>Phase: <strong style={{ color: "var(--kush)" }}>{debugHealth.connectionPhase ?? "Disconnected"}</strong></span>
                  <span>Packets/s: <strong>{debugHealth.packetsPerSec}</strong></span>
                  <span>DLL Bridge: <strong style={{ color: debugHealth.dllConnected ? "#4ade80" : "#f87171" }}>{debugHealth.dllConnected ? "Connected" : "Offline"}</strong></span>
                  <span>Unresolved IL2CPP: <strong style={{ color: debugHealth.unresolvedClasses.length ? "#facc15" : "#4ade80" }}>{debugHealth.unresolvedClasses.length}</strong></span>
                </div>
                {diagMsg && <div style={{ fontSize: 11, color: "#4ade80" }}>{diagMsg}</div>}
                {debugHealth.unresolvedClasses.length > 0 && (
                  <div style={{ fontSize: 11, color: "#facc15", fontFamily: "monospace" }}>
                    {debugHealth.unresolvedClasses.join(", ")}
                  </div>
                )}
              </div>
            )}
            {active.id === "auto-loot" && (
              <div style={{ marginTop: 12 }}>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 6 }}>
                  <span style={{ fontSize: 11, fontWeight: 700, textTransform: "uppercase", letterSpacing: "0.06em", color: "var(--text-muted, #9ca3af)" }}>
                    Recent Loot History ({lootHistory.length})
                  </span>
                  <button className="btn-ghost-dank btn-sm" onClick={() => setLootHistory([])}>Clear</button>
                </div>
                <div style={{ maxHeight: 150, overflowY: "auto", border: "1px solid rgba(255,255,255,0.08)", borderRadius: 6, padding: 6, background: "rgba(0,0,0,0.2)", fontSize: 12, fontFamily: "monospace" }}>
                  {lootHistory.length === 0 ? (
                    <div style={{ color: "#6b7280", padding: "6px 4px" }}>No auto-looted items yet.</div>
                  ) : (
                    lootHistory.map((item, i) => (
                      <div key={`${item.ts}-${i}`} style={{ display: "flex", justifyContent: "space-between", padding: "3px 4px", borderBottom: "1px solid rgba(255,255,255,0.04)" }}>
                        <span style={{ color: "#9ca3af" }}>{new Date(item.ts).toLocaleTimeString()}</span>
                        <span style={{ color: "#4ade80", flex: 1, marginLeft: 8, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{item.itemName}</span>
                        <span style={{ color: "#9ca3af", marginLeft: 8 }}>slot {item.slot >= 1_000_000 ? `QS${item.slot - 999_999}` : item.slot}</span>
                      </div>
                    ))
                  )}
                </div>
              </div>
            )}
            {active.id === "damage-sniffer" && (() => {
              const dpsWindowSec = Math.max(1, Number(values["damage-sniffer._ui_dpsWindow"] ?? 10));
              const nowMs = Date.now();
              const windowCutoff = nowMs - dpsWindowSec * 1000;
              let windowDmg = 0;
              let bossDmg = 0;
              let mobDmg = 0;
              for (const o of outgoingHits) {
                if (o.ts >= windowCutoff) windowDmg += o.damage;
                if (o.isBoss) bossDmg += o.damage; else mobDmg += o.damage;
              }
              const liveDps = Math.round(windowDmg / dpsWindowSec);
              return (
              <div style={{ marginTop: 12 }}>
                <div style={{ display: "grid", gridTemplateColumns: "repeat(3, 1fr)", gap: 8, marginBottom: 10 }}>
                  <div style={{ padding: "8px 10px", borderRadius: 6, background: "rgba(0,0,0,0.25)", border: "1px solid rgba(255,255,255,0.08)" }}>
                    <div style={{ fontSize: 10, color: "#9ca3af", textTransform: "uppercase" }}>Live DPS ({dpsWindowSec}s)</div>
                    <div style={{ fontSize: 16, fontWeight: 700, color: "#4ade80" }}>{liveDps.toLocaleString()}</div>
                  </div>
                  <div style={{ padding: "8px 10px", borderRadius: 6, background: "rgba(0,0,0,0.25)", border: "1px solid rgba(255,255,255,0.08)" }}>
                    <div style={{ fontSize: 10, color: "#9ca3af", textTransform: "uppercase" }}>Boss Damage</div>
                    <div style={{ fontSize: 16, fontWeight: 700, color: "#c084fc" }}>{bossDmg.toLocaleString()}</div>
                  </div>
                  <div style={{ padding: "8px 10px", borderRadius: 6, background: "rgba(0,0,0,0.25)", border: "1px solid rgba(255,255,255,0.08)" }}>
                    <div style={{ fontSize: 10, color: "#9ca3af", textTransform: "uppercase" }}>Mob Damage</div>
                    <div style={{ fontSize: 16, fontWeight: 700, color: "#60a5fa" }}>{mobDmg.toLocaleString()}</div>
                  </div>
                </div>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 6 }}>
                  <span style={{ fontSize: 11, fontWeight: 700, textTransform: "uppercase", letterSpacing: "0.06em", color: "var(--text-muted, #9ca3af)" }}>
                    Incoming Damage Log ({damageHits.length})
                  </span>
                  <button className="btn-ghost-dank btn-sm" onClick={() => { setDamageHits([]); setOutgoingHits([]); }}>Clear</button>
                </div>
                <div style={{ maxHeight: 200, overflowY: "auto", border: "1px solid rgba(255,255,255,0.08)", borderRadius: 6, padding: 6, background: "rgba(0,0,0,0.2)", fontSize: 12, fontFamily: "monospace" }}>
                  {damageHits.length === 0 ? (
                    <div style={{ color: "#6b7280", padding: "8px 4px" }}>No incoming hits recorded yet. Enable Damage Sniffer to track hits.</div>
                  ) : (
                    damageHits.map((h, i) => (
                      <div key={`${h.ts}-${i}`} style={{ display: "flex", justifyContent: "space-between", padding: "3px 4px", borderBottom: "1px solid rgba(255,255,255,0.04)" }}>
                        <span style={{ color: "#9ca3af" }}>{new Date(h.ts).toLocaleTimeString()}</span>
                        <span style={{ color: "#e5e7eb", flex: 1, marginLeft: 8, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{h.source}</span>
                        <span style={{ color: h.kill ? "#ef4444" : "#f59e0b", fontWeight: 700, marginLeft: 8 }}>
                          -{h.damage}{h.kill ? " (KILL)" : ""}
                        </span>
                      </div>
                    ))
                  )}
                </div>
              </div>
              );
            })()}
          </>
        ) : (
          <div className="empty-text">Select a plugin to view its settings.</div>
        )}
      </main>

      {pendingBind && (
        <div style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.6)", display: "flex", alignItems: "center", justifyContent: "center", zIndex: 9999 }}>
          <div style={{ background: "#141820", border: "1px solid #303848", borderRadius: 8, padding: 18, minWidth: 300, boxShadow: "0 12px 32px rgba(0,0,0,0.5)" }}>
            <div style={{ fontWeight: 700, fontSize: 14, marginBottom: 8, color: "#e8ecf4" }}>Confirm Keybind</div>
            <div style={{ fontSize: 13, color: "#b8c0d0", marginBottom: 8 }}>
              Bind <strong style={{ color: "#fff" }}>{pendingBind.label}</strong> to <code style={{ color: "#5fd4ff" }}>[{pendingBind.key}]</code>?
            </div>
            {pendingBind.conflict && (
              <div style={{ fontSize: 12, color: "#f59e0b", marginBottom: 10 }}>
                Replaces existing bind on {pendingBind.conflict}
              </div>
            )}
            <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
              {keybinds[pendingBind.target] && (
                <button
                  className="btn-ghost-dank btn-sm"
                  onClick={() => {
                    setKeybinds((prev) => { const n = { ...prev }; delete n[pendingBind.target]; return n; });
                    syncTargetKeybind(pendingBind.target, null);
                    setPendingBind(null);
                  }}
                >
                  Unbind
                </button>
              )}
              <button className="btn-ghost-dank btn-sm" onClick={() => setPendingBind(null)}>Cancel (Esc)</button>
              <button
                className="btn-primary-dank btn-sm"
                onClick={() => {
                  setKeybinds((prev) => {
                    const n = { ...prev };
                    for (const [tk, tv] of Object.entries(n)) { if (tv === pendingBind.key) delete n[tk]; }
                    n[pendingBind.target] = pendingBind.key;
                    return n;
                  });
                  syncTargetKeybind(pendingBind.target, pendingBind.key);
                  setPendingBind(null);
                }}
              >
                Confirm
              </button>
            </div>
          </div>
        </div>
      )}

    </div>
  );
}

function formatRangeSettingValue(key: string, label: string, val: number, player?: PlayerData): string {
  const isHpPct = key === "zdodgeDamageThresholdPct" || key === "_ui_minAutohealHpPct" || key === "_ui_forceAutoNexusHealth" || key === "_ui_autoEatHpPct";
  const isMpPct = key === "autoAbilityMpPct" || key === "_ui_autoEatMpPct";
  if (isHpPct) {
    if (player?.alive && player.maxHp && player.maxHp > 0) {
      return `${val}% (${Math.round((val / 100) * player.maxHp)} HP)`;
    }
    return `${val}%`;
  }
  if (isMpPct) {
    if (player?.alive && player.maxMp && player.maxMp > 0) {
      return `${val}% (${Math.round((val / 100) * player.maxMp)} MP)`;
    }
    return `${val}%`;
  }
  if (label.includes("%")) {
    return `${val}%`;
  }
  return String(val);
}

/** Renders a single plugin setting based on its type. */
const PluginSettingRow = memo(function PluginSettingRow({ setting, pluginId, value, player, onChange, boundKey, onHoverBind }: { setting: PluginSetting; pluginId: string; value: any; player?: PlayerData; onChange: (pid: string, key: string, val: any) => void; boundKey?: string; onHoverBind?: (t: string | null, lbl?: string) => void }) {
  const s = setting;
  const val = value ?? s.default;

  if (s.type === "boolean") {
    const target = `setting:${pluginId}.${s.key}`;
    return (
      <div
        onMouseEnter={() => onHoverBind?.(target, s.label)}
        onMouseLeave={() => onHoverBind?.(null)}
        title={s.hint ? `${s.hint} (Hover + press key to bind)` : "Hover and press A-Z or F1-F12 to bind, Backspace to clear"}
      >
        <SettingRow label={boundKey ? `${s.label} [${boundKey}]` : s.label} hint={s.hint}><Toggle checked={!!val} onChange={(v) => onChange(pluginId, s.key, v)} /></SettingRow>
      </div>
    );
  }
  if (s.type === "number") {
    return (
      <SettingRow label={s.label} hint={s.hint}>
        <input type="number" className="setting-num" value={val ?? 0} min={s.min} max={s.max} step={s.step}
          onChange={(e) => onChange(pluginId, s.key, Number(e.target.value))} />
      </SettingRow>
    );
  }
  if (s.type === "range") {
    const numVal = Number(val ?? s.default ?? 0);
    return (
      <SettingRow label={s.label} hint={s.hint}>
        <div className="setting-range-row">
          <input type="range" className="setting-slider" value={numVal} min={s.min ?? 0} max={s.max ?? 100} step={s.step ?? 1}
            onChange={(e) => onChange(pluginId, s.key, Number(e.target.value))} />
          <span className="setting-range-val" style={{ whiteSpace: "nowrap" }}>{formatRangeSettingValue(s.key, s.label, numVal, player)}</span>
        </div>
      </SettingRow>
    );
  }
  if (s.type === "select") {
    const idx = Number(val ?? 0);
    return (
      <SettingRow label={s.label} hint={s.hint}>
        <select className="sort-select" value={String(Number.isFinite(idx) ? idx : 0)} onChange={(e) => onChange(pluginId, s.key, Number(e.target.value))}>
          {(s.options ?? []).map((o, i) => <option key={i} value={String(i)}>{o}</option>)}
        </select>
      </SettingRow>
    );
  }
  if (s.type === "text") {
    return (
      <SettingRow label={s.label} hint={s.hint}>
        <input type="text" className="setting-text" value={val ?? ""} onChange={(e) => onChange(pluginId, s.key, e.target.value)} />
      </SettingRow>
    );
  }
  if (s.type === "button") {
    const btnText = s.key === "internalDumpMetadata" ? "Dump Meta" : s.label;
    return (
      <SettingRow label={s.label} hint={s.hint}>
        <button className="btn-ghost-dank btn-sm" onClick={() => onChange(pluginId, s.key, true)}>{btnText}</button>
      </SettingRow>
    );
  }
  return null;
});

function SettingRow({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  const [focused, setFocused] = useState(false);
  return (
    <div className="setting-row" title={hint}>
      <span className="setting-label" style={{ position: "relative" }}>
        {label}
        {hint && (
          <span
            tabIndex={0}
            role="button"
            aria-label={hint}
            title={hint}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            style={{ marginLeft: 6, fontSize: 10, color: "#7f8ea3", border: "1px solid rgba(255,255,255,0.16)", borderRadius: 9999, padding: "0 5px", cursor: "help", outline: focused ? "1px solid var(--kush)" : "none" }}
          >
            ?
          </span>
        )}
        {hint && focused && (
          <div style={{ position: "absolute", left: 0, top: "100%", marginTop: 4, zIndex: 40, background: "var(--panel)", border: "1px solid var(--kush)", borderRadius: 6, padding: "5px 8px", fontSize: 11, color: "var(--frost)", maxWidth: 260, boxShadow: "0 6px 18px rgba(0,0,0,0.45)" }}>
            {hint}
          </div>
        )}
      </span>
      <div className="setting-control">{children}</div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   ACCOUNTS TAB
   ═══════════════════════════════════════════════════════════════════════════ */

interface EamAccount {
  id: string;
  group: string;
  name: string;
  email: string;
  password?: string;
  method: "email" | "steam";
  lastLogin: string;
  server: string;
  dailyLogin: boolean;
  lastState: "Success" | "In use" | "Pending";
}

export function AccountsTab({ gameData }: { gameData: GameData | null }) {
  const [subTab, setSubTab] = useState<"accounts" | "vault" | "daily">("accounts");
  const [vaultView, setVaultView] = useState<"totals" | "accounts">("totals");
  const [vaultTypeFilter, setVaultTypeFilter] = useState<"all" | "consumables" | "gear">("all");
  const [vaultTierFilter, setVaultTierFilter] = useState<"all" | "utst" | "high">("all");
  const [accounts, setAccounts] = useState<EamAccount[]>([]);
  const accountsLoadedRef = useRef(false);
  const [syncMsg, setSyncMsg] = useState("");
  const [dailyHistory, setDailyHistory] = useState<Array<{
    finished: boolean; startTime: string; endTime: string; durationSec: number; accounts: number; failed: number; successful: number;
  }>>([]);
  const [dailyRunning, setDailyRunning] = useState(false);

  const [search, setSearch] = useState("");
  const [groupFilter, setGroupFilter] = useState("All");
  const [rowsPerPage, setRowsPerPage] = useState(25);
  const [page, setPage] = useState(1);
  const [showAdd, setShowAdd] = useState(false);
  const [showImportAccounts, setShowImportAccounts] = useState(false);
  const [importAccountsRaw, setImportAccountsRaw] = useState("");
  const [stashEntries, setStashEntries] = useState<Array<{
    name: string; className: string; level: number; fame: number; stars: number; mapName: string;
    equipment: [number, string][]; inventory: [number, string][]; backpack: [number, string][];
    quickSlots?: [number, number, string][];
    vaultChests?: [number, string][][];
    vaultChestDetails?: { entityId: number; slots: [number, string][]; lastSeenMs: number; liveVerified: boolean }[];
    vaultItems?: [number, string][];
    seasonalVaultItems?: [number, string][];
    giftItems?: [number, string][];
    seasonalGiftItems?: [number, string][];
    potionItems?: [number, string][];
    materialItems?: [number, string][];
    ownedSkins?: number[];
    petYardType?: number;
    characters?: Record<string, {
      charId: number; className: string; level: number; fame: number;
      seasonal?: boolean; skinId?: number;
      pet?: { name: string; rarity: number; skinId: number; maxAbilityPower: number; abilities: [number, number][] } | null;
      equipment: [number, string][]; inventory: [number, string][]; backpack: [number, string][];
      freeInvSlots?: number; updatedAtMs: number;
    }>;
    freeInvSlots?: number;
    vaultFreeSlots?: number;
    vaultTotalSlots?: number;
    updatedAtMs: number;
  }>>([]);
  const [stashSearch, setStashSearch] = useState("");
  const [expandedStash, setExpandedStash] = useState<Record<string, boolean>>({});

  const refreshStash = useCallback(() => {
    invoke<any[]>("get_stash_cache").then((res) => setStashEntries(res ?? [])).catch(() => {});
  }, []);

  useEffect(() => {
    refreshStash();
    const stashPoll = setInterval(refreshStash, 3000);
    invoke<any[]>("get_daily_login_history").then((h) => setDailyHistory(h ?? [])).catch(() => {});
    invoke<any[]>("list_managed_accounts")
      .then((dpapiList) => {
        if (Array.isArray(dpapiList) && dpapiList.length > 0) {
          setAccounts(dpapiList.map((a) => ({ ...a, label: a.label ?? a.name ?? "" })));
        } else {
          try {
            const legacy = JSON.parse(localStorage.getItem("dank_accounts_v1") || "[]");
            if (Array.isArray(legacy) && legacy.length > 0) {
              setAccounts(legacy);
            }
          } catch {}
        }
      })
      .catch(() => {
        try {
          const legacy = JSON.parse(localStorage.getItem("dank_accounts_v1") || "[]");
          if (Array.isArray(legacy)) setAccounts(legacy);
        } catch {}
      })
      .finally(() => {
        accountsLoadedRef.current = true;
      });
    return () => clearInterval(stashPoll);
  }, [refreshStash]);

  const [newAcc, setNewAcc] = useState<{
    group: string;
    name: string;
    email: string;
    password: string;
    method: "email" | "steam";
    server: string;
  }>({ group: "Main", name: "", email: "", password: "", method: "email", server: "Default" });

  useEffect(() => {
    if (!accountsLoadedRef.current) return;
    const payload = accounts.map((a) => ({
      id: a.id,
      group: a.group,
      label: a.name,
      email: a.email,
      password: a.password ?? "",
      method: a.method,
      server: a.server,
      dailyLogin: a.dailyLogin,
      lastLogin: a.lastLogin,
      lastState: a.lastState,
    }));
    invoke("save_managed_accounts", { accounts: payload }).catch(() => {});
  }, [accounts]);

  const groups = useMemo(() => ["All", ...Array.from(new Set(accounts.map((a) => a.group || "Default")))], [accounts]);
  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return accounts.filter((a) => {
      if (groupFilter !== "All" && (a.group || "Default") !== groupFilter) return false;
      if (!q) return true;
      return (
        a.name.toLowerCase().includes(q) ||
        a.email.toLowerCase().includes(q) ||
        a.group.toLowerCase().includes(q) ||
        a.server.toLowerCase().includes(q)
      );
    });
  }, [accounts, search, groupFilter]);

  const totalPages = Math.max(1, Math.ceil(filtered.length / rowsPerPage));
  const paged = filtered.slice((page - 1) * rowsPerPage, page * rowsPerPage);

  const handleAdd = () => {
    if (!newAcc.name.trim() && !newAcc.email.trim()) return;
    const entry: EamAccount = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      group: newAcc.group.trim() || "Main",
      name: newAcc.name.trim() || newAcc.email.split("@")[0] || "Account",
      email: newAcc.email.trim(),
      password: newAcc.password,
      method: newAcc.method,
      lastLogin: "Never",
      server: newAcc.server.trim() || "Default",
      dailyLogin: true,
      lastState: "Pending",
    };
    setAccounts((prev) => [entry, ...prev]);
    setNewAcc({ group: "Main", name: "", email: "", password: "", method: "email", server: "Default" });
    setShowAdd(false);
  };

  const launchAccount = async (acc: EamAccount) => {
    const nowStr = new Date().toLocaleString();
    setAccounts((prev) =>
      prev.map((a) => (a.id === acc.id ? { ...a, lastLogin: nowStr, lastState: "Success" } : a)),
    );
    try {
      await invoke("find_game");
      await invoke("launch_game", { launcherType: acc.method === "steam" ? "steam" : "official" });
    } catch (e) {
      console.error("Account launch failed:", e);
    }
  };

  return (
    <div className="eam-accounts animate-fade-in">
      {/* EAM-Style Sub-Tabs */}
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", borderBottom: "1px solid var(--line)", marginBottom: 10, paddingBottom: 4 }}>
        <div style={{ display: "flex", gap: 4 }}>
          {([
            ["accounts", `Accounts (${accounts.length})`],
            ["vault", `Vault Peeker (${stashEntries.length})`],
            ["daily", `Daily Logins (${accounts.filter((a) => a.dailyLogin).length})`],
          ] as const).map(([id, label]) => {
            const active = subTab === id;
            return (
              <button
                key={id}
                onClick={() => setSubTab(id)}
                style={{
                  background: active ? "rgba(116,255,33,0.12)" : "transparent",
                  border: active ? "1px solid rgba(116,255,33,0.35)" : "1px solid transparent",
                  color: active ? "var(--kush)" : "#9aa5b5",
                  fontWeight: active ? 700 : 500,
                  fontSize: 12.5,
                  padding: "6px 12px",
                  borderRadius: 6,
                  cursor: "pointer",
                }}
              >
                {label}
              </button>
            );
          })}
        </div>
        {syncMsg && <span style={{ fontSize: 11.5, color: "#4ade80" }}>{syncMsg}</span>}
      </div>

      {subTab === "accounts" && (
        <>
          <div className="eam-toolbar">
            <div className="eam-toolbar-left">
              <button className="btn-kush btn-sm" onClick={() => setShowAdd(true)}>+ Add Account</button>
              <button
                className="btn-ghost-dank btn-sm"
                onClick={() => {
                  navigator.clipboard?.writeText(JSON.stringify(accounts, null, 2)).catch(() => {});
                }}
                title="Copy account roster JSON to clipboard"
              >
                Export JSON
              </button>
              <button
                className="btn-ghost-dank btn-sm"
                onClick={() => { setImportAccountsRaw(""); setShowImportAccounts(true); }}
                title="Import account roster JSON"
              >
                Import JSON
              </button>
              <select className="sort-select" value={groupFilter} onChange={(e) => { setGroupFilter(e.target.value); setPage(1); }}>
                {groups.map((g) => <option key={g} value={g}>Group: {g}</option>)}
              </select>
            </div>
            <div className="eam-toolbar-right">
              <input
                type="search"
                className="search-input"
                style={{ width: 220, marginBottom: 0 }}
                placeholder="Search accounts…"
                value={search}
                onChange={(e) => { setSearch(e.target.value); setPage(1); }}
              />
            </div>
          </div>

          <div className="eam-table-wrap dank-scroll" style={{ flex: 1, minHeight: 0 }}>
            <table className="eam-table">
              <thead>
                <tr>
                  <th>Group</th>
                  <th>Accountname</th>
                  <th>Email / Method</th>
                  <th>Last Login</th>
                  <th>Server</th>
                  <th>Daily Login</th>
                  <th>Last State</th>
                  <th style={{ textAlign: "right" }}>Actions</th>
                </tr>
              </thead>
              <tbody>
                {paged.length === 0 ? (
                  <tr>
                    <td colSpan={8} style={{ textAlign: "center", padding: 28, color: "var(--mute)" }}>
                      No accounts added yet. Click <strong>+ Add Account</strong> to configure multi-account logins.
                    </td>
                  </tr>
                ) : (
                  paged.map((acc) => (
                    <tr key={acc.id}>
                      <td><span className="eam-pill">{acc.group}</span></td>
                      <td style={{ fontWeight: 600 }}>{acc.name}</td>
                      <td style={{ color: "var(--mute)" }}>{acc.method === "steam" ? "Steam Library" : (acc.email || "—")}</td>
                      <td style={{ color: "var(--mute)", fontSize: 11.5 }}>{acc.lastLogin}</td>
                      <td><span className="eam-pill server">{acc.server}</span></td>
                      <td>
                        <input
                          type="checkbox"
                          checked={acc.dailyLogin}
                          onChange={() =>
                            setAccounts((prev) => prev.map((a) => (a.id === acc.id ? { ...a, dailyLogin: !a.dailyLogin } : a)))
                          }
                        />
                      </td>
                      <td>
                        <span className={`eam-pill${acc.lastState === "Pending" ? " warn" : ""}`}>{acc.lastState}</span>
                      </td>
                      <td style={{ textAlign: "right", whiteSpace: "nowrap" }}>
                        {acc.method === "email" && acc.email && acc.password && (
                          <button
                            className="btn-ghost-dank btn-sm"
                            style={{ marginRight: 6 }}
                            onClick={() => {
                              setSyncMsg(`Syncing ${acc.name}…`);
                              invoke<string>("sync_account_char_list", { accountId: acc.id })
                                .then((msg) => { setSyncMsg(msg); refreshStash(); })
                                .catch((err) => setSyncMsg(`Sync failed: ${err}`));
                            }}
                            title="Sync characters, vault, gifts & potions via /char/list"
                          >
                            Sync
                          </button>
                        )}
                        <button className="btn-kush btn-sm" style={{ marginRight: 6 }} onClick={() => launchAccount(acc)}>Launch</button>
                        <button
                          className="btn-ghost-dank btn-sm"
                          onClick={() => setAccounts((prev) => prev.filter((a) => a.id !== acc.id))}
                        >
                          Remove
                        </button>
                      </td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>

          <div className="eam-footer">
            <span>Rows per page:</span>
            <select className="sort-select" value={rowsPerPage} onChange={(e) => { setRowsPerPage(Number(e.target.value)); setPage(1); }}>
              {[25, 50, 100].map((n) => <option key={n} value={n}>{n}</option>)}
            </select>
            <button className="btn-ghost-dank btn-sm" disabled={page <= 1} onClick={() => setPage((p) => Math.max(1, p - 1))}>&lt;</button>
            <span>{page} / {totalPages}</span>
            <button className="btn-ghost-dank btn-sm" disabled={page >= totalPages} onClick={() => setPage((p) => Math.min(totalPages, p + 1))}>&gt;</button>
          </div>
        </>
      )}

      {subTab === "vault" && (
        <div className="card" style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column", gap: 10 }}>
          <div className="card-hdr" style={{ flexWrap: "wrap", gap: 8 }}>
            <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
              <button
                className={vaultView === "totals" ? "btn-kush btn-xs" : "btn-ghost-dank btn-xs"}
                onClick={() => setVaultView("totals")}
              >
                Totals
              </button>
              <button
                className={vaultView === "accounts" ? "btn-kush btn-xs" : "btn-ghost-dank btn-xs"}
                onClick={() => setVaultView("accounts")}
              >
                Per Account ({stashEntries.length})
              </button>
            </div>
            <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
              <select className="sort-select" style={{ fontSize: 11.5 }} value={vaultTypeFilter} onChange={(e) => setVaultTypeFilter(e.target.value as any)}>
                <option value="all">Type: All</option>
                <option value="consumables">Potions &amp; Consumables</option>
                <option value="gear">Gear / Equips</option>
              </select>
              <select className="sort-select" style={{ fontSize: 11.5 }} value={vaultTierFilter} onChange={(e) => setVaultTierFilter(e.target.value as any)}>
                <option value="all">Tier: All</option>
                <option value="utst">UT / ST</option>
                <option value="high">T12+</option>
              </select>
              <input
                type="search"
                className="search-input"
                style={{ width: 190, marginBottom: 0 }}
                placeholder="Search items / IGN…"
                value={stashSearch}
                onChange={(e) => setStashSearch(e.target.value)}
              />
              <button className="btn-ghost-dank btn-xs" onClick={refreshStash}>Refresh</button>
            </div>
          </div>

          {stashEntries.length === 0 ? (
            <div className="empty-text" style={{ fontSize: 12 }}>
              Log into any character or click <strong>Sync</strong> on an account — characters, vault, gifts, and potions appear here.
            </div>
          ) : vaultView === "totals" ? (
            <div className="dank-scroll" style={{ flex: 1, minHeight: 0, overflowY: "auto" }}>
              {(() => {
                const stockMap = new Map<number, { id: number; name: string; tier: number; count: number }>();
                for (const st of stashEntries) {
                  const chars = st.characters && Object.keys(st.characters).length > 0
                    ? Object.values(st.characters)
                    : [{ equipment: st.equipment, inventory: st.inventory, backpack: st.backpack }];
                  for (const ch of chars) {
                    for (const [id, n] of [...ch.equipment, ...ch.inventory, ...ch.backpack]) {
                      if (id > 0) {
                        const meta = itemLookup(gameData, id);
                        const label = meta?.[0] || n || `Item #${id}`;
                        const tier = meta?.[3] ?? -1;
                        const prev = stockMap.get(id);
                        if (prev) prev.count += 1;
                        else stockMap.set(id, { id, name: label, tier, count: 1 });
                      }
                    }
                  }
                  const vaultPool = (st.vaultItems && st.vaultItems.length > 0)
                    ? st.vaultItems
                    : (st.vaultChests ?? []).flat();
                  for (const [id, n] of [
                    ...vaultPool,
                    ...(st.seasonalVaultItems ?? []),
                    ...(st.giftItems ?? []),
                    ...(st.seasonalGiftItems ?? []),
                    ...(st.potionItems ?? []),
                    ...(st.materialItems ?? []),
                  ]) {
                    if (id > 0) {
                      const meta = itemLookup(gameData, id);
                      const label = meta?.[0] || n || `Item #${id}`;
                      const tier = meta?.[3] ?? -1;
                      const prev = stockMap.get(id);
                      if (prev) prev.count += 1;
                      else stockMap.set(id, { id, name: label, tier, count: 1 });
                    }
                  }
                }
                const q = stashSearch.trim().toLowerCase();
                const items = Array.from(stockMap.values())
                  .filter((it) => {
                    if (q && !it.name.toLowerCase().includes(q)) return false;
                    const isConsumable = /potion|tincture|elixir|juice|ichor|wine|candy|clover/i.test(it.name);
                    if (vaultTypeFilter === "consumables" && !isConsumable) return false;
                    if (vaultTypeFilter === "gear" && isConsumable) return false;
                    if (vaultTierFilter === "utst" && it.tier !== -1 && !/\b(UT|ST|SB)\b/i.test(it.name)) return false;
                    if (vaultTierFilter === "high" && it.tier < 12) return false;
                    return true;
                  })
                  .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
                return (
                  <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                    <div style={{ fontSize: 11, color: "var(--mute)" }}>
                      Showing <strong style={{ color: "var(--kush)" }}>{items.length}</strong> unique items ({items.reduce((s, x) => s + x.count, 0)} total)
                    </div>
                    <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(44px, 1fr))", gap: 6 }}>
                      {items.map((it) => (
                        <ItemSlot
                          key={it.id}
                          id={it.id}
                          gameData={gameData}
                          badge={it.count > 1 ? `×${it.count}` : undefined}
                          titleOverride={`${it.name} (×${it.count})`}
                        />
                      ))}
                    </div>
                  </div>
                );
              })()}
            </div>
          ) : (
            <div className="accounts-roster dank-scroll" style={{ flex: 1, minHeight: 0, overflowY: "auto", display: "flex", flexDirection: "column", gap: 6 }}>
              {stashEntries
                .filter((st) => {
                  if (!stashSearch.trim()) return true;
                  const q = stashSearch.toLowerCase();
                  const chars = st.characters && Object.keys(st.characters).length > 0 ? Object.values(st.characters) : [st];
                  return st.name.toLowerCase().includes(q)
                    || chars.some((ch) =>
                      ch.equipment.some(([, n]) => n.toLowerCase().includes(q))
                      || ch.inventory.some(([, n]) => n.toLowerCase().includes(q))
                      || ch.backpack.some(([, n]) => n.toLowerCase().includes(q)))
                    || (st.vaultItems ?? []).some(([, n]) => n.toLowerCase().includes(q))
                    || (st.seasonalVaultItems ?? []).some(([, n]) => n.toLowerCase().includes(q))
                    || (st.giftItems ?? []).some(([, n]) => n.toLowerCase().includes(q))
                    || (st.seasonalGiftItems ?? []).some(([, n]) => n.toLowerCase().includes(q))
                    || (st.potionItems ?? []).some(([, n]) => n.toLowerCase().includes(q))
                    || (st.materialItems ?? []).some(([, n]) => n.toLowerCase().includes(q))
                    || (st.vaultChests ?? []).some((c) => c.some(([, n]) => n.toLowerCase().includes(q)));
                })
                .map((st) => {
                  const isExp = !!expandedStash[st.name];
                  const chars = st.characters && Object.keys(st.characters).length > 0
                    ? Object.values(st.characters).sort((a, b) => b.updatedAtMs - a.updatedAtMs)
                    : [{ charId: 0, className: st.className, level: st.level, fame: st.fame, equipment: st.equipment, inventory: st.inventory, backpack: st.backpack, freeInvSlots: st.freeInvSlots, updatedAtMs: st.updatedAtMs }];
                  const freeInv = st.freeInvSlots ?? [...st.inventory, ...st.backpack].filter(([id]) => id <= 0).length;
                  const freeVault = st.vaultFreeSlots ?? 0;
                  const totVault = st.vaultTotalSlots ?? 0;
                  return (
                    <div key={st.name} style={{ padding: "7px 10px", borderRadius: 6, background: "rgba(0,0,0,0.24)", border: "1px solid rgba(255,255,255,0.08)" }}>
                      <div
                        style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 12, cursor: "pointer" }}
                        onClick={() => setExpandedStash((prev) => ({ ...prev, [st.name]: !prev[st.name] }))}
                      >
                        <span>
                          <strong style={{ color: "var(--kush)" }}>{st.name}</strong> · {chars.length} Char{chars.length === 1 ? "" : "s"} · {st.className || "Hero"} Lv{st.level} · {st.fame} Fame
                        </span>
                        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                          <span style={{ fontSize: 11, color: "#9aa5b5" }}>
                            Free Inv: <strong style={{ color: "#4ade80" }}>{freeInv}</strong>
                            {totVault > 0 ? <> · Vault Free: <strong style={{ color: "#4ade80" }}>{freeVault}/{totVault}</strong></> : " · Visit Vault"}
                          </span>
                          <span style={{ color: "var(--mute)", fontSize: 11 }}>{isExp ? "▲" : "▼"}</span>
                        </div>
                      </div>
                      {isExp && (
                        <div style={{ marginTop: 8, display: "flex", flexDirection: "column", gap: 10 }}>
                          {((st.ownedSkins && st.ownedSkins.length > 0) || (st.petYardType ?? 0) > 0) && (
                            <div style={{ display: "flex", flexWrap: "wrap", gap: 8, fontSize: 10.5, color: "#9aa5b5" }}>
                              {st.ownedSkins && st.ownedSkins.length > 0 && (
                                <span style={{ padding: "2px 7px", borderRadius: 4, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.08)" }}>
                                  Skins: <strong style={{ color: "var(--frost)" }}>{st.ownedSkins.length}</strong>
                                </span>
                              )}
                              {(st.petYardType ?? 0) > 0 && (
                                <span style={{ padding: "2px 7px", borderRadius: 4, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.08)" }}>
                                  Pet Yard: <strong style={{ color: "var(--frost)" }}>{["Common", "Uncommon", "Rare", "Legendary", "Divine"][(st.petYardType ?? 1) - 1] ?? `Tier ${st.petYardType}`}</strong>
                                </span>
                              )}
                            </div>
                          )}
                          {chars.map((ch) => {
                            const chFree = ch.freeInvSlots ?? [...ch.inventory, ...ch.backpack].filter(([id]) => id <= 0).length;
                            const chClassId = ch.className && gameData?.classes
                              ? Number(Object.entries(gameData.classes).find(([, n]) => n === ch.className)?.[0] ?? 0) || undefined
                              : undefined;
                            const charSprite = renderCharSprite(gameData, ch.skinId, chClassId, 24);
                            return (
                              <div key={ch.charId} style={{ padding: "6px 8px", borderRadius: 6, background: "rgba(255,255,255,0.025)", border: "1px solid rgba(255,255,255,0.06)" }}>
                                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 11, color: "#cbd5e1", marginBottom: 5, gap: 8 }}>
                                  <span style={{ display: "inline-flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                                    {charSprite}
                                    <strong>{ch.className || "Hero"}</strong> Lv{ch.level} · {ch.fame} Fame
                                    {ch.seasonal && (
                                      <span style={{ fontSize: 9.5, padding: "1px 5px", borderRadius: 3, background: "rgba(16,185,129,0.18)", color: "#34d399", fontWeight: 700 }}>
                                        SEASONAL
                                      </span>
                                    )}
                                    {ch.pet && (
                                      <span style={{ fontSize: 10, color: "#9aa5b5" }} title={ch.pet.abilities.map(([t, p]) => `Ability #${t}: Lv${p}`).join(" | ")}>
                                        · Pet: <strong style={{ color: "#e2e8f0" }}>{ch.pet.name}</strong>
                                        {ch.pet.abilities.length > 0 ? ` (${ch.pet.abilities.map(([, p]) => p).join("/")})` : ""}
                                      </span>
                                    )}
                                  </span>
                                  <span style={{ color: "var(--mute)" }}>Free Inv: <strong style={{ color: "#4ade80" }}>{chFree}</strong></span>
                                </div>
                                <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 4 }}>
                                  {ch.equipment.map(([id], idx) => <ItemSlot key={`eq-${ch.charId}-${idx}`} id={id} gameData={gameData} />)}
                                  <span style={{ width: 1, height: 24, background: "rgba(255,255,255,0.14)", margin: "0 3px" }} />
                                  {ch.inventory.map(([id], idx) => <ItemSlot key={`inv-${ch.charId}-${idx}`} id={id} gameData={gameData} />)}
                                  {ch.backpack.length > 0 && (
                                    <>
                                      <span style={{ width: 1, height: 24, background: "rgba(255,255,255,0.14)", margin: "0 3px" }} />
                                      {ch.backpack.map(([id], idx) => <ItemSlot key={`bp-${ch.charId}-${idx}`} id={id} gameData={gameData} />)}
                                    </>
                                  )}
                                </div>
                              </div>
                            );
                          })}
                          {([
                            ["VAULT STORAGE", st.vaultItems, true],
                            ["SEASONAL VAULT", st.seasonalVaultItems, true],
                            ["GIFT CHEST", st.giftItems, false],
                            ["SEASONAL / SPOILS GIFTS", st.seasonalGiftItems, false],
                            ["POTION RACK", st.potionItems, false],
                            ["MATERIAL STORAGE", st.materialItems, false],
                          ] as [string, [number, string][] | undefined, boolean][]).map(([label, list, showEmpty]) => {
                            if (!list || list.length === 0) return null;
                            const nonEmpty = showEmpty ? list : list.filter(([id]) => id > 0);
                            if (nonEmpty.length === 0) return null;
                            return (
                              <div key={label}>
                                <div style={{ fontSize: 10.5, color: "var(--mute)", marginBottom: 4 }}>
                                  {label} ({list.filter(([id]) => id > 0).length}{showEmpty ? `/${list.length} used` : " items"})
                                </div>
                                <div style={{ display: "grid", gridTemplateColumns: "repeat(8, auto)", justifyContent: "start", gap: 3, padding: 6, borderRadius: 6, background: "rgba(255,255,255,0.03)", border: "1px solid var(--line)", maxHeight: 210, overflowY: "auto" }} className="dank-scroll">
                                  {nonEmpty.map(([id], si) => <ItemSlot key={`${label}-${si}`} id={id} gameData={gameData} />)}
                                </div>
                              </div>
                            );
                          })}
                          {(!st.vaultItems || st.vaultItems.length === 0) && ((st.vaultChestDetails && st.vaultChestDetails.length > 0) || (st.vaultChests ?? []).length > 0) && (
                            <div>
                              <div style={{ fontSize: 10.5, color: "var(--mute)", marginBottom: 4 }}>
                                VAULT CHESTS ({st.vaultChestDetails?.length ?? st.vaultChests!.length})
                              </div>
                              <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
                                {(st.vaultChestDetails && st.vaultChestDetails.length > 0
                                  ? st.vaultChestDetails
                                  : st.vaultChests!.map((slots, idx) => ({ entityId: idx + 1, slots, lastSeenMs: st.updatedAtMs, liveVerified: false }))
                                ).map((chest, ci) => (
                                  <div key={`${chest.entityId}-${ci}`} style={{ padding: 5, borderRadius: 6, background: "rgba(255,255,255,0.03)", border: "1px solid var(--line)" }}>
                                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 9.5, color: "var(--mute)", marginBottom: 4, gap: 6 }}>
                                      <span>#{chest.entityId}</span>
                                      <span style={{ color: chest.liveVerified ? "#4ade80" : "#facc15" }}>
                                        {chest.liveVerified ? "live" : "live-verify"} · {new Date(chest.lastSeenMs).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                                      </span>
                                    </div>
                                    <div style={{ display: "grid", gridTemplateColumns: "repeat(4, auto)", gap: 3 }}>
                                      {chest.slots.map(([id], si) => <ItemSlot key={`vc-${chest.entityId}-${si}`} id={id} gameData={gameData} />)}
                                    </div>
                                  </div>
                                ))}
                              </div>
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}
            </div>
          )}
        </div>
      )}

      {subTab === "daily" && (
        <div className="card" style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column", gap: 10 }}>
          <div className="card-hdr">
            <span className="card-label">DAILY LOGIN REPORTS ({dailyHistory.length})</span>
            <button
              className="btn-kush btn-sm"
              disabled={dailyRunning || accounts.filter((a) => a.dailyLogin).length === 0}
              onClick={() => {
                setDailyRunning(true);
                invoke<any>("run_daily_logins")
                  .then((run) => {
                    if (run) setDailyHistory((prev) => [run, ...prev].slice(0, 50));
                    refreshStash();
                    setSyncMsg(`Daily login complete: ${run?.successful ?? 0}/${run?.accounts ?? 0} succeeded`);
                  })
                  .catch((err) => setSyncMsg(`Daily login error: ${err}`))
                  .finally(() => setDailyRunning(false));
              }}
            >
              {dailyRunning ? "Running…" : `Run Daily Logins (${accounts.filter((a) => a.dailyLogin).length})`}
            </button>
          </div>
          <div className="eam-table-wrap dank-scroll" style={{ flex: 1, minHeight: 0 }}>
            <table className="eam-table">
              <thead>
                <tr>
                  <th>Finished</th>
                  <th>Start Time</th>
                  <th>End Time</th>
                  <th>Duration</th>
                  <th>Accounts</th>
                  <th>Failed</th>
                  <th>Successful</th>
                </tr>
              </thead>
              <tbody>
                {dailyHistory.length === 0 ? (
                  <tr>
                    <td colSpan={7} style={{ textAlign: "center", padding: 24, color: "var(--mute)" }}>
                      No daily login runs recorded yet.
                    </td>
                  </tr>
                ) : (
                  dailyHistory.map((r, i) => (
                    <tr key={i}>
                      <td style={{ color: r.finished ? "#4ade80" : "#f87171", fontWeight: 700 }}>{r.finished ? "✓" : "✕"}</td>
                      <td>{new Date(Number(r.startTime) * 1000).toLocaleString()}</td>
                      <td>{new Date(Number(r.endTime) * 1000).toLocaleString()}</td>
                      <td>{r.durationSec}s</td>
                      <td>{r.accounts}</td>
                      <td style={{ color: r.failed > 0 ? "#f87171" : "var(--mute)" }}>{r.failed}</td>
                      <td style={{ color: "#4ade80" }}>{r.successful}</td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {showAdd && (
        <div
          style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.65)", zIndex: 9999, display: "flex", alignItems: "center", justifyContent: "center" }}
          onClick={() => setShowAdd(false)}
        >
          <div className="setup-card" style={{ minWidth: 360 }} onClick={(e) => e.stopPropagation()}>
            <h2 className="setup-title" style={{ marginBottom: 10 }}>Add Account</h2>
            <div className="setup-form">
              <label className="form-label">
                Login Method
                <select className="sort-select" value={newAcc.method} onChange={(e) => setNewAcc({ ...newAcc, method: e.target.value as "email" | "steam" })}>
                  <option value="email">Official (Email &amp; Password)</option>
                  <option value="steam">Steam Library</option>
                </select>
              </label>
              <label className="form-label">Group<input type="text" className="form-input" value={newAcc.group} onChange={(e) => setNewAcc({ ...newAcc, group: e.target.value })} placeholder="Main / Mule / Seasonal" /></label>
              <label className="form-label">Account Name<input type="text" className="form-input" value={newAcc.name} onChange={(e) => setNewAcc({ ...newAcc, name: e.target.value })} placeholder="Display name" /></label>
              {newAcc.method === "email" && (
                <>
                  <label className="form-label">Email<input type="email" className="form-input" value={newAcc.email} onChange={(e) => setNewAcc({ ...newAcc, email: e.target.value })} placeholder="user@example.com" /></label>
                  <label className="form-label">Password<input type="password" className="form-input" value={newAcc.password} onChange={(e) => setNewAcc({ ...newAcc, password: e.target.value })} /></label>
                </>
              )}
              <label className="form-label">Preferred Server<input type="text" className="form-input" value={newAcc.server} onChange={(e) => setNewAcc({ ...newAcc, server: e.target.value })} placeholder="Default" /></label>
              <div className="setup-form-btns">
                <button className="btn-ghost-dank btn-sm" onClick={() => setShowAdd(false)}>Cancel</button>
                <button className="btn-kush btn-sm" onClick={handleAdd}>Save Account</button>
              </div>
            </div>
          </div>
        </div>
      )}

      {showImportAccounts && (
        <div
          style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.65)", zIndex: 9999, display: "flex", alignItems: "center", justifyContent: "center" }}
          onClick={() => setShowImportAccounts(false)}
        >
          <div className="setup-card" style={{ minWidth: 420, maxWidth: 500 }} onClick={(e) => e.stopPropagation()}>
            <h2 className="setup-title" style={{ marginBottom: 8 }}>Import Accounts JSON</h2>
            <p style={{ fontSize: 12, color: "var(--mute)", marginBottom: 10 }}>Paste your exported accounts JSON array below.</p>
            <textarea
              className="dank-scroll"
              value={importAccountsRaw}
              onChange={(e) => setImportAccountsRaw(e.target.value)}
              placeholder='[{"id":"...","name":"Main","email":"..."}]'
              style={{ width: "100%", height: 140, background: "rgba(0,0,0,0.28)", color: "var(--frost)", border: "1px solid var(--line)", borderRadius: 8, padding: 10, fontFamily: "monospace", fontSize: 12, resize: "vertical" }}
            />
            <div className="setup-form-btns" style={{ marginTop: 12 }}>
              <button className="btn-ghost-dank btn-sm" onClick={() => setShowImportAccounts(false)}>Cancel</button>
              <button
                className="btn-kush btn-sm"
                onClick={() => {
                  try {
                    const parsed = JSON.parse(importAccountsRaw);
                    if (Array.isArray(parsed)) {
                      setAccounts(parsed);
                      setShowImportAccounts(false);
                    }
                  } catch {}
                }}
              >
                Import Accounts
              </button>
            </div>
          </div>
        </div>
      )}

    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   SCRIPTS TAB
   ═══════════════════════════════════════════════════════════════════════════ */

function ScriptFieldControl({
  field, value, onChange,
}: {
  field: ScriptConfigField;
  value: any;
  onChange: (val: any) => void;
}) {
  if (field.type === "checkbox") {
    return (
      <label style={{ display: "inline-flex", alignItems: "center", gap: 7, fontSize: 12, color: "var(--frost)", cursor: "pointer" }}>
        <input type="checkbox" checked={Boolean(value)} onChange={(e) => onChange(e.target.checked)} />
        <span>{field.label}</span>
      </label>
    );
  }
  if (field.type === "radio" && field.options) {
    return (
      <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
        <span style={{ fontSize: 11.5, color: "#9aa5b5", fontWeight: 600 }}>{field.label}</span>
        <div style={{ display: "flex", flexWrap: "wrap", gap: 10 }}>
          {field.options.map((opt) => (
            <label key={opt} style={{ display: "inline-flex", alignItems: "center", gap: 5, fontSize: 12, color: "var(--frost)", cursor: "pointer" }}>
              <input type="radio" name={`radio-${field.key}`} checked={value === opt} onChange={() => onChange(opt)} />
              <span>{opt}</span>
            </label>
          ))}
        </div>
      </div>
    );
  }
  if (field.type === "select" && field.options) {
    return (
      <div style={{ display: "grid", gridTemplateColumns: "185px 1fr", alignItems: "center", gap: 10 }}>
        <span style={{ fontSize: 12, color: "#cbd5e1" }}>{field.label}:</span>
        <select className="sort-select" style={{ width: "100%", maxWidth: 260 }} value={String(value ?? "")} onChange={(e) => onChange(e.target.value)}>
          {field.options.map((opt) => <option key={opt} value={opt}>{opt}</option>)}
        </select>
      </div>
    );
  }
  if (field.type === "number") {
    return (
      <div style={{ display: "grid", gridTemplateColumns: "185px auto", alignItems: "center", gap: 10 }}>
        <span style={{ fontSize: 12, color: "#cbd5e1" }}>{field.label}:</span>
        <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
          <input
            type="number"
            className="setting-text"
            style={{ width: 78, fontSize: 12, padding: "4px 8px", textAlign: "right" }}
            min={field.min}
            max={field.max}
            step={field.step ?? 1}
            value={value ?? 0}
            onChange={(e) => onChange(Number(e.target.value))}
          />
          {field.unit && <span style={{ fontSize: 11.5, color: "var(--mute)" }}>{field.unit}</span>}
        </div>
      </div>
    );
  }
  return (
    <div style={{ display: "grid", gridTemplateColumns: "185px 1fr", alignItems: "center", gap: 10 }}>
      <span style={{ fontSize: 12, color: "#cbd5e1" }}>{field.label}:</span>
      <input
        type="text"
        className="setting-text"
        style={{ width: "100%", maxWidth: 260, fontSize: 12 }}
        value={String(value ?? "")}
        onChange={(e) => onChange(e.target.value)}
      />
    </div>
  );
}

export function ScriptsTab({
  scriptsDir, setScriptsDir, selectedScript, setSelectedScript, scriptRunning, scriptStatus, scriptLogs,
  scriptSafety, setScriptSafety, onRunScript, onStopScript, player, gameData,
}: {
  scriptsDir: string;
  setScriptsDir: (d: string) => void;
  selectedScript: ScriptPackageInfo | null;
  setSelectedScript: (pkg: ScriptPackageInfo | null) => void;
  scriptRunning: boolean;
  scriptStatus: string;
  scriptLogs: string[];
  scriptSafety: ScriptSafetyConfig;
  setScriptSafety: (s: ScriptSafetyConfig) => void;
  onRunScript: (pkg?: ScriptPackageInfo, inlineEntry?: string, inlineCode?: string, scriptConfig?: ScriptConfigState) => void;
  onStopScript: () => void;
  player?: PlayerData;
  gameData: GameData | null;
}) {
  const [packages, setPackages] = useState<ScriptPackageInfo[]>([]);
  const [activeFile, setActiveFile] = useState("starter.txt");
  const [content, setContent] = useState("// DankRealm Local Automation Script\n// One command per line: /loc, /recon, /con USEast, /tp <name>, walk <x> <y>\n/loc\n");
  const [statusMsg, setStatusMsg] = useState("");
  const [flowMode, setFlowMode] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<ScriptPackageInfo | null>(null);
  const [cfgTab, setCfgTab] = useState<string>("main");
  const [profileInput, setProfileInput] = useState("");
  const [selectedProfile, setSelectedProfile] = useState("");
  const [eqPresetInput, setEqPresetInput] = useState("");
  const [taskSearch, setTaskSearch] = useState("");
  const [taskCat, setTaskCat] = useState<string>("All");
  const [selectedAvailTask, setSelectedAvailTask] = useState<string | null>(null);
  const [selectedRunIdx, setSelectedRunIdx] = useState<number | null>(null);
  const [flowSteps, setFlowSteps] = useState<Array<{ type: "walk" | "portal" | "follow" | "tpquest" | "wait" | "connect" | "onMapChanged" | "onHpBelow" | "onBagDropped"; arg1: string; arg2: string }>>([
    { type: "tpquest", arg1: "", arg2: "" },
    { type: "wait", arg1: "1200", arg2: "" },
  ]);

  const activeScriptId = selectedScript?.id ?? "__scratch__";
  const activeScriptName = selectedScript?.name ?? "Custom Script";
  const capabilities = useMemo(
    () => resolveScriptCapabilities(activeScriptId, activeScriptName, selectedScript?.configSchema),
    [activeScriptId, activeScriptName, selectedScript?.configSchema],
  );
  const configTabs: ScriptConfigTabDef[] = capabilities.tabs;
  const [cfgState, setCfgState] = useState<ScriptConfigState>(() => loadScriptConfig(activeScriptId, configTabs, capabilities.addons));

  useEffect(() => {
    const loaded = loadScriptConfig(activeScriptId, configTabs, capabilities.addons);
    setCfgState(loaded);
    setSelectedProfile("");
    if (
      (cfgTab === "addons" && capabilities.addons.length === 0)
      || (cfgTab === "equipment" && !capabilities.supportsEquipment)
      || (cfgTab === "runorder" && !capabilities.supportsRunOrder)
      || (cfgTab !== "addons" && cfgTab !== "equipment" && cfgTab !== "runorder" && cfgTab !== "stop" && cfgTab !== "code" && !configTabs.some((t) => t.id === cfgTab))
    ) {
      setCfgTab(configTabs[0]?.id ?? "main");
    }
  }, [activeScriptId, configTabs, capabilities]);

  const updateCfg = useCallback((updater: (prev: ScriptConfigState) => ScriptConfigState) => {
    setCfgState((prev) => {
      const next = updater(prev);
      saveScriptConfig(activeScriptId, next);
      return next;
    });
  }, [activeScriptId]);

  const compileFlowToSdk = (steps: typeof flowSteps) => {
    const lines = steps.map((s) => {
      if (s.type === "walk") return `  await dank.move.walkTo(${Number(s.arg1) || 100}, ${Number(s.arg2) || 100});`;
      if (s.type === "portal") return `  await dank.world.enterPortal(${JSON.stringify(s.arg1 || "Realm")});`;
      if (s.type === "follow") return `  await dank.world.follow(${JSON.stringify(s.arg1 || "")});`;
      if (s.type === "tpquest") return `  await dank.command("/pq");`;
      if (s.type === "wait") return `  await dank.sleep(${Math.max(50, Number(s.arg1) || 500)});`;
      if (s.type === "onMapChanged") return `  dank.events.onMapChanged((map) => dank.ui.log('Entered ' + map));`;
      if (s.type === "onHpBelow") return `  if (dank.self.hpPct <= ${Math.min(95, Math.max(5, Number(s.arg1) || 40))}) await dank.command(${JSON.stringify(s.arg2 || "/recon")});`;
      if (s.type === "onBagDropped") return `  dank.events.onBagDropped((bag) => dank.ui.log('Bag dropped: ' + bag.bagLabel));`;
      return `  await dank.command(${JSON.stringify(`/con ${s.arg1 || "USEast"}`)});`;
    });
    return `import { Dank } from '@dankrealm/sdk';\n\nexport default async function (dank) {\n${lines.join("\n")}\n}\n`;
  };

  const refresh = useCallback((overrideDir?: string) => {
    const dir = (overrideDir !== undefined ? overrideDir : scriptsDir).trim() || null;
    invoke<ScriptPackageInfo[]>("list_script_packages", { dir })
      .then((list) => {
        const rows = list ?? [];
        setPackages(rows);
        if (!selectedScript && rows.length > 0) {
          setSelectedScript(rows[0]);
          setActiveFile(rows[0].entry);
          invoke<string>("read_local_script", { name: rows[0].entry, dir })
            .then((txt) => setContent(txt))
            .catch(() => {});
        }
      })
      .catch(() => setStatusMsg("Failed to list scripts directory"));
  }, [scriptsDir, selectedScript, setSelectedScript]);

  useEffect(() => { refresh(); }, [refresh]);

  const loadFile = useCallback((relPath: string) => {
    setActiveFile(relPath);
    const dir = scriptsDir.trim() || null;
    invoke<string>("read_local_script", { name: relPath, dir })
      .then((txt) => setContent(txt))
      .catch(() => setStatusMsg("Failed to read script file"));
  }, [scriptsDir]);

  const selectPackage = (pkg: ScriptPackageInfo) => {
    setSelectedScript(pkg);
    loadFile(pkg.entry);
    setStatusMsg(`Selected ${pkg.name}`);
  };

  const saveScript = () => {
    if (!activeFile.trim()) return;
    const dir = scriptsDir.trim() || null;
    invoke("save_local_script", { name: activeFile.trim(), content, dir })
      .then(() => { setStatusMsg(`Saved ${activeFile}`); refresh(); })
      .catch(() => setStatusMsg("Failed to save script"));
  };

  const createNewScript = () => {
    const slug = `custom-script-${Date.now().toString().slice(-4)}`;
    const dir = scriptsDir.trim() || null;
    const manifest = JSON.stringify({
      id: slug,
      name: slug,
      version: "1.0.0",
      developer: "User",
      entry: "index.mjs",
      files: ["index.mjs"],
    }, null, 2);
    const starter = `import { Dank } from '@dankrealm/sdk';\n\nexport default async function (dank) {\n  dank.ui.log('Running ${slug}...');\n  dank.ui.status('Active in ' + (dank.self.map || 'Nexus'));\n  while (!dank.signal.aborted) {\n    await dank.sleep(500);\n  }\n}\n`;
    Promise.all([
      invoke("save_local_script", { name: `${slug}/realmengine.script.json`, content: manifest, dir }),
      invoke("save_local_script", { name: `${slug}/index.mjs`, content: starter, dir }),
    ])
      .then(() => {
        setActiveFile(`${slug}/index.mjs`);
        setContent(starter);
        setStatusMsg(`Created ${slug}`);
        refresh();
      })
      .catch(() => setStatusMsg("Failed to create script package"));
  };

  const filteredTasks = useMemo(() => {
    const q = taskSearch.trim().toLowerCase();
    return ROTMG_RUN_TASKS.filter((t) => {
      if (taskCat !== "All" && t.category !== taskCat) return false;
      if (q && !t.name.toLowerCase().includes(q) && !t.tag.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [taskSearch, taskCat]);

  const activeCustomTab = configTabs.find((t) => t.id === cfgTab);
  const profileNames = Object.keys(cfgState.profiles);

  return (
    <div className="scripts-tab animate-fade-in" style={{ display: "grid", gridTemplateColumns: "270px 1fr", gap: 14, height: "100%", minHeight: 0 }}>
      {/* LEFT ROSTER */}
      <div className="card" style={{ display: "flex", flexDirection: "column", gap: 8, minHeight: 0 }}>
        <div className="card-hdr">
          <span className="card-label">SCRIPTS ({packages.length})</span>
          <div style={{ display: "flex", gap: 4 }}>
            <button className="btn-ghost-dank btn-xs" onClick={createNewScript} title="Create new script package">+ New</button>
            <button className="btn-ghost-dank btn-xs" onClick={() => refresh()}>Refresh</button>
          </div>
        </div>
        <div style={{ display: "flex", gap: 4 }}>
          <input
            type="text"
            className="setting-text"
            style={{ flex: 1, fontSize: 11 }}
            value={scriptsDir}
            onChange={(e) => setScriptsDir(e.target.value)}
            placeholder="%LOCALAPPDATA%\DankRealm\scripts"
            title="Scripts directory (shared with Settings → Paths & Storage)"
          />
          <button className="btn-ghost-dank btn-xs" onClick={() => refresh(scriptsDir)}>Load</button>
        </div>
        <div className="accounts-roster dank-scroll" style={{ flex: 1, minHeight: 0, overflowY: "auto", display: "flex", flexDirection: "column", gap: 6 }}>
          {packages.length === 0 ? (
            <div className="empty-text">No scripts found in directory.</div>
          ) : (
            packages.map((pkg) => {
              const isSel = selectedScript?.id === pkg.id;
              return (
                <div
                  key={pkg.id}
                  onClick={() => selectPackage(pkg)}
                  style={{
                    cursor: "pointer",
                    padding: "8px 10px",
                    borderRadius: 8,
                    border: isSel ? "1px solid var(--kush)" : "1px solid rgba(255,255,255,0.08)",
                    background: isSel ? "rgba(116,255,33,0.08)" : "rgba(0,0,0,0.22)",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                    <span style={{ fontWeight: 700, fontSize: 12.5, color: "var(--frost)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }} title={pkg.name}>
                      {pkg.name}
                    </span>
                    <span style={{ fontSize: 10.5, color: "var(--mute)", flexShrink: 0 }}>v{pkg.version}</span>
                  </div>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginTop: 4, gap: 4 }}>
                    <span style={{ fontSize: 11, color: "#9aa5b5" }}>{pkg.developer}</span>
                    <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                      <button
                        className="btn-ghost-dank btn-xs"
                        onClick={(e) => {
                          e.stopPropagation();
                          const rel = pkg.isPackage ? pkg.id : pkg.entry;
                          const copyName = `${pkg.id}-copy-${Date.now().toString().slice(-3)}`;
                          invoke("duplicate_script_package", { name: rel, newName: copyName, dir: scriptsDir.trim() || null })
                            .then(() => { setStatusMsg(`Duplicated ${pkg.name}`); refresh(); })
                            .catch(() => setStatusMsg("Failed to duplicate script"));
                        }}
                        title="Duplicate script"
                      >
                        Dup
                      </button>
                      <button
                        className="btn-ghost-dank btn-xs"
                        style={{ color: "#f87171" }}
                        onClick={(e) => { e.stopPropagation(); setDeleteTarget(pkg); }}
                        title="Delete script"
                      >
                        Del
                      </button>
                      <button
                        className={isSel && scriptRunning ? "btn-ghost-dank btn-xs btn-stop" : "btn-kush btn-xs"}
                        onClick={(e) => {
                          e.stopPropagation();
                          if (isSel && scriptRunning) {
                            onStopScript();
                          } else {
                            selectPackage(pkg);
                            const loaded = loadScriptConfig(pkg.id, resolveScriptTabs(pkg.id, pkg.name, pkg.configSchema));
                            onRunScript(pkg, undefined, undefined, loaded);
                          }
                        }}
                      >
                        {isSel && scriptRunning ? "Stop" : "Play"}
                      </button>
                    </div>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>

      {/* RIGHT OSRS-STYLE SCRIPT CONFIG PANEL */}
      <div className="card" style={{ display: "flex", flexDirection: "column", gap: 0, minWidth: 0, minHeight: 0, padding: 0, overflow: "hidden" }}>
        {/* Header + Profiles bar */}
        <div style={{ padding: "12px 16px 8px", borderBottom: "1px solid var(--line)", display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10 }}>
          <div style={{ display: "flex", alignItems: "baseline", gap: 8, minWidth: 0 }}>
            <span style={{ fontWeight: 800, fontSize: 15, color: "var(--frost)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }} title={activeScriptName}>
              {activeScriptName}
            </span>
            {selectedScript && (
              <span style={{ fontSize: 11, color: "var(--mute)", flexShrink: 0 }}>
                v{selectedScript.version} · {selectedScript.developer}
              </span>
            )}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            <span style={{ fontSize: 11, color: "var(--mute)" }}>Profile:</span>
            <select
              className="sort-select"
              style={{ width: 120, fontSize: 11 }}
              value={selectedProfile}
              onChange={(e) => {
                const name = e.target.value;
                setSelectedProfile(name);
                if (name && cfgState.profiles[name]) {
                  const p = cfgState.profiles[name];
                  updateCfg((prev) => ({
                    ...prev,
                    values: { ...prev.values, ...p.values },
                    runOrder: [...(p.runOrder ?? prev.runOrder)],
                    stopBreak: { ...DEFAULT_STOP_BREAK, ...(p.stopBreak ?? {}) },
                  }));
                  setStatusMsg(`Loaded profile "${name}"`);
                }
              }}
            >
              <option value="">Default</option>
              {profileNames.map((n) => <option key={n} value={n}>{n}</option>)}
            </select>
            <input
              type="text"
              className="setting-text"
              style={{ width: 100, fontSize: 11, padding: "3px 7px" }}
              placeholder="Profile name…"
              value={profileInput}
              onChange={(e) => setProfileInput(e.target.value)}
            />
            <button
              className="btn-ghost-dank btn-xs"
              onClick={() => {
                const pname = (profileInput.trim() || selectedProfile || "Preset 1");
                updateCfg((prev) => ({
                  ...prev,
                  profiles: {
                    ...prev.profiles,
                    [pname]: { values: prev.values, runOrder: prev.runOrder, stopBreak: prev.stopBreak },
                  },
                }));
                setSelectedProfile(pname);
                setProfileInput("");
                setStatusMsg(`Saved profile "${pname}"`);
              }}
            >
              Save
            </button>
            {selectedProfile && cfgState.profiles[selectedProfile] && (
              <button
                className="btn-ghost-dank btn-xs"
                style={{ color: "#f87171" }}
                onClick={() => {
                  const target = selectedProfile;
                  updateCfg((prev) => {
                    const nextP = { ...prev.profiles };
                    delete nextP[target];
                    return { ...prev, profiles: nextP };
                  });
                  setSelectedProfile("");
                  setStatusMsg(`Deleted profile "${target}"`);
                }}
              >
                Del
              </button>
            )}
          </div>
        </div>

        {/* Sub-Tabs Bar */}
        <div style={{ display: "flex", gap: 2, padding: "0 14px", borderBottom: "1px solid var(--line)", background: "rgba(0,0,0,0.18)" }}>
          {[
            ...configTabs.map((t) => ({ id: t.id, label: t.label })),
            ...(capabilities.addons.length > 0 ? [{ id: "addons", label: `Addons (${capabilities.addons.length})` }] : []),
            ...(capabilities.supportsEquipment ? [{ id: "equipment", label: "Equipment" }] : []),
            ...(capabilities.supportsRunOrder ? [{ id: "runorder", label: "Run Order" }] : []),
            { id: "stop", label: "Stop & Break" },
            { id: "code", label: "Code" },
          ].map((t) => {
            const active = cfgTab === t.id;
            return (
              <button
                key={t.id}
                onClick={() => setCfgTab(t.id)}
                style={{
                  background: "transparent",
                  border: "none",
                  borderBottom: active ? "2px solid var(--kush)" : "2px solid transparent",
                  color: active ? "var(--frost)" : "#9aa5b5",
                  fontWeight: active ? 700 : 500,
                  fontSize: 12.5,
                  padding: "9px 12px",
                  cursor: "pointer",
                  transition: "color 120ms",
                }}
              >
                {t.label}
              </button>
            );
          })}
        </div>

        {/* Sub-Tab Body */}
        <div className="dank-scroll" style={{ flex: 1, minHeight: 0, overflowY: "auto", padding: "14px 16px", display: "flex", flexDirection: "column", gap: 12 }}>
          {activeCustomTab && activeCustomTab.groups.map((grp) => (
            <fieldset
              key={grp.title}
              style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 14px 12px", margin: 0, background: "rgba(0,0,0,0.18)" }}
            >
              <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)", letterSpacing: "0.03em" }}>
                {grp.title}
              </legend>
              {grp.note && <div style={{ fontSize: 11.5, color: "#9aa5b5", marginBottom: 8 }}>{grp.note}</div>}
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                {grp.fields.map((field, idx) => {
                  if (field.inlineWithPrev) return null;
                  const nextField = grp.fields[idx + 1]?.inlineWithPrev ? grp.fields[idx + 1] : null;
                  return (
                    <div key={field.key} style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 14 }}>
                      <ScriptFieldControl
                        field={field}
                        value={cfgState.values[field.key]}
                        onChange={(v) => updateCfg((prev) => ({ ...prev, values: { ...prev.values, [field.key]: v } }))}
                      />
                      {nextField && (
                        <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                          <span style={{ fontSize: 11.5, color: "#9aa5b5" }}>{nextField.label}:</span>
                          <input
                            type="number"
                            className="setting-text"
                            style={{ width: 64, fontSize: 12, padding: "3px 6px", textAlign: "right" }}
                            min={nextField.min}
                            max={nextField.max}
                            value={cfgState.values[nextField.key] ?? 0}
                            onChange={(e) => updateCfg((prev) => ({ ...prev, values: { ...prev.values, [nextField.key]: Number(e.target.value) } }))}
                          />
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </fieldset>
          ))}

          {cfgTab === "addons" && capabilities.addons.length > 0 && (
            <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 14px 12px", margin: 0, background: "rgba(0,0,0,0.18)" }}>
              <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Script Addons</legend>
              <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                {capabilities.addons.map((addon) => (
                  <label key={addon.id} style={{ display: "flex", alignItems: "flex-start", gap: 8, cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      checked={Boolean(cfgState.addons?.[addon.id] ?? addon.defaultEnabled)}
                      onChange={(e) => updateCfg((prev) => ({
                        ...prev,
                        addons: { ...(prev.addons ?? {}), [addon.id]: e.target.checked },
                      }))}
                      style={{ marginTop: 2 }}
                    />
                    <div>
                      <div style={{ fontSize: 12.5, fontWeight: 600, color: "var(--frost)" }}>{addon.name}</div>
                      <div style={{ fontSize: 11, color: "#9aa5b5" }}>{addon.description}</div>
                    </div>
                  </label>
                ))}
              </div>
            </fieldset>
          )}

          {cfgTab === "equipment" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "12px 14px", margin: 0, background: "rgba(0,0,0,0.18)" }}>
                <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Equipped Loadout &amp; Swapouts</legend>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 12 }}>
                  <div>
                    <div style={{ fontSize: 11, color: "#9aa5b5", marginBottom: 6 }}>PRIMARY GEAR (WEAPON / ABILITY / ARMOR / RING)</div>
                    <div style={{ display: "flex", gap: 6 }}>
                      {cfgState.equipment.map((itemId, i) => (
                        <ItemSlot key={`eq-${i}`} id={itemId} gameData={gameData} label={["WPN", "ABL", "ARM", "RNG"][i]} />
                      ))}
                    </div>
                  </div>
                  <div>
                    <div style={{ fontSize: 11, color: "#9aa5b5", marginBottom: 6 }}>SWAPOUT SLOTS (1–4)</div>
                    <div style={{ display: "flex", gap: 6 }}>
                      {cfgState.swapouts.map((itemId, i) => (
                        <ItemSlot key={`sw-${i}`} id={itemId} gameData={gameData} label={`SW${i + 1}`} />
                      ))}
                    </div>
                  </div>
                </div>
                <div style={{ marginTop: 12, display: "flex", gap: 8, alignItems: "center" }}>
                  <button
                    className="btn-kush btn-sm"
                    onClick={() => {
                      const inv = player?.inventory ?? [];
                      if (inv.length < 4) {
                        setStatusMsg("No live character equipment detected — connect in-game first.");
                        return;
                      }
                      const eq: [number, number, number, number] = [inv[0] ?? -1, inv[1] ?? -1, inv[2] ?? -1, inv[3] ?? -1];
                      const sw: [number, number, number, number] = [inv[4] ?? -1, inv[5] ?? -1, inv[6] ?? -1, inv[7] ?? -1];
                      updateCfg((prev) => ({ ...prev, equipment: eq, swapouts: sw }));
                      setStatusMsg(`Loaded equipped gear from ${player?.name || "live character"}`);
                    }}
                  >
                    Load Equipped
                  </button>
                  <button
                    className="btn-ghost-dank btn-sm"
                    onClick={() => updateCfg((prev) => ({ ...prev, equipment: [-1, -1, -1, -1], swapouts: [-1, -1, -1, -1] }))}
                  >
                    Clear Slots
                  </button>
                </div>
              </fieldset>

              <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 14px", margin: 0, background: "rgba(0,0,0,0.18)" }}>
                <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Gear Preset</legend>
                <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                  <select
                    className="sort-select"
                    style={{ minWidth: 180 }}
                    value={cfgState.activeEquipmentPreset}
                    onChange={(e) => {
                      const name = e.target.value;
                      const found = cfgState.equipmentPresets.find((p) => p.name === name);
                      updateCfg((prev) => ({
                        ...prev,
                        activeEquipmentPreset: name,
                        equipment: found ? [...found.slots] as [number, number, number, number] : prev.equipment,
                        swapouts: found ? [...found.swapouts] as [number, number, number, number] : prev.swapouts,
                      }));
                    }}
                  >
                    <option value="">-- Select Preset --</option>
                    {cfgState.equipmentPresets.map((p) => <option key={p.name} value={p.name}>{p.name}</option>)}
                  </select>
                  <input
                    type="text"
                    className="setting-text"
                    style={{ width: 140, fontSize: 11.5 }}
                    placeholder="New preset name…"
                    value={eqPresetInput}
                    onChange={(e) => setEqPresetInput(e.target.value)}
                  />
                  <button
                    className="btn-ghost-dank btn-sm"
                    onClick={() => {
                      const pname = eqPresetInput.trim() || cfgState.activeEquipmentPreset || `Gear ${cfgState.equipmentPresets.length + 1}`;
                      updateCfg((prev) => {
                        const filtered = prev.equipmentPresets.filter((p) => p.name !== pname);
                        return {
                          ...prev,
                          activeEquipmentPreset: pname,
                          equipmentPresets: [...filtered, { name: pname, slots: prev.equipment, swapouts: prev.swapouts }],
                        };
                      });
                      setEqPresetInput("");
                      setStatusMsg(`Saved equipment preset "${pname}"`);
                    }}
                  >
                    Save as new
                  </button>
                  {cfgState.activeEquipmentPreset && (
                    <button
                      className="btn-ghost-dank btn-sm"
                      style={{ color: "#f87171" }}
                      onClick={() => {
                        const target = cfgState.activeEquipmentPreset;
                        updateCfg((prev) => ({
                          ...prev,
                          activeEquipmentPreset: "",
                          equipmentPresets: prev.equipmentPresets.filter((p) => p.name !== target),
                        }));
                      }}
                    >
                      Delete
                    </button>
                  )}
                </div>
              </fieldset>
            </div>
          )}

          {cfgTab === "runorder" && (
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12, minHeight: 280 }}>
              {/* Left: Available Dungeons / Tasks */}
              <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 12px", margin: 0, display: "flex", flexDirection: "column", gap: 8, minHeight: 0, background: "rgba(0,0,0,0.18)" }}>
                <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Dungeons &amp; Tasks</legend>
                <div style={{ display: "flex", gap: 6 }}>
                  <input
                    type="text"
                    className="setting-text"
                    style={{ flex: 1, fontSize: 11.5 }}
                    placeholder="Search dungeon / task…"
                    value={taskSearch}
                    onChange={(e) => setTaskSearch(e.target.value)}
                  />
                  <select className="sort-select" style={{ width: 105, fontSize: 11.5 }} value={taskCat} onChange={(e) => setTaskCat(e.target.value)}>
                    <option value="All">All</option>
                    <option value="Realm">Realm</option>
                    <option value="Godlands">Godlands</option>
                    <option value="Endgame">Endgame</option>
                  </select>
                </div>
                <div className="dank-scroll" style={{ flex: 1, minHeight: 170, maxHeight: 230, overflowY: "auto", border: "1px solid var(--line)", borderRadius: 6, background: "rgba(0,0,0,0.25)" }}>
                  {filteredTasks.map((t) => {
                    const sel = selectedAvailTask === t.id;
                    const queued = cfgState.runOrder.includes(t.id);
                    return (
                      <div
                        key={t.id}
                        onClick={() => setSelectedAvailTask(t.id)}
                        onDoubleClick={() => updateCfg((prev) => ({ ...prev, runOrder: [...prev.runOrder, t.id] }))}
                        style={{
                          padding: "5px 8px",
                          fontSize: 12,
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          cursor: "pointer",
                          background: sel ? "rgba(116,255,33,0.14)" : "transparent",
                          color: "var(--frost)",
                        }}
                      >
                        <span>{t.name}</span>
                        <span style={{ fontSize: 10.5, color: queued ? "#4ade80" : "var(--mute)" }}>
                          {queued ? "✓ queued" : t.tag}
                        </span>
                      </div>
                    );
                  })}
                </div>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    className="btn-kush btn-xs"
                    disabled={!selectedAvailTask}
                    onClick={() => {
                      if (!selectedAvailTask) return;
                      updateCfg((prev) => ({ ...prev, runOrder: [...prev.runOrder, selectedAvailTask] }));
                    }}
                  >
                    Add &gt;
                  </button>
                  <button
                    className="btn-ghost-dank btn-xs"
                    onClick={() => updateCfg((prev) => ({ ...prev, runOrder: [...prev.runOrder, ...filteredTasks.map((t) => t.id)] }))}
                  >
                    Add all shown &gt;&gt;
                  </button>
                </div>
              </fieldset>

              {/* Right: Run Order */}
              <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 12px", margin: 0, display: "flex", flexDirection: "column", gap: 8, minHeight: 0, background: "rgba(0,0,0,0.18)" }}>
                <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Run order (top to bottom)</legend>
                <div className="dank-scroll" style={{ flex: 1, minHeight: 202, maxHeight: 262, overflowY: "auto", border: "1px solid var(--line)", borderRadius: 6, background: "rgba(0,0,0,0.25)" }}>
                  {cfgState.runOrder.length === 0 ? (
                    <div className="empty-text" style={{ padding: 12 }}>Queue empty — add tasks from the left.</div>
                  ) : (
                    cfgState.runOrder.map((tid, idx) => {
                      const meta = ROTMG_RUN_TASKS.find((x) => x.id === tid);
                      const sel = selectedRunIdx === idx;
                      return (
                        <div
                          key={`${tid}-${idx}`}
                          onClick={() => setSelectedRunIdx(idx)}
                          style={{
                            padding: "5px 8px",
                            fontSize: 12,
                            display: "flex",
                            justifyContent: "space-between",
                            alignItems: "center",
                            cursor: "pointer",
                            background: sel ? "rgba(116,255,33,0.14)" : "transparent",
                            color: "var(--frost)",
                          }}
                        >
                          <span>{idx + 1}. {meta?.name ?? tid}</span>
                          <span style={{ fontSize: 10.5, color: "var(--mute)" }}>{meta?.tag ?? "Task"}</span>
                        </div>
                      );
                    })
                  )}
                </div>
                <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                  <button
                    className="btn-ghost-dank btn-xs"
                    disabled={selectedRunIdx === null || selectedRunIdx <= 0}
                    onClick={() => {
                      if (selectedRunIdx === null || selectedRunIdx <= 0) return;
                      const i = selectedRunIdx;
                      updateCfg((prev) => {
                        const arr = [...prev.runOrder];
                        [arr[i - 1], arr[i]] = [arr[i], arr[i - 1]];
                        return { ...prev, runOrder: arr };
                      });
                      setSelectedRunIdx(i - 1);
                    }}
                  >
                    Up
                  </button>
                  <button
                    className="btn-ghost-dank btn-xs"
                    disabled={selectedRunIdx === null || selectedRunIdx >= cfgState.runOrder.length - 1}
                    onClick={() => {
                      if (selectedRunIdx === null || selectedRunIdx >= cfgState.runOrder.length - 1) return;
                      const i = selectedRunIdx;
                      updateCfg((prev) => {
                        const arr = [...prev.runOrder];
                        [arr[i + 1], arr[i]] = [arr[i], arr[i + 1]];
                        return { ...prev, runOrder: arr };
                      });
                      setSelectedRunIdx(i + 1);
                    }}
                  >
                    Down
                  </button>
                  <button
                    className="btn-ghost-dank btn-xs"
                    disabled={selectedRunIdx === null}
                    onClick={() => {
                      if (selectedRunIdx === null) return;
                      const i = selectedRunIdx;
                      updateCfg((prev) => ({ ...prev, runOrder: prev.runOrder.filter((_, idx) => idx !== i) }));
                      setSelectedRunIdx(null);
                    }}
                  >
                    Remove
                  </button>
                  <button
                    className="btn-ghost-dank btn-xs"
                    style={{ color: "#f87171" }}
                    onClick={() => { updateCfg((prev) => ({ ...prev, runOrder: [] })); setSelectedRunIdx(null); }}
                  >
                    Clear
                  </button>
                  <span style={{ marginLeft: "auto", fontSize: 11, color: "var(--mute)" }}>{cfgState.runOrder.length} tasks</span>
                </div>
              </fieldset>
            </div>
          )}

          {cfgTab === "stop" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 14px 12px", margin: 0, background: "rgba(0,0,0,0.18)" }}>
                <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Stop settings</legend>
                <div style={{ display: "flex", flexDirection: "column", gap: 9, fontSize: 12, color: "var(--frost)" }}>
                  <label style={{ display: "inline-flex", alignItems: "center", gap: 7, cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      checked={cfgState.stopBreak.stopOnNexus}
                      onChange={(e) => {
                        const v = e.target.checked;
                        updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, stopOnNexus: v } }));
                        setScriptSafety({ ...scriptSafety, stopOnNexus: v });
                      }}
                    />
                    Stop on Nexus escape
                  </label>
                  <div style={{ display: "flex", alignItems: "center", gap: 7 }}>
                    <label style={{ display: "inline-flex", alignItems: "center", gap: 7, cursor: "pointer" }}>
                      <input
                        type="checkbox"
                        checked={cfgState.stopBreak.stopOnLowHp}
                        onChange={(e) => {
                          const v = e.target.checked;
                          updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, stopOnLowHp: v } }));
                          setScriptSafety({ ...scriptSafety, guardHpPct: v ? cfgState.stopBreak.lowHpPct : 0 });
                        }}
                      />
                      Stop if HP drops below
                    </label>
                    <input
                      type="number"
                      className="setting-text"
                      style={{ width: 64, fontSize: 12, padding: "3px 6px", textAlign: "right" }}
                      min={5}
                      max={95}
                      value={cfgState.stopBreak.lowHpPct}
                      onChange={(e) => {
                        const v = Number(e.target.value) || 35;
                        updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, lowHpPct: v } }));
                        if (cfgState.stopBreak.stopOnLowHp) setScriptSafety({ ...scriptSafety, guardHpPct: v });
                      }}
                    />
                    <span style={{ color: "var(--mute)" }}>%</span>
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 7 }}>
                    <label style={{ display: "inline-flex", alignItems: "center", gap: 7, cursor: "pointer" }}>
                      <input
                        type="checkbox"
                        checked={cfgState.stopBreak.stopAfterEnabled}
                        onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, stopAfterEnabled: e.target.checked } }))}
                      />
                      Stop after
                    </label>
                    <input
                      type="number"
                      className="setting-text"
                      style={{ width: 68, fontSize: 12, padding: "3px 6px", textAlign: "right" }}
                      min={1}
                      value={cfgState.stopBreak.stopAfterAmount}
                      onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, stopAfterAmount: Math.max(1, Number(e.target.value) || 1) } }))}
                    />
                    <select
                      className="sort-select"
                      value={cfgState.stopBreak.stopAfterUnit}
                      onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, stopAfterUnit: e.target.value as any } }))}
                    >
                      <option value="Runs">Runs</option>
                      <option value="Minutes">Minutes</option>
                      <option value="Fame">Fame</option>
                    </select>
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                    <span style={{ color: "#cbd5e1" }}>On stop:</span>
                    <select
                      className="sort-select"
                      value={cfgState.stopBreak.onStopAction}
                      onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, onStopAction: e.target.value as any } }))}
                    >
                      <option value="Do Nothing">Do Nothing</option>
                      <option value="Stay in Nexus">Stay in Nexus</option>
                      <option value="Go to Vault">Go to Vault</option>
                      <option value="Close Client">Close Client</option>
                    </select>
                  </div>
                </div>
              </fieldset>

              <fieldset style={{ border: "1px solid rgba(255,255,255,0.12)", borderRadius: 8, padding: "10px 14px 12px", margin: 0, background: "rgba(0,0,0,0.18)" }}>
                <legend style={{ padding: "0 6px", fontSize: 11.5, fontWeight: 700, color: "var(--kush)" }}>Break settings</legend>
                <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: 7, fontSize: 12, color: "var(--frost)" }}>
                  <label style={{ display: "inline-flex", alignItems: "center", gap: 7, cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      checked={cfgState.stopBreak.breakEnabled}
                      onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, breakEnabled: e.target.checked } }))}
                    />
                    Break after
                  </label>
                  <input
                    type="number"
                    className="setting-text"
                    style={{ width: 60, fontSize: 12, padding: "3px 6px", textAlign: "right" }}
                    min={1}
                    value={cfgState.stopBreak.breakAfterRuns}
                    onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, breakAfterRuns: Math.max(1, Number(e.target.value) || 1) } }))}
                  />
                  <span>run(s) for</span>
                  <input
                    type="number"
                    className="setting-text"
                    style={{ width: 58, fontSize: 12, padding: "3px 6px", textAlign: "right" }}
                    min={1}
                    value={cfgState.stopBreak.breakMinMinutes}
                    onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, breakMinMinutes: Math.max(1, Number(e.target.value) || 1) } }))}
                  />
                  <span>to</span>
                  <input
                    type="number"
                    className="setting-text"
                    style={{ width: 58, fontSize: 12, padding: "3px 6px", textAlign: "right" }}
                    min={1}
                    value={cfgState.stopBreak.breakMaxMinutes}
                    onChange={(e) => updateCfg((prev) => ({ ...prev, stopBreak: { ...prev.stopBreak, breakMaxMinutes: Math.max(1, Number(e.target.value) || 1) } }))}
                  />
                  <span>minutes</span>
                </div>
              </fieldset>
            </div>
          )}

          {cfgTab === "code" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 8, flex: 1, minHeight: 240 }}>
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                {selectedScript && selectedScript.files.length > 1 ? (
                  <select className="sort-select" style={{ maxWidth: 260 }} value={activeFile} onChange={(e) => loadFile(e.target.value)}>
                    {selectedScript.files.map((f) => <option key={f} value={f}>{f}</option>)}
                  </select>
                ) : (
                  <input type="text" className="setting-text" style={{ width: 220 }} value={activeFile} onChange={(e) => setActiveFile(e.target.value)} placeholder="script_name.mjs" />
                )}
                <div style={{ display: "flex", gap: 6 }}>
                  <button className={flowMode ? "btn-kush btn-xs" : "btn-ghost-dank btn-xs"} onClick={() => setFlowMode((v) => !v)}>
                    {flowMode ? "Hide Flow Builder" : "Flow Builder"}
                  </button>
                  <button className="btn-ghost-dank btn-xs" onClick={saveScript}>Save File</button>
                </div>
              </div>
              {flowMode && (
                <div style={{ display: "flex", flexDirection: "column", gap: 6, padding: 8, borderRadius: 6, background: "rgba(0,0,0,0.28)", border: "1px solid var(--line)" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 11.5 }}>
                    <strong style={{ color: "var(--kush)" }}>FLOW STEPS</strong>
                    <div style={{ display: "flex", gap: 6 }}>
                      <button className="btn-ghost-dank btn-xs" onClick={() => setFlowSteps((s) => [...s, { type: "wait", arg1: "500", arg2: "" }])}>+ Step</button>
                      <button
                        className="btn-kush btn-xs"
                        onClick={() => {
                          setContent(compileFlowToSdk(flowSteps));
                          if (!activeFile.endsWith(".mjs") && !activeFile.endsWith(".js")) setActiveFile("flow-script.mjs");
                          setFlowMode(false);
                          setStatusMsg("Compiled flow steps into @dankrealm/sdk script");
                        }}
                      >
                        Compile to SDK
                      </button>
                    </div>
                  </div>
                  {flowSteps.map((step, idx) => (
                    <div key={idx} style={{ display: "flex", gap: 6, alignItems: "center" }}>
                      <select
                        className="sort-select"
                        value={step.type}
                        onChange={(e) => setFlowSteps((prev) => prev.map((it, i) => i === idx ? { ...it, type: e.target.value as any } : it))}
                      >
                        <option value="walk">Walk To (X, Y)</option>
                        <option value="portal">Enter Portal</option>
                        <option value="follow">Follow Player</option>
                        <option value="tpquest">TP Quest (/pq)</option>
                        <option value="wait">Wait (ms)</option>
                        <option value="connect">Connect Server</option>
                        <option value="onMapChanged">Trigger: On Map Changed</option>
                        <option value="onHpBelow">Trigger: If HP% Below</option>
                        <option value="onBagDropped">Trigger: On Bag Dropped</option>
                      </select>
                      {step.type !== "tpquest" && (
                        <input
                          type="text"
                          className="setting-text"
                          style={{ width: 110, fontSize: 11 }}
                          placeholder={step.type === "walk" ? "X" : step.type === "wait" ? "ms" : "Name / Server"}
                          value={step.arg1}
                          onChange={(e) => setFlowSteps((prev) => prev.map((it, i) => i === idx ? { ...it, arg1: e.target.value } : it))}
                        />
                      )}
                      {step.type === "walk" && (
                        <input
                          type="text"
                          className="setting-text"
                          style={{ width: 80, fontSize: 11 }}
                          placeholder="Y"
                          value={step.arg2}
                          onChange={(e) => setFlowSteps((prev) => prev.map((it, i) => i === idx ? { ...it, arg2: e.target.value } : it))}
                        />
                      )}
                      <button className="btn-ghost-dank btn-xs" style={{ color: "#f87171", marginLeft: "auto" }} onClick={() => setFlowSteps((prev) => prev.filter((_, i) => i !== idx))}>×</button>
                    </div>
                  ))}
                </div>
              )}
              <textarea
                className="dank-scroll"
                value={content}
                onChange={(e) => setContent(e.target.value)}
                style={{ flex: 1, minHeight: 200, background: "rgba(0,0,0,0.28)", color: "var(--frost)", border: "1px solid var(--line)", borderRadius: 8, padding: 10, fontFamily: "monospace", fontSize: 12, resize: "none" }}
              />
            </div>
          )}

          {scriptLogs.length > 0 && (
            <div style={{ position: "relative", marginTop: 4 }}>
              <button
                className="btn-ghost-dank btn-xs"
                style={{ position: "absolute", top: 4, right: 6, zIndex: 2 }}
                onClick={() => navigator.clipboard.writeText(scriptLogs.join("\n")).catch(() => {})}
                title="Copy script console output"
              >
                Copy
              </button>
              <div className="dank-scroll" style={{ maxHeight: 88, overflowY: "auto", background: "rgba(0,0,0,0.34)", border: "1px solid var(--line)", borderRadius: 6, padding: "6px 8px", fontFamily: "monospace", fontSize: 11, color: "#cbd5e1", lineHeight: 1.4 }}>
                {scriptLogs.map((l, i) => <div key={i}>{l}</div>)}
              </div>
            </div>
          )}
        </div>

        {/* Sticky Bottom Action Bar */}
        <div style={{ padding: "10px 16px", borderTop: "1px solid var(--line)", background: "rgba(0,0,0,0.22)", display: "flex", alignItems: "center", gap: 10 }}>
          <button
            className="btn-ghost-dank btn-sm"
            style={{ color: "#f87171" }}
            onClick={() => {
              const reset = buildDefaultScriptConfig(configTabs);
              setCfgState((prev) => {
                const next = { ...reset, profiles: prev.profiles, equipmentPresets: prev.equipmentPresets };
                saveScriptConfig(activeScriptId, next);
                return next;
              });
              setStatusMsg("Reset script config to defaults");
            }}
          >
            Reset to defaults
          </button>
          {(scriptStatus || statusMsg) && (
            <span style={{ fontSize: 11.5, color: "#4ade80", flex: 1, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
              {scriptStatus || statusMsg}
            </span>
          )}
          {!(scriptStatus || statusMsg) && <span style={{ flex: 1 }} />}
          {scriptRunning ? (
            <button className="btn-ghost-dank btn-sm btn-stop" style={{ minWidth: 140, fontWeight: 700 }} onClick={onStopScript}>
              Stop Script
            </button>
          ) : (
            <button
              className="btn-kush btn-sm"
              style={{ minWidth: 140, fontWeight: 700 }}
              onClick={() => onRunScript(selectedScript ?? undefined, activeFile, content, cfgState)}
            >
              Start
            </button>
          )}
        </div>

        {deleteTarget && (
          <div
            style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.65)", zIndex: 9999, display: "flex", alignItems: "center", justifyContent: "center" }}
            onClick={() => setDeleteTarget(null)}
          >
            <div
              style={{ background: "var(--panel)", border: "1px solid var(--line)", borderRadius: 10, padding: "18px 22px", minWidth: 340 }}
              onClick={(e) => e.stopPropagation()}
            >
              <div style={{ fontWeight: 700, fontSize: 14, color: "#f87171", marginBottom: 6 }}>Delete Script?</div>
              <div style={{ fontSize: 12.5, color: "#cbd5e1", marginBottom: 14 }}>
                Permanently delete <strong>{deleteTarget.name}</strong> from disk?
              </div>
              <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
                <button className="btn-ghost-dank btn-sm" onClick={() => setDeleteTarget(null)}>Cancel</button>
                <button
                  className="btn-sm"
                  style={{ background: "#dc2626", color: "#fff", border: "none", borderRadius: 6, padding: "6px 12px", fontWeight: 600, cursor: "pointer" }}
                  onClick={() => {
                    const target = deleteTarget;
                    const rel = target.isPackage ? target.id : target.entry;
                    const dir = scriptsDir.trim() || null;
                    invoke("delete_script_package", { name: rel, dir })
                      .then(() => {
                        if (selectedScript?.id === target.id) setSelectedScript(null);
                        setStatusMsg(`Deleted ${target.name}`);
                        refresh();
                      })
                      .catch(() => setStatusMsg("Failed to delete script"));
                    setDeleteTarget(null);
                  }}
                >
                  Delete
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   SETTINGS TAB
   ═══════════════════════════════════════════════════════════════════════════ */

function SettingsTab({
  getExportJson, onImportConfig, onResetConfig, saveDir, setSaveDir, scriptsDir, setScriptsDir, mapAutoProfile, setMapAutoProfile, optimizedLaunch, setOptimizedLaunch,
}: {
  getExportJson: () => string;
  onImportConfig: (json: string) => void;
  onResetConfig: () => void;
  saveDir: string;
  setSaveDir: (v: string) => void;
  scriptsDir: string;
  setScriptsDir: (v: string) => void;
  mapAutoProfile: boolean;
  setMapAutoProfile: (v: boolean) => void;
  optimizedLaunch: boolean;
  setOptimizedLaunch: (v: boolean) => void;
}) {
  const [strain, setStrain] = useState(() => document.documentElement.getAttribute("data-strain") ?? "og");
  const [winHotkey, setWinHotkey] = useState(() => localStorage.getItem("dank_window_hotkey") || "");
  const [capturingWinKey, setCapturingWinKey] = useState(false);
  const [profileName, setProfileName] = useState("Default");
  const [profiles, setProfiles] = useState<Record<string, string>>(() => {
    try { return JSON.parse(localStorage.getItem("dank_profiles_v1") || "{}"); } catch { return {}; }
  });
  const [profileMsg, setProfileMsg] = useState("");

  useEffect(() => {
    if (!capturingWinKey) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setCapturingWinKey(false);
        return;
      }
      const next = (e.key === "Backspace" || e.key === "Delete") ? "" : e.key.toUpperCase();
      setWinHotkey(next);
      setCapturingWinKey(false);
      try { localStorage.setItem("dank_window_hotkey", next); } catch {}
      invoke("set_window_toggle_hotkey", { hotkey: next }).catch(() => {});
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [capturingWinKey]);

  useEffect(() => {
    try { localStorage.setItem("dank_profiles_v1", JSON.stringify(profiles)); } catch {}
  }, [profiles]);

  const changeStrain = (s: string) => {
    document.documentElement.setAttribute("data-strain", s);
    setStrain(s);
  };

  const handleSaveProfile = () => {
    const name = profileName.trim();
    if (!name) return;
    setProfiles((prev) => ({ ...prev, [name]: getExportJson() }));
    setProfileMsg(`Saved profile "${name}"`);
  };

  const handleExportFile = () => {
    const blob = new Blob([getExportJson()], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `dankrealm-${profileName.trim() || "config"}.json`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const handleImportFile = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    file.text().then((txt) => {
      onImportConfig(txt);
      setProfileMsg(`Loaded ${file.name}`);
    }).catch(() => {});
    e.target.value = "";
  };

  return (
    <div className="settings-tab animate-fade-in">
      <div className="card" style={{ maxWidth: 640 }}>
        <div className="card-label">APPEARANCE</div>
        <SettingRow label="Theme">
          <select className="sort-select" value={strain} onChange={(e) => changeStrain(e.target.value)}>
            <option value="og">OG Kush</option>
            <option value="haze">Purple Haze</option>
            <option value="dream">Blue Dream</option>
            <option value="diesel">Sour Diesel</option>
            <option value="lights">Northern Lights</option>
          </select>
        </SettingRow>
        <SettingRow label="Open / Minimize Window Hotkey" hint="Global keybind to unminimize & focus DankRealm, or minimize it when focused.">
          <div style={{ display: "flex", gap: 6 }}>
            <button className="btn-ghost-dank btn-sm" onClick={() => setCapturingWinKey(true)}>
              {capturingWinKey ? "Press key… (Esc)" : (winHotkey || "Unbound")}
            </button>
            {winHotkey && (
              <button
                className="btn-ghost-dank btn-xs"
                onClick={() => {
                  setWinHotkey("");
                  try { localStorage.setItem("dank_window_hotkey", ""); } catch {}
                  invoke("set_window_toggle_hotkey", { hotkey: "" }).catch(() => {});
                }}
              >
                Clear
              </button>
            )}
          </div>
        </SettingRow>
      </div>
      <div className="card" style={{ maxWidth: 640, marginTop: 12 }}>
        <div className="card-label">PATHS &amp; STORAGE</div>
        <SettingRow label="Default save location">
          <input type="text" className="setting-text" style={{ width: 260 }} value={saveDir} onChange={(e) => setSaveDir(e.target.value)} />
        </SettingRow>
        <SettingRow label="Scripts directory">
          <input type="text" className="setting-text" style={{ width: 260 }} value={scriptsDir} onChange={(e) => setScriptsDir(e.target.value)} />
        </SettingRow>
        <SettingRow label="Metadata cache"><span className="setting-text-ro">%LOCALAPPDATA%/DankRealm/il2cpp-meta/</span></SettingRow>
        <SettingRow label="Game directory"><span className="setting-text-ro">Auto-detected</span></SettingRow>
        <SettingRow label="Map profile auto-switch">
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "#cbd5e1", cursor: "pointer" }}>
            <input type="checkbox" checked={mapAutoProfile} onChange={(e) => setMapAutoProfile(e.target.checked)} />
            Auto-enable Anti-Lag &amp; Unified Dodge in endgame dungeons
          </label>
        </SettingRow>
        <SettingRow label="Optimized launcher args" hint="Passes -nolog -screen-quality Fastest to RotMG Exalt when launching.">
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "#cbd5e1", cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={optimizedLaunch}
              onChange={(e) => {
                const v = e.target.checked;
                setOptimizedLaunch(v);
                try { localStorage.setItem("dank_optimized_launch", v ? "1" : "0"); } catch {}
              }}
            />
            Low-overhead launch flags (-nolog -screen-quality Fastest)
          </label>
        </SettingRow>
      </div>
      <div className="card" style={{ maxWidth: 640, marginTop: 12 }}>
        <div className="card-label">PROFILES &amp; BACKUP</div>
        <div style={{ display: "flex", gap: 8, marginBottom: 10 }}>
          <input type="text" className="setting-text" style={{ flex: 1 }} placeholder="Profile name (e.g. O3, FameFarm)…" value={profileName} onChange={(e) => setProfileName(e.target.value)} />
          <button className="btn-kush btn-sm" onClick={handleSaveProfile}>Save Profile</button>
          <button className="btn-ghost-dank btn-sm" onClick={handleExportFile}>Export File</button>
          <label className="btn-ghost-dank btn-sm" style={{ cursor: "pointer", display: "inline-flex", alignItems: "center" }}>
            Load File
            <input type="file" accept=".json,application/json" style={{ display: "none" }} onChange={handleImportFile} />
          </label>
          <button className="btn-ghost-dank btn-sm" style={{ color: "#f87171" }} onClick={onResetConfig}>Reset Defaults</button>
        </div>
        {Object.keys(profiles).length > 0 && (
          <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
            {Object.entries(profiles).map(([pname, pjson]) => (
              <div key={pname} style={{ display: "inline-flex", alignItems: "center", gap: 6, padding: "4px 8px", borderRadius: 6, background: "rgba(255,255,255,0.05)", border: "1px solid rgba(255,255,255,0.1)" }}>
                <span style={{ fontSize: 12, color: "var(--frost)" }}>{pname}</span>
                <button className="btn-ghost-dank btn-xs" onClick={() => { onImportConfig(pjson); setProfileName(pname); setProfileMsg(`Loaded profile "${pname}"`); }}>Load</button>
                <button className="btn-ghost-dank btn-xs" style={{ color: "#f87171" }} onClick={() => setProfiles((prev) => { const n = { ...prev }; delete n[pname]; return n; })}>×</button>
              </div>
            ))}
          </div>
        )}
        {profileMsg && <div style={{ fontSize: 11.5, color: "#4ade80", marginTop: 8 }}>{profileMsg}</div>}
      </div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   PLUGIN SYNC HELPERS
   ═══════════════════════════════════════════════════════════════════════════ */

function buildDefaultPluginValues(): Record<string, any> {
  const init: Record<string, any> = {};
  for (const p of PLUGIN_DEFINITIONS) {
    for (const s of p.settings) {
      if (s.default !== undefined) {
        init[`${p.id}.${s.key}`] = s.type === "select" ? Number(s.default) : s.default;
      }
    }
  }
  return init;
}

function sendDllSetting(pluginId: string, key: string, value: any) {
  invoke("set_plugin_setting", { plugin: pluginId, key, value }).catch(() => {});
}

function sendProxySetting(key: string, value: any) {
  invoke("set_proxy_plugin", { key, value }).catch(() => {});
}

/**
 * Push a plugin's enable/disable state and all its relevant settings to the
 * Rust backend (DLL cache + proxy config). Safe to call before DLL connects.
 */
function syncPluginToBackend(plugin: PluginDef, vals: Record<string, any>) {
  const v = (key: string, fallback?: any) => vals[`${plugin.id}.${key}`] ?? fallback;
  const on = plugin.enabled;

  // Proxy-only plugins
  if (plugin.id === "glow") {
    if (on) {
      sendProxySetting("_ui_glowColor", v("_ui_glowColor", "0"));
    } else {
      sendProxySetting("_ui_glowColor", -1);
    }
    return;
  }
  if (plugin.id === "anti-debuffs") {
    for (const s of plugin.settings) {
      if (s.key.startsWith("_ui_ignore")) {
        sendProxySetting(s.key, on ? !!v(s.key, false) : false);
      }
    }
    return;
  }
  if (plugin.id === "auto-eat") {
    sendProxySetting("_ui_autoEatEnabled", on);
    if (on) {
      for (const s of plugin.settings) {
        if (s.key.startsWith("_ui_")) {
          const sv = v(s.key, s.default);
          if (sv !== undefined) sendProxySetting(s.key, sv);
        }
      }
    }
    return;
  }
  if (plugin.id === "anti-lag") {
    sendProxySetting("_ui_antiLagEnabled", on);
    if (on) {
      sendProxySetting("_ui_hideOtherPlayers", !!v("_ui_hideOtherPlayers", false));
      sendProxySetting("_ui_showGuildPlayers", !!v("_ui_showGuildPlayers", true));
      sendProxySetting("_ui_allyPlayerSize", Number(v("_ui_allyPlayerSize", 100)));
      sendProxySetting("_ui_localPlayerSize", Number(v("_ui_localPlayerSize", 100)));
      sendProxySetting("_ui_petVisibility", Number(v("_ui_petVisibility", "0")));
      sendProxySetting("_ui_stripParticles", !!v("_ui_stripParticles", true));
      sendProxySetting("_ui_stripProjectileVisuals", !!v("_ui_stripProjectileVisuals", true));
    }
    return;
  }
  if (plugin.id === "chat-filter") {
    sendProxySetting("_ui_chatFilterEnabled", on);
    if (on) {
      sendProxySetting("_ui_blockAds", !!v("_ui_blockAds", true));
      sendProxySetting("_ui_blockOryx", !!v("_ui_blockOryx", false));
      sendProxySetting("_ui_blockServerMsg", !!v("_ui_blockServerMsg", false));
    }
    return;
  }
  if (plugin.id === "damage-sniffer") {
    sendProxySetting("_ui_damageSnifferEnabled", on);
    if (on) sendProxySetting("_ui_logHits", !!v("_ui_logHits", false));
    return;
  }
  if (plugin.id === "packet-logger") {
    sendProxySetting("_ui_packetLoggerEnabled", on);
    if (on) {
      sendProxySetting("_ui_logServer", !!v("_ui_logServer", true));
      sendProxySetting("_ui_logClient", !!v("_ui_logClient", false));
    }
    return;
  }

  // Send all non-_ui_ settings first when enabled, or force off when disabled
  if (plugin.id === "auto-dodge") {
    const mode = Number(v("autoDodgeMode", 7));
    sendDllSetting(plugin.id, "autoDodgeMode", on ? mode : 0);
    if (v("_ui_capFps60", false)) {
      sendDllSetting(plugin.id, "targetFrameRate", on && mode > 0 ? 60 : -1);
    }
    if (on) {
      for (const s of plugin.settings) {
        if (!s.key.startsWith("_ui_") && s.key !== "autoDodgeMode" && s.type !== "button") {
          const sv = v(s.key);
          if (sv !== undefined) sendDllSetting(plugin.id, s.key, sv);
        }
      }
    }
    return;
  }

  if (plugin.id === "auto-loot") {
    sendProxySetting("_ui_autoLootEnabled", on);
    sendDllSetting(plugin.id, "bagLooterEnabled", false);
    if (on) {
      for (const s of plugin.settings) {
        if (s.key.startsWith("_ui_")) {
          const sv = v(s.key, s.default);
          if (sv !== undefined) sendProxySetting(s.key, sv);
        }
      }
    }
    return;
  }

  if (plugin.id === "big-loot-bags") {
    sendProxySetting("_ui_bigLootBags", on);
    if (on) {
      sendProxySetting("_ui_bagScale", Number(v("_ui_bagScale", 175)));
      sendProxySetting("_ui_bagScaleFilter", v("_ui_bagScaleFilter", "0"));
    }
    return;
  }

  if (plugin.id === "auto-shoot") {
    sendDllSetting("auto-aim", "autoFireEnabled", on);
    return;
  }
  if (plugin.id === "trade-guard") {
    sendProxySetting("_ui_tradeGuardEnabled", on);
    if (on) sendProxySetting("_ui_tradeGuardMs", Number(v("_ui_tradeGuardMs", 1500)));
    return;
  }
  if (plugin.id === "hitless") {
    sendProxySetting("_ui_suppressPlayerHit", on);
    return;
  }
  if (plugin.id === "auto-recon") {
    sendProxySetting("_ui_autoReconnectOnNexus", on);
    return;
  }
  if (plugin.id === "teleport") {
    sendProxySetting("_ui_safeTpGuard", on ? !!v("_ui_safeTpGuard", true) : false);
    sendProxySetting("_ui_bootsOnGroundGuard", on ? !!v("_ui_bootsOnGroundGuard", false) : false);
    return;
  }
  if (plugin.id === "connect-tools" || plugin.id === "dungeon-tp" || plugin.id === "ping-watcher") {
    return;
  }
  if (plugin.id === "portal-tools") {
    sendProxySetting("_ui_bigPortals", on && !!v("_ui_bigPortals", true));
    if (on) {
      sendProxySetting("_ui_portalScale", Number(v("_ui_portalScale", 200)));
    }
    return;
  }

  if (plugin.id === "endgame-callouts") {
    sendDllSetting(plugin.id, "endgameOverlay", on);
    return;
  }

  if (plugin.id === "aoe-danger") {
    sendDllSetting(plugin.id, "aoeDangerOverlay", on);
    return;
  }

  if (plugin.id === "safe-walk") {
    sendDllSetting(plugin.id, "udodgeSafeWalk", on);
    sendDllSetting(plugin.id, "pjdodgeSafeWalk", on);
    sendDllSetting(plugin.id, "reppAvoidHazards", on);
    return;
  }

  if (plugin.id === "anti-afk") {
    sendProxySetting("_ui_antiAfk", on);
    if (on) {
      sendProxySetting("_ui_antiAfkIntervalSec", Number(v("_ui_antiAfkIntervalSec", 240)));
    }
    return;
  }

  if (plugin.id === "fps-setter") {
    sendDllSetting(plugin.id, "targetFrameRate", on ? Number(v("targetFrameRate", -1)) : -1);
    return;
  }

  if (plugin.id === "camera-controls") {
    sendDllSetting(plugin.id, "cameraZoomActive", on ? !!v("cameraZoomActive", false) : false);
    sendDllSetting(plugin.id, "cameraAngleActive", on ? !!v("cameraAngleActive", false) : false);
    sendDllSetting(plugin.id, "cameraCenteringActive", on ? !!v("cameraCenteringActive", false) : false);
    if (on) {
      sendDllSetting(plugin.id, "cameraZoomValue", Number(v("cameraZoomValue", 8)));
      sendDllSetting(plugin.id, "cameraAngleValue", Number(v("cameraAngleValue", 0)));
      sendDllSetting(plugin.id, "cameraCentered", !!v("cameraCentered", true));
    }
    return;
  }

  if (plugin.id === "spoofing") {
    sendProxySetting("_ui_spoofName", on ? !!v("_ui_spoofName", false) : false);
    sendProxySetting("_ui_displayedName", String(v("_ui_displayedName", "Streamer")));
    sendProxySetting("_ui_spoofStars", on ? !!v("_ui_spoofStars", false) : false);
    sendProxySetting("_ui_displayedStars", Number(v("_ui_displayedStars", 0)));
    sendProxySetting("_ui_spoofGuild", on ? !!v("_ui_spoofGuild", false) : false);
    sendProxySetting("_ui_displayedGuild", String(v("_ui_displayedGuild", "")));
    sendDllSetting(plugin.id, "skinOverrideEnabled", on ? !!v("skinOverrideEnabled", false) : false);
    sendDllSetting(plugin.id, "petSkinOverrideEnabled", on ? !!v("petSkinOverrideEnabled", false) : false);
    sendDllSetting(plugin.id, "titleOverrideEnabled", on ? !!v("titleOverrideEnabled", false) : false);
    sendDllSetting(plugin.id, "entranceOverrideEnabled", on ? !!v("entranceOverrideEnabled", false) : false);
    if (on) {
      for (const k of ["skinOverrideId", "petSkinOverrideId", "titleOverrideId", "entranceOverrideId"]) {
        const sv = v(k);
        if (sv !== undefined && sv !== "") sendDllSetting(plugin.id, k, sv);
      }
    }
    return;
  }

  // Standard DLL/hybrid plugins with a primary boolean enable key
  const primaryKeyMap: Record<string, string> = {
    "auto-aim": "autoAimEnabled",
    "killaura": "killauraEnabled",
    "auto-ability": "autoAbilityEnabled",
    "auto-nexus": "autoNexusEnabled",
    "collider": "colliderEnabled",
    "noclip": "playerNoclipEnabled",
    "follow": "followEntityActive",
    "socket": "socketHotkeyActive",
  };
  const primaryKey = primaryKeyMap[plugin.id];
  if (primaryKey) {
    sendDllSetting(plugin.id, primaryKey, on);
  }
  if (plugin.id === "auto-aim" && !on) {
    sendDllSetting(plugin.id, "autoFireEnabled", false);
    sendDllSetting(plugin.id, "projectileNoclipEnabled", false);
  }
  if (on) {
    for (const s of plugin.settings) {
      if (s.key.startsWith("_ui_") && (plugin.id === "auto-nexus" || plugin.id === "killaura" || plugin.id === "auto-ability")) {
        const sv = v(s.key);
        if (sv !== undefined) sendProxySetting(s.key, sv);
      } else if (!s.key.startsWith("_ui_") && s.key !== primaryKey && s.type !== "button") {
        const sv = v(s.key);
        if (sv !== undefined) sendDllSetting(plugin.id, s.key, sv);
      }
    }
  }
  if (plugin.id === "noclip" && !on) {
    sendDllSetting(plugin.id, "playerNoclipActive", false);
  }
  if (plugin.id === "speed-hack" && !on) {
    sendDllSetting(plugin.id, "speedHackMult", 1.0);
  }
  if (plugin.id === "follow" && !on) {
    sendDllSetting(plugin.id, "walkTargetActive", false);
  }
}

/* ═══════════════════════════════════════════════════════════════════════════
   APP ROOT
   ═══════════════════════════════════════════════════════════════════════════ */

export default function App() {
  const [tab, setTab] = useState<TabId>("home");
  const [status, setStatus] = useState<AppStatus>(DEFAULT_STATUS);
  const [player, setPlayer] = useState<PlayerData | undefined>();
  const [portals, setPortals] = useState<PortalInfo[]>([]);
  const [realmHeroesLeft, setRealmHeroesLeft] = useState<number | null>(null);
  const [saveDir, setSaveDir] = useState(() => localStorage.getItem("dank_save_dir") || "%LOCALAPPDATA%\\DankRealm\\");
  const [scriptsDir, setScriptsDir] = useState(() => localStorage.getItem("dank_scripts_dir") || `${localStorage.getItem("dank_save_dir") || "%LOCALAPPDATA%\\DankRealm\\"}scripts`);
  const [selectedScript, setSelectedScript] = useState<ScriptPackageInfo | null>(null);
  const [scriptRunning, setScriptRunning] = useState(false);

  useEffect(() => {
    try { localStorage.setItem("dank_save_dir", saveDir); } catch {}
  }, [saveDir]);

  useEffect(() => {
    try { localStorage.setItem("dank_scripts_dir", scriptsDir); } catch {}
  }, [scriptsDir]);

  const scriptAbortRef = useRef<AbortController | null>(null);
  const [scriptStatus, setScriptStatus] = useState("");
  const [scriptLogs, setScriptLogs] = useState<string[]>([]);
  const [scriptSafety, setScriptSafety] = useState<ScriptSafetyConfig>(DEFAULT_SCRIPT_SAFETY);
  const [whiteBagCount, setWhiteBagCount] = useState(0);
  const [soulboundDmg, setSoulboundDmg] = useState<{ boss: string; dmg: number; damaging?: boolean; berserk?: boolean } | null>(null);
  const [realmAlert, setRealmAlert] = useState<{ kind: string; text: string; ts: number } | null>(null);
  const [lootNotifs, setLootNotifs] = useState<{ bagLabel: string; items: string[]; mapName: string; ts: number }[]>([]);
  const [bossPhaseAlert, setBossPhaseAlert] = useState<{ bossName: string; pct: number; threshold: number; ts: number } | null>(null);
  const [realmTimeline, setRealmTimeline] = useState<{ text: string; ts: number }[]>([]);
  const [tinkererPots, setTinkererPots] = useState<Record<string, number>>({});
  const [realmDeck, setRealmDeck] = useState<RealmDeckEntry[]>([]);
  const [marketDeals, setMarketDeals] = useState<{ seller: string; kind: string; text: string; ts: number }[]>([]);
  const lastAutoTpRef = useRef<Record<string, number>>({});
  const [mapAutoProfile, setMapAutoProfile] = useState(() => localStorage.getItem("dank_map_auto_profile") === "1");
  const calledPortalsRef = useRef<Set<number>>(new Set());

  useEffect(() => {
    try { localStorage.setItem("dank_map_auto_profile", mapAutoProfile ? "1" : "0"); } catch {}
  }, [mapAutoProfile]);

  const handleStopSelectedScript = useCallback(() => {
    scriptAbortRef.current?.abort();
    scriptAbortRef.current = null;
    setScriptRunning(false);
    setScriptStatus("Stopped");
    invoke("clear_walk_target").catch(() => {});
    invoke("set_script_active", { active: false }).catch(() => {});
  }, []);

  const handleRunSelectedScript = useCallback(async (pkg?: ScriptPackageInfo, inlineEntry?: string, inlineCode?: string, scriptConfig?: ScriptConfigState) => {
    const target = pkg ?? selectedScript;
    const entry = target?.entry ?? inlineEntry ?? "starter.txt";
    const label = target?.name ?? entry;
    const resolvedCfg = scriptConfig ?? (target ? loadScriptConfig(target.id, resolveScriptTabs(target.id, target.name, target.configSchema)) : undefined);
    scriptAbortRef.current?.abort();
    const ctrl = new AbortController();
    scriptAbortRef.current = ctrl;
    if (target) setSelectedScript(target);
    setScriptRunning(true);
    setScriptStatus(`Running ${label}...`);
    setScriptLogs([]);
    await runDankScript(entry, scriptsDir.trim() || null, ctrl.signal, {
      onLog: (line) => setScriptLogs((prev) => [...prev.slice(-39), line]),
      onStatus: (msg) => setScriptStatus(msg),
      onDone: () => {
        if (scriptAbortRef.current === ctrl) {
          scriptAbortRef.current = null;
          setScriptRunning(false);
        }
      },
    }, scriptSafety, target ? undefined : inlineCode, resolvedCfg);
  }, [selectedScript, scriptsDir, scriptSafety]);
  const [callouts, setCallouts] = useState<{ caller: string; text: string; ts: number }[]>([]);

  useEffect(() => {
    const u1 = listen<{ kind: string; text: string; ts: number }>("realm-alert", (ev) => {
      setRealmAlert(ev.payload);
      setRealmTimeline((prev) => [{ text: ev.payload.text, ts: ev.payload.ts }, ...prev].slice(0, 10));
      playSoftChime(880);
    });
    const u2 = listen<{ bagLabel: string; isWhiteOrRed: boolean; items: string[]; mapName: string; ts: number }>("rare-bag-spawn", (ev) => {
      setLootNotifs((prev) => [ev.payload, ...prev].slice(0, 20));
      if (ev.payload.isWhiteOrRed) {
        setWhiteBagCount((c) => c + 1);
        playSoftChime(1046);
        setTimeout(() => playSoftChime(1318), 110);
      } else {
        playSoftChime(784);
      }
    });
    const u3 = listen<{ targetName: string; damage: number; isBoss: boolean; damaging?: boolean; berserk?: boolean }>("damage-sniffer-outgoing", (ev) => {
      if (ev.payload.damage > 0 && ev.payload.isBoss) {
        setSoulboundDmg((prev) => {
          const same = prev && prev.boss === ev.payload.targetName;
          return {
            boss: ev.payload.targetName,
            dmg: (same ? prev.dmg : 0) + ev.payload.damage,
            damaging: ev.payload.damaging,
            berserk: ev.payload.berserk,
          };
        });
      }
    });
    const u4 = listen<{ bossName: string; pct: number; threshold: number; ts: number }>("boss-phase-alert", (ev) => {
      setBossPhaseAlert(ev.payload);
      playSoftChime(660);
    });
    const u5 = listen<{ itemName: string }>("auto-loot-pickup", (ev) => {
      const m = /Potion of ([A-Za-z]+)/i.exec(ev.payload.itemName || "");
      if (m) {
        const stat = m[1];
        setTinkererPots((prev) => ({ ...prev, [stat]: (prev[stat] ?? 0) + 1 }));
      }
    });
    invoke<RealmDeckEntry[]>("get_realm_deck").then((list) => setRealmDeck(list ?? [])).catch(() => {});
    const u6 = listen<RealmDeckEntry[]>("realm-deck-update", (ev) => {
      setRealmDeck(ev.payload ?? []);
    });
    const u7 = listen<{ seller: string; kind: string; text: string; ts: number }>("market-deal", (ev) => {
      setMarketDeals((prev) => [ev.payload, ...prev].slice(0, 20));
    });
    return () => {
      u1.then((fn) => fn());
      u2.then((fn) => fn());
      u3.then((fn) => fn());
      u4.then((fn) => fn());
      u5.then((fn) => fn());
      u6.then((fn) => fn());
      u7.then((fn) => fn());
    };
  }, []);
  const [updater, setUpdater] = useState<GameUpdaterState>(DEFAULT_UPDATER);
  const [accounts] = useState<AccountInfo[]>([]);
  const [gameData, setGameData] = useState<GameData | null>(null);

  const [plugins, setPlugins] = useState<PluginDef[]>(() => PLUGIN_DEFINITIONS.map((p) => ({ ...p })));
  const [pluginValues, setPluginValues] = useState<Record<string, any>>(buildDefaultPluginValues);
  const [favorites, setFavorites] = useState<Set<string>>(() => new Set(["auto-nexus", "auto-eat", "auto-aim", "auto-shoot", "anti-debuffs", "chat-filter", "auto-dodge"]));
  const configLoadedRef = useRef(false);
  const saveTimerRef = useRef<number | null>(null);

  const dungeonTpPlugin = plugins.find((p) => p.id === "dungeon-tp");
  const autoTpEnabled = dungeonTpPlugin?.enabled ?? false;
  const setAutoTpEnabled = useCallback((v: boolean) => {
    setPlugins((prev) => prev.map((p) => (p.id === "dungeon-tp" ? { ...p, enabled: v } : p)));
  }, []);
  const autoTpFilter = String(pluginValues["dungeon-tp._ui_autoTpFilter"] ?? "shatters,o3,cult,void,fungal,nest");
  const setAutoTpFilter = useCallback((v: string) => {
    setPluginValues((prev) => ({ ...prev, "dungeon-tp._ui_autoTpFilter": v }));
  }, []);

  const portalToolsPlugin = plugins.find((p) => p.id === "portal-tools");
  const autoCallPortals = !!(portalToolsPlugin?.enabled && pluginValues["portal-tools._ui_autoCallPortals"]);
  const setAutoCallPortals = useCallback((v: boolean) => {
    setPlugins((prev) => prev.map((p) => (p.id === "portal-tools" ? { ...p, enabled: v ? true : p.enabled } : p)));
    setPluginValues((prev) => ({ ...prev, "portal-tools._ui_autoCallPortals": v }));
  }, []);

  useEffect(() => {
    const unlisten = listen<{ caller: string; text: string; ts: number }>("chat-callout", (ev) => {
      const cutoff = Date.now() - 120_000;
      setCallouts((prev) => [ev.payload, ...prev.filter((c) => c.ts >= cutoff)].slice(0, 25));
      if (autoTpEnabled) {
        const filters = autoTpFilter.split(",").map((s) => s.trim().toLowerCase()).filter(Boolean);
        const lower = ev.payload.text.toLowerCase();
        if (filters.length === 0 || filters.some((f) => lower.includes(f))) {
          const now = Date.now();
          const last = lastAutoTpRef.current[ev.payload.caller] ?? 0;
          if (now - last >= 10_000) {
            lastAutoTpRef.current[ev.payload.caller] = now;
            invoke("send_chat_command", { command: `/tp ${ev.payload.caller}` }).catch(() => {});
          }
        }
      }
    });
    return () => { unlisten.then((fn) => fn()); };
  }, [autoTpEnabled, autoTpFilter]);

  // Hold-to-Slow-Walk (Shift)
  const holdSlowEnabled = !!pluginValues["speed-hack._ui_holdSlowWalkEnabled"];
  const holdSlowMult = Number(pluginValues["speed-hack._ui_holdSlowWalkMult"] ?? 0.6);
  const normalSpeedMult = Number(pluginValues["speed-hack.speedHackMult"] ?? 1.0);
  useEffect(() => {
    if (!holdSlowEnabled) return;
    let active = false;
    const onDown = (e: KeyboardEvent) => {
      if (e.key === "Shift" && !active) {
        active = true;
        sendDllSetting("speed-hack", "speedHackMult", holdSlowMult);
      }
    };
    const onUp = (e: KeyboardEvent) => {
      if (e.key === "Shift" && active) {
        active = false;
        sendDllSetting("speed-hack", "speedHackMult", normalSpeedMult);
      }
    };
    window.addEventListener("keydown", onDown);
    window.addEventListener("keyup", onUp);
    return () => {
      window.removeEventListener("keydown", onDown);
      window.removeEventListener("keyup", onUp);
    };
  }, [holdSlowEnabled, holdSlowMult, normalSpeedMult]);

  // Map-Based Profile Auto-Switcher
  const lastAutoMapRef = useRef("");
  useEffect(() => {
    if (!mapAutoProfile || !player?.map) return;
    const m = player.map;
    if (m === lastAutoMapRef.current) return;
    lastAutoMapRef.current = m;
    const isEndgame = /sanctuary|shatters|lost halls|void|oryx's castle|wine cellar|fungal|nest|moonlight/i.test(m);
    const isSafe = /^(nexus|vault|guild hall|pet yard|cloth bazaar|daily quest room)$/i.test(m);
    if (isEndgame) {
      invoke("set_proxy_plugin", { key: "_ui_antiLagEnabled", value: true }).catch(() => {});
      sendDllSetting("auto-dodge", "autoDodgeMode", "7");
    } else if (isSafe) {
      invoke("set_proxy_plugin", { key: "_ui_antiLagEnabled", value: false }).catch(() => {});
    }
  }, [mapAutoProfile, player?.map]);

  // Auto-Call Rare Portals
  useEffect(() => {
    if (!autoCallPortals || portals.length === 0) return;
    for (const p of portals) {
      if (calledPortalsRef.current.has(p.objectId)) continue;
      if (/shatters|oryx|sanctuary|cult|void|fungal|nest|kogbold|moonlight|tomb|ocean/i.test(p.name)) {
        calledPortalsRef.current.add(p.objectId);
        invoke("send_chat_command", { command: `${p.name} up!` }).catch(() => {});
        break;
      }
    }
  }, [autoCallPortals, portals]);

  const handleToggleFavorite = useCallback((id: string) => {
    setFavorites((prev) => {
      const next = new Set(prev);
      next.has(id) ? next.delete(id) : next.add(id);
      return next;
    });
  }, []);

  const [optimizedLaunch, setOptimizedLaunch] = useState(() => localStorage.getItem("dank_optimized_launch") === "1");
  const [serverPings, setServerPings] = useState<Record<string, { p50: number; p95: number; jitter: number; samples: number[]; updatedAt: number }>>({});

  // Load saved plugin config on startup and seed Rust backend cache
  useEffect(() => {
    const savedWinHk = localStorage.getItem("dank_window_hotkey") || "";
    if (savedWinHk) {
      invoke("set_window_toggle_hotkey", { hotkey: savedWinHk }).catch(() => {});
    }
    invoke<{
      enabled?: Record<string, boolean>;
      values?: Record<string, any>;
      favorites?: string[];
      uiPrefs?: {
        defaultServer?: string;
        mapAutoProfile?: boolean;
        optimizedLaunch?: boolean;
        serverPings?: Record<string, { p50: number; p95: number; jitter: number; samples: number[]; updatedAt: number }>;
      };
    }>("load_plugin_config")
      .then((saved) => {
        const nextValues = { ...buildDefaultPluginValues(), ...(saved?.values ?? {}) };
        // Normalize any legacy string select values to numeric indices
        for (const p of PLUGIN_DEFINITIONS) {
          for (const s of p.settings) {
            if (s.type === "select" && s.options) {
              const k = `${p.id}.${s.key}`;
              const cur = nextValues[k];
              if (typeof cur === "string") {
                const idx = s.options.indexOf(cur);
                nextValues[k] = idx >= 0 ? idx : Number(cur) || 0;
              }
            }
          }
        }
        const nextPlugins = PLUGIN_DEFINITIONS.map((p) => ({
          ...p,
          enabled: saved?.enabled?.[p.id] ?? p.enabled,
        }));
        if (Array.isArray(saved?.favorites)) {
          setFavorites(new Set(saved.favorites));
        }
        if (typeof saved?.uiPrefs?.mapAutoProfile === "boolean") {
          setMapAutoProfile(saved.uiPrefs.mapAutoProfile);
        }
        if (typeof saved?.uiPrefs?.optimizedLaunch === "boolean") {
          setOptimizedLaunch(saved.uiPrefs.optimizedLaunch);
        }
        if (saved?.uiPrefs?.serverPings && typeof saved.uiPrefs.serverPings === "object") {
          setServerPings(saved.uiPrefs.serverPings);
        }
        if (saved?.uiPrefs?.defaultServer !== undefined) {
          nextValues["connect-tools._ui_defaultServer"] = Number(saved.uiPrefs.defaultServer) || 0;
        }
        setPluginValues(nextValues);
        setPlugins(nextPlugins);
        for (const p of nextPlugins) {
          syncPluginToBackend(p, nextValues);
        }
      })
      .catch(() => {
        for (const p of PLUGIN_DEFINITIONS) {
          syncPluginToBackend(p, buildDefaultPluginValues());
        }
      })
      .finally(() => {
        configLoadedRef.current = true;
      });
  }, []);

  // Sync toggles changed in the in-game egui overlay back into React state + plugin-config.json
  useEffect(() => {
    const FEATURE_TO_PLUGIN: Record<string, string> = {
      autoAimEnabled: "auto-aim",
      autoFireEnabled: "auto-aim",
      killauraEnabled: "killaura",
      autoAbilityEnabled: "auto-ability",
      autoNexusEnabled: "auto-nexus",
      colliderEnabled: "collider",
      playerNoclipEnabled: "noclip",
      udodgeSafeWalk: "safe-walk",
      followEntityActive: "follow",
      _ui_bigLootBags: "big-loot-bags",
      _ui_bigPortals: "big-portals",
      endgameOverlay: "endgame-callouts",
      aoeDangerOverlay: "aoe-danger",
      socketHotkeyActive: "socket",
      _ui_autoLootEnabled: "auto-loot",
      _ui_autoEatEnabled: "auto-eat",
      _ui_enableGlow: "glow",
      _ui_purpleGlow: "glow",
      _ui_antiLagEnabled: "anti-lag",
      _ui_chatFilterEnabled: "chat-filter",
      _ui_damageSnifferEnabled: "damage-sniffer",
      _ui_packetLoggerEnabled: "packet-logger",
      _ui_antiAfk: "anti-afk",
      cameraZoomActive: "camera-controls",
      cameraAngleActive: "camera-controls",
      cameraCenteringActive: "camera-controls",
      skinOverrideEnabled: "spoofing",
      petSkinOverrideEnabled: "spoofing",
      titleOverrideEnabled: "spoofing",
      entranceOverrideEnabled: "spoofing",
    };
    const unlisten = listen<{ key: string; value: any }>("overlay-feature-changed", (ev) => {
      const { key, value } = ev.payload;
      setPluginValues((prev) => {
        const next = { ...prev };
        for (const p of PLUGIN_DEFINITIONS) {
          if (p.settings.some((s) => s.key === key)) {
            next[`${p.id}.${key}`] = value;
          }
        }
        return next;
      });
      if (key === "autoDodgeMode") {
        setPlugins((prev) => prev.map((p) => (p.id === "auto-dodge" ? { ...p, enabled: Number(value) > 0 } : p)));
      } else {
        const pid = FEATURE_TO_PLUGIN[key];
        if (pid) {
          setPlugins((prev) => prev.map((p) => (p.id === pid ? { ...p, enabled: !!value } : p)));
        }
      }
    });
    return () => { unlisten.then((fn) => fn()); };
  }, []);

  // Debounced save of plugin config whenever plugins, values, or favorites change
  useEffect(() => {
    if (!configLoadedRef.current) return;
    if (saveTimerRef.current !== null) window.clearTimeout(saveTimerRef.current);
    saveTimerRef.current = window.setTimeout(() => {
      const enabled: Record<string, boolean> = {};
      for (const p of plugins) enabled[p.id] = p.enabled;
      const defaultServer = String(pluginValues["connect-tools._ui_defaultServer"] ?? "0");
      invoke("save_plugin_config", {
        config: {
          enabled,
          values: pluginValues,
          favorites: Array.from(favorites),
          uiPrefs: {
            defaultServer,
            mapAutoProfile,
            optimizedLaunch,
            serverPings,
          },
        },
      }).catch(() => {});
    }, 300);
  }, [plugins, pluginValues, favorites, mapAutoProfile, serverPings]);

  const handleTogglePlugin = useCallback((id: string) => {
    setPlugins((prev) =>
      prev.map((p) => {
        if (p.id !== id) return p;
        const nextEnabled = !p.enabled;
        if (id === "auto-scripts" && !nextEnabled && scriptRunning) {
          handleStopSelectedScript();
          setScriptLogs((logs) => [...logs.slice(-38), "[guard] Stopped script: auto-scripts disabled."]);
        }
        const updated = { ...p, enabled: nextEnabled };
        // If auto-dodge is toggled ON while mode is 0 (Off), default to Unified (7)
        if (id === "auto-dodge" && nextEnabled && Number(pluginValues["auto-dodge.autoDodgeMode"] ?? 0) === 0) {
          const nextVals = { ...pluginValues, "auto-dodge.autoDodgeMode": 7 };
          setPluginValues(nextVals);
          syncPluginToBackend(updated, nextVals);
        } else {
          syncPluginToBackend(updated, pluginValues);
        }
        return updated;
      }),
    );
  }, [pluginValues, scriptRunning, handleStopSelectedScript]);

  const handleSetPluginValue = useCallback((pluginId: string, key: string, val: any) => {
    setPluginValues((prev) => {
      const next = { ...prev, [`${pluginId}.${key}`]: val };
      const plugin = plugins.find((p) => p.id === pluginId);
      if (key.startsWith("_ui_")) {
        if (!plugin || plugin.enabled) {
          sendProxySetting(key, val);
        }
        if (pluginId === "auto-dodge" && key === "_ui_capFps60" && plugin?.enabled) {
          const mode = Number(next["auto-dodge.autoDodgeMode"] ?? 0);
          sendDllSetting(pluginId, "targetFrameRate", val && mode > 0 ? 60 : -1);
        }
      } else {
        sendDllSetting(pluginId, key, val);
      }
      return next;
    });
  }, [plugins]);

  // Load game data (item names, class names) on mount
  useEffect(() => {
    fetch("/game-data.json")
      .then((r) => r.json())
      .then((d: GameData) => setGameData(d))
      .catch(() => console.warn("[ui] Failed to load game-data.json"));
  }, []);

  // Auto-check game build version on mount
  useEffect(() => {
    const check = async () => {
      setUpdater((u) => ({ ...u, status: "Checking for updates…" }));
      const { buildId, lastUpdated } = await fetchGameBuild();
      setUpdater({
        status: buildId === "error" ? "Check failed" : "Up to date",
        build: buildId,
        lastChecked: new Date().toLocaleTimeString(),
        lastUpdated,
      });
    };
    check();
  }, []);

  useEffect(() => {
    const poll = setInterval(async () => {
      try {
        const s = await invoke<any>("get_status");
        setStatus((prev) => ({ ...prev, ...s }));

        if (Array.isArray(s.hotkeyEvents) && s.hotkeyEvents.length > 0) {
          for (const ev of s.hotkeyEvents) {
            if (ev.pluginId === "player-noclip" && ev.action === "noclipEnabled") {
              const on = !!ev.value;
              setPlugins((prev) => prev.map((p) => (p.id === "noclip" ? { ...p, enabled: on } : p)));
              setPluginValues((prev) => ({ ...prev, "noclip.playerNoclipEnabled": on }));
            } else if (ev.action === "togglePlugin" && typeof ev.pluginId === "string") {
              setPlugins((prev) =>
                prev.map((p) => (p.id === ev.pluginId ? { ...p, enabled: !p.enabled } : p)),
              );
            } else if (ev.pluginId === "socket" && ev.action === "toggle") {
              setPlugins((prev) =>
                prev.map((p) => (p.id === "socket" ? { ...p, enabled: !p.enabled } : p)),
              );
            }
          }
        }

        // Merge player data: proxy-parsed data (full) takes priority over DLL
        // bridge data (minimal). The proxy parser provides name, class, all stats,
        // equipment, inventory, map — the DLL only sends alive/hp/maxHp/def/pos.
        if (s.proxyPlayer && s.proxyPlayer.alive) {
          const pp = s.proxyPlayer as ProxyPlayer;
          setPlayer({
            alive: pp.alive,
            name: pp.name,
            className: pp.className,
            level: pp.level,
            hp: pp.hp,
            maxHp: pp.maxHp,
            mp: pp.mp,
            maxMp: pp.maxMp,
            atk: pp.atk,
            def: pp.def,
            spd: pp.spd,
            dex: pp.dex,
            vit: pp.vit,
            wis: pp.wis,
            maxHpBoost: pp.maxHpBoost,
            maxMpBoost: pp.maxMpBoost,
            atkBoost: pp.atkBoost,
            defBoost: pp.defBoost,
            spdBoost: pp.spdBoost,
            dexBoost: pp.dexBoost,
            vitBoost: pp.vitBoost,
            wisBoost: pp.wisBoost,
            skin: pp.skin,
            fame: pp.fame,
            stars: pp.stars,
            guild: pp.guild,
            map: pp.mapName,
            x: pp.x,
            y: pp.y,
            objectId: pp.objectId,
            objectType: pp.objectType,
            equipment: pp.equipment,
            inventory: pp.inventory,
            server: pp.server,
            // Backpack & quickslot data
            hasBackpack: pp.hasBackpack,
            backpackTier: pp.backpackTier,
            backpack: pp.backpack,
            quickSlots: pp.quickSlots,
          } as any);
        } else if (s.playerData) {
          // Fallback to DLL bridge data (minimal fields).
          setPlayer(s.playerData);
        } else {
          setPlayer(undefined);
        }
      } catch { /* backend not ready */ }
    }, 1000); // Poll every 1s for more responsive player data

    const unlisteners = [
      listen<any>("status-update", (e) => setStatus((prev) => ({ ...prev, ...e.payload }))),
      listen<any>("player-data", (e) => setPlayer(e.payload)),
      listen("dll-connected", () => setStatus((prev) => ({ ...prev, dllConnected: true }))),
      listen("dll-disconnected", () => {
        setStatus((prev) => ({ ...prev, dllConnected: false }));
        setPlayer(undefined);
        setPortals([]);
      }),
      listen<PortalInfo[]>("portals-update", (e) => setPortals(e.payload ?? [])),
      listen<number | null>("realm-heroes-left", (e) => setRealmHeroesLeft(e.payload ?? null)),
    ];

    return () => {
      clearInterval(poll);
      unlisteners.forEach((p) => p.then((fn) => fn()));
    };
  }, []);

  const [launchPromptOpen, setLaunchPromptOpen] = useState(false);
  const [exitPromptOpen, setExitPromptOpen] = useState(false);
  const [pingStats, setPingStats] = useState<{ rttMs: number; p50Us: number; pps: number } | null>(null);
  const defaultServerKey = String(pluginValues["connect-tools._ui_defaultServer"] ?? "0");

  useEffect(() => {
    const pollHealth = () => {
      invoke<{ rttMs: number; latencyP50Us: number; packetsPerSec: number }>("get_debug_health")
        .then((h) => {
          const rttMs = h.rttMs ?? 0;
          setPingStats({ rttMs, p50Us: h.latencyP50Us ?? 0, pps: h.packetsPerSec ?? 0 });
          if (rttMs > 0) {
            setServerPings((prev) => {
              const cur = prev[defaultServerKey];
              const samples = [...(cur?.samples ?? []).slice(-59), rttMs];
              const sorted = [...samples].sort((a, b) => a - b);
              const p50 = sorted[Math.floor(sorted.length * 0.5)] ?? rttMs;
              const p95 = sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * 0.95))] ?? rttMs;
              let diffSum = 0;
              for (let i = 1; i < samples.length; i++) diffSum += Math.abs(samples[i] - samples[i - 1]);
              const jitter = samples.length > 1 ? Math.round(diffSum / (samples.length - 1)) : 0;
              return { ...prev, [defaultServerKey]: { p50, p95, jitter, samples, updatedAt: Date.now() } };
            });
          }
        })
        .catch(() => {});
    };
    pollHealth();
    const t = setInterval(pollHealth, 2500);
    return () => clearInterval(t);
  }, [defaultServerKey]);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteQuery, setPaletteQuery] = useState("");
  const [paletteIdx, setPaletteIdx] = useState(0);

  useEffect(() => {
    const onGlobalKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
        setPaletteQuery("");
        setPaletteIdx(0);
      } else if (e.key === "Escape" && paletteOpen) {
        setPaletteOpen(false);
      }
    };
    window.addEventListener("keydown", onGlobalKey);
    return () => window.removeEventListener("keydown", onGlobalKey);
  }, [paletteOpen]);

  const showAccountsTab = plugins.find((p) => p.id === "account-manager")?.enabled ?? true;
  const showScriptsTab = plugins.find((p) => p.id === "auto-scripts")?.enabled ?? true;
  useEffect(() => {
    if ((tab === "accounts" && !showAccountsTab) || (tab === "scripts" && !showScriptsTab)) {
      setTab("home");
    }
  }, [tab, showAccountsTab, showScriptsTab]);

  const paletteActions = useMemo(() => {
    const items: Array<{ id: string; label: string; category: string; run: () => void }> = [
      { id: "nav-home", label: "Go to Home", category: "Tab", run: () => setTab("home") },
      { id: "nav-plugins", label: "Go to Plugins", category: "Tab", run: () => setTab("plugins") },
      ...(showAccountsTab ? [{ id: "nav-accounts", label: "Go to Accounts", category: "Tab", run: () => setTab("accounts") }] : []),
      ...(showScriptsTab ? [{ id: "nav-scripts", label: "Go to Scripts", category: "Tab", run: () => setTab("scripts") }] : []),
      { id: "nav-settings", label: "Go to Settings", category: "Tab", run: () => setTab("settings") },
      ...["/pq", "/recon", "/loc", "/orgbp", "/con USEast", "/con USWest3", "/con EUWest"].map((cmd) => ({
        id: `cmd-${cmd}`,
        label: `Run ${cmd}`,
        category: "Command",
        run: () => { invoke("send_proxy_command", { command: cmd }).catch(() => {}); },
      })),
      ...plugins.map((p) => ({
        id: `plug-${p.id}`,
        label: `${p.enabled ? "Disable" : "Enable"} ${p.name}`,
        category: p.category,
        run: () => handleTogglePlugin(p.id),
      })),
      ...plugins.flatMap((p) =>
        p.settings.map((s) => ({
          id: `setting-${p.id}-${s.key}`,
          label: `${p.name} → ${s.label}`,
          category: "Setting",
          run: () => { setTab("plugins"); },
        })),
      ),
      ...realmDeck.map((r) => ({
        id: `realm-${r.key}`,
        label: `Connect to ${r.realmName || r.serverIp}`,
        category: "RealmDeck",
        run: () => { invoke("send_proxy_command", { command: `/goto ${r.serverIp}` }).catch(() => {}); },
      })),
    ];
    const q = paletteQuery.trim().toLowerCase();
    return (q ? items.filter((it) => it.label.toLowerCase().includes(q) || it.category.toLowerCase().includes(q)) : items).slice(0, 12);
  }, [paletteQuery, plugins, realmDeck, handleTogglePlugin]);

  const handleLaunchWithType = useCallback(async (launcherType: "official" | "steam") => {
    setLaunchPromptOpen(false);
    if (status.gameRunning) return;
    try {
      await invoke("find_game");
      await invoke("launch_game", { launcherType, optimizedArgs: optimizedLaunch });
    } catch (e) {
      console.error("Launch failed:", e);
    }
  }, [status.gameRunning, optimizedLaunch]);

  const handleLaunch = useCallback(() => {
    if (status.gameRunning) return;
    setLaunchPromptOpen(true);
  }, [status.gameRunning]);

  return (
    <div className="dank-win-shell">
      <TitleBar
        onRequestExit={() => setExitPromptOpen(true)}
        mapName={player?.map}
        onOpenPalette={() => { setPaletteOpen(true); setPaletteQuery(""); setPaletteIdx(0); }}
      />
      <div className="app-body">
        <Sidebar active={tab} onSelect={setTab} showAccounts={showAccountsTab} showScripts={showScriptsTab} />
        <div className="main-col">
          <TopBar status={status} onLaunch={handleLaunch} realmHeroesLeft={realmHeroesLeft} pingStats={pingStats} />
          <div className="content-area dank-scroll">
            {tab === "home" && (
              <HomeTab
                player={player}
                updater={updater}
                accounts={accounts}
                gameData={gameData}
                portals={portals}
                realmDeck={realmDeck}
                marketDeals={marketDeals}
                callouts={callouts}
                autoTpEnabled={autoTpEnabled}
                setAutoTpEnabled={setAutoTpEnabled}
                autoTpFilter={autoTpFilter}
                setAutoTpFilter={setAutoTpFilter}
                selectedScript={selectedScript}
                scriptRunning={scriptRunning}
                onRunScript={() => handleRunSelectedScript()}
                onStopScript={handleStopSelectedScript}
                onOpenScripts={() => setTab("scripts")}
                whiteBagCount={whiteBagCount}
                soulboundDmg={soulboundDmg}
                realmAlert={realmAlert}
                lootNotifs={lootNotifs}
                bossPhaseAlert={bossPhaseAlert}
                realmTimeline={realmTimeline}
                tinkererPots={tinkererPots}
                autoCallPortals={autoCallPortals}
                setAutoCallPortals={setAutoCallPortals}
                plugins={plugins}
                favorites={favorites}
                onTogglePlugin={handleTogglePlugin}
                defaultServer={String(pluginValues["connect-tools._ui_defaultServer"] ?? "0")}
                onChangeDefaultServer={(idx) => handleSetPluginValue("connect-tools", "_ui_defaultServer", idx)}
                serverPingRollup={serverPings[defaultServerKey] ? {
                  p50: serverPings[defaultServerKey].p50,
                  p95: serverPings[defaultServerKey].p95,
                  jitter: serverPings[defaultServerKey].jitter,
                  count: serverPings[defaultServerKey].samples.length,
                } : null}
                onClearCallouts={() => setCallouts([])}
              />
            )}
            {tab === "plugins" && (
              <PluginsTab
                plugins={plugins}
                values={pluginValues}
                favorites={favorites}
                player={player}
                onToggleFavorite={handleToggleFavorite}
                onTogglePlugin={handleTogglePlugin}
                onSetValue={handleSetPluginValue}
              />
            )}
            {tab === "accounts" && <AccountsTab gameData={gameData} />}
            {tab === "scripts" && (
              <ScriptsTab
                scriptsDir={scriptsDir}
                setScriptsDir={setScriptsDir}
                selectedScript={selectedScript}
                setSelectedScript={setSelectedScript}
                scriptRunning={scriptRunning}
                scriptStatus={scriptStatus}
                scriptLogs={scriptLogs}
                scriptSafety={scriptSafety}
                setScriptSafety={setScriptSafety}
                onRunScript={handleRunSelectedScript}
                onStopScript={handleStopSelectedScript}
                player={player}
                gameData={gameData}
              />
            )}
            {tab === "settings" && (
              <SettingsTab
                saveDir={saveDir}
                setSaveDir={setSaveDir}
                scriptsDir={scriptsDir}
                setScriptsDir={setScriptsDir}
                mapAutoProfile={mapAutoProfile}
                setMapAutoProfile={setMapAutoProfile}
                optimizedLaunch={optimizedLaunch}
                setOptimizedLaunch={setOptimizedLaunch}
                getExportJson={() => JSON.stringify({
                  enabled: Object.fromEntries(plugins.map((p) => [p.id, p.enabled])),
                  values: pluginValues,
                  favorites: Array.from(favorites),
                }, null, 2)}
                onImportConfig={(raw) => {
                  try {
                    const parsed = JSON.parse(raw);
                    const nextValues = { ...buildDefaultPluginValues(), ...(parsed?.values ?? {}) };
                    const nextPlugins = PLUGIN_DEFINITIONS.map((p) => ({
                      ...p,
                      enabled: parsed?.enabled?.[p.id] ?? p.enabled,
                    }));
                    setPluginValues(nextValues);
                    setPlugins(nextPlugins);
                    if (Array.isArray(parsed?.favorites)) setFavorites(new Set(parsed.favorites));
                    for (const p of nextPlugins) syncPluginToBackend(p, nextValues);
                  } catch {}
                }}
                onResetConfig={() => {
                  const defVals = buildDefaultPluginValues();
                  const defPlugins = PLUGIN_DEFINITIONS.map((p) => ({ ...p }));
                  setPluginValues(defVals);
                  setPlugins(defPlugins);
                  setFavorites(new Set(["auto-nexus", "auto-eat", "auto-aim", "anti-debuffs", "chat-filter", "auto-dodge"]));
                  for (const p of defPlugins) syncPluginToBackend(p, defVals);
                }}
              />
            )}
          </div>
        </div>
      </div>
      <StatusBar status={status} />
      {launchPromptOpen && (
        <div
          style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.65)", zIndex: 9999, display: "flex", alignItems: "center", justifyContent: "center" }}
          onClick={() => setLaunchPromptOpen(false)}
        >
          <div
            style={{ background: "#141820", border: "1px solid #2a3342", borderRadius: 10, padding: "18px 22px", minWidth: 340, boxShadow: "0 12px 32px rgba(0,0,0,0.6)" }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ fontWeight: 700, fontSize: 15, marginBottom: 6, color: "#e8ecf4" }}>Select Launcher Type</div>
            <div style={{ fontSize: 12.5, color: "#9aa5b5", marginBottom: 14 }}>
              Choose whether to launch RotMG Exalt via the Official Deca Launcher or Steam Library.
            </div>
            <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
              <button className="btn-ghost-dank btn-sm" onClick={() => setLaunchPromptOpen(false)}>Cancel</button>
              <button className="btn-ghost-dank btn-sm" onClick={() => handleLaunchWithType("steam")}>Steam Library</button>
              <button className="btn-kush btn-sm" onClick={() => handleLaunchWithType("official")}>Official Launcher (Default)</button>
            </div>
          </div>
        </div>
      )}
      {exitPromptOpen && (
        <div
          style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.65)", zIndex: 9999, display: "flex", alignItems: "center", justifyContent: "center" }}
          onClick={() => setExitPromptOpen(false)}
        >
          <div
            style={{ background: "#141820", border: "1px solid #2a3342", borderRadius: 10, padding: "18px 22px", minWidth: 360, maxWidth: 420, boxShadow: "0 12px 32px rgba(0,0,0,0.6)" }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ fontWeight: 700, fontSize: 15, marginBottom: 6, color: "#f87171" }}>Exit DankRealm?</div>
            <div style={{ fontSize: 12.5, color: "#9aa5b5", marginBottom: 14, lineHeight: 1.45 }}>
              Closing DankRealm will shut down the local proxy and immediately disconnect your active game session.
            </div>
            <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
              <button className="btn-ghost-dank btn-sm" onClick={() => setExitPromptOpen(false)}>Cancel</button>
              <button
                className="btn-sm"
                style={{ background: "#dc2626", color: "#fff", border: "none", borderRadius: 6, padding: "6px 12px", fontWeight: 600, cursor: "pointer" }}
                onClick={() => getCurrentWindow().close()}
              >
                Exit &amp; Disconnect
              </button>
            </div>
          </div>
        </div>
      )}
      {paletteOpen && (
        <div
          style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.65)", zIndex: 10000, display: "flex", alignItems: "flex-start", justifyContent: "center", paddingTop: 90 }}
          onClick={() => setPaletteOpen(false)}
        >
          <div
            style={{ background: "var(--panel)", border: "1px solid var(--line)", borderRadius: 12, padding: 12, width: 460, maxWidth: "90vw", boxShadow: "0 18px 42px rgba(0,0,0,0.7)" }}
            onClick={(e) => e.stopPropagation()}
          >
            <input
              type="text"
              autoFocus
              className="search-input"
              placeholder="Type a command, plugin, tab, or realm… (Enter to run)"
              value={paletteQuery}
              onChange={(e) => { setPaletteQuery(e.target.value); setPaletteIdx(0); }}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setPaletteIdx((i) => Math.min(paletteActions.length - 1, i + 1));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setPaletteIdx((i) => Math.max(0, i - 1));
                } else if (e.key === "Enter" && paletteActions[paletteIdx]) {
                  e.preventDefault();
                  paletteActions[paletteIdx].run();
                  setPaletteOpen(false);
                }
              }}
            />
            <div className="dank-scroll" style={{ maxHeight: 280, overflowY: "auto", marginTop: 8, display: "flex", flexDirection: "column", gap: 4 }}>
              {paletteActions.length === 0 ? (
                <div style={{ fontSize: 12, color: "var(--mute)", padding: 10, textAlign: "center" }}>No matching actions</div>
              ) : (
                paletteActions.map((act, idx) => (
                  <div
                    key={act.id}
                    onClick={() => { act.run(); setPaletteOpen(false); }}
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      padding: "7px 10px",
                      borderRadius: 6,
                      cursor: "pointer",
                      background: idx === paletteIdx ? "rgba(140,255,58,0.12)" : "rgba(255,255,255,0.03)",
                      border: idx === paletteIdx ? "1px solid rgba(140,255,58,0.35)" : "1px solid transparent",
                    }}
                  >
                    <span style={{ fontSize: 12.5, color: "var(--frost)" }}>{act.label}</span>
                    <span style={{ fontSize: 10.5, color: "var(--mute)" }}>{act.category}</span>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      )}

    </div>
  );
}
