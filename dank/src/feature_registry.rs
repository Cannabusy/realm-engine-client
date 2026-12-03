//! Canonical FeatureRegistry — single typed, versioned schema & priority resolver
//! for DankRealm features across Proxy, DLL, UI, and @dankrealm/sdk.

#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FeatureLayer {
    Proxy,
    Dll,
    Hybrid,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ExperienceTier {
    Guided,
    Standard,
    Expert,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum WriteOwner {
    Default = 0,
    Profile = 1,
    Manual = 2,
    Script = 3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureSchemaEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub layer: FeatureLayer,
    pub tier: ExperienceTier,
    pub default_enabled: bool,
    pub description: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureRegistrySnapshot {
    pub schema_version: u32,
    pub entries: Vec<FeatureSchemaEntry>,
}

pub fn canonical_registry() -> Vec<FeatureSchemaEntry> {
    use ExperienceTier::*;
    use FeatureLayer::*;
    vec![
        FeatureSchemaEntry { id: "auto-aim", name: "Auto Aim", category: "Combat", layer: Dll, tier: Guided, default_enabled: true, description: "Automatically aims at enemies using your weapon." },
        FeatureSchemaEntry { id: "auto-shoot", name: "Auto Shoot", category: "Combat", layer: Dll, tier: Guided, default_enabled: true, description: "Automatically fires your weapon while a valid target is acquired." },
        FeatureSchemaEntry { id: "auto-dodge", name: "Auto Dodge", category: "Combat", layer: Dll, tier: Guided, default_enabled: false, description: "Automatically dodges incoming projectiles (Unified recommended)." },
        FeatureSchemaEntry { id: "auto-ability", name: "Auto Ability", category: "Combat", layer: Hybrid, tier: Standard, default_enabled: false, description: "Automatically uses your ability with class-specific rules." },
        FeatureSchemaEntry { id: "auto-nexus", name: "Auto Nexus", category: "Defense", layer: Hybrid, tier: Guided, default_enabled: true, description: "Returns to nexus at low HP with burst detection." },
        FeatureSchemaEntry { id: "hitless", name: "Hitless", category: "Defense", layer: Proxy, tier: Expert, default_enabled: false, description: "Drops outbound bullet hit packets (AoE still applies)." },
        FeatureSchemaEntry { id: "auto-eat", name: "Auto Eat", category: "Defense", layer: Proxy, tier: Guided, default_enabled: true, description: "Consumes HP/MP potions with Conditional JIT burst guard." },
        FeatureSchemaEntry { id: "anti-debuffs", name: "Anti-Debuffs", category: "Defense", layer: Proxy, tier: Guided, default_enabled: true, description: "Clears debuff effect bits." },
        FeatureSchemaEntry { id: "auto-loot", name: "Auto Loot", category: "Utility", layer: Proxy, tier: Guided, default_enabled: false, description: "Priority-ranked bag & stat-pot looting with rescue swap." },
        FeatureSchemaEntry { id: "portal-tools", name: "Portal Tools", category: "Utility", layer: Proxy, tier: Standard, default_enabled: false, description: "Big portal scaling, despawn timers, and rare portal auto-call." },
        FeatureSchemaEntry { id: "dungeon-tp", name: "Dungeon TP", category: "Utility", layer: Proxy, tier: Standard, default_enabled: false, description: "Automatically teleport to matching dungeon callouts." },
        FeatureSchemaEntry { id: "auto-recon", name: "Auto Recon", category: "Utility", layer: Proxy, tier: Standard, default_enabled: false, description: "Automatically rejoin your last dungeon after Auto-Nexus." },
        FeatureSchemaEntry { id: "trade-guard", name: "Trade Guard", category: "Utility", layer: Proxy, tier: Standard, default_enabled: true, description: "1.5s confirm cooldown on partner trade offer changes." },
        FeatureSchemaEntry { id: "chat-filter", name: "Chat Filter", category: "Utility", layer: Proxy, tier: Standard, default_enabled: true, description: "Filter spam/ads from server TEXT packets." },
        FeatureSchemaEntry { id: "anti-afk", name: "Anti-AFK", category: "Utility", layer: Proxy, tier: Standard, default_enabled: false, description: "Nudges your character slightly when idle." },
        FeatureSchemaEntry { id: "collider", name: "Collider", category: "Movement", layer: Dll, tier: Expert, default_enabled: false, description: "Shrink collision radius for tighter dodge movement." },
        FeatureSchemaEntry { id: "noclip", name: "Wall NoClip", category: "Movement", layer: Dll, tier: Expert, default_enabled: false, description: "Walk through rendered walls with 16s grace window." },
        FeatureSchemaEntry { id: "speed-hack", name: "Speed / Slow", category: "Movement", layer: Dll, tier: Standard, default_enabled: false, description: "Scale movement speed or hold Shift to slow-walk." },
        FeatureSchemaEntry { id: "safe-walk", name: "Safe Walk", category: "Movement", layer: Dll, tier: Standard, default_enabled: false, description: "Treat damaging ground hazards as impassable." },
        FeatureSchemaEntry { id: "follow", name: "Auto Follow", category: "Movement", layer: Hybrid, tier: Standard, default_enabled: false, description: "Follow a named player with optional crowd fallback." },
        FeatureSchemaEntry { id: "teleport", name: "Teleport", category: "Movement", layer: Proxy, tier: Standard, default_enabled: true, description: "Safe /tp, /tp!, and /pq with HP & fame-bonus guards." },
        FeatureSchemaEntry { id: "camera-controls", name: "Camera", category: "Visual", layer: Dll, tier: Standard, default_enabled: false, description: "Lock camera zoom, angle, and centering." },
        FeatureSchemaEntry { id: "fps-setter", name: "FPS Cap", category: "Visual", layer: Dll, tier: Standard, default_enabled: false, description: "Override game target framerate." },
        FeatureSchemaEntry { id: "glow", name: "Glow", category: "Visual", layer: Proxy, tier: Standard, default_enabled: false, description: "Custom player glow color." },
        FeatureSchemaEntry { id: "big-loot-bags", name: "Big Bags", category: "Visual", layer: Proxy, tier: Standard, default_enabled: false, description: "Scale loot bag sprites by tier." },
        FeatureSchemaEntry { id: "endgame-callouts", name: "Callouts", category: "Visual", layer: Dll, tier: Standard, default_enabled: false, description: "Highlight Sanctuary Monuments, Counters, and Gemsbok." },
        FeatureSchemaEntry { id: "aoe-danger", name: "AoE Danger", category: "Visual", layer: Dll, tier: Standard, default_enabled: false, description: "Highlight damaging tiles and AoE blast zones." },
        FeatureSchemaEntry { id: "spoofing", name: "Spoofing", category: "Visual", layer: Proxy, tier: Expert, default_enabled: false, description: "Override display name, stars, guild, skin, and pet." },
        FeatureSchemaEntry { id: "connect-tools", name: "Connect Tools", category: "Network", layer: Proxy, tier: Standard, default_enabled: true, description: "Quick /con, /goto, and IP-leak chat guard." },
        FeatureSchemaEntry { id: "socket", name: "Lag Switch", category: "Network", layer: Dll, tier: Expert, default_enabled: false, description: "Hold outbound packets with hotkey." },
        FeatureSchemaEntry { id: "anti-lag", name: "Anti-Lag", category: "Network", layer: Proxy, tier: Standard, default_enabled: false, description: "Hide allies, pets, and particles to boost FPS." },
        FeatureSchemaEntry { id: "admin", name: "Admin", category: "Debug", layer: Dll, tier: Expert, default_enabled: false, description: "Debug overlays, metadata dump, and DLL management." },
        FeatureSchemaEntry { id: "damage-sniffer", name: "DPS Meter", category: "Debug", layer: Proxy, tier: Expert, default_enabled: false, description: "Boss-split DPS, Soulbound progress, and HP% alerts." },
        FeatureSchemaEntry { id: "packet-logger", name: "Packet Log", category: "Debug", layer: Proxy, tier: Expert, default_enabled: false, description: "Log packets and unknown packet IDs for R&D." },
        FeatureSchemaEntry { id: "ping-watcher", name: "Ping Watcher", category: "Debug", layer: Proxy, tier: Expert, default_enabled: true, description: "Live packet rate, connection phase, and IL2CPP health." },
        FeatureSchemaEntry { id: "character-tracker", name: "Character Tracker", category: "Utility", layer: Proxy, tier: Standard, default_enabled: true, description: "Show live character stats, gear, and inventory on Home." },
        FeatureSchemaEntry { id: "account-manager", name: "Account Manager", category: "Utility", layer: Proxy, tier: Standard, default_enabled: true, description: "Passive multi-character & vault stash cache viewer." },
        FeatureSchemaEntry { id: "auto-scripts", name: "Auto Scripts", category: "Utility", layer: Hybrid, tier: Standard, default_enabled: true, description: "Show automation script card and runner on Home." },
    ]
}

#[derive(Default)]
pub struct FeatureOwnershipState {
    owners: HashMap<String, (WriteOwner, serde_json::Value)>,
}

impl FeatureOwnershipState {
    pub fn apply_write(&mut self, key: &str, owner: WriteOwner, value: serde_json::Value) -> bool {
        if let Some((cur_owner, _)) = self.owners.get(key) {
            if owner < *cur_owner {
                return false;
            }
        }
        self.owners.insert(key.to_string(), (owner, value));
        true
    }

    pub fn release_owner(&mut self, owner: WriteOwner) {
        self.owners.retain(|_, (o, _)| *o != owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn canonical_registry_has_unique_ids() {
        let reg = canonical_registry();
        assert_eq!(reg.len(), 38);
        let ids: HashSet<_> = reg.iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), reg.len());
    }

    #[test]
    fn write_owner_precedence_and_release() {
        let mut st = FeatureOwnershipState::default();
        assert!(st.apply_write("safeWalkEnabled", WriteOwner::Manual, serde_json::json!(false)));
        assert!(st.apply_write("safeWalkEnabled", WriteOwner::Script, serde_json::json!(true)));
        // Lower-priority owner cannot overwrite Script while active
        assert!(!st.apply_write("safeWalkEnabled", WriteOwner::Manual, serde_json::json!(false)));
        // Once Script releases, Manual can write again
        st.release_owner(WriteOwner::Script);
        assert!(st.apply_write("safeWalkEnabled", WriteOwner::Manual, serde_json::json!(false)));
    }
}
