//! DankRealm — Tauri 2 backend entry point.
//!
//! Ports the Electron client's main process (client/src/main.ts) to native Rust.
//! Registers Tauri commands for game launch, DLL injection, IPC bridge status,
//! and feature toggling. Spawns background tasks for the named-pipe IPC server
//! and the TCP relay proxy.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod logger;
mod account_store;
mod behavior_profile;
mod intelligence;
mod overseer;
mod feature_registry;
mod exalt_finder;
mod game_hooker;
mod injector;
mod ipc_bridge;
mod overlay;
pub mod packet_parser;
mod process;
mod proxy;
mod resolver;

use ipc_bridge::BridgeHandle;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

// ── Shared application state ───────────────────────────────────────────────

/// Mirrors the runtime state the Electron app kept across renderer ↔ main IPC.
pub struct AppState {
    pub inner: Mutex<Inner>,
}

pub struct Inner {
    /// PID of the running RotMG Exalt process, if any.
    pub game_pid: Option<u32>,
    /// Whether the DLL has been injected into the current game process.
    pub dll_injected: bool,
    /// Whether a background NEWTICK-triggered injection is currently running.
    pub injection_in_progress: bool,
    /// Path to the game install directory (populated by ExaltFinder).
    pub game_dir: Option<PathBuf>,
    /// Path to the internal DLL to inject.
    pub dll_path: Option<PathBuf>,
    /// Handle to the IPC bridge (named-pipe server).
    pub bridge: Option<BridgeHandle>,
    /// Last known player data received from the DLL.
    pub player_data: Option<serde_json::Value>,
    /// Player state parsed from proxy packet traffic (full character data).
    pub proxy_player: Option<packet_parser::PlayerState>,
    /// Whether the DLL bridge is connected.
    pub dll_connected: bool,
    /// Latest feature values sent/configured — replayed in full on every DLL connect.
    pub last_sent_features: HashMap<String, serde_json::Value>,
    /// Unresolved IL2CPP classes reported by the DLL after its 5s settle timeout.
    pub unresolved_classes: Vec<String>,
    /// Pending hotkey events from the DLL to be consumed by UI polling.
    pub pending_hotkeys: Vec<serde_json::Value>,
    /// Latest threat bus snapshot from the DLL (for Auto-Nexus).
    pub latest_threats: Option<ipc_bridge::ThreatSnapshot>,
    /// Latest aim bus snapshot from the DLL (for Killaura PLAYERSHOOT).
    pub latest_aim: Option<ipc_bridge::AimSnapshot>,
    /// Latest camera & viewport snapshot from the DLL (for egui overlay W2S).
    pub latest_camera: Option<ipc_bridge::CameraSnapshot>,
    pub latest_debug: Option<std::sync::Arc<ipc_bridge::DebugSnapshot>>,
    /// Proxy-side plugin config (glow, anti-debuffs, spoofing, etc.).
    pub proxy_plugin_config: packet_parser::ProxyPluginConfig,
    pub keybinds_dirty: bool,
    pub walking_to_bag: bool,
    pub escape_notify: std::sync::Arc<tokio::sync::Notify>,
    pub recon_notify: std::sync::Arc<tokio::sync::Notify>,
    pub script_snapshot_active: bool,
    pub script_quest_id: Option<i32>,
    pub script_entities: Vec<ScriptEntityInfo>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScriptEntityInfo {
    pub object_id: i32,
    pub object_type: u16,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub hp: i32,
    pub max_hp: i32,
    pub is_player: bool,
    pub is_portal: bool,
    pub effects: u32,
    pub bag_slots: [i32; 8],
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScriptWorldSnapshot {
    pub dll_connected: bool,
    pub player: Option<packet_parser::PlayerState>,
    pub quest_object_id: Option<i32>,
    pub entities: Vec<ScriptEntityInfo>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            game_pid: None,
            dll_injected: false,
            injection_in_progress: false,
            game_dir: None,
            dll_path: None,
            bridge: None,
            player_data: None,
            proxy_player: None,
            dll_connected: false,
            last_sent_features: HashMap::new(),
            unresolved_classes: Vec::new(),
            pending_hotkeys: Vec::new(),
            latest_threats: None,
            latest_aim: None,
            latest_camera: None,
            latest_debug: None,
            proxy_plugin_config: packet_parser::ProxyPluginConfig::default(),
            keybinds_dirty: false,
            walking_to_bag: false,
            escape_notify: std::sync::Arc::new(tokio::sync::Notify::new()),
            recon_notify: std::sync::Arc::new(tokio::sync::Notify::new()),
            script_snapshot_active: false,
            script_quest_id: None,
            script_entities: Vec::new(),
        }
    }
}

// ── Status payload sent to the UI ──────────────────────────────────────────

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StatusPayload {
    pub game_running: bool,
    pub game_pid: Option<u32>,
    pub dll_injected: bool,
    pub dll_connected: bool,
    pub game_dir: Option<String>,
    pub player_data: Option<serde_json::Value>,
    /// Full player state parsed from proxy packet traffic.
    pub proxy_player: Option<packet_parser::PlayerState>,
    /// Unresolved IL2CPP class names reported by DLL (empty when healthy).
    pub unresolved_classes: Vec<String>,
    /// Hotkey events emitted by the DLL since the last poll.
    pub hotkey_events: Vec<serde_json::Value>,
}

// ── Tauri commands ─────────────────────────────────────────────────────────

/// Return current client status to the React UI.
#[tauri::command]
fn get_status(state: State<'_, AppState>) -> StatusPayload {
    let mut s = state.inner.lock().unwrap();
    let hotkey_events = std::mem::take(&mut s.pending_hotkeys);
    StatusPayload {
        game_running: s.game_pid.is_some(),
        game_pid: s.game_pid,
        dll_injected: s.dll_injected,
        dll_connected: s.dll_connected,
        game_dir: s.game_dir.as_ref().map(|p| p.display().to_string()),
        player_data: s.player_data.clone(),
        proxy_player: s.proxy_player.clone(),
        unresolved_classes: s.unresolved_classes.clone(),
        hotkey_events,
    }
}

/// Locate the RotMG Exalt install directory.
#[tauri::command]
async fn find_game(state: State<'_, AppState>) -> Result<String, String> {
    let dir = exalt_finder::find_exalt_dir().map_err(|e| e.to_string())?;
    let display = dir.display().to_string();
    state.inner.lock().unwrap().game_dir = Some(dir);
    Ok(display)
}

/// Launch the game, install the hook DLL, and inject.
#[tauri::command]
async fn launch_game(
    app: AppHandle,
    state: State<'_, AppState>,
    launcher_type: Option<String>,
    optimized_args: Option<bool>,
) -> Result<StatusPayload, String> {
    // 0. Guard against re-launching or re-injecting while the game is already running
    {
        let s = state.inner.lock().unwrap();
        if s.dll_injected || s.dll_connected {
            return Err("Game is already running with DLL loaded.".to_string());
        }
        if let Some(pid) = s.game_pid {
            if process::list_processes().unwrap_or_default().iter().any(|p| p.pid == pid) {
                return Err("Game is already running.".to_string());
            }
        }
    }

    // 1. Find game directory (auto-detect if not set)
    let game_dir = {
        let mut s = state.inner.lock().unwrap();
        if s.game_dir.is_none() {
            if let Ok(dir) = exalt_finder::find_exalt_dir() {
                s.game_dir = Some(dir);
            }
        }
        if s.dll_path.is_none() {
            s.dll_path = resolve_dll_path();
        }
        s.game_dir
            .clone()
            .ok_or_else(|| "Game directory not found. Install RotMG Exalt first.".to_string())?
    };

    // 2. Install winhttp.dll hook
    let _ = app.emit("launch-progress", "Installing hook DLL…");
    let dll_dir = {
        let s = state.inner.lock().unwrap();
        s.dll_path.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf()))
    };
    game_hooker::install_hook(&game_dir, dll_dir.as_deref()).map_err(|e| format!("Hook install failed: {e}"))?;

    // 3. Open the selected launcher (Steam or Official RotMG Exalt Launcher).
    let mode = launcher_type.as_deref().unwrap_or("official");
    if mode == "steam" {
        let _ = app.emit("launch-progress", "Opening RotMG Exalt via Steam…");
        std::process::Command::new("cmd")
            .args(["/C", "start", "", "steam://rungameid/200210"])
            .spawn()
            .map_err(|e| format!("Failed to start Steam game: {e}"))?;
        let _ = app.emit("launch-progress", "Steam launch requested — waiting for RotMG Exalt.exe…");
    } else {
        let launcher = exalt_finder::find_launcher_exe(Some(&game_dir))
            .ok_or_else(|| "RotMG Exalt Launcher.exe not found.".to_string())?;

        let _ = app.emit("launch-progress", "Opening RotMG Exalt Launcher…");
        let launcher_dir = launcher.parent().unwrap_or(&game_dir);
        let mut cmd = std::process::Command::new(&launcher);
        cmd.current_dir(launcher_dir);
        if optimized_args.unwrap_or(false) {
            cmd.args(["-nolog", "-screen-quality", "Fastest"]);
        }
        cmd.spawn()
            .map_err(|e| format!("Failed to start launcher: {e}"))?;

        let _ = app.emit("launch-progress", "Launcher opened — waiting for RotMG Exalt.exe…");
    }
    Ok(get_status(state))
}

/// Inject the DLL into an already-running game process.
#[tauri::command]
async fn inject_dll(
    pid: u32,
    dll_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    {
        let s = state.inner.lock().unwrap();
        if s.dll_injected || s.dll_connected {
            return Err("DLL is already loaded.".to_string());
        }
    }
    let path = PathBuf::from(&dll_path);
    injector::inject(pid, &path).map_err(|e| e.to_string())?;
    let mut s = state.inner.lock().unwrap();
    s.game_pid = Some(pid);
    s.dll_injected = true;
    s.dll_path = Some(path);
    Ok(())
}

/// Return recent diagnostic log lines for the GUI "Copy Logs" button.
#[tauri::command]
fn reconnect_last_dungeon(state: State<'_, AppState>) -> Result<String, String> {
    let name = proxy::last_dungeon_reconnect_name()
        .ok_or_else(|| "No recent dungeon reconnect available (or portal window expired).".to_string())?;
    let s = state.inner.lock().unwrap();
    s.recon_notify.notify_one();
    Ok(name)
}

