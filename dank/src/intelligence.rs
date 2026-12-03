//! Intelligence Layer — Config Cascade, Weighted Target/Loot Scorers & Ack-Confirmed Loot Gate
//!
//! Pure, deterministic decision math designed for 16ms / packet-cadence budgets.

use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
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

#[derive(Debug, Clone)]
pub struct EffectivePolicy {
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
    /// Resolve ordered cascade: Class -> WeaponArchetype -> Dungeon -> Map -> Manual -> Script.
    pub fn resolve(deltas: &[PolicyDelta]) -> Self {
        let mut out = Self::default();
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
            format!("Default (standoff={:.1}, switch={:.2})", self.dodge_standoff, self.w_switch)
        } else {
            format!("{} (standoff={:.1}, switch={:.2})", self.layers.join(" + "), self.dodge_standoff, self.w_switch)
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
    pub is_invulnerable: bool,
    pub counter_active: bool,
}

/// Unified weighted enemy scorer with hysteresis and invulnerability/counter gating.
pub fn score_target(t: &TargetCandidate, p: &EffectivePolicy) -> f32 {
    if t.is_invulnerable || t.counter_active {
        return f32::NEG_INFINITY;
    }
    let switch_penalty = if t.is_recent_target { 0.0 } else { p.w_switch };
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
    pub retries: u8,
}

/// Ack-confirmed serial LootOp gate preventing invalid-operation spam and race conditions.
#[derive(Debug, Default)]
pub struct LootTransactionGate {
    pub in_flight: Option<InFlightLootOp>,
    pub last_confirmed_ms: u64,
    demoted_bags_until_ms: HashMap<i32, u64>,
    bag_failures: HashMap<i32, u8>,
}

impl LootTransactionGate {
    pub fn can_admit(&mut self, bag_id: i32, now_ms: u64, rtt_ms: u64, escaping: bool) -> bool {
        if escaping {
            return false;
        }
        if let Some(&until) = self.demoted_bags_until_ms.get(&bag_id) {
            if now_ms < until {
                return false;
            }
            self.demoted_bags_until_ms.remove(&bag_id);
        }
        let timeout_ms = (rtt_ms * 2).max(250);
        if let Some(op) = &self.in_flight {
            if now_ms.saturating_sub(op.sent_at_ms) < timeout_ms {
                return false;
            }
            // Timed out — release lock and record failure toward k=2 demotion
            let timed_out_bag = op.bag_id;
            self.in_flight = None;
            let fails = self.bag_failures.entry(timed_out_bag).or_insert(0);
            *fails = fails.saturating_add(1);
            if *fails >= 2 {
                self.demoted_bags_until_ms.insert(timed_out_bag, now_ms + 5_000);
                self.bag_failures.remove(&timed_out_bag);
            }
            if timed_out_bag == bag_id && self.demoted_bags_until_ms.contains_key(&bag_id) {
                return false;
            }
        }
        let min_spacing = rtt_ms.clamp(80, 350);
        now_ms.saturating_sub(self.last_confirmed_ms) >= min_spacing
    }

    pub fn mark_sent(&mut self, bag_id: i32, bag_slot: i32, dest_slot: i32, now_ms: u64) {
        self.in_flight = Some(InFlightLootOp {
            bag_id,
            bag_slot,
            dest_slot,
            sent_at_ms: now_ms,
            retries: 0,
        });
    }

    pub fn confirm(&mut self, now_ms: u64) {
        if let Some(op) = self.in_flight.take() {
            self.bag_failures.remove(&op.bag_id);
        }
        self.last_confirmed_ms = now_ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_cascade_resolves_deltas_in_order() {
        let policy = EffectivePolicy::resolve(&[
            PolicyDelta { label: "Wizard".into(), dodge_standoff: Some(4.5), ..Default::default() },
            PolicyDelta { label: "O3".into(), w_tag: Some(2.5), ..Default::default() },
            PolicyDelta { label: "Script".into(), dodge_standoff: Some(5.2), ..Default::default() },
        ]);
        assert_eq!(policy.dodge_standoff, 5.2);
        assert_eq!(policy.w_tag, 2.5);
        assert!(policy.format_readout().contains("Wizard + O3 + Script"));
    }

    #[test]
    fn target_scorer_blocks_invuln_and_prefers_sticky_target() {
        let p = EffectivePolicy::default();
        let invuln = TargetCandidate {
            object_id: 1, threat: 5.0, loot_value: 5.0, tag_priority: 5.0, clearance: 1.0,
            dist_norm: 0.1, is_recent_target: true, is_invulnerable: true, counter_active: false,
        };
        assert_eq!(score_target(&invuln, &p), f32::NEG_INFINITY);

        let a = TargetCandidate {
            object_id: 2, threat: 1.0, loot_value: 0.0, tag_priority: 1.0, clearance: 1.0,
            dist_norm: 0.5, is_recent_target: true, is_invulnerable: false, counter_active: false,
        };
        let b = TargetCandidate { object_id: 3, is_recent_target: false, ..a.clone() };
        assert!(score_target(&a, &p) > score_target(&b, &p));
    }

    #[test]
    fn loot_gate_serializes_blocks_escape_and_demotes_after_two_timeouts() {
        let mut gate = LootTransactionGate::default();
        assert!(!gate.can_admit(10, 1000, 80, true)); // Escaping blocked
        assert!(gate.can_admit(10, 1000, 80, false));
        gate.mark_sent(10, 0, 4, 1000);
        // Concurrent op blocked while in_flight within timeout
        assert!(!gate.can_admit(10, 1050, 80, false));
        // Timeout #1 (>= 250ms) releases lock and allows retry #2
        assert!(gate.can_admit(10, 1300, 80, false));
        gate.mark_sent(10, 0, 4, 1300);
        // Timeout #2 demotes bag 10 for 5000ms
        assert!(!gate.can_admit(10, 1600, 80, false));
        // Other bag 11 is still allowed after spacing
        assert!(gate.can_admit(11, 1600, 80, false));
        gate.mark_sent(11, 0, 5, 1600);
        gate.confirm(1670);
        assert!(gate.in_flight.is_none());
    }
}
