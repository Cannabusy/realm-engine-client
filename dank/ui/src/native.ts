/**
 * Typed Tauri invoke wrappers for DankRealm backend commands.
 * Each function maps to a #[tauri::command] in the Rust backend.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/* ── Status ─────────────────────────────────────────────────────────────── */

export interface ProxyPlayer {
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
  alive: boolean;
  objectType: number;
  server: string;
}

export interface AppStatus {
  gameRunning: boolean;
  gamePid?: number;
  dllInjected: boolean;
  dllConnected: boolean;
  gameDir?: string;
  playerData?: Record<string, unknown>;
  proxyPlayer?: ProxyPlayer;
}

export async function getStatus(): Promise<AppStatus> {
  return invoke("get_status");
}

/* ── Game & Launch ──────────────────────────────────────────────────────── */

export async function findGame(): Promise<string> {
  return invoke("find_game");
}

export interface LaunchResult {
  gameRunning: boolean;
  gamePid?: number;
  dllInjected: boolean;
  dllConnected: boolean;
}

export async function launchGame(): Promise<LaunchResult> {
  return invoke("launch_game");
}

export async function injectDll(pid: number, dllPath: string): Promise<void> {
  return invoke("inject_dll", { pid, dllPath });
}

/* ── Feature Toggles ────────────────────────────────────────────────────── */

export async function setFeature(key: string, enabled: boolean): Promise<void> {
  return invoke("set_feature", { key, enabled });
}

export interface DllState {
  connected: boolean;
  playerData?: Record<string, unknown>;
}

export async function getDllState(): Promise<DllState> {
  return invoke("get_dll_state");
}

/* ── Plugins ────────────────────────────────────────────────────────────── */

export interface PluginInfo {
  id: string;
  name: string;
  category: string;
  enabled: boolean;
  hotkey?: string;
  description?: string;
  hasSettings: boolean;
}

export async function getPlugins(): Promise<PluginInfo[]> {
  return invoke("get_plugins");
}

export async function togglePlugin(id: string, enabled: boolean): Promise<void> {
  return invoke("toggle_plugin", { id, enabled });
}

/* ── Accounts ───────────────────────────────────────────────────────────── */

export interface AccountInfo {
  id: string;
  label: string;
  email?: string;
  method: string;
  server?: string;
  lastPlayed?: string;
  fame?: number;
}

export async function getAccounts(): Promise<AccountInfo[]> {
  return invoke("get_accounts");
}

export async function addAccount(
  email: string,
  password: string,
  method: string
): Promise<AccountInfo> {
  return invoke("add_account", { email, password, method });
}

export async function launchAccount(
  id: string,
  server?: string
): Promise<void> {
  return invoke("launch_account", { id, server });
}

/* ── Scripts ────────────────────────────────────────────────────────────── */

export interface ScriptInfo {
  name: string;
  status: "idle" | "running" | "paused" | "error";
  runtime: number;
}

export async function getScripts(): Promise<ScriptInfo[]> {
  return invoke("get_scripts");
}

export async function runScript(name: string): Promise<void> {
  return invoke("run_script", { name });
}

export async function stopScript(): Promise<void> {
  return invoke("stop_script");
}

/* ── Metadata Resolver ──────────────────────────────────────────────────── */

export async function resolveMetadata(): Promise<{ typeCount: number; methodCount: number }> {
  return invoke("resolve_metadata");
}

export async function getBeebyte(): Promise<Record<string, string>> {
  return invoke("get_beebyte");
}

/* ── Event Listeners ────────────────────────────────────────────────────── */

export function onStatusUpdate(
  cb: (status: Partial<AppStatus>) => void
): Promise<UnlistenFn> {
  return listen<Partial<AppStatus>>("status-update", (e) => cb(e.payload));
}

export function onPlayerData(
  cb: (data: Record<string, unknown>) => void
): Promise<UnlistenFn> {
  return listen<Record<string, unknown>>("player-data", (e) => cb(e.payload));
}

export function onDllConnected(cb: () => void): Promise<UnlistenFn> {
  return listen("dll-connected", () => cb());
}

export function onDllDisconnected(cb: () => void): Promise<UnlistenFn> {
  return listen("dll-disconnected", () => cb());
}

export interface LaunchProgress {
  stage: "manifest" | "waiting" | "detected" | "staging" | "ready" | "error";
  title: string;
  stepDetail: string;
  progress: number;
}

export function onLaunchProgress(
  cb: (progress: LaunchProgress) => void
): Promise<UnlistenFn> {
  return listen<LaunchProgress>("launch-progress", (e) => cb(e.payload));
}
