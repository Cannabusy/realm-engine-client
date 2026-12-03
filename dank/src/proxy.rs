//! TCP relay proxy with packet parsing — listen on 127.0.0.1:2050, pipe bytes
//! to the real game server, AND decrypt/parse server→client packets to extract
//! live player state.
//!
//! Ports `client/src/proxy/Proxy.ts` + `ClientConnection.ts` cipher/parsing
//! logic into the Tauri backend.
//!
//! The DLL writes the original server IP to a temp file
//! (`rotmg_proxy_target_{PID}.txt`), which we read when a connection arrives.

use crate::packet_parser::{ClientPacketSession, ParsedEvent, ProxySession, ReconnectTarget};
use crate::AppState;
use std::io;
use std::panic;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};

/// Shared state for pending RECONNECT targets — persists across connections.
/// When RECONNECT rewrites the packet to point back to 127.0.0.1:2050, the
/// real target is stored here so the next connection uses it.
static PENDING_RECONNECT: Mutex<Option<(ReconnectTarget, std::time::Instant)>> = Mutex::new(None);
static LAST_REAL_SERVER: Mutex<Option<(String, u16)>> = Mutex::new(None);
static LAST_DUNGEON_RECONNECT: Mutex<Option<(ReconnectTarget, String, std::time::Instant)>> = Mutex::new(None);
static AUTO_RECONNECT_ARMED_UNTIL: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static UI_CHAT_QUEUE: Mutex<Vec<String>> = Mutex::new(Vec::new());
static UI_CHAT_NOTIFY: std::sync::LazyLock<tokio::sync::Notify> = std::sync::LazyLock::new(tokio::sync::Notify::new);

static ACTIVE_FOLLOW_NAME: Mutex<Option<String>> = Mutex::new(None);
static UI_DEFAULT_SERVER: Mutex<String> = Mutex::new(String::new());

pub fn set_follow_target(name: Option<String>) {
    let clean = name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    *ACTIVE_FOLLOW_NAME.lock().unwrap() = clean;
}

pub fn set_default_server(server: &str) {
    *UI_DEFAULT_SERVER.lock().unwrap() = server.trim().to_string();
}
static PACKETS_THIS_SEC: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PACKETS_PER_SEC: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static LAST_PPS_ROLL: Mutex<Option<std::time::Instant>> = Mutex::new(None);

// Lock-free proxy latency histogram (<10, <25, <50, <100, <200, <500, <1000, >=1000 us)
static LATENCY_BUCKETS: [std::sync::atomic::AtomicU64; 8] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
static S2C_CHUNKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static C2S_CHUNKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static S2C_BYTES_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static S2C_BYTES_OUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LAST_HELLO_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static LAST_PONG_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static LAST_RTT_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(60);
static LAST_RTT_UPDATED_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Update through-proxy RTT EMA from PONG / HELLO->MapInfo samples.
/// Intentionally includes proxy forwarding latency in both directions because
/// JIT Eat's USEITEM packet traverses the exact same MITM path.
pub fn update_rtt_ema(sample_ms: u32) {
    if !(1..=1500).contains(&sample_ms) {
        return;
    }
    let prev = LAST_RTT_MS.load(std::sync::atomic::Ordering::Relaxed);
    let ema = if prev == 0 {
        sample_ms
    } else {
        ((prev as f32 * 0.75) + (sample_ms as f32 * 0.25)).round() as u32
    };
    LAST_RTT_MS.store(ema, std::sync::atomic::Ordering::Relaxed);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    LAST_RTT_UPDATED_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
}