#[tauri::command]
fn walk_and_enter_portal(object_id: i32, x: f32, y: f32, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let cur_pos = {
        let mut s = state.inner.lock().unwrap();
        s.walking_to_bag = false;
        let pos = s.proxy_player.as_ref().map(|p| (p.x, p.y, p.map_name.clone()));
        let dist = pos.as_ref().map(|(px, py, _)| (px - x).hypot(py - y)).unwrap_or(999.0);
        if dist <= 1.35 {
            drop(s);
            proxy::queue_chat_command(format!("/enterid {object_id}"));
            return Ok(());
        }
        if let Some(bridge) = &s.bridge {
            let _ = bridge.send_feature_value("walkTargetX", &serde_json::json!(x));
            let _ = bridge.send_feature_value("walkTargetY", &serde_json::json!(y));
            let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(true));
        } else {
            return Err("DLL bridge not connected".into());
        }
        pos.map(|(_, _, m)| m).unwrap_or_default()
    };

    AUTO_ENTER_PORTAL_ID.store(-1, std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 18 {
            std::thread::sleep(std::time::Duration::from_millis(120));
            let Some(st) = app.try_state::<AppState>() else { break };
            let s = st.inner.lock().unwrap();
            let Some(ref p) = s.proxy_player else { break };
            if !cur_pos.is_empty() && p.map_name != cur_pos {
                break;
            }
            if (p.x - x).hypot(p.y - y) <= 1.35 {
                if let Some(bridge) = &s.bridge {
                    let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
                }
                drop(s);
                for _ in 0..8 {
                    proxy::queue_chat_command(format!("/enterid {object_id}"));
                    std::thread::sleep(std::time::Duration::from_millis(320));
                    if let Some(st2) = app.try_state::<AppState>() {
                        if st2.inner.lock().unwrap().proxy_player.as_ref().is_some_and(|p2| !cur_pos.is_empty() && p2.map_name != cur_pos) {
                            break;
                        }
                    }
                }
                break;
            }
        }
    });
    Ok(())
}

#[tauri::command]
fn walk_to_portal(x: f32, y: f32, state: State<'_, AppState>) -> Result<(), String> {
    let mut s = state.inner.lock().unwrap();
    s.walking_to_bag = false;
    if let Some(bridge) = &s.bridge {
        let _ = bridge.send_feature_value("walkTargetX", &serde_json::json!(x));
        let _ = bridge.send_feature_value("walkTargetY", &serde_json::json!(y));
        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(true));
        Ok(())
    } else {
        Err("DLL bridge not connected".into())
    }
}

#[tauri::command]
fn clear_walk_target(state: State<'_, AppState>) {
    let mut s = state.inner.lock().unwrap();
    s.walking_to_bag = false;
    if let Some(bridge) = &s.bridge {
        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
    }
}

#[tauri::command]
fn set_script_active(active: bool, state: State<'_, AppState>) {
    let mut s = state.inner.lock().unwrap();
    s.script_snapshot_active = active;
    if !active {
        s.script_entities.clear();
        s.script_quest_id = None;
    }
}

#[derive(Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VaultChestSnapshot {
    pub entity_id: i32,
    pub slots: Vec<(i32, String)>,
    pub last_seen_ms: u64,
    #[serde(default)]
    pub live_verified: bool,
}

#[derive(Serialize, serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StashCacheFile {
    pub schema_version: u32,
    pub accounts: std::collections::BTreeMap<String, StashAccountEntry>,
}

impl Default for StashCacheFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            accounts: std::collections::BTreeMap::new(),
        }
    }
}

#[derive(Serialize, serde::Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct StashPetInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rarity: i32,
    #[serde(default)]
    pub skin_id: i32,
    #[serde(default)]
    pub max_ability_power: i32,
    #[serde(default)]
    pub abilities: Vec<(i32, i32)>,
}

#[derive(Serialize, serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StashCharacterEntry {
    pub char_id: i32,
    pub class_name: String,
    pub level: i32,
    pub fame: i32,
    #[serde(default)]
    pub seasonal: bool,
    #[serde(default)]
    pub skin_id: i32,
    #[serde(default)]
    pub pet: Option<StashPetInfo>,
    pub hp: i32,
    pub max_hp: i32,
    pub mp: i32,
    pub max_mp: i32,
    pub atk: i32,
    pub def: i32,
    pub spd: i32,
    pub dex: i32,
    pub vit: i32,
    pub wis: i32,
    pub equipment: Vec<(i32, String)>,
    pub inventory: Vec<(i32, String)>,
    pub backpack: Vec<(i32, String)>,
    #[serde(default)]
    pub quick_slots: Vec<(i32, i32, String)>,
    #[serde(default)]
    pub free_inv_slots: usize,
    pub updated_at_ms: u64,
}

#[derive(Serialize, serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StashAccountEntry {
    pub name: String,
    pub class_name: String,
    pub level: i32,
    pub fame: i32,
    pub stars: i32,
    pub map_name: String,
    pub hp: i32,
    pub max_hp: i32,
    pub mp: i32,
    pub max_mp: i32,
    pub atk: i32,
    pub def: i32,
    pub spd: i32,
    pub dex: i32,
    pub vit: i32,
    pub wis: i32,
    pub equipment: Vec<(i32, String)>,
    pub inventory: Vec<(i32, String)>,
    pub backpack: Vec<(i32, String)>,
    #[serde(default)]
    pub quick_slots: Vec<(i32, i32, String)>,
    #[serde(default)]
    pub vault_chests: Vec<Vec<(i32, String)>>,
    #[serde(default)]
    pub vault_chest_details: Vec<VaultChestSnapshot>,
    #[serde(default)]
    pub vault_items: Vec<(i32, String)>,
    #[serde(default)]
    pub seasonal_vault_items: Vec<(i32, String)>,
    #[serde(default)]
    pub gift_items: Vec<(i32, String)>,
    #[serde(default)]
    pub seasonal_gift_items: Vec<(i32, String)>,
    #[serde(default)]
    pub potion_items: Vec<(i32, String)>,
    #[serde(default)]
    pub material_items: Vec<(i32, String)>,
    #[serde(default)]
    pub owned_skins: Vec<i32>,
    #[serde(default)]
    pub pet_yard_type: i32,
    #[serde(default)]
    pub characters: std::collections::BTreeMap<i32, StashCharacterEntry>,
    #[serde(default)]
    pub free_inv_slots: usize,
    #[serde(default)]
    pub vault_free_slots: usize,
    #[serde(default)]
    pub vault_total_slots: usize,
    pub updated_at_ms: u64,
}

static ACCOUNT_MANAGER_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static STASH_CACHE_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static LAST_STASH_HASH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LAST_STASH_WRITE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PENDING_STASH_MAP: std::sync::Mutex<Option<StashCacheFile>> = std::sync::Mutex::new(None);

pub fn migrate_stash_cache(raw: &str) -> StashCacheFile {
    let mut file = if let Ok(v1) = serde_json::from_str::<StashCacheFile>(raw) {
        v1
    } else if let Ok(legacy) = serde_json::from_str::<std::collections::BTreeMap<String, StashAccountEntry>>(raw) {
        StashCacheFile {
            schema_version: 1,
            accounts: legacy,
        }
    } else {
        StashCacheFile::default()
    };
    file.schema_version = 1;
    purge_and_merge_stash_map(&mut file.accounts);
    file
}

/// Remove comma-suffixed duplicate IGNs (e.g. "Ign,a19d,9a0e") idempotently, keeping the latest snapshot per canonical IGN.
pub fn purge_and_merge_stash_map(map: &mut std::collections::BTreeMap<String, StashAccountEntry>) {
    let mut merged: std::collections::BTreeMap<String, StashAccountEntry> = std::collections::BTreeMap::new();
    for (k, mut entry) in std::mem::take(map) {
        let canonical = k.split(',').next().unwrap_or(&k).trim().to_string();
        if canonical.is_empty() {
            continue;
        }
        entry.name = canonical.clone();
        match merged.get(&canonical) {
            Some(existing) if existing.updated_at_ms > entry.updated_at_ms => {}
            _ => {
                merged.insert(canonical, entry);
            }
        }
    }
    *map = merged;
}

pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn flush_stash_cache() {
    let pending = PENDING_STASH_MAP.lock().unwrap().take();
    let Some(file) = pending else { return };
    let Some(path) = stash_cache_path() else { return };
    let _guard = STASH_CACHE_WRITE_LOCK.lock().unwrap();
    if let Ok(json) = serde_json::to_string_pretty(&file) {
        let _ = write_atomic(&path, json.as_bytes());
    }
}

fn stash_cache_path() -> Option<PathBuf> {
    logger::dankrealm_dir().map(|d| d.join("stash_cache.json"))
}

