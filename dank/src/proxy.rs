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

    // ── Server → Client: decrypt, parse, selective rewrite/suppress, re-encrypt ──
    let c2s_for_escape = Arc::clone(&c2s_shared);
    let app_s2c = app.clone();
    let s2c = tokio::spawn(async move {
        let mut session = ProxySession::new();
        let mut escaped_this_map = false;
        let mut buf = vec![0u8; 65536];

        loop {
            let n = match server_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };

            // Sync proxy-side plugin config from AppState before processing.
            if let Some(state) = app_s2c.try_state::<AppState>() {
                let s = state.inner.lock().unwrap();
                session.plugin_config = s.proxy_plugin_config.clone();
            }

            let (out_bytes, events) = session.process_server_chunk(&buf[..n]);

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
                    let mut guard = c2s_writer.lock().await;
                    let pkt = guard.1.build_escape_packet();
                    if guard.0.write_all(&pkt).await.is_err() {
                        break;
                    }
                    continue;
                }
            };

            let (killaura_origin, log_client) = if let Some(state) = app_c2s.try_state::<AppState>() {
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
                (origin, log_c)
            } else {
                (None, false)
            };

            let (out_bytes, events) = {
                let mut guard = c2s_writer.lock().await;
                let (out, ev) = guard.1.process_client_chunk(&buf[..n], killaura_origin, log_client);
                if !out.is_empty() {
                    if guard.0.write_all(&out).await.is_err() {
                        break;
                    }
                }
                (out, ev)
            };
            let _ = out_bytes;

            if !events.is_empty() {
                process_client_events(&app_c2s, &events);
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

fn process_client_events(app: &AppHandle, events: &[ParsedEvent]) {
    let Some(state) = app.try_state::<AppState>() else { return };
    for event in events {
        match event {
            ParsedEvent::ClientHello => {
                let s = state.inner.lock().unwrap();
                if s.dll_connected {
                    if let Some(bridge) = &s.bridge {
                        let _ = bridge.send_feature_value("playerColliderSceneReset", &serde_json::json!(1));
                        let _ = bridge.send_feature_value("navMapInfo", &serde_json::json!("0,0"));
                    }
                }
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
                crate::trigger_dll_injection_on_newtick(app);
            }
            ParsedEvent::PlayerUpdate(player) => {
                if let Some(state) = app.try_state::<AppState>() {
                    let mut s = state.inner.lock().unwrap();
                    s.proxy_player = Some(player.clone());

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

                    // Proxy-side Auto-Nexus check (confirmed HP + ThreatBus forecast)
                    if !*escaped_this_map
                        && s.proxy_plugin_config.auto_nexus_enabled
                        && player.alive
                        && player.max_hp > 0
                        && !is_safe_zone_map(&player.map_name)
                    {
                        let threshold_hp =
                            (player.max_hp as f32) * (s.proxy_plugin_config.auto_nexus_hp_pct as f32 / 100.0);
                        let mut predicted_hp = player.hp as f32;

                        if s.proxy_plugin_config.auto_nexus_proj_predict {
                            if let Some(ref threats) = s.latest_threats {
                                if threats.received_at.elapsed().as_millis() <= 250 {
                                    let horizon = s.proxy_plugin_config.auto_nexus_pred_time_ms as f32;
                                    let incoming_dmg = compute_predicted_damage(&player, threats, horizon);
                                    predicted_hp -= incoming_dmg as f32;
                                    if incoming_dmg > 0 {
                                        crate::dlog!(
                                            "[auto-nexus] predict hp={}/{} incoming={} pred_hp={:.0} thresh={:.0} threats={}",
                                            player.hp, player.max_hp, incoming_dmg, predicted_hp, threshold_hp, threats.threats.len()
                                        );
                                    }
                                }
                            }
                        }

                        if (player.hp as f32) <= threshold_hp || predicted_hp <= threshold_hp {
                            eprintln!(
                                "[auto-nexus] ESCAPE triggered! hp={}/{} predicted={:.0} threshold={:.0} map={}",
                                player.hp, player.max_hp, predicted_hp, threshold_hp, player.map_name
                            );
                            trigger_escape = true;
                        }
                    }
                }
            }
            ParsedEvent::MapInfo { width, height, name, display_name } => {
                *escaped_this_map = false;
                let safe_zone = matches!(
                    name.as_str(),
                    "Nexus" | "Vault" | "Guild Hall" | "Pet Yard" | "Daily Quest Room" | "Cloth Bazaar"
                );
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
                if let Some(state) = app.try_state::<AppState>() {
                    let s = state.inner.lock().unwrap();
                    let udodge_active = s.last_sent_features.get("autoDodgeMode").and_then(|v| v.as_i64()) == Some(7);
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
                if let Some(state) = app.try_state::<AppState>() {
                    let s = state.inner.lock().unwrap();
                    let udodge_active = s.last_sent_features.get("autoDodgeMode").and_then(|v| v.as_i64()) == Some(7);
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
                    eprintln!("[proxy] Stored pending reconnect → {}:{}", target.host, target.port);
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
                if !name.is_empty() {
                    eprintln!("[proxy] Text [{name}]: {text}");
                }
            }
            ParsedEvent::LootSwap(req) => {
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
                let _ = app.emit("damage-sniffer-hit", serde_json::json!({
                    "source": source,
                    "damage": damage,
                    "kill": kill,
                    "ts": chrono_or_unix_ms()
                }));
            }
            ParsedEvent::ClientHello | ParsedEvent::PlayerHit { .. } => {}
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
