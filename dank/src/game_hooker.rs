//! GameHooker — install the winhttp.dll proxy shim into the game directory.
//!
//! The shim DLL redirects the game's winhttp calls through our proxy, then
//! loads the real winhttp.dll from System32. It also triggers early loading
//! of dank-realm.dll so the bridge connects before the game reaches servers.

use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::Path;

/// Name of our proxy shim DLL.
const SHIM_NAME: &str = "winhttp.dll";

/// Backup name for the game's original winhttp.dll.
const BACKUP_NAME: &str = "winhttp_orig.dll";

/// Install the hook DLL into `game_dir`.
///
/// `dll_dir` is a hint — the directory containing dank-realm.dll, where the
/// shim also lives during development. In a bundled release, the shim is next
/// to the exe as a Tauri resource.
pub fn install_hook(game_dir: &Path, dll_dir: Option<&Path>) -> io::Result<()> {
    let shim_source = resolve_shim_source(dll_dir)?;
    eprintln!("[hooker] Found shim at {}", shim_source.display());

    let target = game_dir.join(SHIM_NAME);
    let backup = game_dir.join(BACKUP_NAME);

    // If there's already a winhttp.dll in the game dir, check if it's ours.
    if target.exists() {
        let target_hash = sha256_file(&target)?;
        let source_hash = sha256_file(&shim_source)?;

        if target_hash == source_hash {
            // Already installed and up to date.
            return Ok(());
        }

        // It's either the original or an outdated shim — back it up.
        if !backup.exists() {
            fs::copy(&target, &backup)?;
        }
    }

    // Copy our shim into place.
    fs::copy(&shim_source, &target)?;
    eprintln!("[hooker] Shim installed to {}", target.display());
    Ok(())
}

/// Remove our hook DLL and restore the original.
#[allow(dead_code)]
pub fn uninstall_hook(game_dir: &Path) -> io::Result<()> {
    let target = game_dir.join(SHIM_NAME);
    let backup = game_dir.join(BACKUP_NAME);

    if backup.exists() {
        fs::copy(&backup, &target)?;
        fs::remove_file(&backup)?;
    } else if target.exists() {
        fs::remove_file(&target)?;
    }

    Ok(())
}

// ── Helpers ──────────────────────────────────────────────────────────────

fn resolve_shim_source(dll_dir: Option<&Path>) -> io::Result<std::path::PathBuf> {
    let exe_dir = std::env::current_exe()
        .map(|p| p.parent().unwrap_or(Path::new(".")).to_path_buf())
        .unwrap_or_else(|_| std::path::PathBuf::from("."));

    let mut candidates: Vec<std::path::PathBuf> = vec![
        // 1. Tauri bundled resource (next to exe)
        exe_dir.join(SHIM_NAME),
        // 2. data/ subfolder
        exe_dir.join("data").join(SHIM_NAME),
        // 3. assets/ subfolder
        exe_dir.join("assets").join(SHIM_NAME),
    ];

    // 4. Same directory as dank-realm.dll (dev: client/assets/)
    if let Some(dir) = dll_dir {
        candidates.push(dir.join(SHIM_NAME));
    }

    for c in &candidates {
        if c.exists() {
            return Ok(c.clone());
        }
    }

    #[cfg(not(debug_assertions))]
    {
        static EMBEDDED_SHIM: &[u8] = include_bytes!("../../client/assets/winhttp.dll");
        if let Some(base) = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from) {
            let dir = base.join("DankRealm").join("bin");
            if fs::create_dir_all(&dir).is_ok() {
                let dest = dir.join(SHIM_NAME);
                let needs_write = match fs::read(&dest) {
                    Ok(existing) => existing != EMBEDDED_SHIM,
                    Err(_) => true,
                };
                if !needs_write || fs::write(&dest, EMBEDDED_SHIM).is_ok() {
                    return Ok(dest);
                }
            }
        }
    }

    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("Shim DLL not found. Searched: {:?}", candidates),
    ))
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let data = fs::read(path)?;
    let hash = Sha256::digest(&data);
    Ok(hex::encode(hash))
}