pub fn record_stash_snapshot(player: &packet_parser::PlayerState) {
    if !ACCOUNT_MANAGER_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let clean_name = player.name.split(',').next().unwrap_or(&player.name).trim().to_string();
    if clean_name.is_empty() || player.object_id <= 0 {
        return;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    clean_name.hash(&mut h);
    player.map_name.hash(&mut h);
    player.char_id.hash(&mut h);
    player.fame.hash(&mut h);
    player.level.hash(&mut h);
    player.equipment.hash(&mut h);
    player.inventory.hash(&mut h);
    player.quick_slots.hash(&mut h);
    player.vault_chests.hash(&mut h);
    player.vault_items.hash(&mut h);
    player.gift_items.hash(&mut h);
    player.potion_items.hash(&mut h);
    if player.has_backpack {
        player.backpack.hash(&mut h);
    }
    let sig = h.finish();
    if LAST_STASH_HASH.swap(sig, std::sync::atomic::Ordering::Relaxed) == sig {
        return;
    }
    let Some(path) = stash_cache_path() else { return };
    let _guard = STASH_CACHE_WRITE_LOCK.lock().unwrap();
    let mut cache_file = std::fs::read_to_string(&path)
        .ok()
        .map(|raw| migrate_stash_cache(&raw))
        .unwrap_or_default();

    let to_named = |ids: &[i32]| -> Vec<(i32, String)> {
        ids.iter()
            .map(|&id| {
                if id > 0 {
                    (id, packet_parser::item_name_by_id(id))
                } else {
                    (-1, String::new())
                }
            })
            .collect()
    };

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let prev_write = LAST_STASH_WRITE_MS.load(std::sync::atomic::Ordering::Relaxed);
    let should_flush_now = now_ms.saturating_sub(prev_write) >= 2_000
        || player.map_name.eq_ignore_ascii_case("Nexus");

    let prev_entry = cache_file.accounts.get(&clean_name);
    let prev_details = prev_entry.map(|e| e.vault_chest_details.clone()).unwrap_or_default();
    let vault_chest_details: Vec<VaultChestSnapshot> = if !player.vault_chests.is_empty() {
        let mut by_id: std::collections::BTreeMap<i32, VaultChestSnapshot> = prev_details
            .into_iter()
            .map(|c| (c.entity_id, c))
            .collect();
        for (eid, slots) in &player.vault_chests {
            by_id.insert(
                *eid,
                VaultChestSnapshot {
                    entity_id: *eid,
                    slots: to_named(slots),
                    last_seen_ms: now_ms,
                    live_verified: false, // live-verify: chest contents source via inventory packet pending live capture
                },
            );
        }
        by_id.into_values().collect()
    } else {
        prev_details
    };
    let vault_chests: Vec<Vec<(i32, String)>> = if !vault_chest_details.is_empty() {
        vault_chest_details.iter().map(|c| c.slots.clone()).collect()
    } else {
        prev_entry.map(|e| e.vault_chests.clone()).unwrap_or_default()
    };
    let vault_items: Vec<(i32, String)> = if !player.vault_items.is_empty() {
        to_named(&player.vault_items)
    } else {
        prev_entry.map(|e| e.vault_items.clone()).unwrap_or_default()
    };
    let gift_items: Vec<(i32, String)> = if !player.gift_items.is_empty() {
        to_named(&player.gift_items)
    } else {
        prev_entry.map(|e| e.gift_items.clone()).unwrap_or_default()
    };
    let potion_items: Vec<(i32, String)> = if !player.potion_items.is_empty() {
        to_named(&player.potion_items)
    } else {
        prev_entry.map(|e| e.potion_items.clone()).unwrap_or_default()
    };
    let free_inv_slots = player.inventory.iter().filter(|&&id| id <= 0).count()
        + if player.has_backpack {
            let bp_len = (player.backpack_tier.clamp(0, 16) as usize).max(8);
            player.backpack[..bp_len].iter().filter(|&&id| id <= 0).count()
        } else {
            0
        };
    let (vault_total_slots, vault_free_slots) = if !vault_items.is_empty() {
        (vault_items.len(), vault_items.iter().filter(|(id, _)| *id <= 0).count())
    } else {
        (
            vault_chests.iter().map(|c| c.len()).sum::<usize>(),
            vault_chests.iter().flat_map(|c| c.iter()).filter(|(id, _)| *id <= 0).count(),
        )
    };
    let quick_slots: Vec<(i32, i32, String)> = player.quick_slots.iter().map(|&(id, qty)| {
        if id > 0 { (id, qty, packet_parser::item_name_by_id(id)) } else { (-1, 0, String::new()) }
    }).collect();
    let eq_named = to_named(&player.equipment);
    let inv_named = to_named(&player.inventory);
    let bp_named = if player.has_backpack {
        let bp_len = (player.backpack_tier.clamp(0, 16) as usize).max(8);
        to_named(&player.backpack[..bp_len])
    } else {
        Vec::new()
    };
    let mut characters = prev_entry.map(|e| e.characters.clone()).unwrap_or_default();
    let char_key = player.char_id.max(0);
    let prev_char = characters.get(&char_key).cloned();
    characters.insert(
        char_key,
        StashCharacterEntry {
            char_id: char_key,
            class_name: player.class_name.clone(),
            level: player.level,
            fame: player.fame,
            seasonal: prev_char.as_ref().map(|c| c.seasonal).unwrap_or(false),
            skin_id: if player.skin > 0 { player.skin } else { prev_char.as_ref().map(|c| c.skin_id).unwrap_or(0) },
            pet: prev_char.and_then(|c| c.pet),
            hp: player.hp,
            max_hp: player.max_hp,
            mp: player.mp,
            max_mp: player.max_mp,
            atk: player.atk,
            def: player.def,
            spd: player.spd,
            dex: player.dex,
            vit: player.vit,
            wis: player.wis,
            equipment: eq_named.clone(),
            inventory: inv_named.clone(),
            backpack: bp_named.clone(),
            quick_slots: quick_slots.clone(),
            free_inv_slots,
            updated_at_ms: now_ms,
        },
    );

    cache_file.accounts.insert(
        clean_name.clone(),
        StashAccountEntry {
            name: clean_name,
            class_name: player.class_name.clone(),
            level: player.level,
            fame: player.fame,
            stars: player.stars,
            map_name: player.map_name.clone(),
            hp: player.hp,
            max_hp: player.max_hp,
            mp: player.mp,
            max_mp: player.max_mp,
            atk: player.atk,
            def: player.def,
            spd: player.spd,
            dex: player.dex,
            vit: player.vit,
            wis: player.wis,
            equipment: eq_named,
            inventory: inv_named,
            backpack: bp_named,
            quick_slots,
            vault_chests,
            vault_chest_details,
            vault_items,
            seasonal_vault_items: prev_entry.map(|e| e.seasonal_vault_items.clone()).unwrap_or_default(),
            gift_items,
            seasonal_gift_items: prev_entry.map(|e| e.seasonal_gift_items.clone()).unwrap_or_default(),
            potion_items,
            material_items: prev_entry.map(|e| e.material_items.clone()).unwrap_or_default(),
            owned_skins: prev_entry.map(|e| e.owned_skins.clone()).unwrap_or_default(),
            pet_yard_type: prev_entry.map(|e| e.pet_yard_type).unwrap_or(0),
            characters,
            free_inv_slots,
            vault_free_slots,
            vault_total_slots,
            updated_at_ms: now_ms,
        },
    );
    if should_flush_now {
        LAST_STASH_WRITE_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
        *PENDING_STASH_MAP.lock().unwrap() = None;
        if let Ok(json) = serde_json::to_string_pretty(&cache_file) {
            let _ = write_atomic(&path, json.as_bytes());
        }
    } else {
        *PENDING_STASH_MAP.lock().unwrap() = Some(cache_file);
    }
}

#[tauri::command]
fn get_stash_cache() -> Vec<StashAccountEntry> {
    if !ACCOUNT_MANAGER_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return Vec::new();
    }
    let Some(path) = stash_cache_path() else { return Vec::new() };
    let file = std::fs::read_to_string(&path)
        .ok()
        .map(|raw| migrate_stash_cache(&raw))
        .unwrap_or_default();
    file.accounts.into_values().collect()
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DebugHealthInfo {
    pub packets_per_sec: u32,
    pub dll_connected: bool,
    pub connection_phase: &'static str,
    pub unresolved_classes: Vec<String>,
    pub reconnect_cmd: Option<String>,
    pub latency_p50_us: u32,
    pub latency_p99_us: u32,
    pub rtt_ms: u32,
    pub effective_policy: String,
}

#[tauri::command]
fn get_debug_health(state: State<'_, AppState>) -> DebugHealthInfo {
    let s = state.inner.lock().unwrap();
    let (latency_p50_us, latency_p99_us) = proxy::latency_p50_p99_us();
    let mut deltas = Vec::new();
    if let Some(p) = &s.proxy_player {
        if !p.class_name.is_empty() && p.class_name != "Unknown" {
            deltas.push(intelligence::PolicyDelta { label: p.class_name.clone(), ..Default::default() });
        }
        if !p.map_name.is_empty() {
            deltas.push(intelligence::PolicyDelta { label: p.map_name.clone(), ..Default::default() });
        }
    }
    let effective_policy = intelligence::EffectivePolicy::resolve(&deltas).format_readout();
    DebugHealthInfo {
        packets_per_sec: proxy::packets_per_sec(),
        dll_connected: s.dll_connected,
        connection_phase: proxy::connection_phase(),
        unresolved_classes: s.unresolved_classes.clone(),
        reconnect_cmd: proxy::last_server_cmd(),
        latency_p50_us,
        latency_p99_us,
        rtt_ms: proxy::last_rtt_ms(),
        effective_policy,
    }
}

#[tauri::command]
fn get_realm_deck() -> Vec<proxy::RealmDeckEntry> {
    proxy::get_realm_deck()
}

#[tauri::command]
fn get_feature_registry() -> feature_registry::FeatureRegistrySnapshot {
    feature_registry::FeatureRegistrySnapshot {
        schema_version: feature_registry::SCHEMA_VERSION,
        entries: feature_registry::canonical_registry(),
    }
}

/// Scrub session credentials, reconnect keys, and auth tokens before exporting diagnostic bundles.
pub fn scrub_diag_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("reconnect_key")
            || lower.contains("accesstoken")
            || lower.contains("access_token")
            || lower.contains("password=")
            || lower.contains("secret=")
            || lower.contains("clienttoken")
            || lower.contains("game_id=") && lower.contains("key=")
        {
            out.push_str("[REDACTED-CREDENTIAL-LINE]\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[tauri::command]
fn export_diagnostic_bundle(state: State<'_, AppState>) -> Result<String, String> {
    let dir = logger::dankrealm_dir().ok_or_else(|| "Unable to resolve DankRealm directory".to_string())?;
    let mut health = get_debug_health(state);
    health.reconnect_cmd = health.reconnect_cmd.map(|c| scrub_diag_text(&c));
    let unknown_pkts = scrub_diag_text(&std::fs::read_to_string(dir.join("unknown_packets.log")).unwrap_or_default());
    let recent_log = scrub_diag_text(&logger::read_recent_logs());
    let plugin_cfg = config_dir()
        .ok()
        .and_then(|c| std::fs::read_to_string(c.join("plugin-config.json")).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    let mut flight = overseer::snapshot_flight_slice();
    for entry in &mut flight {
        entry.message = scrub_diag_text(&entry.message).trim_end().to_string();
    }
    let bundle = serde_json::json!({
        "schemaVersion": feature_registry::SCHEMA_VERSION,
        "health": health,
        "overseerCheckpoint": overseer::snapshot_checkpoint(),
        "flightRecorder": flight,
        "pluginConfig": plugin_cfg,
        "unknownPacketsLog": unknown_pkts,
        "recentLogs": recent_log,
    });
    let out_path = dir.join("dankrealm_diag_bundle.json");
    let bytes = serde_json::to_vec_pretty(&bundle).map_err(|e| e.to_string())?;
    write_atomic(&out_path, &bytes).map_err(|e| e.to_string())?;
    Ok(out_path.to_string_lossy().into_owned())
}

#[tauri::command]
fn get_overseer_status() -> overseer::OverseerCheckpoint {
    overseer::snapshot_checkpoint()
}

#[tauri::command]
fn trigger_kill_switch(state: State<'_, AppState>) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    overseer::with_overseer(|st| st.activate_kill_switch(ts));
    overseer::save_checkpoint_disk();
    let s = state.inner.lock().unwrap();
    if let Some(bridge) = &s.bridge {
        let _ = bridge.send_feature_value("speedHackMult", &serde_json::json!(1.0));
        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
    }
    s.escape_notify.notify_one();
}

#[tauri::command]
fn trigger_escape_now(state: State<'_, AppState>) {
    let s = state.inner.lock().unwrap();
    s.escape_notify.notify_one();
}

static AUTO_ENTER_PORTAL_ID: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

#[tauri::command]
fn auto_enter_portal(object_id: Option<i32>) {
    use std::sync::atomic::Ordering;
    match object_id {
        Some(oid) if oid > 0 => {
            let prev = AUTO_ENTER_PORTAL_ID.swap(oid, Ordering::Relaxed);
            if prev <= 0 {
                std::thread::spawn(|| {
                    for _ in 0..60 {
                        let cur = AUTO_ENTER_PORTAL_ID.load(Ordering::Relaxed);
                        if cur <= 0 {
                            break;
                        }
                        proxy::queue_chat_command(format!("/enterid {cur}"));
                        std::thread::sleep(std::time::Duration::from_millis(350));
                    }
                    AUTO_ENTER_PORTAL_ID.store(-1, Ordering::Relaxed);
                });
            }
        }
        _ => {
            AUTO_ENTER_PORTAL_ID.store(-1, Ordering::Relaxed);
        }
    }
}

#[tauri::command]
fn get_script_snapshot(state: State<'_, AppState>) -> ScriptWorldSnapshot {
    let s = state.inner.lock().unwrap();
    ScriptWorldSnapshot {
        dll_connected: s.dll_connected,
        player: s.proxy_player.clone(),
        quest_object_id: s.script_quest_id,
        entities: s.script_entities.clone(),
    }
}

#[tauri::command]
fn send_chat_command(command: String) {
    let trimmed = command.trim().to_string();
    if !trimmed.is_empty() {
        proxy::queue_chat_command(trimmed);
    }
}

#[tauri::command]
fn get_logs() -> String {
    logger::read_recent_logs()
}

fn should_cache_feature(key: &str) -> bool {
    key != "internalUnloadDll" && key != "internalDumpMetadata" && key != "scriptNavigationGoal"
}

/// Send a setFeature message to the DLL through the IPC bridge (and cache for replay).
#[tauri::command]
async fn set_feature(
    key: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let val = serde_json::Value::Bool(enabled);
    let mut s = state.inner.lock().unwrap();
    if should_cache_feature(&key) {
        s.last_sent_features.insert(key.clone(), val.clone());
    }
    if s.dll_connected {
        if let Some(bridge) = &s.bridge {
            let _ = bridge.send_feature_value(&key, &val);
        }
    }
    Ok(())
}

/// Send a plugin setting value to the DLL through the IPC bridge (and cache for replay).
/// Uses the DLL's native setFeature format with valueType "b"|"n"|"s".
/// The `key` parameter is the DLL feature key (e.g. "autoAimEnabled").
pub fn mirror_dll_feature_to_proxy(s: &mut Inner, key: &str, value: &serde_json::Value) {
    if key == "killauraEnabled" {
        s.proxy_plugin_config.killaura_enabled = value.as_bool().unwrap_or(false);
    } else if key == "followEntityActive" {
        s.proxy_plugin_config.follow_entity_active = value.as_bool().unwrap_or(false);
    } else if key == "followEntityName" {
        let name = value.as_str().unwrap_or("").trim().to_string();
        s.proxy_plugin_config.follow_entity_name = name.clone();
        proxy::set_follow_target(if name.is_empty() { None } else { Some(name) });
    } else if key == "autoNexusEnabled" {
        s.proxy_plugin_config.auto_nexus_enabled = value.as_bool().unwrap_or(false);
    } else if key == "autoNexusProjPredict" {
        s.proxy_plugin_config.auto_nexus_proj_predict = value.as_bool().unwrap_or(false);
    } else if key == "autoNexusPredictedTimeMs" {
        s.proxy_plugin_config.auto_nexus_pred_time_ms = value.as_i64().unwrap_or(250) as i32;
    } else if key == "autoAbilityEnabled" {
        s.proxy_plugin_config.auto_ability_enabled = value.as_bool().unwrap_or(false);
    } else if key == "autoAbilityMpPct" {
        s.proxy_plugin_config.auto_ability_mp_pct = value.as_i64().unwrap_or(25) as i32;
    }
}

#[tauri::command]
async fn set_plugin_setting(
    plugin: String,
    key: String,
    value: serde_json::Value,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if plugin == "account-manager" && key == "enabled" {
        ACCOUNT_MANAGER_ENABLED.store(value.as_bool().unwrap_or(true), std::sync::atomic::Ordering::Relaxed);
    }
    let mut s = state.inner.lock().unwrap();
    if should_cache_feature(&key) {
        mirror_dll_feature_to_proxy(&mut s, &key, &value);
        s.last_sent_features.insert(key.clone(), value.clone());
    }
    if s.dll_connected {
        if let Some(bridge) = &s.bridge {
            let _ = bridge.send_feature_value(&key, &value);
        }
    }
    Ok(())
}

/// Update a proxy-side plugin setting (glow, anti-debuffs, etc.).
/// These settings modify packets in-flight through the Rust proxy, NOT the DLL.
#[tauri::command]
fn set_proxy_plugin(key: String, value: serde_json::Value, state: State<'_, AppState>) -> Result<(), String> {
    let mut s = state.inner.lock().unwrap();
    apply_proxy_plugin_kv(&mut s, &key, &value);
    Ok(())
}

pub fn apply_proxy_plugin_kv(s: &mut Inner, key: &str, value: &serde_json::Value) {
    s.last_sent_features.insert(key.to_string(), value.clone());
    let config = &mut s.proxy_plugin_config;
    match key {
        // Glow
        "_ui_enableGlow" => {
            let red = value.as_bool().unwrap_or(false);
            if red {
                config.glow_mode = packet_parser::GlowMode::Red;
            } else if config.glow_mode == packet_parser::GlowMode::Red {
                config.glow_mode = packet_parser::GlowMode::Off;
            }
        }
        "_ui_purpleGlow" => {
            let purple = value.as_bool().unwrap_or(false);
            if purple {
                config.glow_mode = packet_parser::GlowMode::Purple;
            } else if config.glow_mode == packet_parser::GlowMode::Purple {
                config.glow_mode = packet_parser::GlowMode::Off;
            }
        }
        "_ui_glowColor" => {
            let idx = value.as_str().and_then(|v| v.parse::<i32>().ok()).or_else(|| value.as_i64().map(|v| v as i32)).unwrap_or(0);
            config.glow_mode = match idx {
                0 => packet_parser::GlowMode::Red,
                1 => packet_parser::GlowMode::Purple,
                2 => packet_parser::GlowMode::Custom(0x00FFFF), // Aqua
                3 => packet_parser::GlowMode::Custom(0x22C55E), // Green
                4 => packet_parser::GlowMode::Custom(0xFACC15), // Yellow
                5 => packet_parser::GlowMode::Custom(0xFB923C), // Orange
                6 => packet_parser::GlowMode::Custom(0x3B82F6), // Blue
                7 => packet_parser::GlowMode::Custom(0xF472B6), // Pink
                _ => packet_parser::GlowMode::Off,
            };
        }
        // Anti-debuff flags: each maps to a bitmask bit
        // Effects (stat 29) bitmasks
        "_ui_ignoreQuiet"       => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0002, &value),
        "_ui_ignoreWeak"        => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0004, &value),
        "_ui_ignoreSlowed"      => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0008, &value),
        "_ui_ignoreSick"        => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0010, &value),
        "_ui_ignoreDazed"       => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0020, &value),
        "_ui_ignoreStunned"     => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0040, &value),
        "_ui_ignoreBlind"       => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0080, &value),
        "_ui_ignoreHallucinating"=> toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0100, &value),
        "_ui_ignoreDrunk"       => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0200, &value),
        "_ui_ignoreConfused"    => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_0400, &value),
        "_ui_ignoreParalyzed"   => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_2000, &value),
        "_ui_ignoreBleeding"    => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0000_8000, &value),
        "_ui_ignorePetStasis"   => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0020_0000, &value),
        "_ui_ignoreArmorBreak"  => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x0400_0000, &value),
        "_ui_ignoreUnstable"    => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x2000_0000, &value),
        "_ui_ignoreDarkness"    => toggle_mask(&mut config.anti_debuff_effects1_mask, 0x4000_0000, &value),
        // Effects2 (stat 95) bitmasks
        "_ui_ignorePetrified"   => toggle_mask(&mut config.anti_debuff_effects2_mask, 0x0000_0008, &value),
        "_ui_ignoreCurse"       => toggle_mask(&mut config.anti_debuff_effects2_mask, 0x0000_0040, &value),
        "_ui_ignoreSilence"     => toggle_mask(&mut config.anti_debuff_effects2_mask, 0x0001_0000, &value),
        "_ui_ignoreExposed"     => toggle_mask(&mut config.anti_debuff_effects2_mask, 0x0002_0000, &value),
        // Spoofing
        "_ui_spoofName"         => config.spoof_name = value.as_bool().unwrap_or(false),
        "_ui_displayedName"     => config.displayed_name = value.as_str().unwrap_or("Streamer").to_string(),
        "_ui_spoofStars"        => config.spoof_stars = value.as_bool().unwrap_or(false),
        "_ui_displayedStars"    => config.displayed_stars = value.as_i64().unwrap_or(0) as i32,
        "_ui_spoofGuild"        => config.spoof_guild = value.as_bool().unwrap_or(false),
        "_ui_displayedGuild"    => config.displayed_guild = value.as_str().unwrap_or("").to_string(),
        // Anti-Lag
        "_ui_antiLagEnabled"    => config.anti_lag_enabled = value.as_bool().unwrap_or(false),
        "_ui_stripParticles"    => config.strip_particles = value.as_bool().unwrap_or(true),
        "_ui_stripTeleportFx"   => config.strip_teleport_fx = value.as_bool().unwrap_or(true),
        "_ui_muteOtherSounds"   => config.mute_other_sounds = value.as_bool().unwrap_or(false),
        "_ui_keepTelegraphEffects" => config.keep_telegraph_effects = value.as_bool().unwrap_or(true),
        "_ui_stripExpPopups"    => config.strip_exp_popups = value.as_bool().unwrap_or(false),
        "_ui_stripProjectileVisuals" => config.strip_projectile_visuals = value.as_bool().unwrap_or(true),
        "_ui_hideOtherPlayers"  => config.hide_other_players = value.as_bool().unwrap_or(false),
        "_ui_showGuildPlayers"  => config.show_guild_players = value.as_bool().unwrap_or(true),
        "_ui_minStarsToShow"    => config.min_stars_to_show = value.as_i64().unwrap_or(0) as i32,
        "_ui_allyPlayerSize"    => config.ally_player_size = value.as_i64().unwrap_or(100) as i32,
        "_ui_localPlayerSize"   => config.local_player_size = value.as_i64().unwrap_or(100) as i32,
        "_ui_petVisibility"     => config.pet_visibility = value.as_str().and_then(|s| s.parse().ok()).or_else(|| value.as_i64().map(|v| v as i32)).unwrap_or(0),
        // Chat Filter
        "_ui_chatFilterEnabled" => config.chat_filter_enabled = value.as_bool().unwrap_or(false),
        "_ui_blockAds"          => config.block_ads = value.as_bool().unwrap_or(true),
        "_ui_blockOryx"         => config.block_oryx = value.as_bool().unwrap_or(false),
        "_ui_blockServerMsg"    => config.block_server_msg = value.as_bool().unwrap_or(false),
        // Auto-Nexus
        "_ui_forceAutoNexusHealth" => config.auto_nexus_hp_pct = value.as_i64().unwrap_or(30) as i32,
        "_ui_burstGuard"        => config.auto_nexus_burst_guard = value.as_bool().unwrap_or(true),
        "_ui_autoReconnectOnNexus" => config.auto_reconnect_on_nexus = value.as_bool().unwrap_or(false),
        "_ui_suppressPlayerHit" => config.suppress_player_hit = value.as_bool().unwrap_or(false),
        // Auto-Eat
        "_ui_autoEatEnabled"    => config.auto_eat_enabled = value.as_bool().unwrap_or(false),
        "_ui_autoEatHpEnabled"  => config.auto_eat_hp_enabled = value.as_bool().unwrap_or(true),
        "_ui_autoEatHpPct"      => config.auto_eat_hp_pct = value.as_i64().unwrap_or(40) as i32,
        "_ui_autoEatMpEnabled"  => config.auto_eat_mp_enabled = value.as_bool().unwrap_or(false),
        "_ui_autoEatMpPct"      => config.auto_eat_mp_pct = value.as_i64().unwrap_or(25) as i32,
        "_ui_autoEatCooldownMs" => config.auto_eat_cooldown_ms = value.as_i64().unwrap_or(400) as i32,
        "_ui_autoEatFromInventory" => config.auto_eat_from_inventory = value.as_bool().unwrap_or(true),
        "_ui_autoEatFromQuickSlots" => config.auto_eat_from_quickslots = value.as_bool().unwrap_or(true),
        "_ui_qs1Key"            => config.qs_keys[0] = value.as_str().unwrap_or("F").to_string(),
        "_ui_qs2Key"            => config.qs_keys[1] = value.as_str().unwrap_or("V").to_string(),
        "_ui_qs3Key"            => config.qs_keys[2] = value.as_str().unwrap_or("C").to_string(),
        "_ui_autoEatSafeZonePause" => config.auto_eat_safe_zone_pause = value.as_bool().unwrap_or(true),
        "_ui_autoEatThirstySafe" => config.auto_eat_thirsty_safe = value.as_bool().unwrap_or(false),
        "_ui_autoEatPreEat"      => config.auto_eat_pre_eat = value.as_bool().unwrap_or(true),
        "_ui_jitTickMarginMs"    => config.jit_tick_margin_ms = (value.as_f64().unwrap_or(25.0) as f32).clamp(5.0, 100.0),
        // Killaura outbound origin rewrite
        "_ui_rewriteOutbound"    => config.killaura_rewrite_outbound = value.as_bool().unwrap_or(false),
        "_ui_spoofPlayerPosition"=> config.killaura_spoof_player_pos = value.as_bool().unwrap_or(true),
        // Diagnostics
        "_ui_packetLoggerEnabled" => config.packet_logger_enabled = value.as_bool().unwrap_or(false),
        "_ui_logServer"         => config.log_server = value.as_bool().unwrap_or(true),
        "_ui_logClient"         => config.log_client = value.as_bool().unwrap_or(false),
        "_ui_packetDumpHex"     => config.packet_dump_hex = value.as_bool().unwrap_or(false),
        "_ui_recordBehavior"    => {
            let on = value.as_bool().unwrap_or(false);
            behavior_profile::RECORD_BEHAVIOR.store(on, std::sync::atomic::Ordering::Relaxed);
            if !on { behavior_profile::flush_corpus(); }
        }
        "_ui_antiAfk"           => config.anti_afk_enabled = value.as_bool().unwrap_or(false),
        "_ui_antiAfkIntervalSec"=> config.anti_afk_interval_sec = value.as_i64().unwrap_or(240) as i32,
        "_ui_damageSnifferEnabled" => config.damage_sniffer_enabled = value.as_bool().unwrap_or(false),
        "_ui_logHits"           => config.log_hits = value.as_bool().unwrap_or(false),
        "_ui_dpsWindow"         => {}
        "_ui_capFps60"          => {}
        "_ui_selfNeedsTarget"       => config.auto_ability_self_needs_target = value.as_bool().unwrap_or(true),
        "_ui_safeZonePause"         => config.auto_ability_safe_zone_pause = value.as_bool().unwrap_or(true),
        "_ui_minAutohealHpPct"      => config.auto_ability_min_heal_hp_pct = value.as_i64().unwrap_or(80) as i32,
        "_ui_minEnemyHpPct"         => config.auto_ability_min_enemy_hp_pct = value.as_i64().unwrap_or(0) as i32,
        "_ui_customAbilityCooldownMs" => config.auto_ability_cooldown_ms = value.as_i64().unwrap_or(1000) as i32,
        "_ui_abilityTargetMode"     => config.auto_ability_target_mode = value.as_str().and_then(|s| s.parse().ok()).or_else(|| value.as_i64().map(|v| v as i32)).unwrap_or(2),
        "_ui_abilityClassPreset"    => {
            let raw = value.as_str().and_then(|s| s.parse().ok()).or_else(|| value.as_i64().map(|v| v as i32)).unwrap_or(0);
            config.auto_ability_class_preset = if raw >= 4 { 3 } else { raw };
        }
        "_ui_healAllies"            => config.auto_ability_heal_allies = value.as_bool().unwrap_or(true),
        "_ui_abilityKey"            => config.auto_ability_key = value.as_str().unwrap_or("RMB").to_string(),
        "_ui_skipScenery"           => config.auto_ability_skip_scenery = value.as_bool().unwrap_or(true),
        "_ui_minEnemyGroupSize"     => config.auto_ability_min_enemy_group_size = value.as_i64().unwrap_or(0) as i32,
        "_ui_offsetPenetratingBlast"=> config.auto_ability_offset_penetrating_blast = value.as_bool().unwrap_or(false),
        "_ui_mysticOrbTargetSelf"   => config.auto_ability_mystic_orb_target_self = value.as_bool().unwrap_or(false),
        "_ui_autoDrinkMpAfterQuiet" => config.auto_ability_auto_drink_mp_after_quiet = value.as_bool().unwrap_or(false),
        "_ui_showAutoAbilityNotifs" => config.auto_ability_show_notifs = value.as_bool().unwrap_or(false),
        "_ui_abilityBuffRefresh"    => config.auto_ability_buff_refresh = value.as_bool().unwrap_or(true),
        "_ui_abilityMundaneSafe"    => config.auto_ability_mundane_safe = value.as_bool().unwrap_or(false),
        "_ui_ignoreCubes"           => config.auto_ability_ignore_cubes = value.as_bool().unwrap_or(false),
        // Auto-Loot
        "_ui_autoLootEnabled"   => config.auto_loot_enabled = value.as_bool().unwrap_or(false),
        "_ui_bigLootBags"       => config.big_loot_bags = value.as_bool().unwrap_or(false),
        "_ui_bagScale"          => config.bag_scale = value.as_i64().unwrap_or(175) as i32,
        "_ui_bagScaleFilter"    => config.bag_scale_filter = value.as_str().and_then(|s| s.parse().ok()).or_else(|| value.as_i64().map(|v| v as i32)).unwrap_or(0),
        "_ui_publicDelay"       => config.public_delay = value.as_bool().unwrap_or(false),
        "_ui_lootHpPots"        => config.loot_hp_pots = value.as_bool().unwrap_or(true),
        "_ui_lootMpPots"        => config.loot_mp_pots = value.as_bool().unwrap_or(false),
        "_ui_lootStatPots"      => config.loot_stat_pots = value.as_bool().unwrap_or(true),
        "_ui_onlyNeededStatPots" => config.only_needed_stat_pots = value.as_bool().unwrap_or(false),
        "_ui_safeTpGuard"       => config.safe_tp_guard = value.as_bool().unwrap_or(true),
        "_ui_crowdFollowFallback" => config.crowd_follow_fallback = value.as_bool().unwrap_or(false),
        "_ui_bootsOnGroundGuard" => config.boots_on_ground_guard = value.as_bool().unwrap_or(false),
        "_ui_bossPhaseAlerts"   => config.boss_phase_alerts = value.as_bool().unwrap_or(true),
        "_ui_holdSlowWalkEnabled" | "_ui_holdSlowWalkMult" | "_ui_autoCallPortals" | "_ui_autoTpFilter" => {}
        "_ui_blockIpLeak" => {
            packet_parser::BLOCK_IP_LEAK.store(value.as_bool().unwrap_or(true), std::sync::atomic::Ordering::Relaxed);
        }
        "_ui_defaultServer" => {
            const SERVERS: &[&str] = &["USEast", "USEast2", "USWest", "USWest3", "USMidWest", "EUWest", "EUWest2", "EUEast", "EUNorth", "Asia", "Australia"];
            let chosen = if let Some(s) = value.as_str() {
                if let Ok(idx) = s.parse::<usize>() {
                    SERVERS.get(idx).copied().unwrap_or(s)
                } else {
                    s
                }
            } else if let Some(idx) = value.as_i64() {
                SERVERS.get(idx.max(0) as usize).copied().unwrap_or("USEast")
            } else {
                "USEast"
            };
            proxy::set_default_server(chosen);
        }
        "_ui_tradeGuardEnabled" => {
            packet_parser::TRADE_GUARD_ENABLED.store(value.as_bool().unwrap_or(true), std::sync::atomic::Ordering::Relaxed);
        }
        "_ui_tradeGuardMs" => {
            let ms = value.as_i64().unwrap_or(1500).clamp(250, 5000) as u64;
            packet_parser::TRADE_GUARD_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
        }
        "_ui_lootUts"           => config.loot_uts = value.as_bool().unwrap_or(true),
        "_ui_lootSts"           => config.loot_sts = value.as_bool().unwrap_or(true),
        "_ui_bigPortals"        => config.big_portals = value.as_bool().unwrap_or(false),
        "_ui_portalScale"       => config.portal_scale = value.as_i64().unwrap_or(200) as i32,
        "_ui_lootMarks"         => config.loot_marks = value.as_bool().unwrap_or(false),
        "_ui_lootEggs"          => config.loot_eggs = value.as_bool().unwrap_or(false),
        "_ui_minWeaponTier"     => config.min_weapon_tier = value.as_i64().unwrap_or(14) as i32,
        "_ui_minAbilityTier"    => config.min_ability_tier = value.as_i64().unwrap_or(7) as i32,
        "_ui_minArmorTier"      => config.min_armor_tier = value.as_i64().unwrap_or(14) as i32,
        "_ui_minRingTier"       => config.min_ring_tier = value.as_i64().unwrap_or(7) as i32,
        "_ui_stackConsumables"  => config.stack_consumables = value.as_bool().unwrap_or(true),
        "_ui_lootWishlist"      => config.loot_wishlist = parse_csv_patterns(value.as_str().unwrap_or("")),
        "_ui_lootBlacklist"     => config.loot_blacklist = parse_csv_patterns(value.as_str().unwrap_or("")),
        "_ui_walkToBagLoot"     => config.walk_to_bag_loot = value.as_bool().unwrap_or(false),
        "_ui_walkToBagMaxDist"  => config.walk_to_bag_max_dist = value.as_f64().unwrap_or(12.0) as f32,
        "_ui_overfillHpPots"    => config.overfill_hp_pots = value.as_bool().unwrap_or(false),
        "_ui_overfillMpPots"    => config.overfill_mp_pots = value.as_bool().unwrap_or(false),
        _ => {
            eprintln!("[proxy-plugin] unknown key: {key}");
        }
    }
    eprintln!("[proxy-plugin] {key} = {value} → glow={:?}, debuff1=0x{:08X}, debuff2=0x{:08X}",
        config.glow_mode, config.anti_debuff_effects1_mask, config.anti_debuff_effects2_mask);
}

