//! GameHooker — install the winhttp.dll proxy shim into the game directory.
//!
//! Ports `client/src/hooker/GameHooker.ts`. The shim DLL redirects the game's
//! outbound connections through 127.0.0.1:2050 (our proxy), then loads the
//! real winhttp.dll from System32.
//!
//! The original winhttp.dll (if present) is backed up to winhttp_orig.dll.
//! SHA-256 comparison skips the copy when the installed shim is already current.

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
/// Looks for the prebuilt shim DLL next to the running executable under `data/`.
pub fn install_hook(game_dir: &Path) -> io::Result<()> {
    let shim_source = resolve_shim_source()?;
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

fn resolve_shim_source() -> io::Result<std::path::PathBuf> {
    let exe_dir = std::env::current_exe()
        .map(|p| p.parent().unwrap_or(Path::new(".")).to_path_buf())
        .unwrap_or_else(|_| std::path::PathBuf::from("."));

    let candidates = [
        exe_dir.join("data").join(SHIM_NAME),
        exe_dir.join("assets").join(SHIM_NAME),
        exe_dir.join(SHIM_NAME),
    ];

    for c in &candidates {
        if c.exists() {
            return Ok(c.clone());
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
