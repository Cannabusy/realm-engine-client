//! DankRealm — Tauri 2 backend entry point.
//!
//! Ports the Electron client's main process (client/src/main.ts) to native Rust.
//! Registers Tauri commands for game launch, DLL injection, IPC bridge status,
//! and feature toggling. Spawns background tasks for the named-pipe IPC server
//! and the TCP relay proxy.

mod exalt_finder;
mod game_hooker;
mod injector;
mod ipc_bridge;
pub mod packet_parser;
mod process;
mod proxy;
mod resolver;

use ipc_bridge::BridgeHandle;
use serde::Serialize;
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
    /// Proxy-side plugin config (glow, anti-debuffs) — read by the proxy, written by UI.
    pub proxy_plugin_config: packet_parser::ProxyPluginConfig,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            game_pid: None,
            dll_injected: false,
            game_dir: None,
            dll_path: None,
            bridge: None,
            player_data: None,
            proxy_player: None,
            dll_connected: false,
            proxy_plugin_config: packet_parser::ProxyPluginConfig::default(),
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
}

// ── Tauri commands ─────────────────────────────────────────────────────────

/// Return current client status to the React UI.
#[tauri::command]
fn get_status(state: State<'_, AppState>) -> StatusPayload {
    let s = state.inner.lock().unwrap();
    StatusPayload {
        game_running: s.game_pid.is_some(),
        game_pid: s.game_pid,
        dll_injected: s.dll_injected,
        dll_connected: s.dll_connected,
        game_dir: s.game_dir.as_ref().map(|p| p.display().to_string()),
        player_data: s.player_data.clone(),
        proxy_player: s.proxy_player.clone(),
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
) -> Result<StatusPayload, String> {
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

    // 3. Launch the game executable
    let exe = game_dir.join("RotMG Exalt.exe");
    if !exe.exists() {
        return Err(format!("Game executable not found at {}", exe.display()));
    }

    let _ = app.emit("launch-progress", "Starting game…");
    let child = std::process::Command::new(&exe)
        .current_dir(&game_dir)
        .spawn()
        .map_err(|e| format!("Failed to start game: {e}"))?;

    let pid = child.id();

    // 4. Wait briefly for the process to initialise
    let _ = app.emit("launch-progress", "Waiting for game to initialise…");
    std::thread::sleep(std::time::Duration::from_secs(3));

    // 5. Inject the DLL
    let dll_path = {
        let s = state.inner.lock().unwrap();
        s.dll_path
            .clone()
            .ok_or_else(|| "DLL path not configured".to_string())?
    };

    let _ = app.emit("launch-progress", "Injecting DLL…");
    injector::inject(pid, &dll_path).map_err(|e| format!("Injection failed: {e}"))?;

    // 6. Update state
    {
        let mut s = state.inner.lock().unwrap();
        s.game_pid = Some(pid);
        s.dll_injected = true;
    }

    let _ = app.emit("launch-progress", "Done");
    Ok(get_status(state))
}

/// Inject the DLL into an already-running game process.
#[tauri::command]
async fn inject_dll(
    pid: u32,
    dll_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let path = PathBuf::from(&dll_path);
    injector::inject(pid, &path).map_err(|e| e.to_string())?;
    let mut s = state.inner.lock().unwrap();
    s.game_pid = Some(pid);
    s.dll_injected = true;
    s.dll_path = Some(path);
    Ok(())
}

/// Send a setFeature message to the DLL through the IPC bridge.
#[tauri::command]
async fn set_feature(
    key: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let s = state.inner.lock().unwrap();
    if let Some(bridge) = &s.bridge {
        bridge
            .send_set_feature(&key, enabled)
            .map_err(|e| e.to_string())
    } else {
        Err("Bridge not connected".into())
    }
}

/// Send a plugin setting value to the DLL through the IPC bridge.
/// Uses the DLL's native setFeature format with valueType "b"|"n"|"s".
/// The `key` parameter is the DLL feature key (e.g. "autoAimEnabled").
#[tauri::command]
async fn set_plugin_setting(
    _plugin: String,
    key: String,
    value: serde_json::Value,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let s = state.inner.lock().unwrap();
    if let Some(bridge) = &s.bridge {
        bridge.send_feature_value(&key, &value).map_err(|e| e.to_string())
    } else {
        Err("Bridge not connected".into())
    }
}

/// Update a proxy-side plugin setting (glow, anti-debuffs, etc.).
/// These settings modify packets in-flight through the Rust proxy, NOT the DLL.
#[tauri::command]
fn set_proxy_plugin(key: String, value: serde_json::Value, state: State<'_, AppState>) -> Result<(), String> {
    let mut s = state.inner.lock().unwrap();
    let config = &mut s.proxy_plugin_config;
    match key.as_str() {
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
        "_ui_ignoreSilence"     => toggle_mask(&mut config.anti_debuff_effects2_mask, 0x0001_0000, &value),
        _ => {
            eprintln!("[proxy-plugin] unknown key: {key}");
        }
    }
    eprintln!("[proxy-plugin] {key} = {value} → glow={:?}, debuff1=0x{:08X}, debuff2=0x{:08X}",
        config.glow_mode, config.anti_debuff_effects1_mask, config.anti_debuff_effects2_mask);
    Ok(())
}

fn toggle_mask(mask: &mut u32, bit: u32, value: &serde_json::Value) {
    if value.as_bool().unwrap_or(false) {
        *mask |= bit;
    } else {
        *mask &= !bit;
    }
}

/// Read the local game build version and its file modification time.
/// Returns JSON: { "version": "6.9.0.1.0", "lastModified": "2026-12-01T05:00:00" }
#[tauri::command]
fn check_game_version(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    // Primary: read gameVersion.txt from project root/client/data/
    let project_root = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent()?.parent()?.parent()?.parent().map(|p| p.to_path_buf()));

    if let Some(ref root) = project_root {
        let ver_file = root.join("client").join("data").join("gameVersion.txt");
        if let Ok(ver) = std::fs::read_to_string(&ver_file) {
            let ver = ver.trim().to_string();
            if !ver.is_empty() {
                // Get file modification time
                let mtime = std::fs::metadata(&ver_file)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(|t| {
                        let dur = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                        dur.as_millis() as u64
                    });
                return Ok(serde_json::json!({
                    "version": ver,
                    "lastModifiedMs": mtime,
                }));
            }
        }
    }

    // Fallback: try reading from the game directory
    let s = state.inner.lock().unwrap();
    if let Some(ref game_dir) = s.game_dir {
        let settings = game_dir.join("RotMG Exalt_Data").join("globalgamemanagers");
        if settings.exists() {
            let mtime = std::fs::metadata(&settings)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| {
                    let dur = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                    dur.as_millis() as u64
                });
            return Ok(serde_json::json!({
                "version": "installed",
                "lastModifiedMs": mtime,
            }));
        }
    }

    Err("Could not determine game version".into())
}