fn toggle_mask(mask: &mut u32, bit: u32, value: &serde_json::Value) {
    if value.as_bool().unwrap_or(false) {
        *mask |= bit;
    } else {
        *mask &= !bit;
    }
}

fn parse_csv_patterns(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Read the local game build version and its file modification time.
/// Returns JSON: { "version": "6.9.0.1.0", "lastModified": "2026-12-01T05:00:00" }
#[tauri::command]
fn check_game_version(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let project_root = exe_dir
        .as_ref()
        .and_then(|d| d.parent()?.parent()?.parent().map(|p| p.to_path_buf()));

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(ref d) = exe_dir {
        candidates.push(d.join("gameVersion.txt"));
        candidates.push(d.join("assets").join("gameVersion.txt"));
    }
    if let Some(ref root) = project_root {
        candidates.push(root.join("assets").join("gameVersion.txt"));
        candidates.push(root.join("client").join("data").join("gameVersion.txt"));
        candidates.push(root.join("client").join("assets").join("gameVersion.txt"));
    }
    for ver_file in candidates {
        if let Ok(ver) = std::fs::read_to_string(&ver_file) {
            let ver = ver.trim().to_string();
            if !ver.is_empty() {
                let mtime = std::fs::metadata(&ver_file)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64);
                return Ok(serde_json::json!({
                    "version": ver,
                    "lastModifiedMs": mtime,
                }));
            }
        }
    }

    // Fallback: try reading build_info or globalgamemanagers mtime from game directory
    let s = state.inner.lock().unwrap();
    if let Some(ref game_dir) = s.game_dir {
        let settings = game_dir.join("RotMG Exalt_Data").join("globalgamemanagers");
        if settings.exists() {
            let mtime = std::fs::metadata(&settings)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64);
            let ver = std::fs::read_to_string(game_dir.join("version.txt"))
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "Exalt (live)".to_string());
            return Ok(serde_json::json!({
                "version": ver,
                "lastModifiedMs": mtime,
            }));
        }
    }

    Err("Could not determine game version".into())
}

