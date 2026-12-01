//! Locate the RotMG Exalt install directory.
//!
//! Ports `client/src/native/ExaltFinder.ts` — same search order:
//!   1. Steam library folders (steamapps/libraryfolders.vdf)
//!   2. Default Steam path
//!   3. Standalone launcher (HKCU registry)
//!   4. Common fallback paths
//!
//! Returns the first directory that contains `RotMG Exalt.exe`.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

/// The game executable we look for inside each candidate directory.
const GAME_EXE: &str = "RotMG Exalt.exe";

/// Relative path under a Steam library to the RotMG app.
const STEAM_APP_SUBDIR: &str = "steamapps/common/RotMG Exalt";

/// Steam app-manifest file name used for a quick existence check.
const STEAM_MANIFEST: &str = "steamapps/appmanifest_200210.acf";

/// Find the RotMG Exalt install directory, trying each source in order.
pub fn find_exalt_dir() -> io::Result<PathBuf> {
    // 1. Steam library folders
    if let Some(dir) = find_via_steam_libraries() {
        return Ok(dir);
    }

    // 2. Default Steam install path
    if let Some(dir) = try_steam_default() {
        return Ok(dir);
    }

    // 3. Registry (standalone launcher)
    #[cfg(windows)]
    if let Some(dir) = find_via_registry() {
        return Ok(dir);
    }

    // 4. Common fallback paths
    if let Some(dir) = try_common_paths() {
        return Ok(dir);
    }

    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "Could not locate RotMG Exalt install directory",
    ))
}

/// Locate `RotMG Exalt Launcher.exe` so Launch Exalt opens the official launcher
/// instead of invoking `RotMG Exalt.exe` directly without auth arguments.
pub fn find_launcher_exe(game_dir: Option<&Path>) -> Option<PathBuf> {
    const LAUNCHER_EXE: &str = "RotMG Exalt Launcher.exe";
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Some(dir) = game_dir {
        candidates.push(dir.join(LAUNCHER_EXE));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join(LAUNCHER_EXE));
        }
    }
    if let Ok(pf) = env::var("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join("RotMG Exalt Launcher").join(LAUNCHER_EXE));
    }
    if let Ok(pf86) = env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join("RotMG Exalt Launcher").join(LAUNCHER_EXE));
    }
    if let Ok(la) = env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&la).join("Programs").join("RotMG Exalt Launcher").join(LAUNCHER_EXE));
        candidates.push(PathBuf::from(&la).join("RealmOfTheMadGod").join(LAUNCHER_EXE));
    }
    if let Ok(home) = env::var("USERPROFILE") {
        candidates.push(PathBuf::from(&home).join("Documents").join("RealmOfTheMadGod").join(LAUNCHER_EXE));
    }

    candidates.into_iter().find(|p| p.is_file())
}

/// Check whether a candidate directory contains the game executable.
fn is_valid_game_dir(dir: &Path) -> bool {
    dir.join(GAME_EXE).is_file()
}

// ── Steam library folders ──────────────────────────────────────────────────

fn find_via_steam_libraries() -> Option<PathBuf> {
    let steam_dir = default_steam_dir()?;
    let vdf = steam_dir.join("steamapps/libraryfolders.vdf");
    let content = fs::read_to_string(&vdf).ok()?;

    // Minimal VDF parser: extract "path" values.
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("\"path\"") {
            if let Some(path_str) = extract_vdf_value(trimmed) {
                let candidate = PathBuf::from(path_str).join(STEAM_APP_SUBDIR);
                if is_valid_game_dir(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn try_steam_default() -> Option<PathBuf> {
    let steam_dir = default_steam_dir()?;

    // Quick check: does the app manifest exist?
    if steam_dir.join(STEAM_MANIFEST).is_file() {
        let candidate = steam_dir.join(STEAM_APP_SUBDIR);
        if is_valid_game_dir(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn default_steam_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // C:\Program Files (x86)\Steam
        let pf86 = env::var("ProgramFiles(x86)").ok()?;
        let dir = PathBuf::from(pf86).join("Steam");
        if dir.is_dir() {
            return Some(dir);
        }
    }
    #[cfg(not(windows))]
    {
        // ~/.steam/steam or ~/.local/share/Steam
        if let Some(home) = env::var("HOME").ok() {
            let a = PathBuf::from(&home).join(".steam/steam");
            if a.is_dir() {
                return Some(a);
            }
            let b = PathBuf::from(&home).join(".local/share/Steam");
            if b.is_dir() {
                return Some(b);
            }
        }
    }
    None
}

// ── Registry (standalone launcher) ─────────────────────────────────────────

#[cfg(windows)]
fn find_via_registry() -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey(r"Software\DECA Live Operations GmbH\RotMGExalt")
        .ok()?;
    let install_dir: String = key.get_value("InstallLocation").ok()?;
    let dir = PathBuf::from(install_dir);
    if is_valid_game_dir(&dir) {
        Some(dir)
    } else {
        None
    }
}

// ── Common fallback paths ──────────────────────────────────────────────────

fn try_common_paths() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    // ROTMG_PATH env override
    if let Ok(p) = env::var("ROTMG_PATH") {
        if !p.is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }

    // AppData/Local — Deca launcher default
    if let Ok(la) = env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&la).join("RealmOfTheMadGod").join("Production"));
    }

    // Documents (legacy)
    if let Ok(home) = env::var("USERPROFILE") {
        candidates.push(
            PathBuf::from(&home)
                .join("Documents")
                .join("RealmOfTheMadGod")
                .join("Production"),
        );
    }

    // Fixed fallback paths
    for p in [
        r"C:\Program Files (x86)\Steam\steamapps\common\RotMG Exalt",
        r"C:\Program Files\Steam\steamapps\common\RotMG Exalt",
        r"D:\Steam\steamapps\common\RotMG Exalt",
        r"D:\SteamLibrary\steamapps\common\RotMG Exalt",
        r"E:\Steam\steamapps\common\RotMG Exalt",
        r"E:\SteamLibrary\steamapps\common\RotMG Exalt",
        r"C:\Program Files\RealmOfTheMadGod\Production",
        r"C:\Program Files (x86)\RealmOfTheMadGod\Production",
        r"C:\Games\RotMG Exalt",
    ] {
        candidates.push(PathBuf::from(p));
    }

    for dir in &candidates {
        if is_valid_game_dir(dir) {
            return Some(dir.clone());
        }
    }
    None
}

// ── Helpers ────────────────────────────────────────────────────────────────

/// Extract the value from a VDF line like `"path"  "C:\\Games\\Steam"`.
fn extract_vdf_value(line: &str) -> Option<String> {
    let mut parts = line.split('"');
    // Skip: empty, key, separator
    parts.next()?; // ""
    parts.next()?; // key
    parts.next()?; // separator
    let val = parts.next()?;
    Some(val.replace("\\\\", "\\"))
}
