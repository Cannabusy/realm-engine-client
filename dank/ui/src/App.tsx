import { useState, useEffect, useCallback, useMemo } from "react";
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
}

interface PluginInfo {
  id: string;
  name: string;
  category: string;
  enabled: boolean;
  hotkey?: string;
  description?: string;
  hasSettings: boolean;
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
}

interface AppStatus {
  gameRunning: boolean;
  gamePid?: number;
  dllInjected: boolean;
  dllConnected: boolean;
  gameDir?: string;
  playerData?: PlayerData;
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
};

/* ═══════════════════════════════════════════════════════════════════════════
   MOCK PLUGINS — matches the Realm Engine plugin list (screenshot 3)
   Will be replaced by IPC data from the DLL once the bridge is live.
   ═══════════════════════════════════════════════════════════════════════════ */

const MOCK_PLUGINS: PluginInfo[] = [
  { id: "admin", name: "Admin", category: "Utility", enabled: true, hasSettings: false },
  { id: "anti-debuffs", name: "Anti-Debuffs", category: "Defense", enabled: true, hasSettings: true, description: "Automatically removes negative status effects." },
  { id: "anti-lag", name: "Anti-lag (size & effects)", category: "Visual", enabled: true, hasSettings: true, description: "Reduce visual clutter by scaling players and blocking effects." },
  { id: "auto-aim", name: "Auto Aim", category: "Combat", enabled: true, hasSettings: true, description: "Automatically aims at the nearest enemy." },
  { id: "auto-dodge", name: "Auto Dodge", category: "Movement", enabled: true, hasSettings: true, description: "Automatically dodges incoming projectiles." },
  { id: "auto-follow", name: "Auto Follow", category: "Movement", enabled: false, hasSettings: true, description: "Follow the nearest ally or quest target." },
  { id: "auto-loot", name: "Auto Loot", category: "Utility", enabled: true, hasSettings: true, description: "Automatically picks up loot bags." },
  { id: "auto-nexus", name: "Auto Nexus", category: "Defense", enabled: true, hasSettings: true, description: "Automatically returns to nexus at low HP." },
  { id: "camera-controls", name: "Camera Controls", category: "Visual", enabled: true, hasSettings: true },
  { id: "chat-filter", name: "Chat Filter", category: "Utility", enabled: true, hasSettings: true },
  { id: "collider-manipulation", name: "Collider Manipulation", category: "Movement", enabled: true, hasSettings: true },
  { id: "fps-setter", name: "FPS Setter", category: "Visual", enabled: true, hasSettings: true },
  { id: "glow", name: "Glow", category: "Visual", enabled: true, hasSettings: true },
  { id: "killaura", name: "Killaura", category: "Combat", enabled: true, hasSettings: true },
  { id: "minimap", name: "Minimap", category: "Visual", enabled: true, hasSettings: true },
  { id: "o3-helper", name: "O3 Helper", category: "Combat", enabled: false, hasSettings: true },
  { id: "speed-hack", name: "Speed Hack", category: "Movement", enabled: false, hasSettings: true },
  { id: "tp-to-quest", name: "TP to Quest", category: "Movement", enabled: false, hasSettings: true },
];

const CATEGORIES = ["All categories", ...Array.from(new Set(MOCK_PLUGINS.map((p) => p.category)))];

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
    <svg viewBox="0 0 20 20" width="18" height="18" fill="currentColor" opacity="0.9">
      <path d="M10 2C6 2 3 5 3 9c0 3 2 5.5 4 7l1-1c-1.5-1.3-3-3.3-3-6 0-3 2.5-5.5 5-5.5S15 6 15 9c0 2.7-1.5 4.7-3 6l1 1c2-1.5 4-4 4-7 0-4-3-7-7-7z" />
      <path d="M10 6v10" strokeWidth="1.5" stroke="currentColor" fill="none" />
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

