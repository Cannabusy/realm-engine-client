//! Named-pipe IPC server for DLL <-> client communication.
//!
//! Uses raw Win32 blocking pipe I/O on a dedicated thread — matching the DLL's
//! synchronous `CreateFileA` + `PeekNamedPipe` + `ReadFile`/`WriteFile` protocol.
//!
//! Wire: 4-byte LE length prefix + UTF-8 JSON. Flat objects, dispatched by "type".

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Manager};

pub const PIPE_NAME: &str = r"\\.\pipe\lfg-dev-bridge";
pub const PROTOCOL_VERSION: u32 = 3;
pub const PROTOCOL_TAG: &str = "bridge-v3";

// ── Inbound DLL Bus Snapshots (DLL -> Client) ────────────────────────────

#[derive(Debug, Clone)]
pub struct ThreatEntry {
    pub attacker_obj_id: i32,
    pub bullet_id: u16,
    pub t_hit_ms: f32,
    pub fallback_damage: i32,
    pub fallback_armor_piercing: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CameraSnapshot {
    pub cam_x: f32,
    pub cam_y: f32,
    pub angle_deg: f32,
    pub zoom: f32,
    pub px: f32,
    pub py: f32,
    pub pw: f32,
    pub ph: f32,
    pub sw: f32,
    pub sh: f32,
    pub fps: f32,
    pub walk_active: bool,
    pub bag_active: bool,
    pub walk_x: f32,
    pub walk_y: f32,
}

#[derive(Debug, Clone)]
pub struct OffsetReportEntry {
    pub class_name: String,
    pub field_name: String,
    pub fallback: u32,
    pub value: u32,
    /// 0=Pending, 1=ResolvedMatch, 2=ResolvedShifted, 3=FallbackFieldName, 4=FallbackGaveUp, 5=Suspect
    pub state: u8,
}

#[derive(Debug, Clone, Default)]
pub struct DebugSnapshot {
    pub app_mgr: String,
    pub world_mgr: String,
    pub local_player: String,
    pub entities: i32,
    pub tiles: i32,
    pub projectiles: i32,
    pub bindings_ready: bool,
    pub all_resolved: bool,
    pub has_given_up: bool,
    pub method_auth: bool,
    pub resolved: i32,
    pub fallback: i32,
    pub suspect: i32,
    pub pending: i32,
    pub pp_witness: String,
    pub offsets: Vec<OffsetReportEntry>,
}

#[derive(Debug, Clone)]
pub struct ThreatSnapshot {
    pub ground_raw_damage: i32,
    pub ground_t_hit_ms: f32,
    pub threats: Vec<ThreatEntry>,
    pub truncated: bool,
    pub received_at: Instant,
}

#[derive(Debug, Clone)]
pub struct AimSnapshot {
    pub armed: bool,
    pub mode: u8,
    pub target_id: i32,
    pub tx: f32,
    pub ty: f32,
    pub px: f32,
    pub py: f32,
    pub origin_valid: bool,
    pub ox: f32,
    pub oy: f32,
    pub generation: u32,
    pub received_at: Instant,
}

/// Decode DllThreatBus schema v1: "1;<ground>;<threats>;<T>"
pub fn decode_threats(payload: &str) -> Option<ThreatSnapshot> {
    if payload.is_empty() {
        return None;
    }
    let segs: Vec<&str> = payload.split(';').collect();
    if segs.len() < 4 || segs[0] != "1" {
        return None;
    }
    let mut ground_dmg = 0i32;
    let mut ground_t = -1.0f32;
    for (i, gseg) in segs[1].split('|').enumerate() {
        if i == 0 { continue; }
        let mut parts = gseg.split(':');
        if let (Some(d), Some(t)) = (parts.next(), parts.next()) {
            if let (Ok(dmg), Ok(tm)) = (d.parse::<i32>(), t.parse::<f32>()) {
                if dmg > 0 {
                    ground_dmg = dmg;
                    ground_t = tm;
                    break;
                }
            }
        }
    }
    let mut threats = Vec::new();
    if !segs[2].is_empty() {
        for entry in segs[2].split(',') {
            let parts: Vec<&str> = entry.split(':').collect();
            if parts.len() != 5 { continue; }
            if let (Ok(att), Ok(bid), Ok(t_hit), Ok(dmg)) = (
                parts[0].parse::<i32>(),
                parts[1].parse::<u16>(),
                parts[2].parse::<f32>(),
                parts[3].parse::<i32>(),
            ) {
                threats.push(ThreatEntry {
                    attacker_obj_id: att,
                    bullet_id: bid,
                    t_hit_ms: t_hit,
                    fallback_damage: dmg,
                    fallback_armor_piercing: parts[4] == "1",
                });
            }
        }
    }
    Some(ThreatSnapshot {
        ground_raw_damage: ground_dmg,
        ground_t_hit_ms: ground_t,
        threats,
        truncated: segs[3] == "1",
        received_at: Instant::now(),
    })
}

/// Decode DllAimBus schema v2 (15 ';'-separated tokens)
pub fn decode_aim(payload: &str) -> Option<AimSnapshot> {
    if payload.is_empty() {
        return None;
    }
    let segs: Vec<&str> = payload.split(';').collect();
    if segs.len() != 15 || segs[0] != "2" {
        return None;
    }
    Some(AimSnapshot {
        armed: segs[1] == "1",
        mode: if segs[2] == "1" { 1 } else { 0 },
        target_id: segs[3].parse().ok()?,
        tx: segs[4].parse().ok()?,
        ty: segs[5].parse().ok()?,
        px: segs[6].parse().ok()?,
        py: segs[7].parse().ok()?,
        origin_valid: segs[11] == "1",
        ox: segs[12].parse().ok()?,
        oy: segs[13].parse().ok()?,
        generation: segs[14].parse().ok()?,
        received_at: Instant::now(),
    })
}

// ── Bridge handle ────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct BridgeHandle {
    tx: Arc<Mutex<Option<std::sync::mpsc::Sender<Vec<u8>>>>>,
}

