import { useState, useEffect, useCallback, useMemo, useRef } from "react";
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

/** Proxy-parsed player state from the Rust backend (packet_parser::PlayerState). */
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
function ItemSlot({ id, gameData, label, slotNum }: { id: number; gameData: GameData | null; label?: string; slotNum?: number }) {
  const entry = itemLookup(gameData, id);
  const name = entry ? entry[0] : (id > 0 ? `0x${id.toString(16)}` : "");

  return (
    <div className="equip-slot" title={label ? `${label}: ${name}` : name}>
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

import { PLUGIN_DEFINITIONS, CATEGORIES, type PluginDef, type PluginSetting } from "./plugins";

/* ═══════════════════════════════════════════════════════════════════════════
   SVG ICONS
   ═══════════════════════════════════════════════════════════════════════════ */

const Icons = {
  home: (
    <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      <path d="M3 10.5L10 4l7 6.5" /><path d="M5 9.5V16h4v-4h2v4h4V9.5" />
    </svg>
  ),
  plugins: (
    <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      <rect x="3" y="3" width="6" height="6" rx="1" /><rect x="11" y="3" width="6" height="6" rx="1" /><rect x="3" y="11" width="6" height="6" rx="1" /><rect x="11" y="11" width="6" height="6" rx="1" />
    </svg>
  ),
  accounts: (
    <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="10" cy="7" r="3" /><path d="M4 17c0-3.3 2.7-6 6-6s6 2.7 6 6" />
    </svg>
  ),
  scripts: (
    <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      <polyline points="7,5 3,10 7,15" /><polyline points="13,5 17,10 13,15" />
    </svg>
  ),
  settings: (
    <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="10" cy="10" r="3" /><path d="M10 2v2m0 12v2m-6.93-3.07l1.41-1.41m9.9-9.9l1.41-1.41M2 10h2m12 0h2m-3.07 6.93l-1.41-1.41m-9.9-9.9L4.49 4.49" />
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

function TitleBar() {
  const win = getCurrentWindow();
  return (
    <header className="titlebar">
      <div className="titlebar-drag" data-tauri-drag-region>
        <div className="titlebar-left">
          <span className="titlebar-leaf">{Icons.leaf}</span>
          <h1 className="titlebar-title">DANK REALM</h1>
        </div>
      </div>
      <div className="titlebar-controls">
        <button className="win-btn" onClick={() => win.minimize()} title="Minimize">
          <svg viewBox="0 0 12 12" width="12" height="12"><rect y="5" width="12" height="1.5" fill="currentColor" /></svg>
        </button>
        <button className="win-btn" onClick={() => win.toggleMaximize()} title="Maximize">
          <svg viewBox="0 0 12 12" width="12" height="12"><rect x="1" y="1" width="10" height="10" rx="1" fill="none" stroke="currentColor" strokeWidth="1.5" /></svg>
        </button>
        <button className="win-btn win-btn-close" onClick={() => win.close()} title="Close">
          <svg viewBox="0 0 12 12" width="12" height="12"><path d="M2 2L10 10M10 2L2 10" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" /></svg>
        </button>
      </div>
    </header>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   SIDEBAR
   ═══════════════════════════════════════════════════════════════════════════ */

function Sidebar({ active, onSelect }: { active: TabId; onSelect: (id: TabId) => void }) {
  return (
    <nav className="sidebar-nav">
      {TABS.map((t) => (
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

function TopBar({ status, onLaunch, onTab }: { status: AppStatus; onLaunch: () => void; onTab: (t: TabId) => void }) {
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
        <button className="topbar-quick-btn" onClick={() => onTab("plugins")}>Plugins</button>
        <button className="topbar-quick-btn" onClick={handleCopyLogs} title="Copy recent diagnostic logs to clipboard">
          {copiedLogs ? "Copied!" : "Copy Logs"}
        </button>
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
      <div className="status-item"><span className={dot(status.dllConnected)} /><span>Bridge: {status.dllConnected ? "connected" : "disconnected"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(proxyActive, status.gameRunning && !proxyActive)} /><span>Proxy: {proxyActive ? "parsing" : status.gameRunning ? "relay" : "idle"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(status.dllInjected)} /><span>DLL: {status.dllInjected ? "injected" : "not injected"}</span></div>
      <div className="status-sep" />
      <div className="status-item" title={unresolvedCount > 0 ? `Unresolved: ${status.unresolvedClasses?.join(", ")}` : undefined}>
        <span className={dot(metaOk, unresolvedCount > 0 || (!metaOk && status.gameRunning))} />
        <span>Metadata: {unresolvedCount > 0 ? `${unresolvedCount} stale` : metaOk ? "ready" : "waiting"}</span>
      </div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(pluginsOk, !pluginsOk && status.gameRunning)} /><span>Plugins: {pluginsOk ? "active" : "waiting"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span style={{ color: "var(--mute)", fontFamily: "var(--f-data)" }}>v0.2.2</span></div>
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

function HomeTab({ player, updater, accounts, gameData }: { player?: PlayerData; updater: GameUpdaterState; accounts: AccountInfo[]; gameData: GameData | null }) {
  const [accountSearch, setAccountSearch] = useState("");
  const [accountSort, setAccountSort] = useState("newest");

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
          {/* Character card — handles both DLL minimal data and full proxy data */}
          <div className="card">
            <div className="card-label">CHARACTER</div>
            <div className="char-top">
              <div className="char-portrait">
                {player?.alive && player.objectType && gameData?.classSpriteIndex?.[String(player.objectType)] !== undefined ? (
                  <div className="char-sprite" style={{
                    backgroundImage: "url(/players.png)",
                    backgroundPosition: `0px -${(gameData.classSpriteIndex[String(player.objectType)] ?? 0) * 24}px`,
                  }} />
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
            <div className="equip-label">Equipment</div>
            <div className="equip-grid">
              {[0, 1, 2, 3].map((i) => (
                <ItemSlot key={i} id={player?.equipment?.[i] ?? -1} gameData={gameData} label={equipLabels[i]} />
              ))}
            </div>
            <InventoryPanel player={player} gameData={gameData} />
          </div>

          {/* Script card */}
          <div className="card">
            <div className="card-label">SCRIPT</div>
            <div className="script-name">No script selected</div>
            <div className="script-btns">
              <button className="btn-kush btn-sm">Run</button>
              <button className="btn-ghost-dank btn-sm btn-stop">Stop</button>
              <button className="btn-ghost-dank btn-sm">Browse</button>
            </div>
            <div className="stats-grid">
              <div className="stat-cell"><span className="stat-label">TIME ONLINE</span><span className="stat-value">0s</span></div>
              <div className="stat-cell"><span className="stat-label">WHITE BAGS</span><span className="stat-value">0</span></div>
              <div className="stat-cell"><span className="stat-label">FAME GAINED</span><span className="stat-value">0</span></div>
              <div className="stat-cell"><span className="stat-label">AVG FPM</span><span className="stat-value">0</span></div>
            </div>
          </div>
        </div>

        {/* RIGHT COLUMN */}
        <div className="home-right">
          <GameUpdaterCard updater={updater} />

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
  onToggleFavorite,
  onTogglePlugin,
  onSetValue,
}: {
  plugins: PluginDef[];
  values: Record<string, any>;
  favorites: Set<string>;
  onToggleFavorite: (id: string) => void;
  onTogglePlugin: (id: string) => void;
  onSetValue: (pluginId: string, key: string, val: any) => void;
}) {
  const [selected, setSelected] = useState<string>(PLUGIN_DEFINITIONS[0]?.id ?? "");
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState("All categories");
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [damageHits, setDamageHits] = useState<{ source: string; damage: number; kill: boolean; ts: number }[]>([]);
  const [hoverBindTarget, setHoverBindTarget] = useState<{ target: string; label: string } | null>(null);
  const [capturingTarget, setCapturingTarget] = useState<{ target: string; label: string } | null>(null);
  const [pendingBind, setPendingBind] = useState<{ target: string; label: string; key: string; conflict?: string } | null>(null);
  const [keybinds, setKeybinds] = useState<Record<string, string>>(() => {
    try { return JSON.parse(localStorage.getItem("dank_ui_keybinds") || "{}"); } catch { return {}; }
  });

  useEffect(() => {
    try { localStorage.setItem("dank_ui_keybinds", JSON.stringify(keybinds)); } catch {}
  }, [keybinds]);

  const syncTargetKeybind = useCallback((target: string, keyName: string | null) => {
    const MAP: Record<string, string> = {
      "plugin:auto-aim": "autoAimEnabled",
      "plugin:auto-fire": "autoFireEnabled",
      "plugin:killaura": "killauraEnabled",
      "plugin:auto-ability": "autoAbilityEnabled",
      "plugin:auto-nexus": "autoNexusEnabled",
      "plugin:auto-eat": "_ui_autoEatEnabled",
      "plugin:auto-loot": "_ui_autoLootEnabled",
      "plugin:collider": "colliderEnabled",
      "plugin:follow": "followEntityActive",
      "plugin:socket": "socketHotkeyActive",
      "plugin:anti-lag": "_ui_antiLagEnabled",
      "plugin:chat-filter": "_ui_chatFilterEnabled",
      "plugin:damage-sniffer": "_ui_damageSnifferEnabled",
      "plugin:packet-logger": "_ui_packetLoggerEnabled",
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
    const unlisten = listen<{ source: string; damage: number; kill: boolean; ts: number }>("damage-sniffer-hit", (ev) => {
      setDamageHits((prev) => [ev.payload, ...prev].slice(0, 120));
    });
    return () => { unlisten.then((fn) => fn()); };
  }, []);

  const toggleFav = onToggleFavorite;

  const filtered = useMemo(() => {
    let list = plugins;
    if (search) list = list.filter((p) => p.name.toLowerCase().includes(search.toLowerCase()));
    if (category !== "All categories") list = list.filter((p) => p.category === category);
    return [...list].sort((a, b) => {
      const af = favorites.has(a.id) ? 0 : 1;
      const bf = favorites.has(b.id) ? 0 : 1;
      return af - bf || a.name.localeCompare(b.name);
    });
  }, [plugins, search, category, favorites]);

  const active = plugins.find((p) => p.id === selected);

  // Filter settings by autoDodgeMode (and visibleWhen) for the active plugin
  const visibleSettings = useMemo(() => {
    if (!active) return [];
    const dodgeIdx = Number(values[`${active.id}.autoDodgeMode`] ?? 0);
    const dodgeSetting = active.settings.find((s) => s.key === "autoDodgeMode");
    const dodgeModeLabel = dodgeSetting?.options?.[dodgeIdx] ?? "";
    return active.settings.filter((s) => {
      if (s.hidden) return false;
      if (!showAdvanced && s.advanced) return false;
      if (s.mode && s.mode !== dodgeModeLabel) return false;
      if (s.visibleWhen) {
        const depVal = values[`${active.id}.${s.visibleWhen.key}`];
        if (s.visibleWhen.value !== undefined && depVal !== s.visibleWhen.value) return false;
      }
      return true;
    });
  }, [active, values, showAdvanced]);

  return (
    <div className="plugins-tab animate-fade-in">
      <aside className="plugin-sidebar">
        <div className="plugin-toolbar">
          <input type="search" className="search-input" placeholder="Search plugins…" value={search} onChange={(e) => setSearch(e.target.value)} />
          <select className="sort-select" value={category} onChange={(e) => setCategory(e.target.value)}>
            {CATEGORIES.map((c) => <option key={c} value={c}>{c}</option>)}
          </select>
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
              </div>
            </div>
            {active.description && <p className="plugin-desc">{active.description}</p>}
            {visibleSettings.length > 0 && (
              <div className="plugin-settings">
                {visibleSettings.map((s, idx) => {
                  const prevSection = idx > 0 ? visibleSettings[idx - 1].section : undefined;
                  const showSection = s.section && s.section !== prevSection;
                  return (
                    <div key={s.key}>
                      {showSection && (
                        <div style={{ fontSize: 11, fontWeight: 700, textTransform: "uppercase", letterSpacing: "0.06em", color: "var(--accent, #8b5cf6)", marginTop: idx === 0 ? 2 : 10, marginBottom: 4 }}>
                          {s.section}
                        </div>
                      )}
                      <PluginSettingRow
                        setting={s}
                        pluginId={active.id}
                        value={values[`${active.id}.${s.key}`]}
                        onChange={onSetValue}
                        boundKey={keybinds[`setting:${active.id}.${s.key}`]}
                        onHoverBind={(t, lbl) => setHoverBindTarget(t && lbl ? { target: t, label: lbl } : null)}
                      />
                    </div>
                  );
                })}
              </div>
            )}
            {active.settings.some((s) => s.advanced) && (
              <div style={{ marginTop: 8 }}>
                <button className="btn-ghost-dank btn-sm" onClick={() => setShowAdvanced(!showAdvanced)}>
                  {showAdvanced ? "Hide advanced" : "Show advanced"}
                </button>
              </div>
            )}
            {active.id === "damage-sniffer" && (
              <div style={{ marginTop: 12 }}>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 6 }}>
                  <span style={{ fontSize: 11, fontWeight: 700, textTransform: "uppercase", letterSpacing: "0.06em", color: "var(--text-muted, #9ca3af)" }}>
                    Incoming Damage Log ({damageHits.length})
                  </span>
                  <button className="btn-ghost-dank btn-sm" onClick={() => setDamageHits([])}>Clear</button>
                </div>
                <div style={{ maxHeight: 220, overflowY: "auto", border: "1px solid rgba(255,255,255,0.08)", borderRadius: 6, padding: 6, background: "rgba(0,0,0,0.2)", fontSize: 12, fontFamily: "monospace" }}>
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
            )}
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

/** Renders a single plugin setting based on its type. */
function PluginSettingRow({ setting, pluginId, value, onChange, boundKey, onHoverBind }: { setting: PluginSetting; pluginId: string; value: any; onChange: (pid: string, key: string, val: any) => void; boundKey?: string; onHoverBind?: (t: string | null, lbl?: string) => void }) {
  const s = setting;
  const val = value ?? s.default;

  if (s.type === "boolean") {
    const target = `setting:${pluginId}.${s.key}`;
    return (
      <div
        onMouseEnter={() => onHoverBind?.(target, s.label)}
        onMouseLeave={() => onHoverBind?.(null)}
        title="Hover and press A-Z or F1-F12 to bind, Backspace to clear"
      >
        <SettingRow label={boundKey ? `${s.label} [${boundKey}]` : s.label}><Toggle checked={!!val} onChange={(v) => onChange(pluginId, s.key, v)} /></SettingRow>
      </div>
    );
  }
  if (s.type === "number") {
    return (
      <SettingRow label={s.label}>
        <input type="number" className="setting-num" value={val ?? 0} min={s.min} max={s.max} step={s.step}
          onChange={(e) => onChange(pluginId, s.key, Number(e.target.value))} />
      </SettingRow>
    );
  }
  if (s.type === "range") {
    return (
      <SettingRow label={s.label}>
        <div className="setting-range-row">
          <input type="range" className="setting-slider" value={val ?? s.default ?? 0} min={s.min ?? 0} max={s.max ?? 100} step={s.step ?? 1}
            onChange={(e) => onChange(pluginId, s.key, Number(e.target.value))} />
          <span className="setting-range-val">{val ?? s.default ?? 0}</span>
        </div>
      </SettingRow>
    );
  }
  if (s.type === "select") {
    const idx = Number(val ?? 0);
    return (
      <SettingRow label={s.label}>
        <select className="sort-select" value={String(Number.isFinite(idx) ? idx : 0)} onChange={(e) => onChange(pluginId, s.key, Number(e.target.value))}>
          {(s.options ?? []).map((o, i) => <option key={i} value={String(i)}>{o}</option>)}
        </select>
      </SettingRow>
    );
  }
  if (s.type === "text") {
    return (
      <SettingRow label={s.label}>
        <input type="text" className="setting-text" value={val ?? ""} onChange={(e) => onChange(pluginId, s.key, e.target.value)} />
      </SettingRow>
    );
  }
  if (s.type === "button") {
    return (
      <SettingRow label={s.label}>
        <button className="btn-ghost-dank btn-sm" onClick={() => onChange(pluginId, s.key, true)}>{s.label}</button>
      </SettingRow>
    );
  }
  return null;
}

function SettingRow({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="setting-row">
      <span className="setting-label">{label}</span>
      <div className="setting-control">{children}</div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   ACCOUNTS TAB
   ═══════════════════════════════════════════════════════════════════════════ */

function AccountsTab() {
  const [method, setMethod] = useState<string | null>(null);

  if (!method) {
    return (
      <div className="accounts-tab animate-fade-in">
        <div className="setup-card">
          <div className="setup-stepbar">Step 1 of 2</div>
          <h2 className="setup-title">How do you sign in to RotMG?</h2>
          <p className="setup-subtitle">Pick a method below. You can change this later.</p>
          <div className="setup-method-grid">
            <button className="setup-method-card" onClick={() => setMethod("email")}>
              <div className="setup-method-icon">{"📧"}</div>
              <div className="setup-method-name">Email &amp; Password</div>
              <div className="setup-method-desc">Sign in with your Deca email + password</div>
            </button>
            <button className="setup-method-card" onClick={() => setMethod("steam")}>
              <div className="setup-method-icon">{"🎮"}</div>
              <div className="setup-method-name">Steam Account</div>
              <div className="setup-method-desc">Sign in via Steam — most common</div>
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="accounts-tab animate-fade-in">
      <div className="setup-card">
        <div className="setup-stepbar">Step 2 of 2 — {method === "email" ? "Email" : "Steam"}</div>
        <h2 className="setup-title">Enter your credentials</h2>
        <div className="setup-form">
          {method === "email" && (
            <>
              <label className="form-label">Email<input type="email" className="form-input" placeholder="user@example.com" /></label>
              <label className="form-label">Password<input type="password" className="form-input" /></label>
            </>
          )}
          {method === "steam" && (
            <label className="form-label">Steam token<input type="text" className="form-input" placeholder="Paste Steam token" /></label>
          )}
          <div className="setup-form-btns">
            <button className="btn-ghost-dank btn-sm" onClick={() => setMethod(null)}>Back</button>
            <button className="btn-kush btn-sm">Save Account</button>
          </div>
        </div>
      </div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   SCRIPTS TAB
   ═══════════════════════════════════════════════════════════════════════════ */

function ScriptsTab() {
  return (
    <div className="scripts-tab animate-fade-in">
      <div className="card" style={{ maxWidth: 600 }}>
        <div className="card-label">SCRIPTS</div>
        <p className="empty-text">Script loading and management will be available in Phase 3. The script engine is being overhauled for the Tauri build.</p>
        <div className="script-btns" style={{ marginTop: 12 }}>
          <button className="btn-ghost-dank btn-sm">Browse Scripts</button>
        </div>
      </div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   SETTINGS TAB
   ═══════════════════════════════════════════════════════════════════════════ */

function SettingsTab() {
  const [strain, setStrain] = useState(() => document.documentElement.getAttribute("data-strain") ?? "og");

  const changeStrain = (s: string) => {
    document.documentElement.setAttribute("data-strain", s);
    setStrain(s);
  };

  return (
    <div className="settings-tab animate-fade-in">
      <div className="card" style={{ maxWidth: 600 }}>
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
      </div>
      <div className="card" style={{ maxWidth: 600, marginTop: 12 }}>
        <div className="card-label">PATHS</div>
        <SettingRow label="Game directory"><span className="setting-text-ro">Auto-detected</span></SettingRow>
        <SettingRow label="DLL path"><span className="setting-text-ro">dank-realm.dll</span></SettingRow>
        <SettingRow label="BeeByte map"><span className="setting-text-ro">%LOCALAPPDATA%/DankRealm/il2cpp-meta/</span></SettingRow>
      </div>
      <div className="card" style={{ maxWidth: 600, marginTop: 12 }}>
        <div className="card-label">METADATA PIPELINE</div>
        <SettingRow label="Auto-resolve on launch"><Toggle checked={true} onChange={() => {}} /></SettingRow>
        <SettingRow label="Cache directory"><span className="setting-text-ro">il2cpp-meta/</span></SettingRow>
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
    sendProxySetting("_ui_enableGlow", on ? !!v("_ui_enableGlow", true) : false);
    sendProxySetting("_ui_purpleGlow", on ? !!v("_ui_purpleGlow", false) : false);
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
    const mode = Number(v("autoDodgeMode", 0));
    sendDllSetting(plugin.id, "autoDodgeMode", on ? mode : 0);
    if (v("_ui_capFps60", true)) {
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
    sendDllSetting(plugin.id, "bagLooterEnabled", on ? !!v("bagLooterEnabled", true) : false);
    if (on) {
      sendDllSetting(plugin.id, "bagLooterMaxDist", Number(v("bagLooterMaxDist", 12)));
      for (const s of plugin.settings) {
        if (s.key.startsWith("_ui_")) {
          const sv = v(s.key, s.default);
          if (sv !== undefined) sendProxySetting(s.key, sv);
        }
      }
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
    "auto-fire": "autoFireEnabled",
    "killaura": "killauraEnabled",
    "auto-ability": "autoAbilityEnabled",
    "auto-nexus": "autoNexusEnabled",
    "collider": "colliderEnabled",
    "follow": "followEntityActive",
    "socket": "socketHotkeyActive",
  };
  const primaryKey = primaryKeyMap[plugin.id];
  if (primaryKey) {
    sendDllSetting(plugin.id, primaryKey, on);
  }
  if (plugin.id === "auto-aim" && !on) {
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
  const [updater, setUpdater] = useState<GameUpdaterState>(DEFAULT_UPDATER);
  const [accounts] = useState<AccountInfo[]>([]);
  const [gameData, setGameData] = useState<GameData | null>(null);

  const [plugins, setPlugins] = useState<PluginDef[]>(() => PLUGIN_DEFINITIONS.map((p) => ({ ...p })));
  const [pluginValues, setPluginValues] = useState<Record<string, any>>(buildDefaultPluginValues);
  const [favorites, setFavorites] = useState<Set<string>>(() => new Set());
  const configLoadedRef = useRef(false);
  const saveTimerRef = useRef<number | null>(null);

  const handleToggleFavorite = useCallback((id: string) => {
    setFavorites((prev) => {
      const next = new Set(prev);
      next.has(id) ? next.delete(id) : next.add(id);
      return next;
    });
  }, []);

  // Load saved plugin config on startup and seed Rust backend cache
  useEffect(() => {
    invoke<{ enabled?: Record<string, boolean>; values?: Record<string, any>; favorites?: string[] }>("load_plugin_config")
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
      autoFireEnabled: "auto-fire",
      killauraEnabled: "killaura",
      autoAbilityEnabled: "auto-ability",
      autoNexusEnabled: "auto-nexus",
      colliderEnabled: "collider",
      followEntityActive: "follow",
      socketHotkeyActive: "socket",
      bagLooterEnabled: "auto-loot",
      _ui_autoLootEnabled: "auto-loot",
      _ui_autoEatEnabled: "auto-eat",
      _ui_enableGlow: "glow",
      _ui_purpleGlow: "glow",
      _ui_antiLagEnabled: "anti-lag",
      _ui_chatFilterEnabled: "chat-filter",
      _ui_damageSnifferEnabled: "damage-sniffer",
      _ui_packetLoggerEnabled: "packet-logger",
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
      invoke("save_plugin_config", { config: { enabled, values: pluginValues, favorites: Array.from(favorites) } }).catch(() => {});
    }, 300);
  }, [plugins, pluginValues, favorites]);

  const handleTogglePlugin = useCallback((id: string) => {
    setPlugins((prev) =>
      prev.map((p) => {
        if (p.id !== id) return p;
        const nextEnabled = !p.enabled;
        const updated = { ...p, enabled: nextEnabled };
        // If auto-dodge is toggled ON while mode is 0 (Off), default to RE-Plus (1)
        if (id === "auto-dodge" && nextEnabled && Number(pluginValues["auto-dodge.autoDodgeMode"] ?? 0) === 0) {
          const nextVals = { ...pluginValues, "auto-dodge.autoDodgeMode": 1 };
          setPluginValues(nextVals);
          syncPluginToBackend(updated, nextVals);
        } else {
          syncPluginToBackend(updated, pluginValues);
        }
        return updated;
      }),
    );
  }, [pluginValues]);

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
        }
      } catch { /* backend not ready */ }
    }, 1000); // Poll every 1s for more responsive player data

    const unlisteners = [
      listen<any>("status-update", (e) => setStatus((prev) => ({ ...prev, ...e.payload }))),
      listen<any>("player-data", (e) => setPlayer(e.payload)),
      listen("dll-connected", () => setStatus((prev) => ({ ...prev, dllConnected: true }))),
      listen("dll-disconnected", () => setStatus((prev) => ({ ...prev, dllConnected: false }))),
    ];

    return () => {
      clearInterval(poll);
      unlisteners.forEach((p) => p.then((fn) => fn()));
    };
  }, []);

  const handleLaunch = useCallback(async () => {
    if (status.gameRunning) return;
    try {
      await invoke("find_game");
      await invoke("launch_game");
    } catch (e) {
      console.error("Launch failed:", e);
    }
  }, [status.gameRunning]);

  return (
    <div className="dank-win-shell">
      <TitleBar />
      <div className="app-body">
        <Sidebar active={tab} onSelect={setTab} />
        <div className="main-col">
          <TopBar status={status} onLaunch={handleLaunch} onTab={setTab} />
          <div className="content-area dank-scroll">
            {tab === "home" && <HomeTab player={player} updater={updater} accounts={accounts} gameData={gameData} />}
            {tab === "plugins" && (
              <PluginsTab
                plugins={plugins}
                values={pluginValues}
                favorites={favorites}
                onToggleFavorite={handleToggleFavorite}
                onTogglePlugin={handleTogglePlugin}
                onSetValue={handleSetPluginValue}
              />
            )}
            {tab === "accounts" && <AccountsTab />}
            {tab === "scripts" && <ScriptsTab />}
            {tab === "settings" && <SettingsTab />}
          </div>
        </div>
      </div>
      <StatusBar status={status} />
    </div>
  );
}