fn expand_env_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("%LOCALAPPDATA%").or_else(|| trimmed.strip_prefix("%localappdata%")) {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let rel = rest.trim_start_matches(['\\', '/']);
            return PathBuf::from(local).join(rel);
        }
    }
    PathBuf::from(trimmed)
}

fn resolve_scripts_dir(custom_dir: Option<String>) -> Result<PathBuf, String> {
    let dir = if let Some(d) = custom_dir.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        expand_env_path(&d)
    } else {
        config_dir().map_err(|e| e.to_string())?.join("scripts")
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let is_empty = std::fs::read_dir(&dir).map(|mut it| it.next().is_none()).unwrap_or(false);
    if is_empty {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(repo_scripts) = exe.ancestors().map(|a| a.join("scripts")).find(|p| p.is_dir()) {
                copy_dir_recursive(&repo_scripts, &dir);
            }
        }
    }
    Ok(dir)
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) {
    let _ = std::fs::create_dir_all(dst);
    if let Ok(entries) = std::fs::read_dir(src) {
        for entry in entries.flatten() {
            let p = entry.path();
            let target = dst.join(entry.file_name());
            if p.is_dir() {
                copy_dir_recursive(&p, &target);
            } else if p.is_file() {
                let _ = std::fs::copy(&p, &target);
            }
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ScriptPackageInfo {
    id: String,
    name: String,
    developer: String,
    version: String,
    entry: String,
    is_package: bool,
    files: Vec<String>,
    config_schema: Option<serde_json::Value>,
}

#[tauri::command]
fn list_script_packages(dir: Option<String>) -> Result<Vec<ScriptPackageInfo>, String> {
    let root = resolve_scripts_dir(dir)?;
    let mut packages = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let folder = entry.file_name().to_string_lossy().to_string();
                let manifest_path = p.join("realmengine.script.json");
                let mut name = folder.clone();
                let mut developer = "Local".to_string();
                let mut version = "1.0.0".to_string();
                let mut entry_file = "index.mjs".to_string();
                let mut is_pkg = false;
                let mut config_schema: Option<serde_json::Value> = None;
                if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        is_pkg = true;
                        if let Some(s) = val.get("name").and_then(|v| v.as_str()) { name = s.to_string(); }
                        if let Some(s) = val.get("developer").and_then(|v| v.as_str()) { developer = s.to_string(); }
                        if let Some(s) = val.get("version").and_then(|v| v.as_str()) { version = s.to_string(); }
                        if let Some(s) = val.get("entry").and_then(|v| v.as_str()) { entry_file = s.to_string(); }
                        config_schema = val.get("config").cloned();
                    }
                }
                let mut files = Vec::new();
                if let Ok(sub) = std::fs::read_dir(&p) {
                    for s in sub.flatten() {
                        if s.path().is_file() {
                            files.push(format!("{folder}/{}", s.file_name().to_string_lossy()));
                        }
                    }
                }
                files.sort();
                if !files.is_empty() {
                    let full_entry = format!("{folder}/{entry_file}");
                    let resolved_entry = if files.contains(&full_entry) { full_entry } else { files[0].clone() };
                    packages.push(ScriptPackageInfo {
                        id: folder,
                        name,
                        developer,
                        version,
                        entry: resolved_entry,
                        is_package: is_pkg,
                        files,
                        config_schema,
                    });
                }
            } else if p.is_file() {
                let fname = entry.file_name().to_string_lossy().to_string();
                packages.push(ScriptPackageInfo {
                    id: fname.clone(),
                    name: fname.clone(),
                    developer: "User".to_string(),
                    version: "1.0.0".to_string(),
                    entry: fname.clone(),
                    is_package: false,
                    files: vec![fname],
                    config_schema: None,
                });
            }
        }
    }
    packages.sort_by(|a, b| b.is_package.cmp(&a.is_package).then_with(|| a.name.cmp(&b.name)));
    Ok(packages)
}