pub fn last_rtt_ms_opt() -> Option<u32> {
    let updated = LAST_RTT_UPDATED_MS.load(std::sync::atomic::Ordering::Relaxed);
    if updated == 0 {
        return None;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if now_ms.saturating_sub(updated) > 30_000 {
        None
    } else {
        Some(LAST_RTT_MS.load(std::sync::atomic::Ordering::Relaxed))
    }
}

pub fn record_packet_latency_us(us: u64) {
    let idx = if us < 10 {
        0
    } else if us < 25 {
        1
    } else if us < 50 {
        2
    } else if us < 100 {
        3
    } else if us < 200 {
        4
    } else if us < 500 {
        5
    } else if us < 1000 {
        6
    } else {
        7
    };
    LATENCY_BUCKETS[idx].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub fn latency_p50_p99_us() -> (u32, u32) {
    const BOUNDS: [u32; 8] = [10, 25, 50, 100, 200, 500, 1000, 2000];
    let counts: [u64; 8] = std::array::from_fn(|i| LATENCY_BUCKETS[i].load(std::sync::atomic::Ordering::Relaxed));
    let total: u64 = counts.iter().sum();
    if total == 0 {
        return (0, 0);
    }
    let p50_target = (total + 1) / 2;
    let p99_target = ((total * 99) + 99) / 100;
    let mut acc = 0u64;
    let mut p50 = 0u32;
    let mut p99 = 0u32;
    for (i, &c) in counts.iter().enumerate() {
        acc += c;
        if p50 == 0 && acc >= p50_target {
            p50 = BOUNDS[i];
        }
        if p99 == 0 && acc >= p99_target {
            p99 = BOUNDS[i];
        }
    }
    (p50, p99)
}

pub fn last_rtt_ms() -> u32 {
    LAST_RTT_MS.load(std::sync::atomic::Ordering::Relaxed)
}

static LAST_STASH_OR_THREAT: Mutex<std::collections::VecDeque<String>> = Mutex::new(std::collections::VecDeque::new());

fn push_recent_threat(entry: String) {
    let mut q = LAST_STASH_OR_THREAT.lock().unwrap();
    if q.len() >= 12 {
        q.pop_front();
    }
    q.push_back(entry);
}

fn dump_recent_threats(tag: &str, hp: i32, max_hp: i32, x: f32, y: f32, map: &str) {
    let lines: Vec<String> = LAST_STASH_OR_THREAT.lock().unwrap().iter().cloned().collect();
    crate::dlog!("[{tag}] map={map} pos=({x:.1},{y:.1}) hp={hp}/{max_hp} recent_events={}", lines.len());
    for l in lines {
        crate::dlog!("[{tag}]   {l}");
    }
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RealmDeckEntry {
    pub key: String,
    pub server_ip: String,
    pub realm_name: String,
    pub heroes_left: Option<i32>,
    pub oryx_shaking: bool,
    pub closed: bool,
    pub last_event: String,
    pub updated_at_ms: u64,
}

static REALM_DECK: Mutex<std::collections::BTreeMap<String, RealmDeckEntry>> = Mutex::new(std::collections::BTreeMap::new());
static CURRENT_REALM_KEY: Mutex<Option<String>> = Mutex::new(None);

pub fn get_realm_deck() -> Vec<RealmDeckEntry> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut deck = REALM_DECK.lock().unwrap();
    deck.retain(|_, v| now_ms.saturating_sub(v.updated_at_ms) <= 900_000);
    let mut list: Vec<RealmDeckEntry> = deck.values().cloned().collect();
    list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    list
}

fn update_realm_deck_current(app: &AppHandle, f: impl FnOnce(&mut RealmDeckEntry)) {
    let key_opt = CURRENT_REALM_KEY.lock().unwrap().clone();
    let Some(key) = key_opt else { return };
    let snapshot = {
        let mut deck = REALM_DECK.lock().unwrap();
        if let Some(entry) = deck.get_mut(&key) {
            f(entry);
            entry.updated_at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
        }
        let mut list: Vec<RealmDeckEntry> = deck.values().cloned().collect();
        list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        list
    };
    let _ = app.emit("realm-deck-update", &snapshot);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ConnectionPhase {
    Disconnected = 0,
    Handshake = 1,
    Nexus = 2,
    Realm = 3,
    Dungeon = 4,
    PendingReconnect = 5,
    Trade = 6,
    Escaping = 7,
    Vaulting = 8,
    Rest = 9,
}

static CONNECTION_PHASE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

impl ConnectionPhase {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Handshake,
            2 => Self::Nexus,
            3 => Self::Realm,
            4 => Self::Dungeon,
            5 => Self::PendingReconnect,
            6 => Self::Trade,
            7 => Self::Escaping,
            8 => Self::Vaulting,
            9 => Self::Rest,
            _ => Self::Disconnected,
        }
    }
}

pub fn current_connection_phase() -> ConnectionPhase {
    ConnectionPhase::from_u8(CONNECTION_PHASE.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn is_escaping() -> bool {
    current_connection_phase() == ConnectionPhase::Escaping
}

pub fn is_valid_transition(from: ConnectionPhase, to: ConnectionPhase) -> bool {
    use ConnectionPhase::*;
    if from == to {
        return true;
    }
    match (from, to) {
        (Disconnected, Handshake | Nexus | Realm | Dungeon | Vaulting | Rest) => true,
        (Handshake, Nexus | Realm | Dungeon | Vaulting | Disconnected | PendingReconnect) => true,
        (Nexus, Realm | Dungeon | Trade | Vaulting | Rest | PendingReconnect | Handshake | Disconnected) => true,
        (Vaulting, Nexus | Rest | Trade | Handshake | Disconnected) => true,
        (Rest, Nexus | Realm | Vaulting | Handshake | Disconnected) => true,
        (Realm, Dungeon | Nexus | Trade | Escaping | PendingReconnect | Handshake | Disconnected) => true,
        (Dungeon, Nexus | Dungeon | Trade | Escaping | PendingReconnect | Handshake | Disconnected) => true,
        (Trade, Nexus | Vaulting | Realm | Dungeon | Escaping | Disconnected) => true,
        (Escaping, Nexus | PendingReconnect | Handshake | Disconnected) => true,
        (PendingReconnect, Handshake | Nexus | Realm | Dungeon | Disconnected) => true,
        _ => false,
    }
}

pub fn set_connection_phase(phase: ConnectionPhase) {
    let prev = current_connection_phase();
    if !is_valid_transition(prev, phase) {
        crate::dlog!("[fsm] illegal phase transition {:?} -> {:?}", prev, phase);
    }
    CONNECTION_PHASE.store(phase as u8, std::sync::atomic::Ordering::Relaxed);
    if matches!(phase, ConnectionPhase::Nexus | ConnectionPhase::Disconnected | ConnectionPhase::Escaping | ConnectionPhase::Vaulting) {
        crate::flush_stash_cache();
    }
}

pub fn dungeon_ttl_ms(map_name: &str) -> u64 {
    let lower = map_name.to_ascii_lowercase();
    if lower.contains("shatters") {
        70_000
    } else if lower.contains("wine cellar") || lower.contains("oryx") || lower.contains("sanctuary") {
        120_000
    } else if lower.is_empty() {
        120_000
    } else {
        30_000
    }
}

pub fn connection_phase() -> &'static str {
    match CONNECTION_PHASE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => "Handshake",
        2 => "Nexus",
        3 => "Realm",
        4 => "Dungeon",
        5 => "PendingReconnect",
        6 => "Trade",
        7 => "Escaping",
        8 => "Vaulting",
        9 => "Rest",
        _ => "Disconnected",
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PersistedRecon {
    target: ReconnectTarget,
    map_name: String,
    saved_epoch_ms: u64,
}

fn save_last_recon_disk(target: &ReconnectTarget, map_name: &str) {
    let Some(dir) = crate::logger::dankrealm_dir() else { return };
    let path = dir.join("last_recon.json");
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let rec = PersistedRecon {
        target: target.clone(),
        map_name: map_name.to_string(),
        saved_epoch_ms: now_ms,
    };
    if let Ok(json) = serde_json::to_vec(&rec) {
        let _ = crate::write_atomic(&path, &json);
    }
}

fn load_last_recon_disk() -> Option<(ReconnectTarget, String)> {
    let dir = crate::logger::dankrealm_dir()?;
    let path = dir.join("last_recon.json");
    let raw = std::fs::read_to_string(&path).ok()?;
    let rec: PersistedRecon = serde_json::from_str(&raw).ok()?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let ttl_ms = dungeon_ttl_ms(&rec.map_name);
    if now_ms.saturating_sub(rec.saved_epoch_ms) <= ttl_ms {
        Some((rec.target, rec.map_name))
    } else {
        None
    }
}

pub fn packets_per_sec() -> u32 {
    PACKETS_PER_SEC.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn last_server_cmd() -> Option<String> {
    LAST_REAL_SERVER
        .lock()
        .unwrap()
        .as_ref()
        .map(|(ip, _)| format!("/goto {ip}"))
}

pub fn record_packet_tick() {
    use std::sync::atomic::Ordering;
    let count = PACKETS_THIS_SEC.fetch_add(1, Ordering::Relaxed) + 1;
    let mut last = LAST_PPS_ROLL.lock().unwrap();
    let now = std::time::Instant::now();
    match *last {
        None => *last = Some(now),
        Some(t) if now.duration_since(t).as_secs_f32() >= 1.0 => {
            PACKETS_PER_SEC.store(count, Ordering::Relaxed);
            PACKETS_THIS_SEC.store(0, Ordering::Relaxed);
            *last = Some(now);
        }
        _ => {}
    }
}

pub fn queue_chat_command(cmd: String) {
    UI_CHAT_QUEUE.lock().unwrap().push(cmd);
    UI_CHAT_NOTIFY.notify_one();
}

#[derive(Clone)]
struct AoeBurst {
    x: f32,
    y: f32,
    radius: f32,
    damage: i32,
    land_at: std::time::Instant,
}
static ACTIVE_AOES: Mutex<Vec<AoeBurst>> = Mutex::new(Vec::new());

fn dungeon_portal_ttl_secs(map_name: &str) -> u64 {
    if map_name.contains("Wine Cellar") {
        120
    } else if map_name.contains("Shatters") {
        70
    } else {
        45
    }
}

pub fn last_dungeon_reconnect_name() -> Option<String> {
    let guard = LAST_DUNGEON_RECONNECT.lock().unwrap();
    let (_, name, at) = guard.as_ref()?;
    let ttl = dungeon_portal_ttl_secs(name);
    if at.elapsed().as_secs() <= ttl {
        Some(if name.is_empty() { "Last Dungeon".to_string() } else { name.clone() })
    } else {
        None
    }
}

fn take_valid_dungeon_reconnect() -> Option<(ReconnectTarget, String)> {
    let guard = LAST_DUNGEON_RECONNECT.lock().unwrap();
    if let Some((target, name, at)) = guard.as_ref() {
        let ttl = dungeon_portal_ttl_secs(name);
        if at.elapsed().as_secs() <= ttl {
            return Some((target.clone(), if name.is_empty() { "Dungeon".to_string() } else { name.clone() }));
        }
        return None;
    }
    drop(guard);
    load_last_recon_disk()
}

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
    // Check for a pending RECONNECT target first (expire stale ones > 12s so char-swap never uses old realm).
    let reconnect_target = PENDING_RECONNECT
        .lock()
        .unwrap()
        .take()
        .and_then(|(t, at)| {
            if at.elapsed() < std::time::Duration::from_secs(12) {
                Some(t)
            } else {
                None
            }
        });

    let (target_ip, target_port) = if let Some(ref target) = reconnect_target {
        let host = if target.host.is_empty() {
            LAST_REAL_SERVER
                .lock()
                .unwrap()
                .as_ref()
                .map(|(h, _)| h.clone())
                .or_else(read_target_ip)
                .unwrap_or_else(|| DEFAULT_SERVER.to_string())
        } else {
            target.host.clone()
        };
        let port = if target.port == 0 { GAME_PORT } else { target.port };
        eprintln!("[proxy] RECONNECT target: {host}:{port}");
        (host, port)
    } else {
        let ip = read_target_ip().unwrap_or_else(|| DEFAULT_SERVER.to_string());
        (ip, GAME_PORT)
    };
    eprintln!("[proxy] relaying to {target_ip}:{target_port}");

    let _ = client.set_nodelay(true);
    let server = TcpStream::connect((target_ip.as_str(), target_port)).await?;
    *LAST_REAL_SERVER.lock().unwrap() = Some((target_ip.clone(), target_port));
    let _ = server.set_nodelay(true);

    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, server_write) = server.into_split();

    // Independent C→S writer + cipher state so s2c never contends on hot path
    // and Auto-Nexus can inject ESCAPE cleanly.
    let c2s_shared: Arc<tokio::sync::Mutex<(OwnedWriteHalf, ClientPacketSession)>> =
        Arc::new(tokio::sync::Mutex::new((server_write, ClientPacketSession::new())));
    let (chat_tx, mut chat_rx) = tokio::sync::mpsc::unbounded_channel::<ClientChatCmd>();

    // ── Server → Client: decrypt, parse, selective rewrite/suppress, re-encrypt ──
    let c2s_for_escape = Arc::clone(&c2s_shared);
    let app_s2c = app.clone();
    let recon_notify = app
        .try_state::<AppState>()
        .map(|st| st.inner.lock().unwrap().recon_notify.clone());
    let s2c = tokio::spawn(async move {
        let mut session = ProxySession::new();
        let mut escaped_this_map = false;
        let mut buf = vec![0u8; 65536];

        loop {
            let n = tokio::select! {
                res = server_read.read(&mut buf) => match res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                },
                Some(cmd) = chat_rx.recv() => {
                    if !handle_client_chat_cmd(&app_s2c, &mut session, &mut client_write, &c2s_for_escape, cmd).await {
                        break;
                    }
                    continue;
                }
                _ = UI_CHAT_NOTIFY.notified() => {
                    let cmds: Vec<String> = {
                        let mut q = UI_CHAT_QUEUE.lock().unwrap();
                        std::mem::take(&mut *q)
                    };
                    let mut ok = true;
                    for c in cmds {
                        if !handle_client_chat_cmd(&app_s2c, &mut session, &mut client_write, &c2s_for_escape, ClientChatCmd::Command(c)).await {
                            ok = false;
                            break;
                        }
                    }
                    if !ok { break; }
                    continue;
                }
                _ = async {
                    if let Some(ref notify) = recon_notify {
                        notify.notified().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    if let Some((target, name)) = take_valid_dungeon_reconnect() {
                        *PENDING_RECONNECT.lock().unwrap() = Some((target.clone(), std::time::Instant::now()));
                        let pkt = session.build_reconnect_to_proxy(&target, &name);
                        eprintln!("[recon] Injecting synthetic RECONNECT -> {name} (gameId={})", target.game_id);
                        if client_write.write_all(&pkt).await.is_err() {
                            break;
                        }
                    }
                    continue;
                }
            };

            // Sync proxy-side plugin config from AppState before processing.
            if let Some(state) = app_s2c.try_state::<AppState>() {
                let s = state.inner.lock().unwrap();
                session.plugin_config = s.proxy_plugin_config.clone();
            }

            let t0 = std::time::Instant::now();
            let (out_bytes, events) = session.process_server_chunk(&buf[..n]);
            record_packet_latency_us(t0.elapsed().as_micros() as u64);
            S2C_CHUNKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            S2C_BYTES_IN.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
            S2C_BYTES_OUT.fetch_add(out_bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);

            if !out_bytes.is_empty() {
                if client_write.write_all(&out_bytes).await.is_err() {
                    break;
                }
            }

            if !events.is_empty() {
                let (should_escape, loot_swaps, ability_uses) = process_server_events(
                    &app_s2c,
                    &events,
                    &session,
                    &mut escaped_this_map,
                );
                if should_escape {
                    escaped_this_map = true;
                    *AUTO_RECONNECT_ARMED_UNTIL.lock().unwrap() = Some(std::time::Instant::now() + std::time::Duration::from_secs(8));
                    let mut guard = c2s_for_escape.lock().await;
                    let pkt = guard.1.build_escape_packet();
                    let _ = guard.0.write_all(&pkt).await;
                }
                if !loot_swaps.is_empty() || !ability_uses.is_empty() {
                    let player_id = session.player.object_id;
                    if player_id > 0 {
                        let mut guard = c2s_for_escape.lock().await;
                        for req in &loot_swaps {
                            if let Some(pkt) = guard.1.build_inventory_swap_packet(req, player_id) {
                                let _ = guard.0.write_all(&pkt).await;
                            }
                        }
                        for req in &ability_uses {
                            if let Some(pkt) = guard.1.build_use_item_packet(req, player_id) {
                                let _ = guard.0.write_all(&pkt).await;
                            }
                        }
                    }
                }
            }
        }
    });

    // ── Client → Server: decrypt, inspect HELLO/PLAYERHIT/PLAYERSHOOT, re-encrypt ──
    let c2s_writer = Arc::clone(&c2s_shared);
    let app_c2s = app.clone();
    let escape_notify = app
        .try_state::<AppState>()
        .map(|st| st.inner.lock().unwrap().escape_notify.clone());
    let c2s = tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        loop {
            let n = tokio::select! {
                res = client_read.read(&mut buf) => match res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                },
                _ = async {
                    if let Some(ref notify) = escape_notify {
                        notify.notified().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    *AUTO_RECONNECT_ARMED_UNTIL.lock().unwrap() = Some(std::time::Instant::now() + std::time::Duration::from_secs(8));
                    let mut guard = c2s_writer.lock().await;
                    let pkt = guard.1.build_escape_packet();
                    if guard.0.write_all(&pkt).await.is_err() {
                        break;
                    }
                    continue;
                }
            };

            let (killaura_origin, log_client, dump_hex, suppress_player_hit) = if let Some(state) = app_c2s.try_state::<AppState>() {
                let s = state.inner.lock().unwrap();
                let origin = if s.proxy_plugin_config.killaura_enabled
                    && s.proxy_plugin_config.killaura_rewrite_outbound
                {
                    let spoof = s.proxy_plugin_config.killaura_spoof_player_pos;
                    s.latest_aim.as_ref().and_then(|a| {
                        if a.armed
                            && a.origin_valid
                            && a.received_at.elapsed().as_millis() <= 80
                        {
                            Some((a.ox, a.oy, spoof))
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                let log_c = s.proxy_plugin_config.packet_logger_enabled
                    && s.proxy_plugin_config.log_client;
                let dump_hex = s.proxy_plugin_config.packet_dump_hex;
                let suppress = s.proxy_plugin_config.suppress_player_hit;
                (origin, log_c, dump_hex, suppress)
            } else {
                (None, false, false, false)
            };

            let (out_bytes, events) = {
                let mut guard = c2s_writer.lock().await;
                let t0 = std::time::Instant::now();
                let (out, ev) = guard.1.process_client_chunk(&buf[..n], killaura_origin, log_client, dump_hex, suppress_player_hit);
                record_packet_latency_us(t0.elapsed().as_micros() as u64);
                C2S_CHUNKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if !out.is_empty() {
                    if guard.0.write_all(&out).await.is_err() {
                        break;
                    }
                }
                (out, ev)
            };
            let _ = out_bytes;

            if !events.is_empty() {
                process_client_events(&app_c2s, &events, &chat_tx);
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

/// Compute total predicted incoming damage over `horizon_ms`, accounting for
/// Armor Broken, Exposed, Cursed, and Invulnerable/Invincible status effects.
pub fn compute_predicted_damage(
    player: &crate::packet_parser::PlayerState,
    threats: &crate::ipc_bridge::ThreatSnapshot,
    horizon_ms: f32,
) -> i32 {
    if (player.effects & 0x0240_0000) != 0 {
        return 0;
    }
    let armor_broken = (player.effects & 0x0400_0000) != 0;
    let exposed = (player.effects2 & 0x0002_0000) != 0;
    let cursed = (player.effects2 & 0x0000_0040) != 0;
    let eff_def = if armor_broken {
        0
    } else if exposed {
        (player.def - 20).max(0)
    } else {
        player.def
    };

    let mut incoming_dmg = 0i32;
    for t in &threats.threats {
        if t.t_hit_ms >= 0.0 && t.t_hit_ms <= horizon_ms {
            let raw = t.fallback_damage;
            let mut applied = if t.fallback_armor_piercing {
                raw
            } else {
                (raw - eff_def).max((raw as f32 * 0.1) as i32)
            };
            if cursed {
                applied = ((applied as f32) * 1.25).ceil() as i32;
            }
            incoming_dmg += applied.max(0);
        }
    }
    if threats.ground_raw_damage > 0
        && threats.ground_t_hit_ms >= 0.0
        && threats.ground_t_hit_ms <= horizon_ms
    {
        incoming_dmg += threats.ground_raw_damage;
    }
    // Include active proxy-tracked AoE bursts landing within horizon_ms that cover (player.x, player.y)
    {
        let now = std::time::Instant::now();
        let mut aoes = ACTIVE_AOES.lock().unwrap();
        aoes.retain(|a| a.land_at > now);
        let horizon_dur = std::time::Duration::from_secs_f32((horizon_ms / 1000.0).max(0.0));
        for a in aoes.iter() {
            if a.land_at.saturating_duration_since(now) <= horizon_dur {
                let dx = player.x - a.x;
                let dy = player.y - a.y;
                if dx * dx + dy * dy <= a.radius * a.radius {
                    let mut applied = (a.damage - eff_def).max((a.damage as f32 * 0.1) as i32);
                    if cursed {
                        applied = ((applied as f32) * 1.25).ceil() as i32;
                    }
                    incoming_dmg += applied.max(0);
                }
            }
        }
    }
    incoming_dmg
}

fn is_safe_zone_map(map_name: &str) -> bool {
    let lower = map_name.to_lowercase();
    lower.contains("nexus")
        || lower.contains("vault")
        || lower.contains("guild hall")
        || lower.contains("pet yard")
        || lower.contains("cloth bazaar")
        || lower.contains("daily quest")
        || lower.contains("daily login")
        || lower.is_empty()
}

enum ClientChatCmd {
    Command(String),
    BlockedIpLeak,
    TradeGuardBlocked,
}

fn resolve_server_ip(input: &str) -> Option<(&'static str, &'static str)> {
    match input.trim().to_ascii_lowercase().as_str() {
        "eueast" | "eue" => Some(("EUEast", "18.184.218.174")),
        "eusouthwest" | "eusw" => Some(("EUSouthWest", "35.180.67.120")),
        "useast2" | "use2" => Some(("USEast2", "54.209.152.223")),
        "eunorth" | "eun" => Some(("EUNorth", "18.159.133.120")),
        "useast" | "use" => Some(("USEast", "54.234.226.24")),
        "uswest4" | "usw4" => Some(("USWest4", "54.235.235.140")),
        "euwest2" | "euw2" => Some(("EUWest2", "52.16.86.215")),
        "asia" => Some(("Asia", "3.0.147.127")),
        "ussouth3" | "uss3" => Some(("USSouth3", "52.207.206.31")),
        "euwest" | "euw" => Some(("EUWest", "15.237.60.223")),
        "uswest" | "usw" => Some(("USWest", "54.86.47.176")),
        "usmidwest2" | "usmw2" => Some(("USMidWest2", "3.140.254.133")),
        "usmidwest" | "usmw" => Some(("USMidWest", "18.221.120.59")),
        "ussouth" | "uss" => Some(("USSouth", "3.82.126.16")),
        "uswest3" | "usw3" => Some(("USWest3", "18.144.30.153")),
        "australia" | "aus" => Some(("Australia", "3.107.164.237")),
        _ => None,
    }
}

async fn handle_client_chat_cmd(
    app: &AppHandle,
    session: &mut ProxySession,
    client_write: &mut tokio::net::tcp::OwnedWriteHalf,
    c2s_shared: &Arc<tokio::sync::Mutex<(OwnedWriteHalf, ClientPacketSession)>>,
    cmd: ClientChatCmd,
) -> bool {
    let send_local = |session: &mut ProxySession, msg: &str| -> Vec<u8> {
        session.build_server_text_packet("DankRealm", msg)
    };
    match cmd {
        ClientChatCmd::BlockedIpLeak => {
            let pkt = send_local(session, "Blocked sending IPv4 address in public chat.");
            return client_write.write_all(&pkt).await.is_ok();
        }
        ClientChatCmd::TradeGuardBlocked => {
            let pkt = send_local(session, "Trade Guard: offer just changed — wait 1.5s to confirm.");
            return client_write.write_all(&pkt).await.is_ok();
        }
        ClientChatCmd::Command(raw) => {
            let mut parts = raw.splitn(2, char::is_whitespace);
            let op = parts.next().unwrap_or("").to_ascii_lowercase();
            let arg = parts.next().unwrap_or("").trim();
            match op.as_str() {
                "/loc" => {
                    let msg = format!(
                        "Pos: ({:.2}, {:.2}) in {}",
                        session.player.x, session.player.y, session.player.map_name
                    );
                    let pkt = send_local(session, &msg);
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/recon" => {
                    if let Some((target, name)) = take_valid_dungeon_reconnect() {
                        *PENDING_RECONNECT.lock().unwrap() = Some((target.clone(), std::time::Instant::now()));
                        let pkt = session.build_reconnect_to_proxy(&target, &name);
                        return client_write.write_all(&pkt).await.is_ok();
                    }
                    let pkt = send_local(session, "No valid dungeon reconnect cached.");
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/con" | "/goto" => {
                    let con_arg = if op == "/con" && arg.trim().is_empty() {
                        let def = UI_DEFAULT_SERVER.lock().unwrap().clone();
                        if def.is_empty() { "USEast".to_string() } else { def }
                    } else {
                        arg.to_string()
                    };
                    let target_opt = if op == "/con" {
                        resolve_server_ip(&con_arg).map(|(n, ip)| (n.to_string(), ip.to_string()))
                    } else if is_valid_ip(arg) {
                        Some((arg.to_string(), arg.to_string()))
                    } else {
                        None
                    };
                    if let Some((label, ip)) = target_opt {
                        let target = ReconnectTarget {
                            host: ip.clone(),
                            port: 2050,
                            game_id: -2,
                            key_time: -1,
                            key: Vec::new(),
                        };
                        *PENDING_RECONNECT.lock().unwrap() = Some((target.clone(), std::time::Instant::now()));
                        let note = send_local(session, &format!("Connecting to {label} ({ip})..."));
                        if client_write.write_all(&note).await.is_err() {
                            return false;
                        }
                        let pkt = session.build_reconnect_to_proxy(&target, "Nexus");
                        return client_write.write_all(&pkt).await.is_ok();
                    }
                    let pkt = send_local(session, "Usage: /con <server> (e.g. USEast, USW3, EUW) or /goto <ip>");
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/tp" | "/tp!" => {
                    let force_tp = op == "/tp!";
                    let (safe_tp, boots_guard) = if force_tp {
                        (false, false)
                    } else {
                        app.try_state::<AppState>()
                            .map(|st| {
                                let c = &st.inner.lock().unwrap().proxy_plugin_config;
                                (c.safe_tp_guard, c.boots_on_ground_guard)
                            })
                            .unwrap_or((true, false))
                    };
                    if boots_guard {
                        let warn = send_local(session, "Boots on the Ground guard: /tp blocked! Use /tp! to force.");
                        return client_write.write_all(&warn).await.is_ok();
                    }
                    let target = if arg.is_empty() {
                        Some((session.player.object_id, session.player.name.clone(), session.player.hp, session.player.max_hp))
                    } else {
                        let needle = arg.to_ascii_lowercase();
                        session
                            .entities
                            .values()
                            .filter(|e| e.is_player && !e.name.is_empty())
                            .find(|e| e.name.to_ascii_lowercase().starts_with(&needle))
                            .or_else(|| {
                                session
                                    .entities
                                    .values()
                                    .filter(|e| e.is_player && !e.name.is_empty())
                                    .find(|e| e.name.to_ascii_lowercase().contains(&needle))
                            })
                            .map(|e| (e.object_id, e.name.clone(), e.hp, e.max_hp))
                    };
                    if let Some((oid, name, hp, max_hp)) = target {
                        if safe_tp && oid != session.player.object_id && max_hp > 0 && hp * 100 / max_hp < 35 {
                            let pct = hp * 100 / max_hp;
                            let warn = send_local(
                                session,
                                &format!("Safe-TP blocked: {name} is at {pct}% HP! Use /tp! {name} to force."),
                            );
                            return client_write.write_all(&warn).await.is_ok();
                        }
                        let mut guard = c2s_shared.lock().await;
                        let pkt = guard.1.build_teleport_packet(oid, &name);
                        if guard.0.write_all(&pkt).await.is_err() {
                            return false;
                        }
                        let note = send_local(session, &format!("Teleporting to {name}"));
                        return client_write.write_all(&note).await.is_ok();
                    }
                    let pkt = send_local(session, &format!("Player '{arg}' not found nearby."));
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/pq" => {
                    if app.try_state::<AppState>().is_some_and(|st| st.inner.lock().unwrap().proxy_plugin_config.boots_on_ground_guard) {
                        let warn = send_local(session, "Boots on the Ground guard: /pq blocked!");
                        return client_write.write_all(&warn).await.is_ok();
                    }
                    let quest_pos = session
                        .quest_object_id
                        .and_then(|qid| session.entities.get(&qid))
                        .map(|q| (q.x, q.y));
                    if let Some((qx, qy)) = quest_pos {
                        let mut best_target: Option<(f32, i32, String)> = None;
                        for e in session.entities.values() {
                            if !e.is_player || e.object_id == session.player.object_id || e.name.is_empty() {
                                continue;
                            }
                            let dist = ((e.x - qx).powi(2) + (e.y - qy).powi(2)).sqrt();
                            let hp_frac = if e.max_hp > 0 { (e.hp as f32 / e.max_hp as f32).clamp(0.0, 1.0) } else { 0.85 };
                            let safe_bonus = if hp_frac >= 0.35 { 1.0 } else { 0.1 };
                            let score = (hp_frac * safe_bonus) / (1.0 + dist);
                            if best_target.as_ref().is_none_or(|(bs, ..)| score > *bs) {
                                best_target = Some((score, e.object_id, e.name.clone()));
                            }
                        }
                        let closest = best_target.map(|(_, oid, n)| (oid, n));
                        if let Some((oid, name)) = closest {
                            let mut guard = c2s_shared.lock().await;
                            let pkt = guard.1.build_teleport_packet(oid, &name);
                            if guard.0.write_all(&pkt).await.is_err() {
                                return false;
                            }
                            let note = send_local(session, &format!("PQ teleport -> {name}"));
                            return client_write.write_all(&note).await.is_ok();
                        }
                        let pkt = send_local(session, "No other players in map to /pq to.");
                        return client_write.write_all(&pkt).await.is_ok();
                    }
                    let pkt = send_local(session, "No active quest object tracked.");
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/follow" => {
                    let active = !arg.is_empty();
                    *ACTIVE_FOLLOW_NAME.lock().unwrap() = if active { Some(arg.to_string()) } else { None };
                    if let Some(state) = app.try_state::<AppState>() {
                        let s = state.inner.lock().unwrap();
                        if s.dll_connected {
                            if let Some(bridge) = s.bridge.clone() {
                                if active {
                                    let _ = bridge.send_feature_value("followEntityName", &serde_json::json!(arg));
                                }
                                let _ = bridge.send_feature_value("followEntityActive", &serde_json::json!(active));
                            }
                        }
                    }
                    let msg = if active {
                        format!("Auto-Follow -> {arg}")
                    } else {
                        "Auto-Follow stopped".to_string()
                    };
                    let pkt = send_local(session, &msg);
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/orgbp" => {
                    if !session.player.has_backpack {
                        let pkt = send_local(session, "No backpack equipped.");
                        return client_write.write_all(&pkt).await.is_ok();
                    }
                    let mut moved = 0usize;
                    let mut bp_copy = session.player.backpack;
                    for inv_slot in 0..8 {
                        let item_id = session.player.inventory[inv_slot];
                        if item_id <= 0 { continue; }
                        let name = crate::packet_parser::item_name_by_id(item_id);
                        let lower = name.to_ascii_lowercase();
                        let should_move = lower.contains("potion of ") || lower.contains("mark of ");
                        if !should_move { continue; }
                        if let Some(bp_idx) = bp_copy.iter().position(|&id| id <= 0) {
                            let req = crate::packet_parser::LootSwapRequest {
                                x: session.player.x,
                                y: session.player.y,
                                bag_id: session.player.object_id,
                                bag_slot: (inv_slot + 4) as i32,
                                bag_item: item_id,
                                dest_slot: (bp_idx + 12) as i32,
                                dest_item: -1,
                                tick_id: 0,
                            };
                            let mut guard = c2s_shared.lock().await;
                            if let Some(pkt) = guard.1.build_inventory_swap_packet(&req, session.player.object_id) {
                                if guard.0.write_all(&pkt).await.is_err() {
                                    return false;
                                }
                                bp_copy[bp_idx] = item_id;
                                moved += 1;
                            }
                        }
                    }
                    let pkt = send_local(session, &format!("Backpack organizer: moved {moved} item(s) to backpack."));
                    return client_write.write_all(&pkt).await.is_ok();
                }
                "/enterid" => {
                    if let Ok(oid) = arg.parse::<i32>() {
                        let mut guard = c2s_shared.lock().await;
                        let pkt = guard.1.build_use_portal_packet(oid);
                        return guard.0.write_all(&pkt).await.is_ok();
                    }
                }
                "/enter" => {
                    let needle = arg.to_ascii_lowercase();
                    let px = session.player.x;
                    let py = session.player.y;
                    let portal = session
                        .entities
                        .values()
                        .filter(|e| e.is_portal && !e.name.is_empty())
                        .filter(|e| needle.is_empty() || e.name.to_ascii_lowercase().contains(&needle))
                        .min_by(|a, b| {
                            let da = (a.x - px).powi(2) + (a.y - py).powi(2);
                            let db = (b.x - px).powi(2) + (b.y - py).powi(2);
                            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|e| (e.object_id, e.name.clone()));
                    if let Some((oid, pname)) = portal {
                        let mut guard = c2s_shared.lock().await;
                        let pkt = guard.1.build_use_portal_packet(oid);
                        if guard.0.write_all(&pkt).await.is_err() {
                            return false;
                        }
                        let note = send_local(session, &format!("Entering portal: {pname}"));
                        return client_write.write_all(&note).await.is_ok();
                    }
                    let pkt = send_local(session, "No matching portal found nearby.");
                    return client_write.write_all(&pkt).await.is_ok();
                }
                _ => {}
            }
        }
    }
    true
}

fn process_client_events(
    app: &AppHandle,
    events: &[ParsedEvent],
    chat_tx: &tokio::sync::mpsc::UnboundedSender<ClientChatCmd>,
) {
    let Some(state) = app.try_state::<AppState>() else { return };
    for event in events {
        match event {
            ParsedEvent::ClientHello => {
                *LAST_HELLO_AT.lock().unwrap() = Some(std::time::Instant::now());
                set_connection_phase(ConnectionPhase::Handshake);
                let s = state.inner.lock().unwrap();
                if s.dll_connected {
                    if let Some(bridge) = &s.bridge {
                        let _ = bridge.send_feature_value("playerColliderSceneReset", &serde_json::json!(1));
                        let _ = bridge.send_feature_value("navMapInfo", &serde_json::json!("0,0"));
                    }
                }
            }
            ParsedEvent::PongSample => {
                let mut g = LAST_PONG_AT.lock().unwrap();
                let now = std::time::Instant::now();
                if let Some(prev) = *g {
                    let dt = now.duration_since(prev).as_millis() as u32;
                    // PONG cadence is ~3s; deviations from tick cadence reflect jitter/RTT
                    if (10..=1500).contains(&dt) {
                        update_rtt_ema(dt);
                    }
                }
                *g = Some(now);
            }
            ParsedEvent::ChatCommand(cmd) => {
                let _ = chat_tx.send(ClientChatCmd::Command(cmd.clone()));
            }
            ParsedEvent::BlockedIpLeak => {
                let _ = chat_tx.send(ClientChatCmd::BlockedIpLeak);
            }
            ParsedEvent::TradeGuardBlocked => {
                let _ = chat_tx.send(ClientChatCmd::TradeGuardBlocked);
            }
            ParsedEvent::PlayerHit { .. } => {}
            _ => {}
        }
    }
}

/// Process parsed S→C events, update AppState, push DLL feeds, and return true
/// if Auto-Nexus requests an immediate ESCAPE packet.
fn process_server_events(
    app: &AppHandle,
    events: &[ParsedEvent],
    session: &ProxySession,
    escaped_this_map: &mut bool,
) -> (bool, Vec<crate::packet_parser::LootSwapRequest>, Vec<crate::packet_parser::UseAbilityRequest>) {
    let mut trigger_escape = false;
    let mut loot_swaps = Vec::new();
    let mut ability_uses = Vec::new();

    for event in events {
        match event {
            ParsedEvent::NewTick => {
                record_packet_tick();
                crate::trigger_dll_injection_on_newtick(app);
                if let Some(qid) = session.quest_object_id {
                    if let Some(q) = session.entities.get(&qid) {
                        if q.max_hp > 0 {
                            let pct = (q.hp * 100 / q.max_hp).clamp(0, 100);
                            let phase = if pct <= 25 { 25 } else if pct <= 50 { 50 } else if pct <= 75 { 75 } else { 100 };
                            static LAST_QUEST_PHASE: Mutex<(i32, i32)> = Mutex::new((-1, 100));
                            let mut lp = LAST_QUEST_PHASE.lock().unwrap();
                            if lp.0 != qid {
                                *lp = (qid, 100);
                            }
                            if phase < lp.1 && phase < 100 {
                                lp.1 = phase;
                                let _ = app.emit("boss-phase-alert", serde_json::json!({
                                    "bossName": q.name,
                                    "pct": pct,
                                    "threshold": phase,
                                    "ts": chrono_or_unix_ms()
                                }));
                            }
                        }
                    }
                }
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    if s.script_snapshot_active {
                        s.script_quest_id = session.quest_object_id;
                        s.script_entities = session
                            .entities
                            .values()
                            .filter(|e| !e.is_pet)
                            .map(|e| crate::ScriptEntityInfo {
                                object_id: e.object_id,
                                object_type: e.object_type,
                                name: e.name.clone(),
                                x: e.x,
                                y: e.y,
                                hp: e.hp,
                                max_hp: e.max_hp,
                                is_player: e.is_player,
                                is_portal: e.is_portal,
                                effects: e.effects,
                                bag_slots: e.bag_slots,
                            })
                            .collect();
                    }
                }
            }
            ParsedEvent::PlayerUpdate(player) => {
                static LAST_STASH_SAVE: Mutex<Option<std::time::Instant>> = Mutex::new(None);
                {
                    let mut last = LAST_STASH_SAVE.lock().unwrap();
                    let due = last.is_none_or(|t| t.elapsed().as_secs() >= 10);
                    if due {
                        *last = Some(std::time::Instant::now());
                        let p_clone = player.clone();
                        tokio::task::spawn_blocking(move || crate::record_stash_snapshot(&p_clone));
                    }
                }
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    s.proxy_player = Some(player.clone());
                    if s.proxy_plugin_config.crowd_follow_fallback && s.dll_connected {
                        let mut follow_guard = ACTIVE_FOLLOW_NAME.lock().unwrap();
                        if let Some(ref cur_name) = *follow_guard {
                            let needle = cur_name.to_ascii_lowercase();
                            let still_here = session.entities.values().any(|e| {
                                e.is_player && e.name.to_ascii_lowercase() == needle
                            });
                            if !still_here {
                                if let Some(next_p) = session
                                    .entities
                                    .values()
                                    .filter(|e| e.is_player && e.object_id != player.object_id && !e.name.is_empty())
                                    .min_by(|a, b| {
                                        let da = (a.x - player.x).powi(2) + (a.y - player.y).powi(2);
                                        let db = (b.x - player.x).powi(2) + (b.y - player.y).powi(2);
                                        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                                    })
                                {
                                    *follow_guard = Some(next_p.name.clone());
                                    if let Some(ref bridge) = s.bridge {
                                        let _ = bridge.send_feature_value("followEntityName", &serde_json::json!(next_p.name));
                                        let _ = bridge.send_feature_value("followEntityActive", &serde_json::json!(true));
                                    }
                                }
                            }
                        }
                    }

                    // Push server-authoritative stats to DLL.
                    if s.dll_connected {
                        if let Some(bridge) = s.bridge.clone() {
                            let def = player.def;
                            let cls = player.object_type as i32;
                            let spd = player.spd;
                            if s.last_sent_features.get("clientDefense").and_then(|v| v.as_i64()) != Some(def as i64) {
                                let v = serde_json::json!(def);
                                s.last_sent_features.insert("clientDefense".to_string(), v.clone());
                                let _ = bridge.send_feature_value("clientDefense", &v);
                            }
                            if s.last_sent_features.get("clientClassType").and_then(|v| v.as_i64()) != Some(cls as i64) {
                                let v = serde_json::json!(cls);
                                s.last_sent_features.insert("clientClassType".to_string(), v.clone());
                                let _ = bridge.send_feature_value("clientClassType", &v);
                            }
                            if spd >= 0 && spd <= 200
                                && s.last_sent_features.get("clientSpeed").and_then(|v| v.as_i64()) != Some(spd as i64)
                            {
                                let v = serde_json::json!(spd);
                                s.last_sent_features.insert("clientSpeed".to_string(), v.clone());
                                let _ = bridge.send_feature_value("clientSpeed", &v);
                            }

                            // Auto Follow: steer DLL walkTarget toward named entity
                            if s.proxy_plugin_config.follow_entity_active
                                && !s.proxy_plugin_config.follow_entity_name.is_empty()
                            {
                                let target_name = &s.proxy_plugin_config.follow_entity_name;
                                if let Some(ent) = session.entities.values().find(|e| {
                                    !e.name.is_empty() && e.name.eq_ignore_ascii_case(target_name)
                                }) {
                                    let dx = ent.x - player.x;
                                    let dy = ent.y - player.y;
                                    if dx * dx + dy * dy > 2.25 {
                                        let _ = bridge.send_feature_value("walkTargetX", &serde_json::json!(ent.x));
                                        let _ = bridge.send_feature_value("walkTargetY", &serde_json::json!(ent.y));
                                        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(true));
                                    } else {
                                        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
                                    }
                                } else {
                                    let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
                                }
                            }
                        }
                    }

                    // Anti-AFK idle nudge (only when idle >= configured interval and not following/walking)
                    if s.proxy_plugin_config.anti_afk_enabled && player.alive && player.x > 0.0 && player.y > 0.0 {
                        use std::sync::Mutex;
                        static AFK_STATE: Mutex<Option<(f32, f32, std::time::Instant, f32)>> = Mutex::new(None);
                        let mut afk = AFK_STATE.lock().unwrap();
                        let now = std::time::Instant::now();
                        let interval = s.proxy_plugin_config.anti_afk_interval_sec.clamp(30, 900) as u64;
                        match *afk {
                            None => {
                                *afk = Some((player.x, player.y, now, 1.0));
                            }
                            Some((lx, ly, ref mut moved_at, ref mut sign)) => {
                                let moved = (player.x - lx).abs() > 0.15 || (player.y - ly).abs() > 0.15;
                                if moved {
                                    *afk = Some((player.x, player.y, now, *sign));
                                } else if now.duration_since(*moved_at).as_secs() >= interval {
                                    if let Some(bridge) = &s.bridge {
                                        let nx = player.x + (*sign) * 0.25;
                                        let _ = bridge.send_feature_value("walkTargetX", &serde_json::json!(nx));
                                        let _ = bridge.send_feature_value("walkTargetY", &serde_json::json!(player.y));
                                        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(true));
                                        *sign = -*sign;
                                        *moved_at = now;
                                    }
                                }
                            }
                        }
                    }

                    // Proxy-side Auto-Nexus & JIT Eat ThreatBus forecast (gated on activation)
                    let forecast_needed = !*escaped_this_map
                        && player.alive
                        && player.max_hp > 0
                        && !is_safe_zone_map(&player.map_name)
                        && (s.proxy_plugin_config.auto_nexus_enabled || s.proxy_plugin_config.auto_eat_enabled);

                    if forecast_needed {
                        let threshold_hp =
                            (player.max_hp as f32) * (s.proxy_plugin_config.auto_nexus_hp_pct as f32 / 100.0);
                        let mut predicted_hp = player.hp as f32;

                        if s.proxy_plugin_config.auto_nexus_proj_predict || s.proxy_plugin_config.auto_eat_pre_eat {
                            if let Some(ref threats) = s.latest_threats {
                                if threats.received_at.elapsed().as_millis() <= 250 {
                                    let horizon = s.proxy_plugin_config.auto_nexus_pred_time_ms as f32;
                                    let incoming_dmg = compute_predicted_damage(&player, threats, horizon);
                                    let dodge_active = s.last_sent_features.get("autoDodgeMode").and_then(|v| v.as_i64()).unwrap_or(0) > 0;
                                    let immobilized = (player.effects & 0x0000_2000) != 0 || (player.effects2 & 0x0000_0008) != 0;
                                    let floor_ms: f32 = if !dodge_active || immobilized { 160.0 } else { 95.0 };
                                    let rtt_ms = last_rtt_ms_opt().unwrap_or(0) as f32;
                                    let margin_ms = s.proxy_plugin_config.jit_tick_margin_ms.clamp(5.0, 100.0);
                                    let jit_horizon = crate::packet_parser::jit_effective_window_ms(floor_ms, rtt_ms, margin_ms);
                                    let committed_dmg = compute_predicted_damage(&player, threats, jit_horizon.min(horizon));
                                    crate::packet_parser::PREDICTED_INCOMING_DMG.store(committed_dmg, std::sync::atomic::Ordering::Relaxed);
                                    predicted_hp -= incoming_dmg as f32;
                                    if incoming_dmg > 0 {
                                        crate::dlog!(
                                            "[auto-nexus] predict hp={}/{} incoming={} pred_hp={:.0} thresh={:.0} threats={}",
                                            player.hp, player.max_hp, incoming_dmg, predicted_hp, threshold_hp, threats.threats.len()
                                        );
                                    }
                                } else {
                                    crate::packet_parser::PREDICTED_INCOMING_DMG.store(0, std::sync::atomic::Ordering::Relaxed);
                                }
                            } else {
                                crate::packet_parser::PREDICTED_INCOMING_DMG.store(0, std::sync::atomic::Ordering::Relaxed);
                            }
                        }

                        if s.proxy_plugin_config.auto_nexus_enabled
                            && ((player.hp as f32) <= threshold_hp || predicted_hp <= threshold_hp)
                        {
                            set_connection_phase(ConnectionPhase::Escaping);
                            dump_recent_threats("ESCAPE-REPLAY", player.hp, player.max_hp, player.x, player.y, &player.map_name);
                            eprintln!(
                                "[auto-nexus] ESCAPE triggered! hp={}/{} predicted={:.0} threshold={:.0} map={}",
                                player.hp, player.max_hp, predicted_hp, threshold_hp, player.map_name
                            );
                            trigger_escape = true;
                        }
                    } else {
                        crate::packet_parser::PREDICTED_INCOMING_DMG.store(0, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            }
            ParsedEvent::PortalList(portals) => {
                let _ = app.emit("portals-update", &portals);
            }
            ParsedEvent::RareBagSpawn { bag_label, is_white_or_red, items, map_name } => {
                let _ = app.emit("rare-bag-spawn", serde_json::json!({
                    "bagLabel": bag_label,
                    "isWhiteOrRed": is_white_or_red,
                    "items": items,
                    "mapName": map_name,
                    "ts": chrono_or_unix_ms()
                }));
            }
            ParsedEvent::WalkToBag(target) => {
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    if let Some((bx, by)) = target {
                        if let Some(bridge) = &s.bridge {
                            let _ = bridge.send_feature_value("walkTargetX", &serde_json::json!(bx));
                            let _ = bridge.send_feature_value("walkTargetY", &serde_json::json!(by));
                            let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(true));
                            s.walking_to_bag = true;
                        }
                    } else if s.walking_to_bag {
                        if let Some(bridge) = &s.bridge {
                            let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
                        }
                        s.walking_to_bag = false;
                    }
                }
            }
            ParsedEvent::MapInfo { width, height, name, display_name } => {
                crate::auto_enter_portal(None);
                let _ = app.emit("portals-update", &Vec::<crate::packet_parser::PortalInfo>::new());
                let _ = app.emit("realm-heroes-left", serde_json::Value::Null);
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    s.walking_to_bag = false;
                    if let Some(bridge) = &s.bridge {
                        let _ = bridge.send_feature_value("walkTargetActive", &serde_json::json!(false));
                    }
                }
                *escaped_this_map = false;
                if let Some(sent_at) = LAST_HELLO_AT.lock().unwrap().take() {
                    let rtt = sent_at.elapsed().as_millis().clamp(1, 1500) as u32;
                    update_rtt_ema(rtt);
                }
                ACTIVE_AOES.lock().unwrap().clear();
                let safe_zone = matches!(
                    name.as_str(),
                    "Nexus" | "Vault" | "Guild Hall" | "Pet Yard" | "Daily Quest Room" | "Cloth Bazaar"
                );
                if name == "Nexus" {
                    set_connection_phase(ConnectionPhase::Nexus);
                    *CURRENT_REALM_KEY.lock().unwrap() = None;
                } else if name.to_ascii_lowercase().contains("realm") {
                    set_connection_phase(ConnectionPhase::Realm);
                    let ip = LAST_REAL_SERVER.lock().unwrap().as_ref().map(|(h, _)| h.clone()).unwrap_or_default();
                    let key = format!("{ip}|{name}");
                    *CURRENT_REALM_KEY.lock().unwrap() = Some(key.clone());
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let snapshot = {
                        let mut deck = REALM_DECK.lock().unwrap();
                        let entry = deck.entry(key.clone()).or_insert_with(|| RealmDeckEntry {
                            key,
                            server_ip: ip.clone(),
                            realm_name: name.clone(),
                            heroes_left: None,
                            oryx_shaking: false,
                            closed: false,
                            last_event: "Entered Realm".to_string(),
                            updated_at_ms: now_ms,
                        });
                        entry.updated_at_ms = now_ms;
                        let mut list: Vec<RealmDeckEntry> = deck.values().cloned().collect();
                        list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
                        list
                    };
                    let _ = app.emit("realm-deck-update", &snapshot);
                } else if !safe_zone {
                    set_connection_phase(ConnectionPhase::Dungeon);
                    *CURRENT_REALM_KEY.lock().unwrap() = None;
                }
                if !safe_zone {
                    let mut recon_guard = LAST_DUNGEON_RECONNECT.lock().unwrap();
                    if let Some((ref target, ref mut map_n, _)) = *recon_guard {
                        *map_n = name.clone();
                        save_last_recon_disk(target, map_n);
                    }
                } else if name == "Nexus" {
                    let armed = AUTO_RECONNECT_ARMED_UNTIL
                        .lock()
                        .unwrap()
                        .take()
                        .is_some_and(|until| std::time::Instant::now() <= until);
                    if armed {
                        if let Some(state) = app.try_state::<AppState>() {
                            let s = state.inner.lock().unwrap();
                            if s.proxy_plugin_config.auto_reconnect_on_nexus && last_dungeon_reconnect_name().is_some() {
                                let notify = s.recon_notify.clone();
                                tokio::spawn(async move {
                                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                                    notify.notify_one();
                                });
                            }
                        }
                    }
                }
                eprintln!("[proxy] MapInfo: name={name}, display={display_name} ({width}x{height}) safe={safe_zone}");
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    s.last_sent_features.insert("inSafeZone".to_string(), serde_json::json!(safe_zone));
                    if s.dll_connected {
                        if let Some(bridge) = s.bridge.clone() {
                            let dim = format!("{width},{height}");
                            let _ = bridge.send_feature_value("navMapInfo", &serde_json::json!(dim));
                            let _ = bridge.send_feature_value("udodgePacketShot", &serde_json::json!("clear"));
                            let _ = bridge.send_feature_value("inSafeZone", &serde_json::json!(safe_zone));
                        }
                    }
                }
            }
            ParsedEvent::EnemyShoot { owner_id, bullet_id, x, y, angle, .. } => {
                if crate::behavior_profile::RECORD_BEHAVIOR.load(std::sync::atomic::Ordering::Relaxed) {
                    let dx = *x - session.player.x;
                    let dy = *y - session.player.y;
                    let r2 = crate::behavior_profile::NEAR_SHOOT_RADIUS_TILES * crate::behavior_profile::NEAR_SHOOT_RADIUS_TILES;
                    if dx * dx + dy * dy <= r2 {
                        crate::behavior_profile::record_event(
                            "ENEMYSHOOT_NEAR",
                            &format!("dist={:.1}", (dx * dx + dy * dy).sqrt()),
                            crate::behavior_profile::BehaviorContext {
                                map: session.player.map_name.clone(),
                                class_name: session.player.class_name.clone(),
                                hp: session.player.hp,
                                max_hp: session.player.max_hp,
                                mp: session.player.mp,
                                max_mp: session.player.max_mp,
                                committed_dmg: crate::packet_parser::PREDICTED_INCOMING_DMG.load(std::sync::atomic::Ordering::Relaxed),
                                effects: session.player.effects,
                            },
                        );
                    }
                }
                if let Some(state) = app.try_state::<AppState>() {
                    let s = state.inner.lock().unwrap();
                    let udodge_active = s.last_sent_features.get("autoDodgeMode").and_then(|v| v.as_i64()) == Some(7)
                        || s.last_sent_features.get("aoeDangerOverlay").and_then(|v| v.as_bool()) == Some(true);
                    if s.dll_connected && udodge_active {
                        if let Some(bridge) = &s.bridge {
                            let feed = format!(
                                "{owner_id},{bullet_id},{x:.3},{y:.3},{angle:.4},0,0,0.5,0"
                            );
                            let _ = bridge.send_feature_value("udodgePacketShot", &serde_json::json!(feed));
                        }
                    }
                }
            }
            ParsedEvent::Aoe { x, y, radius, damage, effect, duration } => {
                push_recent_threat(format!("AOE ({x:.1},{y:.1}) r={radius:.1} dmg={damage} eff={effect}"));
                if crate::behavior_profile::RECORD_BEHAVIOR.load(std::sync::atomic::Ordering::Relaxed) {
                    let dx = *x - session.player.x;
                    let dy = *y - session.player.y;
                    let r2 = crate::behavior_profile::NEAR_AOE_RADIUS_TILES * crate::behavior_profile::NEAR_AOE_RADIUS_TILES;
                    if dx * dx + dy * dy <= r2 {
                        crate::behavior_profile::record_event(
                            "AOE_NEAR",
                            &format!("dmg={damage}"),
                            crate::behavior_profile::BehaviorContext {
                                map: session.player.map_name.clone(),
                                class_name: session.player.class_name.clone(),
                                hp: session.player.hp,
                                max_hp: session.player.max_hp,
                                mp: session.player.mp,
                                max_mp: session.player.max_mp,
                                committed_dmg: crate::packet_parser::PREDICTED_INCOMING_DMG.load(std::sync::atomic::Ordering::Relaxed),
                                effects: session.player.effects,
                            },
                        );
                    }
                }
                {
                    let now = std::time::Instant::now();
                    let mut aoes = ACTIVE_AOES.lock().unwrap();
                    aoes.retain(|a| a.land_at > now);
                    if *damage > 0 {
                        aoes.push(AoeBurst {
                            x: *x,
                            y: *y,
                            radius: *radius,
                            damage: *damage as i32,
                            land_at: now + std::time::Duration::from_secs_f32(duration.clamp(0.05, 5.0)),
                        });
                    }
                }
                if let Some(state) = app.try_state::<AppState>() {
                    let s = state.inner.lock().unwrap();
                    let udodge_active = s.last_sent_features.get("autoDodgeMode").and_then(|v| v.as_i64()) == Some(7)
                        || s.last_sent_features.get("aoeDangerOverlay").and_then(|v| v.as_bool()) == Some(true);
                    if s.dll_connected && udodge_active {
                        if let Some(bridge) = &s.bridge {
                            let feed = format!(
                                "{x:.3},{y:.3},{radius:.3},{damage},{effect},{duration:.3}"
                            );
                            let _ = bridge.send_feature_value("udodgeAoePacket", &serde_json::json!(feed));
                        }
                    }
                }
            }
            ParsedEvent::Reconnect { host, port, game_id, .. } => {
                eprintln!("[proxy] Reconnect: host={host}, port={port}, gameId={game_id}");
                if let Some(target) = &session.pending_reconnect {
                    *PENDING_RECONNECT.lock().unwrap() = Some((target.clone(), std::time::Instant::now()));
                    if *game_id > 0 {
                        *LAST_DUNGEON_RECONNECT.lock().unwrap() = Some((target.clone(), String::new(), std::time::Instant::now()));
                    }
                    eprintln!("[proxy] Stored pending reconnect → {}:{}", target.host, target.port);
                }
            }
            ParsedEvent::Death { killed_by } => {
                set_connection_phase(ConnectionPhase::Nexus);
                dump_recent_threats("DEATH-REPLAY", session.player.hp, session.player.max_hp, session.player.x, session.player.y, &session.player.map_name);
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
                let lower = text.to_ascii_lowercase();
                if lower.contains("closed this realm")
                    || lower.contains("my minions have failed me")
                    || lower.contains("you are food for my minions")
                    || lower.contains("earthquake")
                {
                    let kind = if lower.contains("closed this realm") { "realm_closed" } else { "oryx_shake" };
                    update_realm_deck_current(app, |e| {
                        if kind == "realm_closed" { e.closed = true; }
                        e.oryx_shaking = true;
                        e.last_event = text.clone();
                    });
                    let _ = app.emit("realm-alert", serde_json::json!({
                        "kind": kind,
                        "speaker": name,
                        "text": text,
                        "ts": chrono_or_unix_ms()
                    }));
                }
                if !name.is_empty() && !name.starts_with('#') && !name.starts_with('*') && !name.starts_with('@') {
                    eprintln!("[proxy] Text [{name}]: {text}");
                    let lower = text.to_ascii_lowercase();
                    const CALLOUT_KEYWORDS: &[&str] = &[
                        "shatters", "shatts", "o3", "osanc", "lost halls", "lh", "cult", "void",
                        "mbc", "fungal", "crystal", "nest", "kogbold", "moonlight", "mv",
                        "specpen", "sewers", "wlab", "ddocks", "cdepths", "tomb", "ot", "abyss",
                        "udl", "pup", "cland", "sprite", "snake", "lab", "cem", "thicket", "reef",
                        "ht", "third", "sanctuary", "candyland", "enc", "troom", "call", "tp",
                    ];
                    if CALLOUT_KEYWORDS.iter().any(|k| lower.contains(k)) {
                        let _ = app.emit("chat-callout", serde_json::json!({
                            "caller": name,
                            "text": text,
                            "ts": chrono_or_unix_ms()
                        }));
                    }
                    let in_trade_hub = matches!(
                        session.player.map_name.to_ascii_lowercase().as_str(),
                        "nexus" | "cloth bazaar" | ""
                    );
                    if let Some(kind) = is_market_deal_message(name, &session.player.name, &session.player.map_name, text) {
                        let _ = app.emit("market-deal", serde_json::json!({
                            "seller": name,
                            "kind": kind,
                            "text": text,
                            "ts": chrono_or_unix_ms()
                        }));
                    }
                }
            }
            ParsedEvent::LootSwap(req) => {
                let is_bag_pickup = app
                    .try_state::<AppState>()
                    .and_then(|st| st.inner.lock().unwrap().proxy_player.as_ref().map(|p| req.bag_id != p.object_id))
                    .unwrap_or(true);
                if is_bag_pickup {
                    let _ = app.emit("auto-loot-pickup", serde_json::json!({
                        "itemId": req.bag_item,
                        "itemName": crate::packet_parser::item_name_by_id(req.bag_item),
                        "slot": req.dest_slot,
                        "ts": chrono_or_unix_ms()
                    }));
                }
                loot_swaps.push(req.clone());
            }
            ParsedEvent::UseAbility(req) => {
                if req.slot == 1 {
                    ability_uses.push(req.clone());
                } else if let Some(state) = app.try_state::<AppState>() {
                    let s = state.inner.lock().unwrap();
                    if s.dll_connected {
                        if let Some(bridge) = s.bridge.clone() {
                            let spec = format!("{},{:.3},{:.3}", req.slot, req.x, req.y);
                            let _ = bridge.send_feature_value("useSlotTargeted", &serde_json::json!(spec));
                        }
                    }
                }
            }
            ParsedEvent::TriggerKeybind(key) => {
                let resolved = resolve_dynamic_keybind(key);
                send_game_keybind(&resolved);
            }
            ParsedEvent::IncomingDamage { source, damage, kill } => {
                push_recent_threat(format!("HIT from '{source}' dmg={damage} kill={kill}"));
                let _ = app.emit("damage-sniffer-hit", serde_json::json!({
                    "source": source,
                    "damage": damage,
                    "kill": kill,
                    "ts": chrono_or_unix_ms()
                }));
            }
            ParsedEvent::OutgoingDamage { target_id, target_name, damage, kill, is_boss } => {
                let damaging = (session.player.effects & 0x0004_0000) != 0;
                let berserk = (session.player.effects & 0x0008_0000) != 0;
                let _ = app.emit("damage-sniffer-outgoing", serde_json::json!({
                    "targetId": target_id,
                    "targetName": target_name,
                    "damage": damage,
                    "kill": kill,
                    "isBoss": is_boss,
                    "damaging": damaging,
                    "berserk": berserk,
                    "ts": chrono_or_unix_ms()
                }));
            }
            ParsedEvent::NewPacketDiscovered { dir, id, len, hex, ascii } => {
                crate::logger::record_unknown_packet(dir, *id, *len, hex, ascii);
            }
            ParsedEvent::TradeStarted => {
                set_connection_phase(ConnectionPhase::Trade);
            }
            ParsedEvent::TradeEnded => {
                let m = session.player.map_name.to_ascii_lowercase();
                if matches!(m.as_str(), "nexus" | "cloth bazaar" | "vault" | "guild hall" | "pet yard" | "daily quest room" | "") {
                    set_connection_phase(ConnectionPhase::Nexus);
                } else if m.contains("realm") {
                    set_connection_phase(ConnectionPhase::Realm);
                } else {
                    set_connection_phase(ConnectionPhase::Dungeon);
                }
            }
            ParsedEvent::ClientHello
            | ParsedEvent::PongSample
            | ParsedEvent::PlayerHit { .. }
            | ParsedEvent::ChatCommand(_)
            | ParsedEvent::BlockedIpLeak
            | ParsedEvent::TradeGuardBlocked => {}
            ParsedEvent::RealmHeroesLeft(count) => {
                update_realm_deck_current(app, |e| {
                    e.heroes_left = Some(*count);
                });
                let _ = app.emit("realm-heroes-left", *count);
            }
            ParsedEvent::BehaviorSample { action, detail } => {
                crate::behavior_profile::record_event(
                    action,
                    detail,
                    crate::behavior_profile::BehaviorContext {
                        map: session.player.map_name.clone(),
                        class_name: session.player.class_name.clone(),
                        hp: session.player.hp,
                        max_hp: session.player.max_hp,
                        mp: session.player.mp,
                        max_mp: session.player.max_mp,
                        committed_dmg: crate::packet_parser::PREDICTED_INCOMING_DMG.load(std::sync::atomic::Ordering::Relaxed),
                        effects: session.player.effects,
                    },
                );
            }
        }
    }

    (trigger_escape, loot_swaps, ability_uses)
}

fn chrono_or_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn resolve_dynamic_keybind(key: &str) -> String {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    // Map logical/default keys to Exalt Unity PlayerPrefs Key.* prefixes if rebound
    let prefixes: &[&str] = match key.trim().to_ascii_uppercase().as_str() {
        "F" => &["Key.QuickSlot1", "Key.UseQuickSlot1", "Key.HealthPotion"],
        "V" => &["Key.QuickSlot2", "Key.UseQuickSlot2", "Key.MagicPotion"],
        "C" => &["Key.QuickSlot3", "Key.UseQuickSlot3"],
        "RMB" => &["Key.UseSpecial", "Key.Special", "Key.Ability"],
        _ => return key.to_string(),
    };

    if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\DECA Live Operations GmbH\RotMGExalt")
    {
        for (name, val) in hkcu.enum_values().flatten() {
            if prefixes.iter().any(|p| name.starts_with(p)) {
                if let winreg::RegValue { bytes, .. } = val {
                    if bytes.len() >= 4 {
                        let code = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                        if let Some(mapped) = unity_keycode_to_key(code) {
                            return mapped;
                        }
                    }
                }
            }
        }
    }
    key.to_string()
}

#[cfg(windows)]
fn unity_keycode_to_key(code: u32) -> Option<String> {
    match code {
        32 => Some("SPACE".to_string()),
        48..=57 => Some(((code as u8) as char).to_string()),
        97..=122 => Some((((code - 32) as u8) as char).to_string()),
        324 => Some("RMB".to_string()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn resolve_dynamic_keybind(key: &str) -> String {
    key.to_string()
}

#[cfg(windows)]
fn send_game_keybind(key: &str) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEINPUT, VK_SPACE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd == 0 {
            return;
        }
        let mut title = [0u16; 128];
        let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if len <= 0 {
            return;
        }
        let title_str = String::from_utf16_lossy(&title[..len as usize]);
        if !title_str.contains("RotMG") && !title_str.contains("Realm of the Mad God") {
            return;
        }

        let k = key.trim().to_ascii_uppercase();
        if k == "RMB" || k == "RIGHT" || k == "RBUTTON" {
            let mut inputs = [
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_RIGHTDOWN,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_RIGHTUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            SendInput(2, inputs.as_mut_ptr(), std::mem::size_of::<INPUT>() as i32);
            return;
        }

        let vk: u16 = if k == "SPACE" {
            VK_SPACE
        } else if k.len() == 1 {
            let b = k.as_bytes()[0];
            if b.is_ascii_alphanumeric() { b as u16 } else { return; }
        } else {
            return;
        };

        let mut inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(2, inputs.as_mut_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(not(windows))]
fn send_game_keybind(_key: &str) {}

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

pub fn is_market_deal_message(sender: &str, self_name: &str, map_name: &str, text: &str) -> Option<&'static str> {
    if sender.is_empty() || (!self_name.is_empty() && sender == self_name) {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.starts_with('/') {
        return None;
    }
    let map_lower = map_name.to_ascii_lowercase();
    if !matches!(map_lower.as_str(), "nexus" | "cloth bazaar" | "") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.split_whitespace().any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == "wts") {
        Some("WTS")
    } else if lower.split_whitespace().any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == "wtb") {
        Some("WTB")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_filter_ignores_self_and_slash_commands() {
        assert_eq!(is_market_deal_message("OtherPlayer", "MyChar", "Nexus", "WTS Deca 10GL"), Some("WTS"));
        assert_eq!(is_market_deal_message("MyChar", "MyChar", "Nexus", "WTS Deca 10GL"), None);
        assert_eq!(is_market_deal_message("OtherPlayer", "MyChar", "Nexus", "/tell MyChar WTS Deca"), None);
        assert_eq!(is_market_deal_message("OtherPlayer", "MyChar", "Oryx's Sanctuary", "WTS Deca"), None);
    }

    #[test]
    fn fsm_transition_invariants() {
        use ConnectionPhase::*;
        assert!(is_valid_transition(Disconnected, Handshake));
        assert!(is_valid_transition(Dungeon, Escaping));
        assert!(is_valid_transition(Escaping, Nexus));
        assert!(is_valid_transition(Escaping, PendingReconnect));
        assert!(is_valid_transition(Dungeon, Trade));
        assert!(is_valid_transition(Trade, Dungeon));
        // Illegal: cannot jump directly from Trade to PendingReconnect without closing trade
        assert!(!is_valid_transition(Trade, PendingReconnect));
        // Illegal: cannot jump from Disconnected straight to Escaping
        assert!(!is_valid_transition(Disconnected, Escaping));
    }

    #[test]
    fn per_dungeon_ttl_matches_portal_windows() {
        assert_eq!(dungeon_ttl_ms("The Shatters"), 70_000);
        assert_eq!(dungeon_ttl_ms("Oryx's Sanctuary"), 120_000);
        assert_eq!(dungeon_ttl_ms("Wine Cellar"), 120_000);
        assert_eq!(dungeon_ttl_ms("Snake Pit"), 30_000);
    }
}