/// Get the config directory (%APPDATA%/DankRealm/).
fn config_dir() -> std::io::Result<PathBuf> {
    let appdata = std::env::var("APPDATA")
        .map(PathBuf::from)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::NotFound, e))?;
    let dir = appdata.join("DankRealm");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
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
fn load_plugin_config() -> Result<serde_json::Value, String> {
    let dir = config_dir().map_err(|e| e.to_string())?;
    let path = dir.join("plugin-config.json");
    if !path.exists() {
        return Ok(serde_json::json!({}));
    }
    let json = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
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

/// Resolve the DLL path relative to this executable.
fn resolve_dll_path() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()?
        .parent()?
        .to_path_buf();

    // Check common locations for the realm-engine DLL
    let candidates = [
        exe_dir.join("data").join("realm-engine.dll"),
        exe_dir.join("realm-engine.dll"),
        exe_dir.join("assets").join("realm-engine.dll"),
        // The Electron project's build output (vcxproj OutDir = client/assets/)
        exe_dir.join("..").join("..").join("client").join("assets").join("realm-engine.dll"),
        exe_dir.join("..").join("..").join("..").join("client").join("assets").join("realm-engine.dll"),
        // Absolute fallback for dev — the known location in Austin's workspace
        PathBuf::from(r"C:\Users\canna\Desktop\Workspace\realm-engine-client\client\assets\realm-engine.dll"),
    ];

    for c in &candidates {
        if c.exists() {
            eprintln!("[startup] Found DLL at {}", c.display());
            return Some(c.clone());
        }
    }

    // Also check REALM_ENGINE_DLL env var
    if let Ok(p) = std::env::var("REALM_ENGINE_DLL") {
        let path = PathBuf::from(&p);
        if path.exists() {
            eprintln!("[startup] Found DLL via env at {}", path.display());
            return Some(path);
        }
    }

    eprintln!("[startup] realm-engine.dll not found in any search path");
    None
}

/// Background thread that watches for the game process, auto-injects, and
/// emits status updates to the UI every 2 seconds.
fn spawn_game_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last_pid: Option<u32> = None;
        let mut injection_attempted = false;

        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));

            let current_pid = process::find_by_name("RotMG Exalt.exe").ok().flatten().map(|p| p.pid);

            let state = app.state::<AppState>();
            let mut s = state.inner.lock().unwrap();

            match current_pid {
                Some(pid) => {
                    if last_pid != Some(pid) {
                        // New game process detected
                        eprintln!("[watcher] RotMG Exalt detected — PID {pid}");
                        s.game_pid = Some(pid);
                        injection_attempted = false;
                        last_pid = Some(pid);
                        // State stored — UI polls get_status.
                    }

                    // Mark injected when bridge connects (DLL loaded by winhttp shim).
                    if !s.dll_injected && s.dll_connected {
                        s.dll_injected = true;
                        eprintln!("[watcher] DLL bridge connected — marking as injected");
                    }

                    // If bridge hasn't connected after 10s and we haven't tried
                    // CreateRemoteThread yet, try it as a fallback.
                    if !s.dll_injected && !s.dll_connected && !injection_attempted {
                        let elapsed = std::time::Instant::now();
                        if last_pid == Some(pid) {
                            // We've been watching this PID for a while — try injection
                            if let Some(dll_path) = s.dll_path.clone() {
                                injection_attempted = true;
                                drop(s);
                                eprintln!("[watcher] Bridge not connected — trying CreateRemoteThread fallback...");
                                std::thread::sleep(std::time::Duration::from_secs(2));
                                match injector::inject(pid, &dll_path) {
                                    Ok(()) => eprintln!("[watcher] Fallback injection succeeded"),
                                    Err(e) => eprintln!("[watcher] Fallback injection failed (expected if already loaded): {e}"),
                                }
                                continue;
                            }
                        }
                    }
                }
                None => {
                    if last_pid.is_some() {
                        // Game process exited
                        eprintln!("[watcher] RotMG Exalt exited");
                        s.game_pid = None;
                        s.dll_injected = false;
                        s.dll_connected = false;
                        s.player_data = None;
                        s.proxy_player = None;
                        last_pid = None;
                        injection_attempted = false;
                        // State stored — UI polls.
                    }
                }
            }
        }
    });
}

// ── Entry point ────────────────────────────────────────────────────────────

fn main() {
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running DankRealm");
}
