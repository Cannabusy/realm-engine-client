//! Intelligence Layer — Config Cascade, Weighted Target/Loot Scorers & Ack-Confirmed Loot Gate
//!
//! Pure, deterministic decision math designed for 16ms / packet-cadence budgets.

#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

pub const LOOT_SPACING_FLOOR_MS: u64 = 80;
pub const LOOT_SPACING_CEIL_MS: u64 = 350;
pub const LOOT_RTT_FALLBACK_MS: u64 = 100;

static POLICY_GENERATION: AtomicU64 = AtomicU64::new(1);

pub fn current_policy_generation() -> u64 {
    POLICY_GENERATION.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PolicyDelta {
    pub label: String,
    pub w_danger: Option<f32>,
    pub w_value: Option<f32>,
    pub w_tag: Option<f32>,
    pub w_clear: Option<f32>,
    pub w_dist: Option<f32>,
    pub w_switch: Option<f32>,
    pub dodge_standoff: Option<f32>,
    pub loot_margin_pct: Option<f32>,
    pub loot_threat_weight: Option<f32>,
}

pub fn parse_policy_delta(raw: &str) -> Result<PolicyDelta, String> {
    let delta: PolicyDelta = serde_json::from_str(raw).map_err(|e| format!("Invalid PolicyDelta: {e}"))?;
    if delta.label.trim().is_empty() {
        return Err("PolicyDelta.label must not be empty".to_string());
    }
    Ok(delta)
}

#[derive(Debug, Clone)]
pub struct EffectivePolicy {
    pub generation: u64,
    pub layers: Vec<String>,
    pub w_danger: f32,
    pub w_value: f32,
    pub w_tag: f32,
    pub w_clear: f32,
    pub w_dist: f32,
    pub w_switch: f32,
    pub dodge_standoff: f32,
    pub loot_margin_pct: f32,
    pub loot_threat_weight: f32,
}

impl Default for EffectivePolicy {
    fn default() -> Self {
        Self {
            generation: current_policy_generation(),
            layers: Vec::new(),
            w_danger: 1.0,
            w_value: 1.0,
            w_tag: 1.5,
            w_clear: 0.5,
            w_dist: 1.0,
            w_switch: 0.35,
            dodge_standoff: 3.5,
            loot_margin_pct: 0.20,
            loot_threat_weight: 1.0,
        }
    }
}

impl EffectivePolicy {
    /// Resolve ordered cascade: Class -> WeaponArchetype -> Dungeon -> BossPhase -> Map -> Manual -> Script.
    pub fn resolve(deltas: &[PolicyDelta]) -> Self {
        let gen = POLICY_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        let mut out = Self {
            generation: gen,
            ..Self::default()
        };
        for d in deltas {
            if !d.label.is_empty() {
                out.layers.push(d.label.clone());
            }
            if let Some(v) = d.w_danger { out.w_danger = v; }
            if let Some(v) = d.w_value { out.w_value = v; }
            if let Some(v) = d.w_tag { out.w_tag = v; }
            if let Some(v) = d.w_clear { out.w_clear = v; }
            if let Some(v) = d.w_dist { out.w_dist = v; }
            if let Some(v) = d.w_switch { out.w_switch = v; }
            if let Some(v) = d.dodge_standoff { out.dodge_standoff = v; }
            if let Some(v) = d.loot_margin_pct { out.loot_margin_pct = v; }
            if let Some(v) = d.loot_threat_weight { out.loot_threat_weight = v; }
        }
        out
    }

    pub fn format_readout(&self) -> String {
        if self.layers.is_empty() {
            format!("Default (g{} | standoff={:.1}, switch={:.2})", self.generation, self.dodge_standoff, self.w_switch)
        } else {
            format!("{} (g{} | standoff={:.1}, switch={:.2})", self.layers.join(" + "), self.generation, self.dodge_standoff, self.w_switch)
        }
    }
}

#[derive(Debug, Clone)]
pub struct TargetCandidate {
    pub object_id: i32,
    pub threat: f32,
    pub loot_value: f32,
    pub tag_priority: f32,
    pub clearance: f32,
    pub dist_norm: f32,
    pub is_recent_target: bool,
    pub recent_target_alive: bool,
    pub is_invulnerable: bool,
    pub counter_active: bool,
}

/// Unified weighted enemy scorer with hysteresis (reset when recent target dies) and invuln/counter gating.
pub fn score_target(t: &TargetCandidate, p: &EffectivePolicy) -> f32 {
    if t.is_invulnerable || t.counter_active {
        return f32::NEG_INFINITY;
    }
    let switch_penalty = if t.is_recent_target || !t.recent_target_alive { 0.0 } else { p.w_switch };
    p.w_danger * t.threat
        + p.w_value * t.loot_value
        + p.w_tag * t.tag_priority
        + p.w_clear * t.clearance
        - p.w_dist * t.dist_norm
        - switch_penalty
}

#[derive(Debug, Clone)]
pub struct BagCandidate {
    pub bag_id: i32,
    pub total_value: f32,
    pub needed_pots: f32,
    pub wishlist_hits: f32,
    pub rarity_tier: f32,
    pub dist_norm: f32,
    pub threat_at_pos: f32,
    pub age_sec: f32,
    pub contested_players: f32,
}

/// Unified weighted bag scorer integrating value, needed pots, wishlists, threat, and staleness.
pub fn score_bag(b: &BagCandidate, p: &EffectivePolicy) -> f32 {
    b.total_value
        + b.needed_pots * 1.5
        + b.wishlist_hits * 4.0
        + b.rarity_tier * 2.0
        - b.dist_norm
        - p.loot_threat_weight * b.threat_at_pos
        - 0.15 * b.age_sec
        - 0.8 * b.contested_players
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlightLootOp {
    pub bag_id: i32,
    pub bag_slot: i32,
    pub dest_slot: i32,
    pub sent_at_ms: u64,
}

/// Capability token returned by `LootTransactionGate::admit_slot_op` so inventory emitters
/// cannot bypass admission control & slot locking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateTicket {
    pub target_id: i32,
    pub src_slot: i32,
    pub dst_slot: i32,
}

/// Ack-confirmed serial inventory/loot gate preventing invalid-operation spam and cross-consumer races.
#[derive(Debug, Default)]
pub struct LootTransactionGate {
    pub in_flight: Option<InFlightLootOp>,
    pub locked_slots: HashSet<i32>,
    pub last_confirmed_ms: u64,
    demoted_targets_until_ms: HashMap<i32, u64>,
    target_failures: HashMap<i32, u8>,
}

impl LootTransactionGate {
    /// Jittered spacing: `clamp(rtt_ms, 80, 350)` modulated by ±20% (`jitter_u01` in `[0, 1)`).
    pub fn effective_spacing_ms(rtt_ms: u64, jitter_u01: f32) -> u64 {
        let base = rtt_ms.clamp(LOOT_SPACING_FLOOR_MS, LOOT_SPACING_CEIL_MS) as f32;
        let factor = 0.80 + 0.40 * jitter_u01.clamp(0.0, 1.0);
        (base * factor).round().max(LOOT_SPACING_FLOOR_MS as f32) as u64
    }

    pub fn admit_slot_op(
        &mut self,
        target_id: i32,
        src_slot: i32,
        dst_slot: i32,
        now_ms: u64,
        rtt_ms: u64,
        escaping: bool,
        jitter_u01: f32,
    ) -> Option<GateTicket> {
        if escaping {
            return None;
        }
        if let Some(&until) = self.demoted_targets_until_ms.get(&target_id) {
            if now_ms < until {
                return None;
            }
            self.demoted_targets_until_ms.remove(&target_id);
        }
        let timeout_ms = (rtt_ms * 2).max(250);
        if let Some(op) = &self.in_flight {
            if now_ms.saturating_sub(op.sent_at_ms) < timeout_ms {
                return None;
            }
            let timed_out_id = op.bag_id;
            self.in_flight = None;
            self.locked_slots.clear();
            let fails = self.target_failures.entry(timed_out_id).or_insert(0);
            *fails = fails.saturating_add(1);
            if *fails >= 2 {
                self.demoted_targets_until_ms.insert(timed_out_id, now_ms + 5_000);
                self.target_failures.remove(&timed_out_id);
            }
            if timed_out_id == target_id && self.demoted_targets_until_ms.contains_key(&target_id) {
                return None;
            }
        }
        if self.locked_slots.contains(&src_slot) || self.locked_slots.contains(&dst_slot) {
            return None;
        }
        let spacing = Self::effective_spacing_ms(rtt_ms, jitter_u01);
        if now_ms.saturating_sub(self.last_confirmed_ms) < spacing {
            return None;
        }
        self.in_flight = Some(InFlightLootOp {
            bag_id: target_id,
            bag_slot: src_slot,
            dest_slot: dst_slot,
            sent_at_ms: now_ms,
        });
        self.locked_slots.insert(src_slot);
        self.locked_slots.insert(dst_slot);
        Some(GateTicket { target_id, src_slot, dst_slot })
    }

    pub fn confirm(&mut self, now_ms: u64) {
        if let Some(op) = self.in_flight.take() {
            self.target_failures.remove(&op.bag_id);
        }
        self.locked_slots.clear();
        self.last_confirmed_ms = now_ms;
    }
}

/// Δ1 Auto-Equip BIS evaluator: compares equipped vs dropped item tier with HP-ring preference.
pub fn is_bis_upgrade(
    equipped_tier: Option<i32>,
    dropped_tier: i32,
    is_ring: bool,
    equipped_is_hp: bool,
    dropped_is_hp: bool,
    prefer_hp_ring: bool,
) -> bool {
    if is_ring && prefer_hp_ring {
        if dropped_is_hp && !equipped_is_hp {
            return true;
        }
        if !dropped_is_hp && equipped_is_hp {
            return false;
        }
    }
    match equipped_tier {
        None => true,
        Some(cur) => dropped_tier > cur,
    }
}

/// Humanized aim offset proportional to distance (avoids laser-perfect snap-aim signatures).
pub fn humanized_aim_offset(dist_tiles: f32, u01_a: f32, u01_b: f32) -> (f32, f32) {
    let spread = (dist_tiles.clamp(1.0, 12.0) * 0.025).min(0.30);
    let dx = ((u01_a + u01_b) - 1.0) * spread;
    let dy = ((u01_a - u01_b)) * spread;
    (dx, dy)
}

/// Pet-heal EMA net damage helper: subtracts bounded pet heal over `dt_s` without double-counting.
pub fn net_predicted_damage_with_pet_heal(incoming_dmg: i32, pet_hps_ema: f32, dt_s: f32) -> i32 {
    if incoming_dmg <= 0 {
        return 0;
    }
    let pet_heal = (pet_hps_ema.clamp(0.0, 150.0) * dt_s.clamp(0.0, 0.5)).round() as i32;
    (incoming_dmg - pet_heal).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_cascade_resolves_deltas_in_order_and_bumps_generation() {
        let g0 = current_policy_generation();
        let policy = EffectivePolicy::resolve(&[
            PolicyDelta { label: "Wizard".into(), dodge_standoff: Some(4.5), ..Default::default() },
            PolicyDelta { label: "BossPhase(O3)".into(), w_tag: Some(2.5), ..Default::default() },
            PolicyDelta { label: "Script".into(), dodge_standoff: Some(5.2), ..Default::default() },
        ]);
        assert!(policy.generation > g0);
        assert_eq!(policy.dodge_standoff, 5.2);
        assert_eq!(policy.w_tag, 2.5);
        assert!(policy.format_readout().contains("Wizard + BossPhase(O3) + Script"));
    }

    #[test]
    fn policy_delta_rejects_malformed_json() {
        assert!(parse_policy_delta(r#"{"label":"","wDanger":1.0}"#).is_err());
        assert!(parse_policy_delta(r#"{"label":"O3","unknownField":42}"#).is_err());
        assert!(parse_policy_delta(r#"{"label":"O3","wTag":2.0}"#).is_ok());
    }

    #[test]
    fn target_scorer_blocks_invuln_and_resets_hysteresis_on_death() {
        let p = EffectivePolicy::default();
        let invuln = TargetCandidate {
            object_id: 1, threat: 5.0, loot_value: 5.0, tag_priority: 5.0, clearance: 1.0,
            dist_norm: 0.1, is_recent_target: true, recent_target_alive: true, is_invulnerable: true, counter_active: false,
        };
        assert_eq!(score_target(&invuln, &p), f32::NEG_INFINITY);

        let sticky = TargetCandidate {
            object_id: 2, threat: 1.0, loot_value: 0.0, tag_priority: 1.0, clearance: 1.0,
            dist_norm: 0.5, is_recent_target: true, recent_target_alive: true, is_invulnerable: false, counter_active: false,
        };
        let other_while_alive = TargetCandidate { object_id: 3, is_recent_target: false, ..sticky.clone() };
        assert!(score_target(&sticky, &p) > score_target(&other_while_alive, &p));

        // Once recent target dies, switch penalty resets immediately
        let other_after_death = TargetCandidate { recent_target_alive: false, ..other_while_alive };
        assert_eq!(score_target(&sticky, &p), score_target(&other_after_death, &p));
    }

    #[test]
    fn gate_blocks_cross_consumer_shared_slot_and_demotes_independently() {
        let mut gate = LootTransactionGate::default();
        assert!(gate.admit_slot_op(10, 0, 1_000_000, 1000, 80, true, 0.5).is_none()); // Escaping blocked
        let t1 = gate.admit_slot_op(10, 0, 1_000_000, 1000, 80, false, 0.5);
        assert!(t1.is_some());
        // Cross-consumer (e.g. Auto-Eat on quickslot 1_000_000) blocked while locked
        assert!(gate.admit_slot_op(99, 1_000_000, 1_000_000, 1020, 80, false, 0.5).is_none());
        // Timeout #1 (>= 250ms) -> retry #2
        assert!(gate.admit_slot_op(10, 0, 1_000_000, 1300, 80, false, 0.5).is_some());
        // Timeout #2 -> bag 10 demoted for 5000ms, but unrelated bag 11 is NOT blocked
        assert!(gate.admit_slot_op(10, 0, 1_000_000, 1600, 80, false, 0.5).is_none());
        let t2 = gate.admit_slot_op(11, 0, 5, 1600, 80, false, 0.5);
        assert!(t2.is_some());
        gate.confirm(1670);
        assert!(gate.in_flight.is_none());
        assert!(gate.locked_slots.is_empty());
    }

    #[test]
    fn bis_upgrade_prefers_hp_ring_and_higher_tiers() {
        assert!(is_bis_upgrade(Some(5), 6, false, false, false, true));
        assert!(!is_bis_upgrade(Some(6), 5, false, false, false, true));
        // Prefer HP ring even if non-HP ring is higher tier
        assert!(is_bis_upgrade(Some(6), 4, true, false, true, true));
        assert!(!is_bis_upgrade(Some(4), 6, true, true, false, true));
    }

    #[test]
    fn humanized_aim_is_bounded_and_pet_heal_never_double_counts() {
        let (dx, dy) = humanized_aim_offset(10.0, 0.9, 0.2);
        assert!(dx.abs() <= 0.30 && dy.abs() <= 0.30);
        assert_eq!(net_predicted_damage_with_pet_heal(200, 80.0, 0.25), 180);
        assert_eq!(net_predicted_damage_with_pet_heal(10, 100.0, 0.5), 0);
    }
}