impl BridgeHandle {
    fn new() -> Self {
        Self { tx: Arc::new(Mutex::new(None)) }
    }

    fn set_sender(&self, sender: std::sync::mpsc::Sender<Vec<u8>>) {
        *self.tx.lock().unwrap() = Some(sender);
    }

    fn clear_sender(&self) {
        *self.tx.lock().unwrap() = None;
    }

    pub fn send_set_feature(&self, key: &str, enabled: bool) -> io::Result<()> {
        let json = format!(
            r#"{{"type":"setFeature","key":"{}","valueType":"b","value":{}}}"#,
            key, if enabled { "true" } else { "false" }
        );
        self.send_raw(json.as_bytes())
    }

    /// Send a setFeature with any value type (bool, number, or string).
    /// Matches the DLL's FeatureCommandRegistry format: valueType = "b"|"n"|"s".
    pub fn send_feature_value(&self, key: &str, value: &serde_json::Value) -> io::Result<()> {
        let json = match value {
            serde_json::Value::Bool(b) => format!(
                r#"{{"type":"setFeature","key":"{}","valueType":"b","value":{}}}"#,
                key, b
            ),
            serde_json::Value::Number(n) => format!(
                r#"{{"type":"setFeature","key":"{}","valueType":"n","value":{}}}"#,
                key, n
            ),
            serde_json::Value::String(s) => format!(
                r#"{{"type":"setFeature","key":"{}","valueType":"s","value":"{}"}}"#,
                key, s.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            _ => return Ok(()), // ignore null/array/object
        };
        if key == "clientDefense"
            || key == "clientClassType"
            || key == "clientSpeed"
            || key == "udodgePacketShot"
            || key == "udodgeAoePacket"
            || key == "walkTargetX"
            || key == "walkTargetY"
            || key == "walkTargetActive"
        {
            crate::dlog!("[bridge] >> {}", json);
        } else {
            eprintln!("[bridge] >> {}", json);
            crate::dlog!("[bridge] >> {}", json);
        }
        self.send_raw(json.as_bytes())
    }

    pub fn send_raw(&self, payload: &[u8]) -> io::Result<()> {
        let guard = self.tx.lock().unwrap();
        if let Some(tx) = guard.as_ref() {
            let len = payload.len() as u32;
            let mut frame = Vec::with_capacity(4 + payload.len());
            frame.extend_from_slice(&len.to_le_bytes());
            frame.extend_from_slice(payload);
            tx.send(frame).map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "channel closed"))
        } else {
            Err(io::Error::new(io::ErrorKind::NotConnected, "No DLL connected"))
        }
    }

    fn send_heartbeat(&self) -> io::Result<()> {
        self.send_raw(b"{\"type\":\"heartbeat\"}")
    }

    fn send_heartbeat_resp(&self) -> io::Result<()> {
        self.send_raw(b"{\"type\":\"heartbeatResp\"}")
    }
}

