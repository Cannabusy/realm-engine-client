//! Metadata resolver — runtime IL2CPP metadata resolution.
//!
//! Stub for Phase 1 integration. Hashes GameAssembly.dll for version detection,
//! manages the beebyte-map.json cache, and provides the foundation for future
//! ReadProcessMemory-based metadata capture in Rust.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Cached metadata for a specific game version.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ResolvedMetadata {
    pub game_hash: String,
    pub beebyte_map: HashMap<String, String>,
    pub type_count: usize,
    pub method_count: usize,
}

/// Get the app data directory for cached metadata.
pub fn cache_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .or_else(|_| std::env::var("USERPROFILE").map(|h| format!("{h}\\AppData\\Local")))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("DankRealm").join("il2cpp-meta")
}

/// Hash GameAssembly.dll for version fingerprinting.
pub fn hash_game_assembly(game_dir: &Path) -> io::Result<String> {
    let dll_path = game_dir.join("GameAssembly.dll");
    if !dll_path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "GameAssembly.dll not found",
        ));
    }
    let data = fs::read(&dll_path)?;
    let hash = Sha256::digest(&data);
    Ok(hex::encode(hash))
}

/// Load the BeeByte map from the cache directory.
pub fn load_beebyte_map(game_hash: &str) -> io::Result<HashMap<String, String>> {
    let path = cache_dir().join(format!("{game_hash}.beebyte.json"));
    if !path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No cached BeeByte map for this version",
        ));
    }
    let data = fs::read_to_string(&path)?;
    let map: HashMap<String, String> = serde_json::from_str(&data)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(map)
}

/// Save the BeeByte map to the cache directory.
pub fn save_beebyte_map(game_hash: &str, map: &HashMap<String, String>) -> io::Result<()> {
    let dir = cache_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{game_hash}.beebyte.json"));
    let json = serde_json::to_string_pretty(map)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
    fs::write(&path, json)?;
    Ok(())
}

/// Check whether we have a cached resolution for the current game version.
#[allow(dead_code)]
pub fn is_cached(game_dir: &Path) -> bool {
    if let Ok(hash) = hash_game_assembly(game_dir) {
        load_beebyte_map(&hash).is_ok()
    } else {
        false
    }
}

/// Resolve metadata for the given game directory.
/// Currently loads from cache only — runtime capture will be added in Phase 1.
#[allow(dead_code)]
pub fn resolve(game_dir: &Path) -> io::Result<ResolvedMetadata> {
    let game_hash = hash_game_assembly(game_dir)?;
    let beebyte_map = load_beebyte_map(&game_hash)?;

    Ok(ResolvedMetadata {
        type_count: beebyte_map.len(),
        method_count: 0, // Will be populated by runtime capture
        game_hash,
        beebyte_map,
    })
}