function TitleBar({ status }: { status: AppStatus }) {
  const win = getCurrentWindow();
  const statusText = useMemo(() => {
    const parts: string[] = [];
    parts.push(status.metadataStatus === "resolved" ? "Metadata available" : status.metadataStatus === "loading" ? "Metadata loading" : "Metadata unavailable");
    parts.push(status.pluginsStatus === "loaded" ? "Plugins loaded" : status.pluginsStatus === "failed" ? "Some plugins failed to load" : "Plugins loading");
    return parts.join(" · ");
  }, [status.metadataStatus, status.pluginsStatus]);

  return (
    <header className="titlebar">
      <div className="titlebar-drag" data-tauri-drag-region>
        <div className="titlebar-left">
          <span className="titlebar-leaf">{Icons.leaf}</span>
          <h1 className="titlebar-title">DANK REALM</h1>
          <small className="titlebar-status">{statusText}</small>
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
  const label = status.gameRunning ? (status.dllInjected ? "Connected" : "Injecting…") : "No accounts yet";
  return (
    <div className="topbar">
      <div className="topbar-left">
        <button className="launch-split-main btn-kush" onClick={onLaunch}>
          <span className="launch-glyph">&#9654;</span>
          <span className="launch-text">{label}</span>
        </button>
        <button className="topbar-quick-btn" onClick={() => onTab("plugins")}>Plugins</button>
      </div>
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════════════
   STATUS BAR
   ═══════════════════════════════════════════════════════════════════════════ */

function StatusBar({ status }: { status: AppStatus }) {
  const dot = (ok: boolean, warn?: boolean) => `status-dot ${ok ? "ok" : warn ? "warn" : "err"}`;
  return (
    <div className="status-bar">
      <div className="status-item"><span className={dot(status.dllConnected)} /><span>Bridge: {status.dllConnected ? "connected" : "disconnected"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(status.metadataStatus === "resolved", status.metadataStatus === "loading")} /><span>IL2CPP: {status.metadataStatus}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span className={dot(status.dllInjected)} /><span>DLL: {status.dllInjected ? "injected" : "not injected"}</span></div>
      <div className="status-sep" />
      <div className="status-item"><span style={{ color: "var(--mute)", fontFamily: "var(--f-data)" }}>v0.1.0</span></div>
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

function HomeTab({ player, updater, accounts }: { player?: PlayerData; updater: GameUpdaterState; accounts: AccountInfo[] }) {
  const [accountSearch, setAccountSearch] = useState("");
  const [accountSort, setAccountSort] = useState("newest");

  const filteredAccounts = useMemo(() => {
    let list = [...accounts];
    if (accountSearch) list = list.filter((a) => a.label.toLowerCase().includes(accountSearch.toLowerCase()));
    if (accountSort === "alphabetical") list.sort((a, b) => a.label.localeCompare(b.label));
    if (accountSort === "fame") list.sort((a, b) => (b.fame ?? 0) - (a.fame ?? 0));
    return list;
  }, [accounts, accountSearch, accountSort]);

  return (
    <div className="home-tab animate-fade-in">
      <div className="home-grid">
        {/* LEFT COLUMN */}
        <div className="home-left">
          {/* Character card — handles both DLL minimal data and full proxy data */}
          <div className="card">
            <div className="card-label">CHARACTER</div>
            <div className="char-top">
              <div className="char-portrait">{player?.alive ? (player.className?.charAt(0) ?? "?") : "?"}</div>
              <div className="char-info">
                <div className="char-name">{player?.alive ? (player.name ?? "In Game") : "No character data"}</div>
                <div className="char-class">{player?.alive ? (player.className ? `${player.className} · Lv${player.level}` : `DEF ${player.def ?? 0} · Pos (${(player.posX ?? player.x ?? 0).toFixed(1)}, ${(player.posY ?? player.y ?? 0).toFixed(1)})`) : "Waiting for game connection"}</div>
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
                  <span>Map: <strong>{player?.map ?? "--"}</strong></span>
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
                <div key={i} className="equip-slot">{player?.equipment?.[i] ? `#${player.equipment[i]}` : ""}</div>
              ))}
            </div>
            <div className="equip-label">Inventory</div>
            <div className="equip-grid inv">
              {[0, 1, 2, 3, 4, 5, 6, 7].map((i) => (
                <div key={i} className="equip-slot">{player?.inventory?.[i] ? `#${player.inventory[i]}` : ""}</div>
              ))}
            </div>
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
          <div className="card">
            <div className="card-label">GAME UPDATER</div>
            <div className="script-name">{updater.status}</div>
            <div className="stats-grid">
              <div className="stat-cell"><span className="stat-label">GAME BUILD</span><span className="stat-value">{updater.build}</span></div>
              <div className="stat-cell"><span className="stat-label">LAST CHECKED</span><span className="stat-value">{updater.lastChecked}</span></div>
            </div>
            <div className="script-btns" style={{ marginTop: 8 }}>
              <button className="btn-ghost-dank btn-sm">Check for updates</button>
            </div>
          </div>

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

function PluginsTab() {
  const [plugins, setPlugins] = useState<PluginInfo[]>(MOCK_PLUGINS);
  const [selected, setSelected] = useState<string>(MOCK_PLUGINS[0]?.id ?? "");
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState("All categories");
  const [favorites, setFavorites] = useState<Set<string>>(() => new Set());

  const toggleFav = useCallback((id: string) => {
    setFavorites((prev) => {
      const next = new Set(prev);
      next.has(id) ? next.delete(id) : next.add(id);
      return next;
    });
  }, []);

  const togglePlugin = useCallback((id: string) => {
    setPlugins((prev) => prev.map((p) => (p.id === id ? { ...p, enabled: !p.enabled } : p)));
  }, []);

  const filtered = useMemo(() => {
    let list = plugins;
    if (search) list = list.filter((p) => p.name.toLowerCase().includes(search.toLowerCase()));
    if (category !== "All categories") list = list.filter((p) => p.category === category);
    return [...list].sort((a, b) => {
      const af = favorites.has(a.id) ? 0 : 1;
      const bf = favorites.has(b.id) ? 0 : 1;
      return af - bf;
    });
  }, [plugins, search, category, favorites]);

  const active = plugins.find((p) => p.id === selected);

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
            <div key={p.id} className={`plugin-item${selected === p.id ? " selected" : ""}`} onClick={() => setSelected(p.id)}>
              <button className={`plugin-fav${favorites.has(p.id) ? " faved" : ""}`} onClick={(e) => { e.stopPropagation(); toggleFav(p.id); }} title="Favorite">
                {favorites.has(p.id) ? Icons.star : Icons.starOutline}
              </button>
              <span className="plugin-name">{p.name}</span>
              <Toggle checked={p.enabled} onChange={() => togglePlugin(p.id)} />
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
              <div className="plugin-hotkey-row">
                <span className="plugin-hotkey-label">HOTKEY</span>
                <button className="btn-ghost-dank btn-sm">{active.hotkey ?? "Set"}</button>
              </div>
            </div>
            {active.description && <p className="plugin-desc">{active.description}</p>}
            {active.hasSettings && (
              <div className="plugin-settings">
                <PluginSettingsPlaceholder plugin={active} />
              </div>
            )}
          </>
        ) : (
          <div className="empty-text">Select a plugin to view its settings.</div>
        )}
      </main>
    </div>
  );
}

function PluginSettingsPlaceholder({ plugin }: { plugin: PluginInfo }) {
  if (plugin.id === "anti-lag") {
    return (
      <>
        <SettingRow label="Enable size & pet scale"><Toggle checked={false} onChange={() => {}} /></SettingRow>
        <SettingRow label="Your player size (%)"><input type="number" className="setting-num" defaultValue={100} /></SettingRow>
        <SettingRow label="Other players / default scale (%)"><input type="number" className="setting-num" defaultValue={100} /></SettingRow>
        <SettingRow label="Apply ally scale to guildmates"><Toggle checked={false} onChange={() => {}} /></SettingRow>
        <SettingRow label="Pets on ground"><select className="sort-select"><option>Show (ally % or 100%)</option><option>Hide all</option></select></SettingRow>
        <SettingRow label="Block listed SHOWEFFECT types"><Toggle checked={false} onChange={() => {}} /></SettingRow>
        <SettingRow label="Blocked effect types"><input type="text" className="setting-text" defaultValue="Stream, Line, Burst" /></SettingRow>
        <div style={{ marginTop: 12 }}><button className="btn-ghost-dank btn-sm">Reset to defaults</button></div>
      </>
    );
  }
  if (plugin.id === "auto-nexus") {
    return (
      <>
        <SettingRow label="HP threshold (%)"><input type="number" className="setting-num" defaultValue={30} /></SettingRow>
        <SettingRow label="Include HP bonus"><Toggle checked={true} onChange={() => {}} /></SettingRow>
        <SettingRow label="Nexus on status effect"><Toggle checked={false} onChange={() => {}} /></SettingRow>
      </>
    );
  }
  return <div className="empty-text">Settings for {plugin.name} will be available once the DLL bridge is connected.</div>;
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
        <SettingRow label="DLL path"><span className="setting-text-ro">realm-engine.dll</span></SettingRow>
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
   APP ROOT
   ═══════════════════════════════════════════════════════════════════════════ */

export default function App() {
  const [tab, setTab] = useState<TabId>("home");
  const [status, setStatus] = useState<AppStatus>(DEFAULT_STATUS);
  const [player, setPlayer] = useState<PlayerData | undefined>();
  const [updater] = useState<GameUpdaterState>(DEFAULT_UPDATER);
  const [accounts] = useState<AccountInfo[]>([]);

  useEffect(() => {
    const poll = setInterval(async () => {
      try {
        const s = await invoke<any>("get_status");
        setStatus((prev) => ({ ...prev, ...s }));
        if (s.playerData) setPlayer(s.playerData);
      } catch { /* backend not ready */ }
    }, 2000);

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
    try {
      await invoke("find_game");
      await invoke("launch_game");
    } catch (e) {
      console.error("Launch failed:", e);
    }
  }, []);

  return (
    <div className="dank-win-shell">
      <TitleBar status={status} />
      <div className="app-body">
        <Sidebar active={tab} onSelect={setTab} />
        <div className="main-col">
          <TopBar status={status} onLaunch={handleLaunch} onTab={setTab} />
          <div className="content-area dank-scroll">
            {tab === "home" && <HomeTab player={player} updater={updater} accounts={accounts} />}
            {tab === "plugins" && <PluginsTab />}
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