// ── Blocking pipe server (Win32) ─────────────────────────────────────────

/// Run the named-pipe server on the CURRENT THREAD (blocking).
/// Call from a dedicated std::thread, NOT from async/tokio.
pub fn run_server_blocking(app: AppHandle) {
    eprintln!("[bridge] IPC bridge server starting (blocking mode)...");

    // Catch any panics so the bridge thread doesn't silently kill the app.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_server_inner(app);
    }));
    if let Err(e) = result {
        eprintln!("[bridge] FATAL PANIC in bridge server: {:?}", e);
    }
}

fn run_server_inner(app: AppHandle) {
    let handle = BridgeHandle::new();

    {
        let state = app.state::<crate::AppState>();
        state.inner.lock().unwrap().bridge = Some(handle.clone());
    }

    loop {
        eprintln!("[bridge] Waiting for DLL connection on {PIPE_NAME}...");
        match accept_one_blocking(&app, &handle) {
            Ok(()) => eprintln!("[bridge] DLL session ended normally"),
            Err(e) => eprintln!("[bridge] DLL session error: {e}"),
        }

        {
            let state = app.state::<crate::AppState>();
            let mut s = state.inner.lock().unwrap();
            s.dll_connected = false;
        }
        handle.clear_sender();

        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

#[cfg(windows)]
fn accept_one_blocking(app: &AppHandle, handle: &BridgeHandle) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, FALSE};
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeA, DisconnectNamedPipe,
        PIPE_TYPE_BYTE, PIPE_READMODE_BYTE, PIPE_WAIT,
    };

    // Raw FFI for functions not exported by our windows-sys feature set.
    #[repr(C)]
    struct SecurityAttributes {
        n_length: u32,
        lp_security_descriptor: *mut std::ffi::c_void,
        b_inherit_handle: i32,
    }

    extern "system" {
        fn ReadFile(h: isize, buf: *mut u8, len: u32, read: *mut u32, overlapped: *const std::ffi::c_void) -> i32;
        fn WriteFile(h: isize, buf: *const u8, len: u32, written: *mut u32, overlapped: *const std::ffi::c_void) -> i32;
        fn FlushFileBuffers(h: isize) -> i32;
        fn ConnectNamedPipe(h: isize, overlapped: *mut std::ffi::c_void) -> i32;
        fn InitializeSecurityDescriptor(sd: *mut [u8; 40], revision: u32) -> i32;
        fn SetSecurityDescriptorDacl(sd: *mut [u8; 40], present: i32, acl: *mut std::ffi::c_void, defaulted: i32) -> i32;
    }

    const PIPE_ACCESS_DUPLEX: u32 = 0x00000003;

    let pipe_name = std::ffi::CString::new(PIPE_NAME).unwrap();

    // Create a permissive security descriptor (NULL DACL = allow all processes).
    // This matches what Node.js/libuv does for named pipe servers.
    let mut sd = [0u8; 40]; // SECURITY_DESCRIPTOR is 40 bytes on x64
    unsafe {
        InitializeSecurityDescriptor(&mut sd, 1); // SECURITY_DESCRIPTOR_REVISION
        SetSecurityDescriptorDacl(&mut sd, 1, std::ptr::null_mut(), 0);
    }
    let mut sa = SecurityAttributes {
        n_length: std::mem::size_of::<SecurityAttributes>() as u32,
        lp_security_descriptor: sd.as_mut_ptr() as *mut std::ffi::c_void,
        b_inherit_handle: 0,
    };

    // Create the named pipe server instance with permissive ACL.
    let h_pipe = unsafe {
        CreateNamedPipeA(
            pipe_name.as_ptr() as *const u8,
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            1,       // max instances
            65536,   // out buffer
            65536,   // in buffer
            5000,    // default timeout ms
            &mut sa as *mut SecurityAttributes as *const _,
        )
    };

    if h_pipe == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }

    eprintln!("[bridge] Pipe created. Calling ConnectNamedPipe (blocking)...");

    // Block until a client connects.
    let connected = unsafe { ConnectNamedPipe(h_pipe, std::ptr::null_mut()) };
    if connected == FALSE {
        let err = io::Error::last_os_error();
        // ERROR_PIPE_CONNECTED (535) means client connected between Create and Connect — that's OK.
        if err.raw_os_error() != Some(535) {
            unsafe { CloseHandle(h_pipe); }
            return Err(err);
        }
    }

    eprintln!("[bridge] DLL connected to pipe!");

    // Channel for outbound messages.
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    handle.set_sender(tx);

    // Writer thread — sends frames from the channel to the pipe.
    let h_pipe_write = h_pipe as usize; // HANDLE is isize, send as usize for Send
    let writer = std::thread::spawn(move || {
        let h = h_pipe_write as isize;
        while let Ok(frame) = rx.recv() {
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(h, frame.as_ptr(), frame.len() as u32, &mut written, std::ptr::null_mut())
            };
            if ok == FALSE || written != frame.len() as u32 {
                break;
            }
        }
    });

    // Read loop + heartbeat liveness state.
    let awaiting_heartbeat = Arc::new(AtomicBool::new(false));
    let heartbeat_misses = Arc::new(AtomicU32::new(0));
    let hb_alive = Arc::new(AtomicBool::new(true));

    let mut validated = false;
    let mut _hb_thread: Option<std::thread::JoinHandle<()>> = None;
    let result = loop {
        // Read 4-byte length prefix.
        let mut len_buf = [0u8; 4];
        let mut bytes_read: u32 = 0;
        let ok = unsafe {
            ReadFile(h_pipe, len_buf.as_mut_ptr(), 4, &mut bytes_read, std::ptr::null_mut())
        };
        if ok == FALSE || bytes_read != 4 {
            break Ok(());
        }

        let msg_len = u32::from_le_bytes(len_buf) as usize;
        if msg_len == 0 || msg_len > 10 * 1024 * 1024 {
            eprintln!("[bridge] bad message length: {msg_len}");
            break Ok(());
        }

        let mut buf = vec![0u8; msg_len];
        bytes_read = 0;
        let ok = unsafe {
            ReadFile(h_pipe, buf.as_mut_ptr(), msg_len as u32, &mut bytes_read, std::ptr::null_mut())
        };
        if ok == FALSE || bytes_read != msg_len as u32 {
            break Ok(());
        }

        // Parse flat JSON.
        let msg: serde_json::Value = match serde_json::from_slice(&buf) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[bridge] malformed JSON: {e}");
                continue;
            }
        };

        let msg_type = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");

        if !validated {
            if msg_type != "hello" {
                eprintln!("[bridge] expected hello, got '{msg_type}'");
                break Ok(());
            }
            let version = msg.get("version").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let protocol = msg.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
            if version != PROTOCOL_VERSION || protocol != PROTOCOL_TAG {
                eprintln!("[bridge] protocol mismatch: v{version} ({protocol}) != v{PROTOCOL_VERSION} ({PROTOCOL_TAG})");
                break Ok(());
            }
            validated = true;
            eprintln!("[bridge] Hello validated — protocol v{version} ({protocol})");

            let cached_features = {
                let state = app.state::<crate::AppState>();
                let mut s = state.inner.lock().unwrap();
                s.dll_connected = true;
                s.unresolved_classes.clear();
                s.last_sent_features.clone()
            };

            // Replay all cached feature states to the DLL immediately after hello.
            if !cached_features.is_empty() {
                eprintln!("[bridge] Replaying {} cached feature(s) to DLL...", cached_features.len());
                for (k, v) in &cached_features {
                    let _ = handle.send_feature_value(k, v);
                }
            }

            // Start 5s client -> DLL heartbeat thread.
            let hb_handle = handle.clone();
            let hb_await = Arc::clone(&awaiting_heartbeat);
            let hb_misses = Arc::clone(&heartbeat_misses);
            let hb_run = Arc::clone(&hb_alive);
            _hb_thread = Some(std::thread::spawn(move || {
                while hb_run.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    if !hb_run.load(Ordering::Relaxed) {
                        break;
                    }
                    if hb_await.swap(true, Ordering::SeqCst) {
                        let misses = hb_misses.fetch_add(1, Ordering::SeqCst) + 1;
                        if misses >= 3 {
                            eprintln!("[bridge] {misses} heartbeat misses from DLL");
                            break;
                        }
                    }
                    if hb_handle.send_heartbeat().is_err() {
                        break;
                    }
                }
            }));

            // No emit — UI polls get_status to see dllConnected change.
            continue;
        }

        // Handle messages — store in AppState, NO app.emit() from this thread.
        match msg_type {
            "heartbeat" => {
                let _ = handle.send_heartbeat_resp();
            }
            "heartbeatResp" => {
                awaiting_heartbeat.store(false, Ordering::SeqCst);
                heartbeat_misses.store(0, Ordering::SeqCst);
            }
            "player" => {
                // Store player data for UI polling via get_status.
                let state = app.state::<crate::AppState>();
                let mut s = state.inner.lock().unwrap();
                s.player_data = Some(msg);
            }
            "unresolvedClasses" => {
                let classes_str = msg.get("classes").and_then(|v| v.as_str()).unwrap_or("");
                let list: Vec<String> = classes_str
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                eprintln!("[bridge] unresolvedClasses: {:?}", list);
                let state = app.state::<crate::AppState>();
                let mut s = state.inner.lock().unwrap();
                s.unresolved_classes = list;
            }
            "hotkeyEvent" => {
                eprintln!("[bridge] hotkeyEvent: {}", msg);
                let state = app.state::<crate::AppState>();
                let mut s = state.inner.lock().unwrap();
                if s.pending_hotkeys.len() < 64 {
                    s.pending_hotkeys.push(msg);
                }
            }
            "threats" => {
                if let Some(payload) = msg.get("threats").and_then(|v| v.as_str()) {
                    if let Some(snap) = decode_threats(payload) {
                        let state = app.state::<crate::AppState>();
                        let mut s = state.inner.lock().unwrap();
                        if s.proxy_plugin_config.auto_nexus_enabled
                            && s.proxy_plugin_config.auto_nexus_proj_predict
                        {
                            if let Some(ref p) = s.proxy_player {
                                if p.alive && p.max_hp > 0 && !matches!(
                                    p.map_name.as_str(),
                                    "Nexus" | "Vault" | "Guild Hall" | "Pet Yard" | "Daily Quest Room" | "Cloth Bazaar"
                                ) {
                                    let horizon = s.proxy_plugin_config.auto_nexus_pred_time_ms as f32;
                                    let incoming = crate::proxy::compute_predicted_damage(p, &snap, horizon);
                                    let thresh = (p.max_hp as f32)
                                        * (s.proxy_plugin_config.auto_nexus_hp_pct as f32 / 100.0);
                                    if incoming > 0 && ((p.hp - incoming) as f32) <= thresh {
                                        crate::dlog!(
                                            "[auto-nexus] INSTANT threat-bus escape hp={}/{} incoming={} pred={} thresh={:.0}",
                                            p.hp, p.max_hp, incoming, p.hp - incoming, thresh
                                        );
                                        s.escape_notify.notify_one();
                                    }
                                }
                            }
                        }
                        s.latest_threats = Some(snap);
                    }
                }
            }
            "aim" => {
                if let Some(payload) = msg.get("aim").and_then(|v| v.as_str()) {
                    if let Some(snap) = decode_aim(payload) {
                        let state = app.state::<crate::AppState>();
                        let mut s = state.inner.lock().unwrap();
                        s.latest_aim = Some(snap);
                    }
                }
            }
            "navStatus" => {
                eprintln!("[bridge] navStatus: {}", msg);
            }
            "camera" => {
                let f = |k: &str| msg.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let snap = CameraSnapshot {
                    cam_x: f("camX"),
                    cam_y: f("camY"),
                    angle_deg: f("angle"),
                    zoom: f("zoom"),
                    px: f("px"),
                    py: f("py"),
                    pw: f("pw"),
                    ph: f("ph"),
                    sw: f("sw"),
                    sh: f("sh"),
                    fps: f("fps"),
                    walk_active: msg.get("walkActive").and_then(|v| v.as_u64()).unwrap_or(0) != 0,
                    bag_active: msg.get("bagActive").and_then(|v| v.as_u64()).unwrap_or(0) != 0,
                    walk_x: f("wx"),
                    walk_y: f("wy"),
                };
                let state = app.state::<crate::AppState>();
                let mut s = state.inner.lock().unwrap();
                s.latest_camera = Some(snap);
            }
            "debugSnapshot" => {
                let s_str = |k: &str| {
                    msg.get(k)
                        .and_then(|v| v.as_str())
                        .unwrap_or("0x0")
                        .to_string()
                };
                let b_val = |k: &str| msg.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
                let i_val = |k: &str| msg.get(k).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let mut offsets = Vec::new();
                if let Some(arr) = msg.get("offsets").and_then(|v| v.as_array()) {
                    for row in arr {
                        if let Some(t) = row.as_array() {
                            if t.len() >= 5 {
                                offsets.push(OffsetReportEntry {
                                    class_name: t[0].as_str().unwrap_or("").to_string(),
                                    field_name: t[1].as_str().unwrap_or("").to_string(),
                                    fallback: t[2].as_u64().unwrap_or(0) as u32,
                                    value: t[3].as_u64().unwrap_or(0) as u32,
                                    state: t[4].as_u64().unwrap_or(0) as u8,
                                });
                            }
                        }
                    }
                }
                let dbg = DebugSnapshot {
                    app_mgr: s_str("appMgr"),
                    world_mgr: s_str("worldMgr"),
                    local_player: s_str("localPlayer"),
                    entities: i_val("entities"),
                    tiles: i_val("tiles"),
                    projectiles: i_val("projectiles"),
                    bindings_ready: b_val("bindingsReady"),
                    all_resolved: b_val("allResolved"),
                    has_given_up: b_val("hasGivenUp"),
                    method_auth: b_val("methodAuth"),
                    resolved: i_val("resolved"),
                    fallback: i_val("fallback"),
                    suspect: i_val("suspect"),
                    pending: i_val("pending"),
                    pp_witness: msg
                        .get("ppWitness")
                        .and_then(|v| v.as_str())
                        .unwrap_or("?")
                        .to_string(),
                    offsets,
                };
                let state = app.state::<crate::AppState>();
                let mut s = state.inner.lock().unwrap();
                s.latest_debug = Some(Arc::new(dbg));
            }
            _ => {}
        }
    };

    // Cleanup.
    hb_alive.store(false, Ordering::Relaxed);
    handle.clear_sender();
    drop(writer);
    unsafe {
        FlushFileBuffers(h_pipe);
        DisconnectNamedPipe(h_pipe);
        CloseHandle(h_pipe);
    }

    result
}

#[cfg(not(windows))]
fn accept_one_blocking(_app: &AppHandle, _handle: &BridgeHandle) -> io::Result<()> {
    loop { std::thread::sleep(std::time::Duration::from_secs(3600)); }
}

// Keep the async signature for backward compat but it's unused now.
pub async fn run_server(_app: AppHandle) -> io::Result<()> {
    // The blocking server is called directly from main.rs setup.
    // This async version exists only so the module compiles if referenced.
    Ok(())
}
