//! Offline-learned statistics, deterministic runtime execution:
//! - Schema-versioned (v1) BehaviorEvent JSONL recorder (`behavior_corpus/`)
//! - Distilled `BehaviorProfile` distributions (`player_profiles/*.json`)
//! - Deterministic `SeededSampler` (SplitMix64) for reproducible human-like timing

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub const BEHAVIOR_SCHEMA_VERSION: u32 = 1;
pub static RECORD_BEHAVIOR: AtomicBool = AtomicBool::new(false);
pub static MOVE_SAMPLE_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BehaviorContext {
    pub map: String,
    pub class_name: String,
    pub hp: i32,
    pub max_hp: i32,
    pub mp: i32,
    pub max_mp: i32,
    pub committed_dmg: i32,
    pub effects: u32,
}

/// Schema-v1 behavior event.
/// `dt_ms` is milliseconds elapsed since the previous recorded event in the same session
/// (0 on the first event). Trigger events (`ENEMYSHOOT_NEAR`, `AOE_NEAR`, `PLAYERHIT_S2C`,
/// `DEBUFF_APPLIED`) carry `ts_ms` so offline distillers compute `action.ts_ms - trigger.ts_ms`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BehaviorEvent {
    pub schema_version: u32,
    pub ts_ms: u64,
    pub dt_ms: u64,
    pub action: String,
    pub detail: String,
    pub ctx: BehaviorContext,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PercentilePair {
    pub p50: f32,
    pub p95: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BehaviorProfile {
    pub profile_id: String,
    pub schema_version: u32,
    pub reaction_ms: PercentilePair,
    pub eat_hp_pct: PercentilePair,
    pub nexus_hp_pct: PercentilePair,
    pub ability_cadence_ms: PercentilePair,
    pub path_wobble_sigma: f32,
    pub jit_floor_active_dodge_ms: f32,
    pub jit_floor_immobile_ms: f32,
}

impl Default for BehaviorProfile {
    fn default() -> Self {
        Self {
            profile_id: "careful_default_v1".to_string(),
            schema_version: BEHAVIOR_SCHEMA_VERSION,
            reaction_ms: PercentilePair { p50: 145.0, p95: 260.0 },
            eat_hp_pct: PercentilePair { p50: 42.0, p95: 55.0 },
            nexus_hp_pct: PercentilePair { p50: 28.0, p95: 35.0 },
            ability_cadence_ms: PercentilePair { p50: 950.0, p95: 1400.0 },
            path_wobble_sigma: 0.08,
            jit_floor_active_dodge_ms: 95.0,
            jit_floor_immobile_ms: 160.0,
        }
    }
}

/// Deterministic PRNG (SplitMix64) so human-like jitter/reaction draws are 100% reproducible in replay tests.
#[derive(Debug, Clone)]
pub struct SeededSampler {
    state: u64,
}

impl SeededSampler {
    pub fn new(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32)
    }

    /// Sample deterministically between p50 and p95 (clamped) using a triangular-like draw.
    pub fn sample_percentile_range(&mut self, pair: &PercentilePair) -> f32 {
        let u = (self.next_f32() + self.next_f32()) * 0.5;
        let lo = pair.p50.min(pair.p95);
        let hi = pair.p50.max(pair.p95);
        lo + u * (hi - lo)
    }

    pub fn jit_floor_ms(&self, profile: &BehaviorProfile, dodge_active: bool, immobilized: bool) -> f32 {
        if !dodge_active || immobilized {
            profile.jit_floor_immobile_ms
        } else {
            profile.jit_floor_active_dodge_ms
        }
    }
}

static CORPUS_WRITER: Mutex<Option<std::io::BufWriter<std::fs::File>>> = Mutex::new(None);
static LAST_EVENT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn record_event(action: &str, detail: &str, ctx: BehaviorContext) {
    if !RECORD_BEHAVIOR.load(Ordering::Relaxed) {
        return;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = LAST_EVENT_MS.swap(now_ms, Ordering::Relaxed);
    let dt_ms = if prev == 0 { 0 } else { now_ms.saturating_sub(prev) };

    let ev = BehaviorEvent {
        schema_version: BEHAVIOR_SCHEMA_VERSION,
        ts_ms: now_ms,
        dt_ms,
        action: action.to_string(),
        detail: detail.to_string(),
        ctx,
    };

    let Ok(line) = serde_json::to_string(&ev) else { return };
    let mut guard = CORPUS_WRITER.lock().unwrap();
    if guard.is_none() {
        if let Some(dir) = crate::logger::dankrealm_dir() {
            let corpus_dir = dir.join("behavior_corpus");
            let _ = std::fs::create_dir_all(&corpus_dir);
            let path = corpus_dir.join(format!("session_{now_ms}.jsonl"));
            if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                *guard = Some(std::io::BufWriter::new(f));
            }
        }
    }
    if let Some(w) = guard.as_mut() {
        let _ = writeln!(w, "{line}");
    }
}

pub fn flush_corpus() {
    let mut guard = CORPUS_WRITER.lock().unwrap();
    if let Some(w) = guard.as_mut() {
        let _ = w.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_sampler_is_deterministic() {
        let profile = BehaviorProfile::default();
        let mut a = SeededSampler::new(0xDA4C_2026);
        let mut b = SeededSampler::new(0xDA4C_2026);
        for _ in 0..16 {
            assert_eq!(a.sample_percentile_range(&profile.reaction_ms), b.sample_percentile_range(&profile.reaction_ms));
            assert_eq!(a.sample_percentile_range(&profile.eat_hp_pct), b.sample_percentile_range(&profile.eat_hp_pct));
        }
    }

    #[test]
    fn behavior_event_serializes_with_schema_version() {
        let ev = BehaviorEvent {
            schema_version: BEHAVIOR_SCHEMA_VERSION,
            ts_ms: 1_700_000_000_000,
            dt_ms: 120,
            action: "USEITEM".to_string(),
            detail: "slot=1000000".to_string(),
            ctx: BehaviorContext {
                map: "Oryx's Sanctuary".to_string(),
                class_name: "Wizard".to_string(),
                hp: 420,
                max_hp: 750,
                mp: 200,
                max_mp: 385,
                committed_dmg: 180,
                effects: 0,
            },
        };
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"schemaVersion\":1"));
        assert!(json.contains("\"action\":\"USEITEM\""));
    }
}