#[tauri::command]
fn list_local_scripts(dir: Option<String>) -> Result<Vec<String>, String> {
    let root = resolve_scripts_dir(dir)?;
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    out.push(name.to_string());
                }
            } else if p.is_dir() {
                let sub_name = entry.file_name().to_string_lossy().to_string();
                if let Ok(sub_entries) = std::fs::read_dir(&p) {
                    for sub in sub_entries.flatten() {
                        let sp = sub.path();
                        if sp.is_file() {
                            if let Some(fnm) = sp.file_name().and_then(|n| n.to_str()) {
                                out.push(format!("{sub_name}/{fnm}"));
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

#[tauri::command]
fn read_local_script(name: String, dir: Option<String>) -> Result<String, String> {
    let root = resolve_scripts_dir(dir)?;
    let rel = std::path::Path::new(&name);
    if rel.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
        return Err("Invalid script path".into());
    }
    let path = root.join(rel);
    std::fs::read_to_string(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_local_script(name: String, content: String, dir: Option<String>) -> Result<(), String> {
    let root = resolve_scripts_dir(dir)?;
    let rel = std::path::Path::new(&name);
    if rel.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
        return Err("Invalid script path".into());
    }
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, content).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_script_package(name: String, dir: Option<String>) -> Result<(), String> {
    let root = resolve_scripts_dir(dir)?;
    let rel = std::path::Path::new(&name);
    if rel.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
        return Err("Invalid script path".into());
    }
    let path = root.join(rel);
    if path.is_dir() {
        std::fs::remove_dir_all(&path).map_err(|e| e.to_string())
    } else if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

fn copy_dir_recursive_result(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive_result(&p, &target)?;
        } else {
            std::fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

#[tauri::command]
fn duplicate_script_package(name: String, new_name: String, dir: Option<String>) -> Result<(), String> {
    let root = resolve_scripts_dir(dir)?;
    let rel_src = std::path::Path::new(&name);
    let rel_dst = std::path::Path::new(&new_name);
    if rel_src.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
        || rel_dst.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
    {
        return Err("Invalid script path".into());
    }
    let src = root.join(rel_src);
    let dst = root.join(rel_dst);
    if dst.exists() {
        return Err("Target script already exists".into());
    }
    if src.is_dir() {
        copy_dir_recursive_result(&src, &dst).map_err(|e| e.to_string())
    } else if src.is_file() {
        std::fs::copy(&src, &dst).map(|_| ()).map_err(|e| e.to_string())
    } else {
        Err("Source script not found".into())
    }
}

#[tauri::command]
fn rename_script_package(name: String, new_name: String, dir: Option<String>) -> Result<(), String> {
    let root = resolve_scripts_dir(dir)?;
    let rel_src = std::path::Path::new(&name);
    let rel_dst = std::path::Path::new(&new_name);
    if rel_src.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
        || rel_dst.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
    {
        return Err("Invalid script path".into());
    }
    let src = root.join(rel_src);
    let dst = root.join(rel_dst);
    if dst.exists() {
        return Err("Target script already exists".into());
    }
    std::fs::rename(&src, &dst).map_err(|e| e.to_string())
}

static WINDOW_TOGGLE_VK: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

fn parse_window_hotkey_vk(key: &str) -> i32 {
    let u = key.trim().to_ascii_uppercase();
    if u.len() == 1 {
        let b = u.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return b as i32;
        }
    }
    if let Some(rest) = u.strip_prefix('F') {
        if let Ok(n) = rest.parse::<i32>() {
            if (1..=12).contains(&n) {
                return 0x6F + n;
            }
        }
    }
    match u.as_str() {
        "INSERT" | "INS" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "TAB" => 0x09,
        _ => 0,
    }
}

#[tauri::command]
fn set_window_toggle_hotkey(hotkey: String) {
    let vk = parse_window_hotkey_vk(&hotkey);
    WINDOW_TOGGLE_VK.store(vk, std::sync::atomic::Ordering::Relaxed);
}

/// Get the config directory (`Documents\dankrealm`).
fn config_dir() -> std::io::Result<PathBuf> {
    logger::dankrealm_dir().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "Could not resolve Documents/dankrealm")
    })
}

/// Save plugin settings to %APPDATA%/DankRealm/plugin-config.json.
#[tauri::command]
fn save_plugin_config(config: serde_json::Value) -> Result<(), String> {
    let dir = config_dir().map_err(|e| e.to_string())?;
    let path = dir.join("plugin-config.json");
    let json = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    eprintln!("[config] Saved plugin config to {}", path.display());
    Ok(())
}

/// Load plugin settings from %APPDATA%/DankRealm/plugin-config.json.
#[tauri::command]
fn load_plugin_config(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let dir = config_dir().map_err(|e| e.to_string())?;
    let path = dir.join("plugin-config.json");
    if !path.exists() {
        return Ok(serde_json::json!({}));
    }
    let json = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let val: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    if let Some(enabled) = val.get("enabled").and_then(|v| v.as_object()) {
        if let Some(am) = enabled.get("account-manager").and_then(|v| v.as_bool()) {
            ACCOUNT_MANAGER_ENABLED.store(am, std::sync::atomic::Ordering::Relaxed);
        }
    }
    if let Some(values) = val.get("values").and_then(|v| v.as_object()) {
        let mut s = state.inner.lock().unwrap();
        for (full_key, v) in values {
            let key = full_key.split_once('.').map(|(_, k)| k).unwrap_or(full_key.as_str());
            if key.starts_with("_ui_") {
                apply_proxy_plugin_kv(&mut s, key, v);
            } else {
                s.last_sent_features.insert(key.to_string(), v.clone());
            }
        }
    }
    Ok(val)
}

#[tauri::command]
fn sync_ui_keybind(
    feature_key: String,
    key_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let Some(dir) = logger::dankrealm_dir() else {
        return Ok(());
    };
    let path = dir.join("hud-keybinds.json");
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .unwrap_or_else(|| serde_json::json!({ "menuToggle": "Insert", "features": {} }));
    if !root.is_object() {
        root = serde_json::json!({ "menuToggle": "Insert", "features": {} });
    }
    let feats = root
        .as_object_mut()
        .unwrap()
        .entry("features")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = feats.as_object_mut() {
        match key_name {
            Some(k) if !k.is_empty() => {
                obj.insert(feature_key, serde_json::json!(k));
            }
            _ => {
                obj.remove(&feature_key);
            }
        }
    }
    if let Ok(s) = serde_json::to_string_pretty(&root) {
        let _ = std::fs::write(&path, s);
    }
    state.inner.lock().unwrap().keybinds_dirty = true;
    Ok(())
}

/// Get the DLL connection state from the IPC bridge.
#[tauri::command]
fn get_dll_state(state: State<'_, AppState>) -> DllState {
    let s = state.inner.lock().unwrap();
    DllState {
        connected: s.dll_connected,
        player_data: s.player_data.clone(),
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DllState {
    pub connected: bool,
    pub player_data: Option<serde_json::Value>,
}

// ── Helpers ───────────────────────────────────────────────────────────────

/// Extract an embedded binary resource to `Documents\dankrealm\bin\<name>` if needed.
#[cfg(not(debug_assertions))]
fn extract_embedded_dll(name: &str, bytes: &[u8]) -> Option<PathBuf> {
    let dir = logger::dankrealm_dir()?.join("bin");
    std::fs::create_dir_all(&dir).ok()?;
    let dest = dir.join(name);
    let needs_write = match std::fs::read(&dest) {
        Ok(existing) => existing != bytes,
        Err(_) => true,
    };
    if needs_write {
        std::fs::write(&dest, bytes).ok()?;
    }
    Some(dest)
}

/// Resolve the DLL path relative to this executable.
fn resolve_dll_path() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()?
        .parent()?
        .to_path_buf();

    // Check common locations for the dank-realm DLL
    let candidates = [
        exe_dir.join("data").join("dank-realm.dll"),
        exe_dir.join("dank-realm.dll"),
        exe_dir.join("assets").join("dank-realm.dll"),
        // The Electron project's build output (vcxproj OutDir = client/assets/)
        exe_dir.join("..").join("..").join("client").join("assets").join("dank-realm.dll"),
        exe_dir.join("..").join("..").join("..").join("client").join("assets").join("dank-realm.dll"),
        #[cfg(debug_assertions)]
        PathBuf::from(r"C:\Users\canna\Desktop\Workspace\realm-engine-client\client\assets\dank-realm.dll"),
    ];

    for c in &candidates {
        if c.exists() {
            eprintln!("[startup] Found DLL at {}", c.display());
            return Some(c.clone());
        }
    }

    // Also check DANK_REALM_DLL / REALM_ENGINE_DLL env var
    if let Ok(p) = std::env::var("DANK_REALM_DLL").or_else(|_| std::env::var("REALM_ENGINE_DLL")) {
        let path = PathBuf::from(&p);
        if path.exists() {
            eprintln!("[startup] Found DLL via env at {}", path.display());
            return Some(path);
        }
    }

    #[cfg(not(debug_assertions))]
    {
        static EMBEDDED_DLL: &[u8] = include_bytes!("../../assets/dank-realm.dll");
        if let Some(path) = extract_embedded_dll("dank-realm.dll", EMBEDDED_DLL) {
            eprintln!("[startup] Extracted embedded DLL to {}", path.display());
            return Some(path);
        }
    }

    eprintln!("[startup] dank-realm.dll not found in any search path");
    None
}

/// Trigger DLL injection on the first in-world NEWTICK packet.
/// Spawns a background thread so the proxy packet loop is never blocked.
pub fn trigger_dll_injection_on_newtick(app: &AppHandle) {
    let (pid, dll_path) = {
        let state = app.state::<AppState>();
        let mut s = state.inner.lock().unwrap();
        if s.dll_injected || s.dll_connected || s.injection_in_progress {
            return;
        }
        if s.game_pid.is_none() {
            s.game_pid = process::find_by_name("RotMG Exalt.exe")
                .ok()
                .flatten()
                .map(|p| p.pid);
        }
        if s.dll_path.is_none() {
            s.dll_path = resolve_dll_path();
        }
        let (Some(pid), Some(dll_path)) = (s.game_pid, s.dll_path.clone()) else {
            return;
        };
        s.injection_in_progress = true;
        (pid, dll_path)
    };

    let app_handle = app.clone();
    std::thread::spawn(move || {
        eprintln!("[proxy] First NEWTICK received — injecting DLL into PID {pid}...");
        let res = injector::inject(pid, &dll_path);
        let state = app_handle.state::<AppState>();
        let mut s = state.inner.lock().unwrap();
        s.injection_in_progress = false;
        match res {
            Ok(()) => {
                s.dll_injected = true;
                eprintln!("[proxy] DLL injected on NEWTICK (PID {pid})");
            }
            Err(e) => {
                eprintln!("[proxy] DLL injection on NEWTICK failed: {e}");
            }
        }
    });
}

/// Background thread that watches for the game process and resets state on exit.
fn spawn_game_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last_pid: Option<u32> = None;

        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));

            let current_pid = process::find_by_name("RotMG Exalt.exe").ok().flatten().map(|p| p.pid);

            let state = app.state::<AppState>();
            let mut s = state.inner.lock().unwrap();

            match current_pid {
                Some(pid) => {
                    if last_pid != Some(pid) {
                        // New game process detected (actual injection waits for first NEWTICK).
                        eprintln!("[watcher] RotMG Exalt detected — PID {pid}");
                        s.game_pid = Some(pid);
                        s.dll_injected = false;
                        s.injection_in_progress = false;
                        last_pid = Some(pid);
                    }

                    // Mark injected when bridge connects (e.g., manual/external injection).
                    if !s.dll_injected && s.dll_connected {
                        s.dll_injected = true;
                        eprintln!("[watcher] DLL bridge connected — marking as injected");
                    }
                }
                None => {
                    if last_pid.is_some() {
                        // Game process exited
                        eprintln!("[watcher] RotMG Exalt exited");
                        s.game_pid = None;
                        s.dll_injected = false;
                        s.injection_in_progress = false;
                        s.dll_connected = false;
                        s.player_data = None;
                        s.proxy_player = None;
                        s.unresolved_classes.clear();
                        s.pending_hotkeys.clear();
                        last_pid = None;
                        if let Some(dir) = s.game_dir.clone() {
                            if let Err(e) = game_hooker::uninstall_hook(&dir) {
                                eprintln!("[hooker] Auto-clean on game exit failed: {e}");
                            } else {
                                eprintln!("[hooker] Auto-cleaned winhttp.dll from {}", dir.display());
                            }
                        }
                    }
                }
            }
        }
    });
}

