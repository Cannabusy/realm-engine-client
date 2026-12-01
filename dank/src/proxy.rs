//! TCP relay proxy — listen on 127.0.0.1:2050 and pipe bytes to the real
//! game server.
//!
//! Ports `client/src/proxy/Proxy.ts` as a THIN relay (no packet parsing).
//! The DLL writes the original server IP to a temp file
//! (`rotmg_proxy_target_{PID}.txt`), which we read when a connection arrives.
//!
//! Packet parsing is deferred to Phase 3 — for now this is a transparent
//! bidirectional TCP pipe.

use std::io;
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Default game server when no DLL target file is found.
const DEFAULT_SERVER: &str = "54.241.208.233";

/// Game port the client connects to (and we listen on).
const GAME_PORT: u16 = 2050;

/// Prefix for per-PID target files in the temp directory.
const TARGET_FILE_PREFIX: &str = "rotmg_proxy_target_";

/// Run the TCP relay proxy on 127.0.0.1:2050.
pub async fn run_proxy(_app: AppHandle) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", GAME_PORT)).await?;
    eprintln!("[proxy] listening on 127.0.0.1:{GAME_PORT}");

    loop {
        let (client_stream, addr) = listener.accept().await?;
        eprintln!("[proxy] client connected from {addr}");

        tokio::spawn(async move {
            if let Err(e) = handle_connection(client_stream).await {
                eprintln!("[proxy] connection error: {e}");
            }
        });
    }
}

/// Relay a single client connection to the real game server.
async fn handle_connection(client: TcpStream) -> io::Result<()> {
    let target_ip = read_target_ip().unwrap_or_else(|| DEFAULT_SERVER.to_string());
    eprintln!("[proxy] relaying to {target_ip}:{GAME_PORT}");

    let server = TcpStream::connect((target_ip.as_str(), GAME_PORT)).await?;

    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();

    // Bidirectional pipe.
    let c2s = tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        loop {
            let n = match client_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if server_write.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    });

    let s2c = tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        loop {
            let n = match server_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if client_write.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    });

    // Wait for either direction to close.
    let _ = tokio::select! {
        r = c2s => r,
        r = s2c => r,
    };

    Ok(())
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
