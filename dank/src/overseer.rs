//! Overseer Autopilot Supervisor & Flight Recorder
//!
//! Coordinates unattended operation across REST -> IDLE -> FARM -> LOOT -> VAULT -> MULE -> RECONNECT,
//! enforces 3-strike circuit breakers -> SafeMode, and maintains a 60s rolling FlightRecorder ring.

#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const FLIGHT_SCHEMA_VERSION: u32 = 1;
pub const MAX_STRIKES_BEFORE_SAFE_MODE: u32 = 3;

static RUN_ID_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OverseerPhase {
    Rest,
    Idle,
    Farm,
    Loot,
    Vault,
    Mule,
    Reconnect,
    SafeMode,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CircuitBreakers {
    pub deaths: u32,
    pub rtt_spikes: u32,
    pub packet_errors: u32,
    pub unresolved_classes: u32,
    pub vault_desyncs: u32,
}

impl CircuitBreakers {
    pub fn max_strikes(&self) -> u32 {
        self.deaths
            .max(self.rtt_spikes)
            .max(self.packet_errors)
            .max(self.unresolved_classes)
            .max(self.vault_desyncs)
    }

    pub fn tripped(&self) -> bool {
        self.max_strikes() >= MAX_STRIKES_BEFORE_SAFE_MODE
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightEvent {
    pub run_id: u64,
    pub tick_id: i32,
    pub ts_ms: u64,
    pub phase: OverseerPhase,
    pub subsystem: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverseerCheckpoint {
    pub schema_version: u32,
    pub run_id: u64,
    pub phase: OverseerPhase,
    pub breakers: CircuitBreakers,
    pub session_pnl_life_eq: f32,
    pub kill_switch_active: bool,
    pub updated_at_ms: u64,
}

#[derive(Debug)]
pub struct OverseerState {
    pub run_id: u64,
    pub phase: OverseerPhase,
    pub breakers: CircuitBreakers,
    pub session_pnl_life_eq: f32,
    pub kill_switch_active: bool,
    pub flight_ring: VecDeque<FlightEvent>,
}

impl Default for OverseerState {
    fn default() -> Self {
        Self {
            run_id: RUN_ID_SEQ.fetch_add(1, Ordering::Relaxed),
            phase: OverseerPhase::Idle,
            breakers: CircuitBreakers::default(),
            session_pnl_life_eq: 0.0,
            kill_switch_active: false,
            flight_ring: VecDeque::with_capacity(256),
        }
    }
}

impl OverseerState {
    pub fn record_flight(&mut self, tick_id: i32, ts_ms: u64, subsystem: &str, message: &str) {
        while let Some(front) = self.flight_ring.front() {
            if ts_ms.saturating_sub(front.ts_ms) > 60_000 || self.flight_ring.len() >= 256 {
                self.flight_ring.pop_front();
            } else {
                break;
            }
        }
        self.flight_ring.push_back(FlightEvent {
            run_id: self.run_id,
            tick_id,
            ts_ms,
            phase: self.phase,
            subsystem: subsystem.to_string(),
            message: message.to_string(),
        });
    }

    pub fn record_strike(&mut self, kind: &str, tick_id: i32, ts_ms: u64) -> bool {
        match kind {
            "death" => self.breakers.deaths += 1,
            "rtt_spike" => self.breakers.rtt_spikes += 1,
            "packet_error" => self.breakers.packet_errors += 1,
            "unresolved_class" => self.breakers.unresolved_classes += 1,
            "vault_desync" => self.breakers.vault_desyncs += 1,
            _ => {}
        }
        self.record_flight(tick_id, ts_ms, "overseer", &format!("strike:{kind}"));
        if self.breakers.tripped() {
            self.phase = OverseerPhase::SafeMode;
            self.kill_switch_active = true;
            self.record_flight(tick_id, ts_ms, "overseer", "TRIPWIRE -> SafeMode");
            return true;
        }
        false
    }

    pub fn activate_kill_switch(&mut self, ts_ms: u64) {
        self.phase = OverseerPhase::SafeMode;
        self.kill_switch_active = true;
        self.record_flight(0, ts_ms, "kill_switch", "Manual/Global kill switch activated");
    }

    pub fn checkpoint(&self, ts_ms: u64) -> OverseerCheckpoint {
        OverseerCheckpoint {
            schema_version: FLIGHT_SCHEMA_VERSION,
            run_id: self.run_id,
            phase: self.phase,
            breakers: self.breakers.clone(),
            session_pnl_life_eq: self.session_pnl_life_eq,
            kill_switch_active: self.kill_switch_active,
            updated_at_ms: ts_ms,
        }
    }
}

static OVERSEER: Mutex<Option<OverseerState>> = Mutex::new(None);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn with_overseer<R>(f: impl FnOnce(&mut OverseerState) -> R) -> R {
    let mut guard = OVERSEER.lock().unwrap();
    let st = guard.get_or_insert_with(OverseerState::default);
    f(st)
}

pub fn record_flight(tick_id: i32, subsystem: &str, message: &str) {
    let ts = now_ms();
    with_overseer(|st| st.record_flight(tick_id, ts, subsystem, message));
}

pub fn add_session_pnl(life_eq: f32) {
    if life_eq > 0.0 && life_eq.is_finite() {
        with_overseer(|st| st.session_pnl_life_eq += life_eq);
    }
}

pub fn snapshot_checkpoint() -> OverseerCheckpoint {
    let ts = now_ms();
    with_overseer(|st| st.checkpoint(ts))
}

pub fn snapshot_flight_slice() -> Vec<FlightEvent> {
    with_overseer(|st| st.flight_ring.iter().cloned().collect())
}

pub fn save_checkpoint_disk() {
    let Some(dir) = crate::logger::dankrealm_dir() else { return };
    let cp = snapshot_checkpoint();
    if let Ok(json) = serde_json::to_vec_pretty(&cp) {
        let _ = crate::write_atomic(&dir.join("flight_state.json"), &json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_strikes_trips_safe_mode() {
        let mut st = OverseerState::default();
        assert!(!st.record_strike("vault_desync", 1, 1000));
        assert!(!st.record_strike("vault_desync", 2, 2000));
        assert_eq!(st.phase, OverseerPhase::Idle);
        assert!(st.record_strike("vault_desync", 3, 3000));
        assert_eq!(st.phase, OverseerPhase::SafeMode);
        assert!(st.kill_switch_active);
    }

    #[test]
    fn flight_ring_prunes_events_older_than_60s() {
        let mut st = OverseerState::default();
        st.record_flight(1, 10_000, "loot", "old");
        st.record_flight(2, 75_000, "loot", "fresh");
        assert_eq!(st.flight_ring.len(), 1);
        assert_eq!(st.flight_ring[0].message, "fresh");
    }
}
