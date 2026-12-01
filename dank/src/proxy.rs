//! TCP relay proxy with packet parsing — listen on 127.0.0.1:2050, pipe bytes
//! to the real game server, AND decrypt/parse server→client packets to extract
//! live player state.
//!
//! Ports `client/src/proxy/Proxy.ts` + `ClientConnection.ts` cipher/parsing
//! logic into the Tauri backend.
//!
//! The DLL writes the original server IP to a temp file
//! (`rotmg_proxy_target_{PID}.txt`), which we read when a connection arrives.

use crate::packet_parser::{ParsedEvent, ProxySession, ReconnectTarget};
use crate::AppState;
use std::io;
use std::panic;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Shared state for pending RECONNECT targets — persists across connections.
/// When RECONNECT rewrites the packet to point back to 127.0.0.1:2050, the
/// real target is stored here so the next connection uses it.
static PENDING_RECONNECT: Mutex<Option<ReconnectTarget>> = Mutex::new(None);

/// Default game server when no DLL target file is found.
const DEFAULT_SERVER: &str = "54.241.208.233";

/// Game port the client connects to (and we listen on).
const GAME_PORT: u16 = 2050;

/// Prefix for per-PID target files in the temp directory.
const TARGET_FILE_PREFIX: &str = "rotmg_proxy_target_";

/// Run the TCP relay proxy on 127.0.0.1:2050.
pub async fn run_proxy(app: AppHandle) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", GAME_PORT)).await?;
    eprintln!("[proxy] listening on 127.0.0.1:{GAME_PORT}");

    loop {
        let (client_stream, addr) = listener.accept().await?;
        eprintln!("[proxy] client connected from {addr}");

        let app_clone = app.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(client_stream, app_clone).await {
                eprintln!("[proxy] connection error: {e}");
            }
        });
    }
}

/// Relay a single client connection to the real game server, parsing packets
/// along the way.
async fn handle_connection(client: TcpStream, app: AppHandle) -> io::Result<()> {
    // Check for a pending RECONNECT target first (realm/dungeon transition).
    let reconnect_target = PENDING_RECONNECT.lock().unwrap().take();

    let (target_ip, target_port) = if let Some(ref target) = reconnect_target {
        eprintln!("[proxy] RECONNECT target: {}:{}", target.host, target.port);
        (target.host.clone(), target.port)
    } else {
        let ip = read_target_ip().unwrap_or_else(|| DEFAULT_SERVER.to_string());
        (ip, GAME_PORT)
    };
    eprintln!("[proxy] relaying to {target_ip}:{target_port}");

    let server = TcpStream::connect((target_ip.as_str(), target_port)).await?;

    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();

    // Shared proxy session for packet parsing (both directions feed into it).
    let session = Arc::new(Mutex::new(ProxySession::new()));

    // ── Server → Client: relay raw bytes AND parse packets ──
    // CRITICAL: parsing is best-effort. If it panics or the mutex is
    // poisoned we still forward the raw bytes so the game never freezes.
    let session_s2c = Arc::clone(&session);
    let app_s2c = app.clone();
    let s2c = tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        loop {
            let n = match server_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };

            // Sync proxy-side plugin config from AppState before processing.
            if let Some(state) = app_s2c.try_state::<AppState>() {
                let s = state.inner.lock().unwrap();
                let mut sess = session_s2c.lock().unwrap_or_else(|e| e.into_inner());
                sess.plugin_config = s.proxy_plugin_config.clone();
                drop(sess);
                drop(s);
            }

            // Parse packets for game state extraction (passthrough — no rewriting).
            let raw_copy = buf[..n].to_vec();
            let events = safe_on_server_data(&session_s2c, &raw_copy);

            if !events.is_empty() {
                process_events(&app_s2c, &events, &session_s2c);
            }

            // Forward raw bytes to client UNTOUCHED — zero buffering delay.
            if client_write.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    });

    // ── Client → Server: relay raw bytes AND advance client cipher state ──
    let session_c2s = Arc::clone(&session);
    let c2s = tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        loop {
            let n = match client_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };

            // Feed client data to keep cipher state synchronised.
            // Wrapped in catch_unwind — cipher desync is harmless, relay
            // stalling is fatal.
            let raw_copy = buf[..n].to_vec();
            safe_on_client_data(&session_c2s, &raw_copy);

            // Forward the ORIGINAL encrypted bytes to the server untouched.
            if server_write.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    });

    // Wait for either direction to close.
    let _ = tokio::select! {
        r = c2s => r,
        r = s2c => r,
    };

    // Connection ended — clear proxy player state.
    if let Some(state) = app.try_state::<AppState>() {
        let mut s = state.inner.lock().unwrap();
        s.proxy_player = None;
    }
    eprintln!("[proxy] connection closed");

    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════
// PANIC-SAFE WRAPPERS — parsing must NEVER kill the relay
// ═══════════════════════════════════════════════════════════════════════════