// ── Entry point ────────────────────────────────────────────────────────────

fn main() {
    logger::init();
    tauri::Builder::default()
        .manage(AppState {
            inner: Mutex::new(Inner::default()),
        })
        .setup(|app| {
            let handle = app.handle().clone();

            // ── Startup: auto-detect game dir and DLL path ──
            {
                let state = app.state::<AppState>();
                let mut s = state.inner.lock().unwrap();

                // Find game directory
                match exalt_finder::find_exalt_dir() {
                    Ok(dir) => {
                        eprintln!("[startup] Game dir: {}", dir.display());
                        s.game_dir = Some(dir);
                    }
                    Err(e) => eprintln!("[startup] Game dir not found: {e}"),
                }

                // Resolve DLL path
                s.dll_path = resolve_dll_path();

                // Install winhttp.dll hook shim if game dir found.
                // Pass the DLL directory as a hint — the shim lives next to the DLL.
                let dll_dir = s.dll_path.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf()));
                if let Some(ref game_dir) = s.game_dir {
                    match game_hooker::install_hook(game_dir, dll_dir.as_deref()) {
                        Ok(()) => eprintln!("[startup] Hook shim installed/verified in game dir"),
                        Err(e) => eprintln!("[startup] Hook install skipped: {e}"),
                    }
                }

                // Check if game is already running
                if let Some(pid) = process::find_by_name("RotMG Exalt.exe").ok().flatten().map(|p| p.pid) {
                    eprintln!("[startup] Game already running — PID {pid}");
                    s.game_pid = Some(pid);
                }
            }

            // ── Spawn the IPC bridge (blocking Win32 pipe server) ──
            let bridge_handle = handle.clone();
            std::thread::spawn(move || {
                ipc_bridge::run_server_blocking(bridge_handle);
            });

            // ── Spawn the TCP relay proxy ──
            let proxy_handle = handle.clone();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                rt.block_on(async {
                    if let Err(e) = proxy::run_proxy(proxy_handle).await {
                        eprintln!("[proxy] server error: {e}");
                    }
                });
            });

            // ── Spawn game process watcher ──
            spawn_game_watcher(handle.clone());
            overlay::spawn(handle.clone());
            #[cfg(windows)]
            {
                let win_handle = handle.clone();
                std::thread::spawn(move || {
                    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
                    let mut was_down = false;
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                        let vk = WINDOW_TOGGLE_VK.load(std::sync::atomic::Ordering::Relaxed);
                        if vk <= 0 {
                            was_down = false;
                            continue;
                        }
                        let down = unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
                        if down && !was_down {
                            if let Some(win) = win_handle.get_webview_window("main") {
                                let minimized = win.is_minimized().unwrap_or(false);
                                let focused = win.is_focused().unwrap_or(false);
                                if minimized || !focused {
                                    let _ = win.unminimize();
                                    let _ = win.show();
                                    let _ = win.set_focus();
                                } else {
                                    let _ = win.minimize();
                                }
                            }
                        }
                        was_down = down;
                    }
                });
            }

            // Clean stale PID target files from previous sessions
            proxy::clean_stale_pid_files();

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            find_game,
            launch_game,
            inject_dll,
            set_feature,
            set_plugin_setting,
            set_proxy_plugin,
            get_dll_state,
            check_game_version,
            save_plugin_config,
            load_plugin_config,
            sync_ui_keybind,
            reconnect_last_dungeon,
            walk_to_portal,
            walk_and_enter_portal,
            clear_walk_target,
            set_script_active,
            get_script_snapshot,
            get_stash_cache,
            account_store::list_managed_accounts,
            account_store::save_managed_accounts,
            account_store::get_daily_login_history,
            account_store::sync_account_char_list,
            account_store::run_daily_logins,
            get_debug_health,
            get_overseer_status,
            trigger_kill_switch,
            get_realm_deck,
            get_feature_registry,
            export_diagnostic_bundle,
            trigger_escape_now,
            auto_enter_portal,
            send_chat_command,
            list_local_scripts,
            list_script_packages,
            read_local_script,
            save_local_script,
            delete_script_package,
            duplicate_script_package,
            rename_script_package,
            set_window_toggle_hotkey,
            get_logs,
        ])
        .build(tauri::generate_context!())
        .expect("error while building DankRealm")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                flush_stash_cache();
                behavior_profile::flush_corpus();
                if let Some(state) = app_handle.try_state::<AppState>() {
                    let game_dir = state.inner.lock().unwrap().game_dir.clone();
                    if let Some(dir) = game_dir {
                        let _ = game_hooker::uninstall_hook(&dir);
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diag_scrubber_redacts_credentials_and_reconnect_keys() {
        let sample = "\
[info] Connected to USEast\n\
[recon] game_id=123 key=deadbeef01234567\n\
[auth] accessToken=super_secret_token_value\n\
[net] normal packet count=42\n";
        let scrubbed = scrub_diag_text(sample);
        assert!(scrubbed.contains("Connected to USEast"));
        assert!(scrubbed.contains("normal packet count=42"));
        assert!(!scrubbed.contains("deadbeef01234567"));
        assert!(!scrubbed.contains("super_secret_token_value"));
    }

    #[test]
    fn write_atomic_persists_cleanly() {
        let dir = std::env::temp_dir().join("dankrealm_test_atomic");
        let _ = std::fs::create_dir_all(&dir);
        let target = dir.join("test.json");
        write_atomic(&target, br#"{"ok":true}"#).expect("write_atomic");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"ok":true}"#);
        assert!(!target.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn make_test_stash_entry(name: &str, level: i32, updated_at_ms: u64) -> StashAccountEntry {
        StashAccountEntry {
            name: name.to_string(),
            class_name: "Ninja".to_string(),
            level,
            fame: 1760,
            stars: 40,
            map_name: "Vault".to_string(),
            hp: 700,
            max_hp: 700,
            mp: 250,
            max_mp: 250,
            atk: 50,
            def: 25,
            spd: 60,
            dex: 60,
            vit: 40,
            wis: 40,
            equipment: vec![],
            inventory: vec![],
            backpack: vec![],
            quick_slots: vec![],
            vault_chests: vec![],
            vault_chest_details: vec![],
            vault_items: vec![],
            seasonal_vault_items: vec![],
            gift_items: vec![],
            seasonal_gift_items: vec![],
            potion_items: vec![],
            material_items: vec![],
            owned_skins: vec![],
            pet_yard_type: 0,
            characters: std::collections::BTreeMap::new(),
            free_inv_slots: 8,
            vault_free_slots: 0,
            vault_total_slots: 0,
            updated_at_ms,
        }
    }

    #[test]
    fn stash_cache_purge_is_idempotent_and_latest_wins() {
        let mut map = std::collections::BTreeMap::new();
        map.insert("UndeadKilo".to_string(), make_test_stash_entry("UndeadKilo", 1, 1000));
        map.insert("UndeadKilo,a19d,9a0e".to_string(), make_test_stash_entry("UndeadKilo,a19d,9a0e", 17, 2000));
        purge_and_merge_stash_map(&mut map);
        assert_eq!(map.len(), 1);
        let kept = map.get("UndeadKilo").expect("canonical entry");
        assert_eq!(kept.level, 17);
        assert_eq!(kept.updated_at_ms, 2000);
        // Second pass is strictly idempotent
        purge_and_merge_stash_map(&mut map);
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("UndeadKilo").unwrap().level, 17);
    }

    #[test]
    fn stash_cache_migrates_legacy_map_to_schema_v1() {
        let mut legacy = std::collections::BTreeMap::new();
        legacy.insert("MuleOne,abcd".to_string(), make_test_stash_entry("MuleOne,abcd", 20, 5000));
        let raw = serde_json::to_string(&legacy).unwrap();
        let migrated = migrate_stash_cache(&raw);
        assert_eq!(migrated.schema_version, 1);
        assert_eq!(migrated.accounts.len(), 1);
        assert!(migrated.accounts.contains_key("MuleOne"));
    }
}