/// Lock the session mutex (recovering from poison) and parse server data.
/// Returns parsed events only. Raw bytes are forwarded by the caller.
fn safe_on_server_data(
    session: &Arc<Mutex<ProxySession>>,
    raw: &[u8],
) -> Vec<ParsedEvent> {
    let session = Arc::clone(session);
    let raw = raw.to_vec();
    match panic::catch_unwind(panic::AssertUnwindSafe(move || {
        let mut sess = session.lock().unwrap_or_else(|e| e.into_inner());
        sess.on_server_data(&raw)
    })) {
        Ok(events) => events,
        Err(_) => {
            eprintln!("[proxy] WARN: server packet parser panicked — skipping");
            Vec::new()
        }
    }
}

/// Lock the session mutex and parse client data (cipher sync).
/// Silently ignores failures.
fn safe_on_client_data(
    session: &Arc<Mutex<ProxySession>>,
    raw: &[u8],
) {
    let session = Arc::clone(session);
    let raw = raw.to_vec();
    let _ = panic::catch_unwind(panic::AssertUnwindSafe(move || {
        let mut sess = session.lock().unwrap_or_else(|e| e.into_inner());
        let _ = sess.on_client_data(&raw);
    }));
}

/// Store parsed events in AppState so the UI can poll them.
fn process_events(
    app: &AppHandle,
    events: &[ParsedEvent],
    session: &Arc<Mutex<ProxySession>>,
) {
    for event in events {
        match event {
            ParsedEvent::PlayerUpdate(player) => {
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    s.proxy_player = Some(player.clone());

                    // Push server-authoritative stats to DLL (like Electron auto-aim does).
                    // The DLL needs defense, classType, and speed for combat calculations.
                    if let Some(bridge) = &s.bridge {
                        let def = player.def; // total defense
                        let cls = player.object_type as i32;
                        let spd = player.spd;
                        let _ = bridge.send_feature_value("clientDefense", &serde_json::json!(def));
                        let _ = bridge.send_feature_value("clientClassType", &serde_json::json!(cls));
                        if spd >= 0 && spd <= 200 {
                            let _ = bridge.send_feature_value("clientSpeed", &serde_json::json!(spd));
                        }
                    }
                }
            }
            ParsedEvent::MapInfo { name, display_name } => {
                eprintln!(
                    "[proxy] MapInfo: name={name}, display={display_name}"
                );
            }
            ParsedEvent::Reconnect {
                host,
                port,
                game_id,
                ..
            } => {
                eprintln!(
                    "[proxy] Reconnect: host={host}, port={port}, gameId={game_id}"
                );
                // Store the pending reconnect target so the next incoming connection
                // goes to the real server. The RECONNECT packet has already been
                // rewritten to 127.0.0.1:2050 by the packet rewriter.
                {
                    let sess = session.lock().unwrap();
                    if let Some(target) = &sess.pending_reconnect {
                        *PENDING_RECONNECT.lock().unwrap() = Some(target.clone());
                        eprintln!("[proxy] Stored pending reconnect → {}:{}", target.host, target.port);
                    }
                }
            }
            ParsedEvent::Death { killed_by } => {
                eprintln!("[proxy] Death: killed by {killed_by}");
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    if let Some(ref mut p) = s.proxy_player {
                        p.alive = false;
                        p.hp = 0;
                    }
                }
            }
            ParsedEvent::Text { name, text } => {
                // Log interesting chat messages for debugging.
                if !name.is_empty() {
                    eprintln!("[proxy] Text [{name}]: {text}");
                }
            }
        }
    }
}

/// Read the original server IP from a per-PID target file in the temp dir.
fn read_target_ip() -> Option<String> {
    let tmp = std::env::temp_dir();
    let entries = std::fs::read_dir(&tmp).ok()?;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(TARGET_FILE_PREFIX) && name_str.ends_with(".txt") {
            if let Ok(ip) = std::fs::read_to_string(entry.path()) {
                let ip = ip.trim().to_string();
                if is_valid_ip(&ip) && ip != "127.0.0.1" {
                    // Clean up the file after reading.
                    let _ = std::fs::remove_file(entry.path());
                    return Some(ip);
                }
            }
        }
    }

    // Legacy fallback: single shared file.
    let legacy = tmp.join("rotmg_proxy_target.txt");
    if let Ok(ip) = std::fs::read_to_string(&legacy) {
        let ip = ip.trim().to_string();
        if is_valid_ip(&ip) && ip != "127.0.0.1" {
            return Some(ip);
        }
    }

    None
}

fn is_valid_ip(s: &str) -> bool {
    s.parse::<std::net::Ipv4Addr>().is_ok()
}

/// Clean up stale PID target files from previous sessions.
#[allow(dead_code)]
pub fn clean_stale_pid_files() {
    let tmp = std::env::temp_dir();
    if let Ok(entries) = std::fs::read_dir(&tmp) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with(TARGET_FILE_PREFIX) && name_str.ends_with(".txt") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}
