//! RotMG packet parser — decrypts RC4-encrypted game traffic and extracts
//! player state from UPDATE, NEWTICK, CREATESUCCESS, MAPINFO, RECONNECT, and
//! DEATH packets.
//!
//! Ports the Electron client's `PacketFactory`, `PacketReader`, `RC4Cipher`,
//! `ClientConnection` cipher setup, and `PlayerData` accumulation into a single
//! self-contained Rust module with no external crate dependencies beyond `std`
//! and `serde` / `serde_json` (for JSON serialization of `PlayerState`).
//!
//! ## Wire format
//! ```text
//! [4 bytes BE length] [1 byte packet-id] [N bytes RC4-encrypted body]
//!                                         ^^^^^^^^^^^^^^^^^^^^^^^^
//!                                         cipher starts at offset 5
//! ```
//!
//! ## Cipher keys (from KRelayBetter / ClientConnection.ts)
//! - Client → Server: `5a4d2016bc16dc64883194ffd9`
//! - Server → Client: `c91d9eec420160730d825604e0`

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

// ═══════════════════════════════════════════════════════════════════════════
// RC4 CIPHER
// ═══════════════════════════════════════════════════════════════════════════

const CLIENT_KEY: &str = "5a4d2016bc16dc64883194ffd9";
const SERVER_KEY: &str = "c91d9eec420160730d825604e0";

/// Standard RC4 stream cipher with stateful PRGA across packets.
struct RC4Cipher {
    state: [u8; 256],
    x: u8,
    y: u8,
}

impl RC4Cipher {
    fn new(hex_key: &str) -> Self {
        let key = Self::hex_to_bytes(hex_key);
        let mut c = RC4Cipher {
            state: [0u8; 256],
            x: 0,
            y: 0,
        };
        c.ksa(&key);
        c
    }

    fn ksa(&mut self, key: &[u8]) {
        for i in 0..256 {
            self.state[i] = i as u8;
        }
        self.x = 0;
        self.y = 0;
        let mut j: u8 = 0;
        for i in 0..256 {
            j = j
                .wrapping_add(self.state[i])
                .wrapping_add(key[i % key.len()]);
            self.state.swap(i, j as usize);
        }
    }

    /// Encrypt/decrypt `data` in-place starting at `offset`.
    fn cipher(&mut self, data: &mut [u8], offset: usize) {
        for i in offset..data.len() {
            self.x = self.x.wrapping_add(1);
            self.y = self.y.wrapping_add(self.state[self.x as usize]);
            self.state.swap(self.x as usize, self.y as usize);
            let k = self.state[(self.state[self.x as usize]
                .wrapping_add(self.state[self.y as usize]))
                as usize];
            data[i] ^= k;
        }
    }

    fn hex_to_bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
            .collect()
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PACKET READER — big-endian binary reader
// ═══════════════════════════════════════════════════════════════════════════

struct PacketReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> PacketReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        PacketReader { buf: data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_byte(&mut self) -> u8 {
        if self.pos >= self.buf.len() {
            return 0;
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        v
    }

    fn read_bool(&mut self) -> bool {
        self.read_byte() != 0
    }

    fn read_i16(&mut self) -> i16 {
        if self.pos + 2 > self.buf.len() {
            return 0;
        }
        let v = i16::from_be_bytes([self.buf[self.pos], self.buf[self.pos + 1]]);
        self.pos += 2;
        v
    }

    fn read_u16(&mut self) -> u16 {
        if self.pos + 2 > self.buf.len() {
            return 0;
        }
        let v = u16::from_be_bytes([self.buf[self.pos], self.buf[self.pos + 1]]);
        self.pos += 2;
        v
    }

    fn read_i32(&mut self) -> i32 {
        if self.pos + 4 > self.buf.len() {
            return 0;
        }
        let v = i32::from_be_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]);
        self.pos += 4;
        v
    }

    fn read_u32(&mut self) -> u32 {
        if self.pos + 4 > self.buf.len() {
            return 0;
        }
        let v = u32::from_be_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]);
        self.pos += 4;
        v
    }

    fn read_float(&mut self) -> f32 {
        if self.pos + 4 > self.buf.len() {
            return 0.0;
        }
        let v = f32::from_be_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]);
        self.pos += 4;
        v
    }

    /// Int16-prefixed UTF-8 string.
    fn read_string(&mut self) -> String {
        let len = self.read_i16().max(0) as usize;
        if len == 0 || self.pos + len > self.buf.len() {
            return String::new();
        }
        let s = String::from_utf8_lossy(&self.buf[self.pos..self.pos + len]).into_owned();
        self.pos += len;
        s
    }

    /// Int16-prefixed raw byte array.
    fn read_byte_array16(&mut self) -> Vec<u8> {
        let len = self.read_i16().max(0) as usize;
        if len == 0 || self.pos + len > self.buf.len() {
            return Vec::new();
        }
        let v = self.buf[self.pos..self.pos + len].to_vec();
        self.pos += len;
        v
    }

    /// Variable-length compressed integer (KRelayBetter format).
    /// First byte: bit 6 = sign, bits 0-5 = 6 data bits, bit 7 = continuation.
    /// Subsequent: bits 0-6 = 7 data bits, bit 7 = continuation.
    fn read_compressed_int(&mut self) -> i32 {
        let first = self.read_byte();
        let negative = (first & 0x40) != 0;
        let mut shift = 6u32;
        let mut result = (first & 0x3F) as i32;
        let mut cur = first;

        while (cur & 0x80) != 0 {
            cur = self.read_byte();
            result |= ((cur & 0x7F) as i32) << shift;
            shift += 7;
            if shift > 35 {
                break; // safety: prevent infinite loops on malformed data
            }
        }

        if negative {
            -result
        } else {
            result
        }
    }

    /// Skip `n` bytes.
    fn skip(&mut self, n: usize) {
        self.pos = (self.pos + n).min(self.buf.len());
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PACKET WRITER — big-endian binary writer (for packet re-serialization)
// ═══════════════════════════════════════════════════════════════════════════

#[allow(dead_code)]
struct PacketWriter {
    buf: Vec<u8>,
}

#[allow(dead_code)]
impl PacketWriter {
    fn new() -> Self {
        PacketWriter { buf: Vec::with_capacity(256) }
    }

    fn write_byte(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_float(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_string(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.write_i16(bytes.len() as i16);
        self.buf.extend_from_slice(bytes);
    }

    fn write_compressed_int(&mut self, value: i32) {
        let negative = value < 0;
        let mut val = if negative { -value } else { value } as u32;
        let mut first = (val & 0x3F) as u8;
        if negative { first |= 0x40; }
        val >>= 6;
        if val > 0 { first |= 0x80; }
        self.buf.push(first);
        while val > 0 {
            let mut b = (val & 0x7F) as u8;
            val >>= 7;
            if val > 0 { b |= 0x80; }
            self.buf.push(b);
        }
    }

    fn write_raw(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PROXY-SIDE PLUGIN CONFIG — controls packet rewriting
// ═══════════════════════════════════════════════════════════════════════════

/// Glow mode for the player glow proxy-side plugin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GlowMode {
    Off,
    Red,
    Purple,
    Custom(i32),
}

/// Configuration for proxy-side plugins that modify packets in-flight.
/// Updated by the UI via Tauri commands; read by the packet parser during rewriting.
#[derive(Debug, Clone)]
pub struct ProxyPluginConfig {
    pub glow_mode: GlowMode,
    // Anti-debuff flags (each bit = one debuff type to block)
    pub anti_debuff_effects1_mask: u32,  // mask for STAT_EFFECTS (29)
    pub anti_debuff_effects2_mask: u32,  // mask for STAT_EFFECTS2 (95)
    // Spoofing
    pub spoof_name: bool,
    pub displayed_name: String,
    pub spoof_stars: bool,
    pub displayed_stars: i32,
    pub spoof_guild: bool,
    pub displayed_guild: String,
    // Anti-Lag
    pub anti_lag_enabled: bool,
    pub strip_particles: bool,
    pub strip_teleport_fx: bool,
    pub mute_other_sounds: bool,
    pub keep_telegraph_effects: bool,
    pub strip_exp_popups: bool,
    pub strip_projectile_visuals: bool,
    pub hide_other_players: bool,
    pub show_guild_players: bool,
    pub min_stars_to_show: i32,
    pub ally_player_size: i32,
    pub local_player_size: i32,
    pub pet_visibility: i32, // 0=Show All, 1=Hide Ally, 2=Hide All
    // Chat Filter
    pub chat_filter_enabled: bool,
    pub block_ads: bool,
    pub block_oryx: bool,
    pub block_server_msg: bool,
    // Auto-Nexus
    pub auto_nexus_enabled: bool,
    pub auto_nexus_hp_pct: i32,
    pub auto_nexus_burst_guard: bool,
    pub auto_nexus_proj_predict: bool,
    pub auto_nexus_pred_time_ms: i32,
    pub auto_reconnect_on_nexus: bool,
    pub suppress_player_hit: bool,
    // Killaura
    pub killaura_enabled: bool,
    pub killaura_rewrite_outbound: bool,
    pub killaura_spoof_player_pos: bool,
    // Auto Follow
    pub follow_entity_active: bool,
    pub follow_entity_name: String,
    // Auto Loot
    pub auto_loot_enabled: bool,
    pub big_loot_bags: bool,
    pub bag_scale: i32,
    pub bag_scale_filter: i32, // 0=All, 1=Soulbound+, 2=Rare(Blue/Red/White/Gold/Orange), 3=White&Red
    pub public_delay: bool,
    pub loot_hp_pots: bool,
    pub loot_mp_pots: bool,
    pub overfill_hp_pots: bool,
    pub overfill_mp_pots: bool,
    pub loot_stat_pots: bool,
    pub only_needed_stat_pots: bool,
    pub loot_uts: bool,
    pub loot_sts: bool,
    pub loot_marks: bool,
    pub loot_eggs: bool,
    pub big_portals: bool,
    pub portal_scale: i32,
    pub min_weapon_tier: i32,
    pub min_ability_tier: i32,
    pub min_armor_tier: i32,
    pub min_ring_tier: i32,
    pub stack_consumables: bool,
    pub loot_wishlist: Vec<String>,
    pub loot_blacklist: Vec<String>,
    pub walk_to_bag_loot: bool,
    pub walk_to_bag_max_dist: f32,
    // Auto Ability
    pub auto_ability_enabled: bool,
    pub auto_ability_mp_pct: i32,
    pub auto_ability_min_heal_hp_pct: i32,
    pub auto_ability_min_enemy_hp_pct: i32,
    pub auto_ability_min_enemy_group_size: i32,
    pub auto_ability_cooldown_ms: i32,
    pub auto_ability_target_mode: i32,
    pub auto_ability_self_needs_target: bool,
    pub auto_ability_safe_zone_pause: bool,
    pub auto_ability_heal_allies: bool,
    pub auto_ability_key: String,
    pub auto_ability_class_preset: i32,
    pub auto_ability_offset_penetrating_blast: bool,
    pub auto_ability_mystic_orb_target_self: bool,
    pub auto_ability_auto_drink_mp_after_quiet: bool,
    pub auto_ability_show_notifs: bool,
    pub auto_ability_skip_scenery: bool,
    pub auto_ability_buff_refresh: bool,
    pub auto_ability_mundane_safe: bool,
    pub auto_ability_ignore_cubes: bool,
    // Auto Eat
    pub auto_eat_enabled: bool,
    pub auto_eat_hp_enabled: bool,
    pub auto_eat_hp_pct: i32,
    pub auto_eat_mp_enabled: bool,
    pub auto_eat_mp_pct: i32,
    pub auto_eat_cooldown_ms: i32,
    pub auto_eat_from_inventory: bool,
    pub auto_eat_from_quickslots: bool,
    pub auto_eat_safe_zone_pause: bool,
    pub auto_eat_thirsty_safe: bool,
    pub auto_eat_pre_eat: bool,
    pub jit_tick_margin_ms: f32,
    pub qs_keys: [String; 3],
    // Diagnostics
    pub packet_logger_enabled: bool,
    pub log_server: bool,
    pub log_client: bool,
    pub packet_dump_hex: bool,
    pub damage_sniffer_enabled: bool,
    pub log_hits: bool,
    // Anti-AFK
    pub anti_afk_enabled: bool,
    pub anti_afk_interval_sec: i32,
    // Safety / QoL
    pub safe_tp_guard: bool,
    pub crowd_follow_fallback: bool,
    pub boots_on_ground_guard: bool,
    pub boss_phase_alerts: bool,
}

impl Default for ProxyPluginConfig {
    fn default() -> Self {
        ProxyPluginConfig {
            glow_mode: GlowMode::Off,
            anti_debuff_effects1_mask: 0,
            anti_debuff_effects2_mask: 0,
            spoof_name: false,
            displayed_name: "Streamer".to_string(),
            spoof_stars: false,
            displayed_stars: 0,
            spoof_guild: false,
            displayed_guild: String::new(),
            anti_lag_enabled: false,
            strip_particles: true,
            strip_teleport_fx: true,
            mute_other_sounds: false,
            keep_telegraph_effects: true,
            strip_exp_popups: false,
            strip_projectile_visuals: true,
            hide_other_players: false,
            show_guild_players: true,
            min_stars_to_show: 0,
            ally_player_size: 100,
            local_player_size: 100,
            pet_visibility: 0,
            chat_filter_enabled: false,
            block_ads: true,
            block_oryx: false,
            block_server_msg: false,
            auto_nexus_enabled: true,
            auto_nexus_hp_pct: 30,
            auto_nexus_burst_guard: true,
            auto_nexus_proj_predict: true,
            auto_nexus_pred_time_ms: 250,
            auto_reconnect_on_nexus: false,
            suppress_player_hit: false,
            killaura_enabled: false,
            killaura_rewrite_outbound: false,
            killaura_spoof_player_pos: true,
            follow_entity_active: false,
            follow_entity_name: String::new(),
            auto_loot_enabled: false,
            big_loot_bags: false,
            bag_scale: 175,
            bag_scale_filter: 0,
            public_delay: false,
            loot_hp_pots: true,
            loot_mp_pots: false,
            overfill_hp_pots: false,
            overfill_mp_pots: false,
            loot_stat_pots: true,
            only_needed_stat_pots: false,
            loot_uts: true,
            loot_sts: true,
            loot_marks: false,
            loot_eggs: false,
            big_portals: false,
            portal_scale: 200,
            min_weapon_tier: 14,
            min_ability_tier: 7,
            min_armor_tier: 14,
            min_ring_tier: 7,
            stack_consumables: true,
            loot_wishlist: Vec::new(),
            loot_blacklist: Vec::new(),
            walk_to_bag_loot: false,
            walk_to_bag_max_dist: 12.0,
            auto_ability_enabled: false,
            auto_ability_mp_pct: 25,
            auto_ability_min_heal_hp_pct: 80,
            auto_ability_min_enemy_hp_pct: 0,
            auto_ability_min_enemy_group_size: 0,
            auto_ability_cooldown_ms: 1000,
            auto_ability_target_mode: 2,
            auto_ability_self_needs_target: true,
            auto_ability_safe_zone_pause: true,
            auto_ability_heal_allies: true,
            auto_ability_key: "RMB".to_string(),
            auto_ability_class_preset: 0,
            auto_ability_offset_penetrating_blast: false,
            auto_ability_mystic_orb_target_self: false,
            auto_ability_auto_drink_mp_after_quiet: false,
            auto_ability_show_notifs: false,
            auto_ability_skip_scenery: true,
            auto_ability_buff_refresh: true,
            auto_ability_mundane_safe: false,
            auto_ability_ignore_cubes: false,
            auto_eat_enabled: false,
            auto_eat_hp_enabled: true,
            auto_eat_hp_pct: 40,
            auto_eat_mp_enabled: false,
            auto_eat_mp_pct: 25,
            auto_eat_cooldown_ms: 400,
            auto_eat_from_inventory: true,
            auto_eat_from_quickslots: true,
            auto_eat_safe_zone_pause: true,
            auto_eat_thirsty_safe: false,
            auto_eat_pre_eat: true,
            jit_tick_margin_ms: 25.0,
            qs_keys: ["F".to_string(), "V".to_string(), "C".to_string()],
            packet_logger_enabled: false,
            log_server: true,
            log_client: false,
            packet_dump_hex: false,
            damage_sniffer_enabled: false,
            log_hits: false,
            anti_afk_enabled: false,
            anti_afk_interval_sec: 240,
            safe_tp_guard: true,
            crowd_follow_fallback: false,
            boots_on_ground_guard: false,
            boss_phase_alerts: true,
        }
    }
}

// Stat IDs used by rewrite engine
const STAT_SIZE: u8 = 2;
const STAT_PET_INSTANCE_ID: u8 = 77;
const STAT_GLOWING: u8 = 59;
const STAT_SUPPORTER: u8 = 99;
const RED_GLOW_VALUE: i32 = 100;
const PURPLE_GLOW_VALUE: i32 = 1;
const STAT_EFFECTS: u8 = 29;
const STAT_EFFECTS2: u8 = 95;

// ═══════════════════════════════════════════════════════════════════════════
// STAT TYPES
// ═══════════════════════════════════════════════════════════════════════════

/// Stat IDs whose value is a string rather than a compressed int.
const STRING_STATS: &[u8] = &[6, 31, 38, 54, 62, 71, 72, 78, 80, 82, 115, 121, 127, 128, 147, 155];

fn is_string_stat(id: u8) -> bool {
    STRING_STATS.contains(&id)
}

// Stat ID constants for player fields.
const STAT_MAX_HP: u8 = 0;
const STAT_HP: u8 = 1;
const STAT_MAX_MP: u8 = 3;
const STAT_MP: u8 = 4;
const STAT_LEVEL: u8 = 7;
const STAT_INV0: u8 = 8;
const STAT_ATTACK: u8 = 20;
const STAT_DEFENSE: u8 = 21;
const STAT_SPEED: u8 = 22;
const STAT_TEXTURE: u8 = 25;
const STAT_VITALITY: u8 = 26;
const STAT_WISDOM: u8 = 27;
const STAT_DEXTERITY: u8 = 28;
const STAT_STARS: u8 = 30;
const STAT_NAME: u8 = 31;
const STAT_CURRENT_FAME: u8 = 39;
const STAT_MAX_HP_BOOST: u8 = 46;
const STAT_MAX_MP_BOOST: u8 = 47;
const STAT_ATTACK_BOOST: u8 = 48;
const STAT_DEFENSE_BOOST: u8 = 49;
const STAT_SPEED_BOOST: u8 = 50;
const STAT_VITALITY_BOOST: u8 = 51;
const STAT_WISDOM_BOOST: u8 = 52;
const STAT_DEXTERITY_BOOST: u8 = 53;
const STAT_GUILD_NAME: u8 = 62;
const STAT_HAS_BACKPACK: u8 = 75;
const STAT_SKIN: u8 = 76;
const STAT_BACKPACK_TIER: u8 = 130;
const STAT_BACKPACK0: u8 = 131;
const STAT_QUICKSLOT0: u8 = 116;

// ═══════════════════════════════════════════════════════════════════════════
// PACKET IDS
// ═══════════════════════════════════════════════════════════════════════════

const PKT_FAILURE: u8 = 0;
const PKT_TELEPORT: u8 = 1;
const PKT_PLAYERTEXT: u8 = 9;
const PKT_NEWTICK: u8 = 10;
const PKT_SHOWEFFECT: u8 = 11;
const PKT_PLAYSOUND: u8 = 12;
const PKT_USEITEM: u8 = 13;
const PKT_GOTO: u8 = 18;
const PKT_PLAYERSHOOT: u8 = 30;
const PKT_PONG: u8 = 31;
const PKT_ENEMYSHOOT: u8 = 35;
const PKT_UPDATE: u8 = 42;
const PKT_TEXT: u8 = 44;
const PKT_RECONNECT: u8 = 45;
const PKT_DEATH: u8 = 46;
const PKT_USEPORTAL: u8 = 47;
const PKT_ALLYSHOOT: u8 = 49;
const PKT_INVENTORYSWAP: u8 = 55;
const PKT_MOVE: u8 = 62;
const PKT_AOE: u8 = 64;
const PKT_GOTOACK: u8 = 65;
const PKT_HELLO: u8 = 74;
const PKT_DAMAGE: u8 = 75;
const PKT_QUESTOBJID: u8 = 82;
const PKT_REALM_HERO_LEFT_MSG: u8 = 84;
const PKT_NOTIFICATION: u8 = 67;
const PKT_PLAYERHIT: u8 = 90;
const PKT_MAPINFO: u8 = 92;
const PKT_CREATESUCCESS: u8 = 101;
pub const PKT_ESCAPE: u8 = 105;
const PKT_VAULT_CONTENT: u8 = 149;
const PKT_TRADEACCEPTED_S2C: u8 = 14;
const PKT_TRADECHANGED: u8 = 28;
const PKT_TRADEDONE: u8 = 34;
const PKT_ACCEPTTRADE: u8 = 36;
const PKT_TRADESTART: u8 = 86;

pub static LAST_TRADE_CHANGE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static TRADE_GUARD_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static BLOCK_IP_LEAK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static TRADE_GUARD_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1500);
pub static PREDICTED_INCOMING_DMG: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Effective JIT Eat lookahead window: max(fixed_floor_ms, measured_rtt_ms + tick_margin_ms).
pub fn jit_effective_window_ms(floor_ms: f32, rtt_ms: f32, tick_margin_ms: f32) -> f32 {
    floor_ms.max(rtt_ms.max(0.0) + tick_margin_ms.max(0.0))
}

/// Estimated HP heal amount for common HP consumables (default 100 for standard HP Potions).
pub fn potion_heal_amount(item_id: i32) -> i32 {
    match item_id {
        2594 => 100, // Health Potion
        _ => 100,
    }
}

/// Conditional JIT Eat decision: suppresses drink if ESCAPE is already active (`Escaping` wins),
/// requires post-impact HP <= eat threshold, and avoids overhealing (< 0.6 * potion_heal deficit) unless lethal.
pub fn should_jit_eat_hp(
    hp: i32,
    max_hp: i32,
    eat_hp_pct: i32,
    committed_dmg: i32,
    potion_heal: i32,
    escaping: bool,
) -> bool {
    if escaping || committed_dmg <= 0 || max_hp <= 0 {
        return false;
    }
    let post_impact_hp = (hp - committed_dmg).max(0);
    if (post_impact_hp * 100) > (max_hp * eat_hp_pct) {
        return false;
    }
    let min_deficit = ((potion_heal.max(50) as f32) * 0.6).round() as i32;
    hp <= committed_dmg || (max_hp - hp) >= min_deficit
}
static SEEN_UNKNOWN_S2C: [std::sync::atomic::AtomicBool; 256] = [const { std::sync::atomic::AtomicBool::new(false) }; 256];
static SEEN_UNKNOWN_C2S: [std::sync::atomic::AtomicBool; 256] = [const { std::sync::atomic::AtomicBool::new(false) }; 256];

// ═══════════════════════════════════════════════════════════════════════════
// OBJECT TYPE → CLASS NAME
// ═══════════════════════════════════════════════════════════════════════════

fn class_name(object_type: u16) -> &'static str {
    match object_type {
        768 => "Rogue",
        775 => "Archer",
        782 => "Wizard",
        784 => "Priest",
        785 => "Samurai",
        796 => "Bard",
        797 => "Warrior",
        798 => "Knight",
        799 => "Paladin",
        800 => "Assassin",
        801 => "Necromancer",
        802 => "Huntress",
        803 => "Mystic",
        804 => "Trickster",
        805 => "Sorcerer",
        806 => "Ninja",
        817 => "Summoner",
        818 => "Kensei",
        819 => "Druid",
        _ => "Unknown",
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PLAYER STATE
// ═══════════════════════════════════════════════════════════════════════════

/// Accumulated player data, updated incrementally from UPDATE and NEWTICK packets.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    pub object_id: i32,
    pub char_id: i32,
    pub name: String,
    pub class_name: String,
    pub level: i32,
    pub hp: i32,
    pub max_hp: i32,
    pub mp: i32,
    pub max_mp: i32,
    pub atk: i32,
    pub def: i32,
    pub spd: i32,
    pub dex: i32,
    pub vit: i32,
    pub wis: i32,
    pub max_hp_boost: i32,
    pub max_mp_boost: i32,
    pub atk_boost: i32,
    pub def_boost: i32,
    pub spd_boost: i32,
    pub dex_boost: i32,
    pub vit_boost: i32,
    pub wis_boost: i32,
    pub fame: i32,
    pub stars: i32,
    pub guild: String,
    pub map_name: String,
    pub x: f32,
    pub y: f32,
    pub equipment: [i32; 4],
    pub inventory: [i32; 8],
    pub has_backpack: bool,
    pub backpack_tier: i32,
    pub backpack: [i32; 16],
    pub vault_chests: Vec<(i32, [i32; 8])>,
    pub vault_items: Vec<i32>,
    pub gift_items: Vec<i32>,
    pub potion_items: Vec<i32>,
    pub pet_instance_id: i32,
    pub quick_slots: [(i32, i32); 3],
    pub skin: i32,
    pub effects: u32,
    pub effects2: u32,
    pub alive: bool,
    pub object_type: u16,
    pub server: String,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            object_id: -1,
            char_id: -1,
            name: String::new(),
            class_name: String::new(),
            level: 0,
            hp: 0,
            max_hp: 0,
            mp: 0,
            max_mp: 0,
            atk: 0,
            def: 0,
            spd: 0,
            dex: 0,
            vit: 0,
            wis: 0,
            max_hp_boost: 0,
            max_mp_boost: 0,
            atk_boost: 0,
            def_boost: 0,
            spd_boost: 0,
            dex_boost: 0,
            vit_boost: 0,
            wis_boost: 0,
            fame: 0,
            stars: 0,
            guild: String::new(),
            map_name: String::new(),
            x: 0.0,
            y: 0.0,
            equipment: [-1; 4],
            inventory: [-1; 8],
            has_backpack: false,
            backpack_tier: 0,
            backpack: [-1; 16],
            vault_chests: Vec::new(),
            vault_items: Vec::new(),
            gift_items: Vec::new(),
            potion_items: Vec::new(),
            pet_instance_id: 0,
            quick_slots: [(-1, 0); 3],
            skin: 0,
            effects: 0,
            effects2: 0,
            alive: false,
            object_type: 0,
            server: String::new(),
        }
    }
}

impl PlayerState {
    /// Apply a single stat update.
    fn apply_stat(&mut self, id: u8, int_val: i32, str_val: &str, stack_count: i32) {
        match id {
            STAT_MAX_HP => self.max_hp = int_val,
            STAT_HP => self.hp = int_val,
            STAT_MAX_MP => self.max_mp = int_val,
            STAT_MP => self.mp = int_val,
            STAT_LEVEL => self.level = int_val,
            STAT_ATTACK => self.atk = int_val,
            STAT_DEFENSE => self.def = int_val,
            STAT_SPEED => self.spd = int_val,
            STAT_VITALITY => self.vit = int_val,
            STAT_WISDOM => self.wis = int_val,
            STAT_DEXTERITY => self.dex = int_val,
            STAT_MAX_HP_BOOST => self.max_hp_boost = int_val,
            STAT_MAX_MP_BOOST => self.max_mp_boost = int_val,
            STAT_ATTACK_BOOST => self.atk_boost = int_val,
            STAT_DEFENSE_BOOST => self.def_boost = int_val,
            STAT_SPEED_BOOST => self.spd_boost = int_val,
            STAT_VITALITY_BOOST => self.vit_boost = int_val,
            STAT_WISDOM_BOOST => self.wis_boost = int_val,
            STAT_DEXTERITY_BOOST => self.dex_boost = int_val,
            STAT_STARS => self.stars = int_val,
            STAT_EFFECTS => self.effects = int_val as u32,
            STAT_EFFECTS2 => self.effects2 = int_val as u32,
            STAT_NAME => self.name = str_val.to_string(),
            STAT_CURRENT_FAME => self.fame = int_val,
            STAT_GUILD_NAME => self.guild = str_val.to_string(),
            // Note: STAT_TEXTURE (25) is the visual skin texture, NOT the class
            // object type. Class type comes from the Entity objectType in UPDATE.
            // We store it separately for cosmetics but do NOT overwrite object_type.
            STAT_TEXTURE => {
                if int_val > 0 {
                    self.skin = int_val;
                }
            }
            STAT_HAS_BACKPACK => {
                self.has_backpack = int_val != 0;
                eprintln!("[parser] HasBackpack = {} (raw={})", self.has_backpack, int_val);
            }
            STAT_SKIN => self.skin = int_val,
            STAT_PET_INSTANCE_ID => self.pet_instance_id = int_val,
            STAT_BACKPACK_TIER => {
                self.backpack_tier = int_val;
                eprintln!("[parser] BackpackTier = {}", int_val);
            }
            // Equipment slots 0-3 (stats 8-11)
            s if s >= STAT_INV0 && s <= STAT_INV0 + 3 => {
                self.equipment[(s - STAT_INV0) as usize] = int_val;
            }
            // Inventory slots 0-7 (stats 12-19)
            s if s >= STAT_INV0 + 4 && s <= STAT_INV0 + 11 => {
                self.inventory[(s - STAT_INV0 - 4) as usize] = int_val;
            }
            // Backpack slots 0-15 (stats 131-146)
            // Receiving ANY backpack stat means the character has a backpack.
            s if s >= STAT_BACKPACK0 && s <= STAT_BACKPACK0 + 15 => {
                self.backpack[(s - STAT_BACKPACK0) as usize] = int_val;
                if !self.has_backpack && (int_val > 0 || s < STAT_BACKPACK0 + 8) {
                    self.has_backpack = true;
                    eprintln!("[parser] Backpack detected from slot stat {}", s);
                }
                if s >= STAT_BACKPACK0 + 8 && int_val > 0 {
                    self.backpack_tier = self.backpack_tier.max(16);
                } else if int_val > 0 {
                    self.backpack_tier = self.backpack_tier.max(8);
                }
            }
            // Quickslots 0-2 (stats 116-118): itemType=int_val, quantity=stack_count
            s if s >= STAT_QUICKSLOT0 && s <= STAT_QUICKSLOT0 + 2 => {
                self.quick_slots[(s - STAT_QUICKSLOT0) as usize] = (int_val, stack_count.max(0));
            }
            _ => {} // Ignore other stats
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PARSED EVENTS
// ═══════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone)]
pub struct TrackedEntity {
    pub object_id: i32,
    pub object_type: u16,
    pub x: f32,
    pub y: f32,
    pub hp: i32,
    pub max_hp: i32,
    pub name: String,
    pub guild: String,
    pub base_size: i32,
    pub bag_slots: [i32; 8],
    pub effects: u32,
    pub effects2: u32,
    pub spawned_at: Instant,
    pub is_player: bool,
    pub stars: i32,
    pub is_pet: bool,
    pub is_portal: bool,
    pub pet_instance_id: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortalInfo {
    pub object_id: i32,
    pub object_type: u16,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub distance: f32,
}

#[derive(Debug, Clone)]
pub struct LootSwapRequest {
    pub x: f32,
    pub y: f32,
    pub bag_id: i32,
    pub bag_slot: i32,
    pub bag_item: i32,
    pub dest_slot: i32,
    pub dest_item: i32,
    pub tick_id: i32,
}

#[derive(Debug, Clone)]
pub struct UseAbilityRequest {
    pub slot: i32,
    pub item_id: i32,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct TrackedProjectile {
    pub owner_id: i32,
    pub bullet_id: u16,
    pub bullet_type: u8,
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    pub damage: i16,
    pub spawned_at: Instant,
}

/// Events emitted when packets are parsed. The proxy forwards these to AppState / DLL.
#[derive(Debug, Clone)]
pub enum ParsedEvent {
    /// Client sent HELLO (new map connection).
    ClientHello,
    /// Server tick arrived (signals player is in-world; triggers DLL injection).
    NewTick,
    /// Player stats changed (emitted on every UPDATE/NEWTICK that touches our object).
    PlayerUpdate(PlayerState),
    /// Visible portals in the current map (throttled ~500ms).
    PortalList(Vec<PortalInfo>),
    /// Filtered loot-bag pathfinding target (Some((x, y)) to walk, None to clear).
    WalkToBag(Option<(f32, f32)>),
    /// Rare bag (Blue/Gold/Orange/Red/White) spawned in UPDATE.
    RareBagSpawn {
        bag_label: String,
        is_white_or_red: bool,
        items: Vec<String>,
        map_name: String,
    },
    /// Entered a new map.
    MapInfo {
        width: i32,
        height: i32,
        name: String,
        display_name: String,
    },
    /// Enemy shot spawned.
    EnemyShoot {
        owner_id: i32,
        bullet_id: u16,
        bullet_type: u8,
        x: f32,
        y: f32,
        angle: f32,
        damage: i16,
    },
    /// AoE hazard spawned.
    Aoe {
        x: f32,
        y: f32,
        radius: f32,
        damage: u16,
        effect: u8,
        duration: f32,
    },
    /// Client reported taking a bullet hit.
    PlayerHit {
        bullet_id: u16,
        owner_id: i32,
    },
    /// Server redirect.
    Reconnect {
        host: String,
        port: u16,
        game_id: i32,
        key_time: i32,
        key: Vec<u8>,
    },
    /// Player died.
    Death {
        killed_by: String,
    },
    /// Chat message.
    Text {
        name: String,
        text: String,
    },
    /// Auto-loot INVENTORYSWAP request to send C→S.
    LootSwap(LootSwapRequest),
    /// Auto-ability USEITEM request to send C→S.
    UseAbility(UseAbilityRequest),
    /// Incoming damage to the local player (for Damage Sniffer UI).
    IncomingDamage {
        source: String,
        damage: u16,
        kill: bool,
    },
    /// Outgoing damage dealt by the local player (for Boss-Split DPS analytics).
    OutgoingDamage {
        target_id: i32,
        target_name: String,
        damage: u16,
        kill: bool,
        is_boss: bool,
    },
    /// Keybind/mouse trigger for Auto-Eat quickslots & Auto-Ability (safe, zero-DC).
    TriggerKeybind(String),
    /// Proxy-intercepted chat slash command (`/con`, `/goto`, `/tp`, `/pq`, `/loc`, `/recon`, `/follow`).
    ChatCommand(String),
    /// Outbound chat message blocked because it contained an IPv4 address.
    BlockedIpLeak,
    /// First-seen unhandled packet ID for passive discovery (non-spammy).
    NewPacketDiscovered {
        dir: &'static str,
        id: u8,
        len: usize,
        hex: String,
        ascii: String,
    },
    /// Remaining Realm heroes / quests count from S→C REALM_HERO_LEFT_MSG (84).
    RealmHeroesLeft(i32),
    /// Outbound ACCEPTTRADE blocked during Trade Guard cooldown.
    TradeGuardBlocked,
    /// Schema-versioned C->S human behavior sample for offline corpus distillation.
    BehaviorSample {
        action: &'static str,
        detail: String,
    },
    /// S->C trade window opened (PKT_TRADESTART).
    TradeStarted,
    /// S->C trade window closed/finished (PKT_TRADEDONE).
    TradeEnded,
    /// C->S PONG frame observed for continuous EMA RTT estimation.
    PongSample,
}

/// Upsert an integer stat in a stats list. Returns true if modified.
fn upsert_int_stat(stats: &mut Vec<(u8, i32, String, i32)>, stat_id: u8, value: i32) -> bool {
    if let Some(entry) = stats.iter_mut().find(|(id, _, _, _)| *id == stat_id) {
        if entry.1 != value {
            entry.1 = value;
            return true;
        }
        return false;
    }
    stats.push((stat_id, value, String::new(), 0));
    true
}

/// Upsert a string stat in a stats list. Returns true if modified.
fn upsert_str_stat(stats: &mut Vec<(u8, i32, String, i32)>, stat_id: u8, value: &str) -> bool {
    if let Some(entry) = stats.iter_mut().find(|(id, _, _, _)| *id == stat_id) {
        if entry.2 != value {
            entry.2 = value.to_string();
            return true;
        }
        return false;
    }
    stats.push((stat_id, 0, value.to_string(), 0));
    true
}

// ═══════════════════════════════════════════════════════════════════════════
// PROXY SESSION — packet accumulator + parser
// ═══════════════════════════════════════════════════════════════════════════

static LAST_MANUAL_SWAP_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Holds the per-connection RC4 cipher state and accumulated player data.
/// One `ProxySession` per TCP connection pair (client ↔ server).
pub struct ProxySession {
    /// Decrypt data FROM the game client.
    client_recv_cipher: RC4Cipher,
    /// Encrypt data TO the game client (used for packet rewriting — future).
    #[allow(dead_code)]
    client_send_cipher: RC4Cipher,
    /// Decrypt data FROM the game server.
    server_recv_cipher: RC4Cipher,
    /// Encrypt data TO the game server.
    #[allow(dead_code)]
    server_send_cipher: RC4Cipher,

    /// TCP accumulation buffer for server→client data.
    server_buf: Vec<u8>,
    /// TCP accumulation buffer for client→server data.
    client_buf: Vec<u8>,

    /// Accumulated player state.
    pub player: PlayerState,

    /// All visible entities in the current map (keyed by objectId).
    pub entities: HashMap<i32, TrackedEntity>,

    /// Active enemy projectiles (keyed by (ownerId, bulletId)) for Auto-Nexus hit ledger.
    pub projectiles: HashMap<(i32, u16), TrackedProjectile>,

    /// Proxy-side plugin config — controls glow, anti-debuffs, spoofing, etc.
    pub plugin_config: ProxyPluginConfig,

    /// Pending reconnect target — set when a RECONNECT packet is parsed.
    pub pending_reconnect: Option<ReconnectTarget>,

    /// Auto-loot state: last swap timestamp, attempted (entity_id, slot) -> item_id, and map safety.
    last_loot_swap_at: Option<Instant>,
    swapped_bag_slots: HashMap<(i32, i32), i32>,
    last_ability_at: Option<Instant>,
    last_ability_succeeded_at: Option<Instant>,
    last_ability_cast: Option<(i32, i32, Instant)>, // (mp_before, item_id, sent_at)
    ability_learned_min_mp: HashMap<i32, i32>,       // item_id -> min MP needed
    ability_learned_cooldown_ms: HashMap<i32, u128>, // item_id -> learned in-game cooldown (ms)
    last_eat_at: Option<Instant>,
    last_portal_emit_at: Option<Instant>,
    was_quiet: bool,
    last_anti_lag_sig: (bool, bool, bool, i32, i32, i32),
    pending_antilag_refresh: bool,
    last_tick_id: i32,
    pub quest_object_id: Option<i32>,
    in_safe_zone: bool,
    my_pet_object_id: Option<i32>,
    third_quickslot_locked: bool,
    pending_quickslot2_swap_at: Option<Instant>,
    pending_loot_dest: HashMap<i32, Instant>,
    backpack_rejected: bool,
    pending_backpack_swap_at: Option<Instant>,
    ext_backpack_rejected: bool,
    pending_ext_backpack_swap_at: Option<Instant>,
    #[allow(dead_code)]
    seen_unknown_s2c: HashSet<u8>,
    pub loot_gate: crate::intelligence::LootTransactionGate,
    loot_sampler: crate::behavior_profile::SeededSampler,
}

/// Target server for a pending RECONNECT.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconnectTarget {
    pub host: String,
    pub port: u16,
    pub game_id: i32,
    pub key_time: i32,
    pub key: Vec<u8>,
}

impl ProxySession {
    pub fn new() -> Self {
        ProxySession {
            // Cipher assignment matches KRelayBetter / ClientConnection.ts:
            //   clientReceiveCipher = RC4(CLIENT_KEY)  — decrypt FROM client
            //   clientSendCipher    = RC4(SERVER_KEY)  — encrypt TO client
            //   serverReceiveCipher = RC4(SERVER_KEY)  — decrypt FROM server
            //   serverSendCipher    = RC4(CLIENT_KEY)  — encrypt TO server
            client_recv_cipher: RC4Cipher::new(CLIENT_KEY),
            client_send_cipher: RC4Cipher::new(SERVER_KEY),
            server_recv_cipher: RC4Cipher::new(SERVER_KEY),
            server_send_cipher: RC4Cipher::new(CLIENT_KEY),
            server_buf: Vec::with_capacity(65536),
            client_buf: Vec::with_capacity(65536),
            player: PlayerState::default(),
            entities: HashMap::with_capacity(512),
            projectiles: HashMap::with_capacity(512),
            plugin_config: ProxyPluginConfig::default(),
            pending_reconnect: None,
            last_loot_swap_at: None,
            swapped_bag_slots: HashMap::new(),
            last_ability_at: None,
            last_ability_succeeded_at: None,
            last_ability_cast: None,
            ability_learned_min_mp: HashMap::new(),
            ability_learned_cooldown_ms: HashMap::new(),
            last_eat_at: None,
            last_portal_emit_at: None,
            was_quiet: false,
            last_anti_lag_sig: (false, false, true, 100, 100, 0),
            pending_antilag_refresh: false,
            last_tick_id: 0,
            quest_object_id: None,
            in_safe_zone: false,
            my_pet_object_id: None,
            third_quickslot_locked: false,
            pending_quickslot2_swap_at: None,
            pending_loot_dest: HashMap::new(),
            backpack_rejected: false,
            pending_backpack_swap_at: None,
            ext_backpack_rejected: false,
            pending_ext_backpack_swap_at: None,
            seen_unknown_s2c: HashSet::new(),
            loot_gate: crate::intelligence::LootTransactionGate::default(),
            loot_sampler: crate::behavior_profile::SeededSampler::new(0x4C4F_4F54),
        }
    }

    fn try_emit_gated_loot_swap(&mut self, events: &mut Vec<ParsedEvent>, req: LootSwapRequest) -> bool {
        let rtt_ms = crate::proxy::last_rtt_ms_opt().unwrap_or(crate::intelligence::LOOT_RTT_FALLBACK_MS as u32) as u64;
        let jitter = self.loot_sampler.next_f32();
        let escaping = crate::proxy::is_escaping();
        if let Some(_ticket) = self.loot_gate.admit_slot_op(
            req.bag_id,
            req.bag_slot,
            req.dest_slot,
            now_epoch_ms(),
            rtt_ms,
            escaping,
            jitter,
        ) {
            events.push(ParsedEvent::LootSwap(req));
            true
        } else {
            false
        }
    }

    pub fn build_reconnect_to_proxy(&mut self, target: &ReconnectTarget, name: &str) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.write_string(name);
        w.write_string("127.0.0.1");
        w.write_u16(2050);
        w.write_i32(target.game_id);
        w.write_i32(target.key_time);
        w.write_i16(target.key.len() as i16);
        w.write_raw(&target.key);
        let body = w.finish();
        let total_len = (5 + body.len()) as u32;
        let mut out_pkt = Vec::with_capacity(total_len as usize);
        out_pkt.extend_from_slice(&total_len.to_be_bytes());
        out_pkt.push(PKT_RECONNECT);
        out_pkt.extend_from_slice(&body);
        self.client_send_cipher.cipher(&mut out_pkt, 5);
        out_pkt
    }

    /// Build a synthetic S->C TEXT (44) packet for local in-game chat feedback.
    pub fn build_server_text_packet(&mut self, sender: &str, text: &str) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.write_string(sender);
        w.write_i32(-1);
        w.write_i16(-1);
        w.write_byte(0);
        w.write_string("");
        w.write_string(text);
        w.write_string(text);
        w.write_byte(0);
        w.write_i32(0);
        let body = w.finish();
        let total_len = (5 + body.len()) as u32;
        let mut out_pkt = Vec::with_capacity(total_len as usize);
        out_pkt.extend_from_slice(&total_len.to_be_bytes());
        out_pkt.push(PKT_TEXT);
        out_pkt.extend_from_slice(&body);
        self.client_send_cipher.cipher(&mut out_pkt, 5);
        out_pkt
    }

    /// Process raw server→client bytes: decrypt, parse, optionally suppress or
    /// rewrite packets, and re-encrypt into `out_bytes` for immediate forwarding.
    pub fn process_server_chunk(&mut self, raw: &[u8]) -> (Vec<u8>, Vec<ParsedEvent>) {
        self.server_buf.extend_from_slice(raw);
        let mut events = Vec::new();
        let mut out_bytes = Vec::with_capacity(raw.len());

        loop {
            if self.server_buf.len() < 4 { break; }
            let pkt_len = u32::from_be_bytes([
                self.server_buf[0], self.server_buf[1],
                self.server_buf[2], self.server_buf[3],
            ]) as usize;
            if pkt_len < 5 || pkt_len > 1_000_000 {
                self.server_buf.clear();
                break;
            }
            if self.server_buf.len() < pkt_len { break; }

            let mut pkt = self.server_buf[..pkt_len].to_vec();
            self.server_buf.drain(..pkt_len);

            // Decrypt body using server_recv_cipher.
            self.server_recv_cipher.cipher(&mut pkt, 5);
            let pkt_id = pkt[4];
            let body = &pkt[5..];

            if self.plugin_config.packet_logger_enabled && self.plugin_config.log_server && (pkt_id != 49 || self.plugin_config.packet_dump_hex) {
                if self.plugin_config.packet_dump_hex {
                    let (hex, ascii) = format_packet_preview(body);
                    crate::dlog!("[pkt-log S→C] id={} len={} hex=[{}] ascii=\"{}\"", pkt_id, pkt_len, hex, ascii);
                } else {
                    crate::dlog!("[pkt-log S→C] id={} len={}", pkt_id, pkt_len);
                }
            }

            // Parse for world/player state & events.
            self.dispatch_server_packet(pkt_id, body, &mut events);

            // Check packet suppression (Chat Filter / Anti-Lag).
            if self.should_suppress_server_packet(pkt_id, body) {
                continue;
            }

            // Check packet modification (Glow / Anti-Debuffs / Spoofing).
            if let Some(new_body) = self.rewrite_server_packet(pkt_id, body) {
                let new_len = (5 + new_body.len()) as u32;
                let mut out_pkt = Vec::with_capacity(new_len as usize);
                out_pkt.extend_from_slice(&new_len.to_be_bytes());
                out_pkt.push(pkt_id);
                out_pkt.extend_from_slice(&new_body);
                self.client_send_cipher.cipher(&mut out_pkt, 5);
                out_bytes.extend_from_slice(&out_pkt);
            } else {
                // Re-encrypt original body with client_send_cipher.
                self.client_send_cipher.cipher(&mut pkt, 5);
                out_bytes.extend_from_slice(&pkt);
            }
        }

        (out_bytes, events)
    }

    fn should_suppress_server_packet(&self, pkt_id: u8, body: &[u8]) -> bool {
        if pkt_id == PKT_SHOWEFFECT && self.plugin_config.anti_lag_enabled {
            let effect_type = body.first().copied().unwrap_or(0);
            if self.plugin_config.strip_teleport_fx && matches!(effect_type, 1 | 3 | 7 | 15 | 19 | 20) {
                return true;
            }
            if self.plugin_config.strip_particles {
                if self.plugin_config.keep_telegraph_effects && matches!(effect_type, 4 | 5 | 23 | 39) {
                    return false;
                }
                return true;
            }
        }
        if pkt_id == PKT_PLAYSOUND && self.plugin_config.anti_lag_enabled && self.plugin_config.mute_other_sounds {
            return true;
        }
        if pkt_id == PKT_NOTIFICATION && self.plugin_config.anti_lag_enabled {
            if self.plugin_config.strip_teleport_fx && body.windows(11).any(|w| w == b"s.no_effect") {
                return true;
            }
            if self.plugin_config.strip_exp_popups
                && (body.windows(13).any(|w| w == b"s.plus_symbol") || body.windows(3).any(|w| w == b"exp"))
            {
                return true;
            }
        }
        if pkt_id == PKT_ALLYSHOOT && self.plugin_config.anti_lag_enabled && self.plugin_config.strip_projectile_visuals {
            return true;
        }
        if pkt_id == PKT_TEXT && self.plugin_config.chat_filter_enabled {
            let mut r = PacketReader::new(body);
            let name = r.read_string();
            let _obj_id = r.read_i32();
            let _stars = r.read_i16();
            let _bubble = r.read_byte();
            let _recipient = r.read_string();
            let text = r.read_string();
            let lower = text.to_lowercase();
            let name_lower = name.trim().to_lowercase();
            if self.plugin_config.block_oryx && name_lower.contains("oryx") {
                return true;
            }
            if self.plugin_config.block_server_msg
                && (name_lower.is_empty() || name_lower == "*" || name_lower.starts_with('#') || name_lower == "[server]")
            {
                return true;
            }
            if self.plugin_config.block_ads {
                if lower.contains("dsc.gg")
                    || lower.contains("discord.gg")
                    || lower.contains(".gg/")
                    || lower.contains("famazon")
                    || lower.contains("rotmg.club")
                    || lower.contains("oryxshop")
                    || lower.contains("realmpower")
                    || lower.contains("realmkings")
                    || lower.contains("realmstock")
                    || lower.contains("rotmg.org")
                    || lower.contains("lifepot")
                    || lower.contains("oryx.ln")
                    || lower.contains("realmgods")
                    || lower.contains("rpgstash")
                    || lower.contains("realmbags")
                    || (lower.contains("<sprite name=shiny>") && (lower.contains(".gg") || lower.contains("cheap") || lower.contains("services")))
                {
                    return true;
                }
            }
        }
        false
    }

    /// Feed raw TCP bytes received FROM THE GAME SERVER.
    /// Returns parsed events only. The caller forwards the original raw bytes
    /// to the client UNTOUCHED — this is the passthrough architecture.
    /// No buffering delay: every byte from the server reaches the client immediately.
    pub fn on_server_data(&mut self, raw: &[u8]) -> Vec<ParsedEvent> {
        self.server_buf.extend_from_slice(raw);
        let mut events = Vec::new();
        self.drain_server_packets(&mut events);
        events
    }

    /// Feed raw TCP bytes received FROM THE GAME CLIENT.
    pub fn on_client_data(&mut self, raw: &[u8]) -> Vec<ParsedEvent> {
        self.client_buf.extend_from_slice(raw);
        let mut events = Vec::new();
        self.drain_client_packets(&mut events);
        events
    }

    /// Parse complete server→client packets for game state extraction.
    /// Parsing only — raw bytes are forwarded by the caller untouched.
    fn drain_server_packets(&mut self, events: &mut Vec<ParsedEvent>) {
        loop {
            if self.server_buf.len() < 4 { break; }
            let pkt_len = u32::from_be_bytes([
                self.server_buf[0], self.server_buf[1],
                self.server_buf[2], self.server_buf[3],
            ]) as usize;
            if pkt_len < 5 || pkt_len > 1_000_000 {
                self.server_buf.clear();
                break;
            }
            if self.server_buf.len() < pkt_len { break; }

            let mut pkt = self.server_buf[..pkt_len].to_vec();
            self.server_buf.drain(..pkt_len);

            // Decrypt body for parsing.
            self.server_recv_cipher.cipher(&mut pkt, 5);

            let pkt_id = pkt[4];
            self.dispatch_server_packet(pkt_id, &pkt[5..], events);
        }
    }

    /// Parse complete client→server packets (cipher sync / future use).
    fn drain_client_packets(&mut self, events: &mut Vec<ParsedEvent>) {
        let _ = events;
        loop {
            if self.client_buf.len() < 4 { break; }
            let pkt_len = u32::from_be_bytes([
                self.client_buf[0], self.client_buf[1],
                self.client_buf[2], self.client_buf[3],
            ]) as usize;
            if pkt_len < 5 || pkt_len > 1_000_000 { self.client_buf.clear(); break; }
            if self.client_buf.len() < pkt_len { break; }

            let mut pkt = self.client_buf[..pkt_len].to_vec();
            self.client_buf.drain(..pkt_len);
            self.client_recv_cipher.cipher(&mut pkt, 5);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════
    // PROXY-SIDE PACKET REWRITING
    // ═══════════════════════════════════════════════════════════════════════

    /// Attempt to rewrite a server packet body for proxy-side plugins.
    /// Returns Some(new_body) if modified, None to use original.
    fn rewrite_server_packet(&mut self, pkt_id: u8, body: &[u8]) -> Option<Vec<u8>> {
        let anti_lag_sig = (
            self.plugin_config.anti_lag_enabled,
            self.plugin_config.hide_other_players,
            self.plugin_config.show_guild_players,
            self.plugin_config.ally_player_size,
            self.plugin_config.local_player_size,
            self.plugin_config.pet_visibility,
        );
        if anti_lag_sig != self.last_anti_lag_sig {
            self.last_anti_lag_sig = anti_lag_sig;
            self.pending_antilag_refresh = true;
        }
        let needs_stat_rewrite = self.plugin_config.glow_mode != GlowMode::Off
            || self.plugin_config.anti_debuff_effects1_mask != 0
            || self.plugin_config.anti_debuff_effects2_mask != 0
            || self.plugin_config.spoof_name
            || self.plugin_config.spoof_stars
            || self.plugin_config.spoof_guild
            || self.plugin_config.anti_lag_enabled
            || self.pending_antilag_refresh
            || self.plugin_config.big_portals
            || (self.plugin_config.auto_loot_enabled && self.plugin_config.big_loot_bags);
        if !needs_stat_rewrite {
            return None;
        }
        match pkt_id {
            PKT_UPDATE => self.rewrite_update(body),
            PKT_NEWTICK => {
                let res = self.rewrite_newtick(body);
                self.pending_antilag_refresh = false;
                res
            }
            _ => None,
        }
    }

    /// Rewrite RECONNECT: store real target, redirect game client back to proxy.
    /// Format: [string name][string host][u16 port][i32 gameId][i32 keyTime][byteArray16 key][trailing...]
    #[allow(dead_code)]
    fn rewrite_reconnect(&mut self, body: &[u8]) -> Option<Vec<u8>> {
        let mut r = PacketReader::new(body);
        let name = r.read_string();
        let host = r.read_string();
        let port = r.read_u16();
        let game_id = r.read_i32();
        let key_time = r.read_i32();
        let key = r.read_byte_array16();

        // Store the real target — the proxy will use this for the next connection.
        eprintln!("[parser] RECONNECT: storing target {}:{} (gameId={}, keyTime={}, keyLen={})",
            host, port, game_id, key_time, key.len());
        self.pending_reconnect = Some(ReconnectTarget {
            host: host.clone(),
            port,
            game_id,
            key_time,
            key: key.clone(),
        });

        // Rewrite: redirect to our proxy at 127.0.0.1:2050
        let mut w = PacketWriter::new();
        w.write_string(&name);
        w.write_string("127.0.0.1");
        w.write_u16(2050);
        w.write_i32(game_id);
        w.write_i32(key_time);
        // Replace key with a marker (the proxy will restore the real key on the HELLO)
        w.write_i16(key.len() as i16);
        w.write_raw(&key);
        // Copy any trailing bytes
        if r.pos < r.buf.len() {
            w.write_raw(&r.buf[r.pos..]);
        }

        eprintln!("[parser] RECONNECT: rewritten to 127.0.0.1:2050");
        Some(w.finish())
    }

    /// Rewrite UPDATE packet: modify player's stats in newObjs.
    #[allow(dead_code)]
    fn rewrite_update(&self, body: &[u8]) -> Option<Vec<u8>> {
        let mut r = PacketReader::new(body);
        let mut w = PacketWriter::new();

        // position (Location = 2 floats)
        w.write_float(r.read_float());
        w.write_float(r.read_float());
        // levelType
        w.write_byte(r.read_byte());

        // tiles
        let tile_count = r.read_compressed_int().clamp(0, 10_000);
        w.write_compressed_int(tile_count);
        for _ in 0..tile_count {
            // x:i16, y:i16, type:u16
            w.write_i16(r.read_i16());
            w.write_i16(r.read_i16());
            w.write_u16(r.read_u16());
        }

        // newObjs: entities
        let obj_count = r.read_compressed_int().clamp(0, 5_000);
        w.write_compressed_int(obj_count);
        let mut modified = false;
        for _ in 0..obj_count {
            let obj_type = r.read_u16();
            w.write_u16(obj_type);
            let did_modify = self.read_and_rewrite_status(&mut r, &mut w, Some(obj_type));
            if did_modify { modified = true; }
        }

        // drops
        let drop_count = r.read_compressed_int().clamp(0, 5_000);
        w.write_compressed_int(drop_count);
        for _ in 0..drop_count {
            w.write_compressed_int(r.read_compressed_int());
        }

        // Copy any remaining bytes (future fields we don't parse)
        if r.pos < r.buf.len() {
            w.write_raw(&r.buf[r.pos..]);
        }

        if modified { Some(w.finish()) } else { None }
    }

    /// Rewrite NEWTICK packet: modify player's stats in statuses.
    #[allow(dead_code)]
    fn rewrite_newtick(&self, body: &[u8]) -> Option<Vec<u8>> {
        let mut r = PacketReader::new(body);
        let mut w = PacketWriter::new();

        // tickId:i32, tickTime:i32, serverRealTimeMs:u32, serverLastRttMs:u16
        w.write_i32(r.read_i32());
        w.write_i32(r.read_i32());
        w.write_u32(r.read_u32());
        w.write_i16(r.read_i16()); // u16 but read as i16

        // statuses — NEWTICK uses int16 for count!
        let status_count = r.read_i16().max(0).min(5_000);
        let mut sw = PacketWriter::new();
        let mut seen_ids = std::collections::HashSet::with_capacity(status_count as usize + 32);
        let mut modified = false;
        let mut total_count = status_count;

        for _ in 0..status_count {
            let (did_modify, obj_id) = self.read_and_rewrite_status_tracked(&mut r, &mut sw, None);
            seen_ids.insert(obj_id);
            if did_modify { modified = true; }
        }

        if self.pending_antilag_refresh {
            let cfg = &self.plugin_config;
            let write_size_entry = |out: &mut PacketWriter, oid: i32, x: f32, y: f32, sz: i32| {
                out.write_compressed_int(oid);
                out.write_float(x);
                out.write_float(y);
                out.write_compressed_int(1);
                out.write_byte(STAT_SIZE);
                out.write_compressed_int(sz);
                out.write_compressed_int(0);
            };

            if self.player.object_id > 0 && !seen_ids.contains(&self.player.object_id) {
                let sz = if cfg.anti_lag_enabled { cfg.local_player_size } else { 100 };
                write_size_entry(&mut sw, self.player.object_id, self.player.x, self.player.y, sz);
                total_count += 1;
                modified = true;
            }

            for ent in self.entities.values() {
                if ent.object_id == self.player.object_id || seen_ids.contains(&ent.object_id) {
                    continue;
                }
                if ent.is_player {
                    let is_guildmate = !self.player.guild.is_empty() && ent.guild == self.player.guild;
                    let sz = if cfg.anti_lag_enabled {
                        if is_guildmate {
                            if !cfg.show_guild_players && cfg.hide_other_players {
                                0
                            } else if cfg.ally_player_size != 100 {
                                cfg.ally_player_size
                            } else {
                                ent.base_size
                            }
                        } else if cfg.hide_other_players {
                            0
                        } else {
                            ent.base_size
                        }
                    } else {
                        ent.base_size
                    };
                    write_size_entry(&mut sw, ent.object_id, ent.x, ent.y, sz);
                    total_count += 1;
                    modified = true;
                } else if ent.is_pet {
                    let sz = if cfg.anti_lag_enabled && cfg.pet_visibility > 0 { 0 } else { ent.base_size };
                    write_size_entry(&mut sw, ent.object_id, ent.x, ent.y, sz);
                    total_count += 1;
                    modified = true;
                }
            }
        }

        w.write_i16(total_count);
        let sw_bytes = sw.finish();
        w.write_raw(&sw_bytes);

        // Copy remaining
        if r.pos < r.buf.len() {
            w.write_raw(&r.buf[r.pos..]);
        }

        if modified { Some(w.finish()) } else { None }
    }

    fn read_and_rewrite_status(&self, r: &mut PacketReader, w: &mut PacketWriter, obj_type: Option<u16>) -> bool {
        self.read_and_rewrite_status_tracked(r, w, obj_type).0
    }

    /// Read a Status from `r`, write it (possibly modified) to `w`.
    /// Returns (modified, obj_id).
    #[allow(dead_code)]
    fn read_and_rewrite_status_tracked(&self, r: &mut PacketReader, w: &mut PacketWriter, obj_type: Option<u16>) -> (bool, i32) {
        let obj_id = r.read_compressed_int();
        let x = r.read_float();
        let y = r.read_float();
        let stat_count = r.read_compressed_int().clamp(0, 500);

        // Read all stats for this entity (preserving stack_count).
        let mut stats: Vec<(u8, i32, String, i32)> = Vec::with_capacity(stat_count as usize);
        for _ in 0..stat_count {
            let stat_id = r.read_byte();
            let (int_val, str_val) = if is_string_stat(stat_id) {
                (0, r.read_string())
            } else {
                (r.read_compressed_int(), String::new())
            };
            let stack_count = r.read_compressed_int();
            stats.push((stat_id, int_val, str_val, stack_count));
        }

        let is_player = obj_id == self.player.object_id && self.player.object_id > 0;
        let mut modified = false;

        if is_player {
            // ── Glow rewriting ──
            if self.plugin_config.glow_mode != GlowMode::Off {
                modified |= self.apply_glow_rewrite(&mut stats);
            }

            // ── Anti-debuff bit clearing ──
            if self.plugin_config.anti_debuff_effects1_mask != 0 {
                modified |= Self::apply_debuff_clear(&mut stats, STAT_EFFECTS, self.plugin_config.anti_debuff_effects1_mask);
            }
            if self.plugin_config.anti_debuff_effects2_mask != 0 {
                modified |= Self::apply_debuff_clear(&mut stats, STAT_EFFECTS2, self.plugin_config.anti_debuff_effects2_mask);
            }

            // ── Name / Stars / Guild spoofing ──
            if self.plugin_config.spoof_name && !self.plugin_config.displayed_name.is_empty() {
                modified |= upsert_str_stat(&mut stats, STAT_NAME, &self.plugin_config.displayed_name);
            }
            if self.plugin_config.spoof_stars {
                modified |= upsert_int_stat(&mut stats, STAT_STARS, self.plugin_config.displayed_stars);
            }
            if self.plugin_config.spoof_guild {
                modified |= upsert_str_stat(&mut stats, STAT_GUILD_NAME, &self.plugin_config.displayed_guild);
            }
            if self.plugin_config.anti_lag_enabled && self.plugin_config.local_player_size != 100 {
                modified |= upsert_int_stat(&mut stats, STAT_SIZE, self.plugin_config.local_player_size);
            } else if self.pending_antilag_refresh {
                modified |= upsert_int_stat(&mut stats, STAT_SIZE, 100);
            }
        } else {
            let ent_opt = self.entities.get(&obj_id);
            let resolved_obj_type = obj_type.or_else(|| ent_opt.map(|e| e.object_type));
            if self.plugin_config.big_loot_bags {
                if resolved_obj_type.map(|t| should_scale_bag(t, self.plugin_config.bag_scale_filter)).unwrap_or(false) {
                    modified |= upsert_int_stat(&mut stats, STAT_SIZE, self.plugin_config.bag_scale.clamp(50, 300));
                }
            }
            if self.plugin_config.big_portals {
                let is_portal = ent_opt.map(|e| e.is_portal).unwrap_or(false)
                    || stats.iter().any(|(id, _, s, _)| *id == STAT_NAME && s.contains("Portal"));
                if is_portal {
                    modified |= upsert_int_stat(&mut stats, STAT_SIZE, self.plugin_config.portal_scale.clamp(100, 350));
                }
            }
            if self.plugin_config.anti_lag_enabled || self.pending_antilag_refresh {
                let is_other_player = stats.iter().any(|(id, _, _, _)| *id == STAT_STARS)
                    || ent_opt.map(|e| e.is_player).unwrap_or(false);
                if is_other_player {
                    let guild_name = stats.iter()
                        .find(|(id, _, _, _)| *id == STAT_GUILD_NAME)
                        .map(|(_, _, s, _)| s.as_str())
                        .or_else(|| ent_opt.map(|e| e.guild.as_str()))
                        .unwrap_or("");
                    let is_guildmate = !self.player.guild.is_empty() && guild_name == self.player.guild;
                    let stars = stats.iter()
                        .find(|(id, _, _, _)| *id == STAT_STARS)
                        .map(|(_, iv, _, _)| *iv)
                        .or_else(|| ent_opt.map(|e| e.stars))
                        .unwrap_or(0);
                    let hidden_by_stars = self.plugin_config.min_stars_to_show > 0
                        && stars < self.plugin_config.min_stars_to_show;
                    let base_sz = ent_opt.map(|e| e.base_size).unwrap_or(100);
                    if self.plugin_config.anti_lag_enabled {
                        if is_guildmate {
                            if !self.plugin_config.show_guild_players
                                && (self.plugin_config.hide_other_players || hidden_by_stars)
                            {
                                modified |= upsert_int_stat(&mut stats, STAT_SIZE, 0);
                            } else if self.plugin_config.ally_player_size != 100 {
                                modified |= upsert_int_stat(&mut stats, STAT_SIZE, self.plugin_config.ally_player_size);
                            } else if self.pending_antilag_refresh {
                                modified |= upsert_int_stat(&mut stats, STAT_SIZE, base_sz);
                            }
                        } else if self.plugin_config.hide_other_players || hidden_by_stars {
                            modified |= upsert_int_stat(&mut stats, STAT_SIZE, 0);
                        } else if self.pending_antilag_refresh {
                            modified |= upsert_int_stat(&mut stats, STAT_SIZE, base_sz);
                        }
                    } else if self.pending_antilag_refresh {
                        modified |= upsert_int_stat(&mut stats, STAT_SIZE, base_sz);
                    }
                } else {
                    let is_pet = stats.iter().any(|(id, _, _, _)| matches!(*id, STAT_PET_INSTANCE_ID | 78 | 79 | 81))
                        || ent_opt.map(|e| e.is_pet).unwrap_or(false);
                    if is_pet {
                        let hide_pet = if self.plugin_config.anti_lag_enabled {
                            match self.plugin_config.pet_visibility {
                                2 => true, // Hide All Pets
                                1 => self.my_pet_object_id != Some(obj_id), // Hide Ally Pets (keep own)
                                _ => false,
                            }
                        } else {
                            false
                        };
                        if hide_pet {
                            modified |= upsert_int_stat(&mut stats, STAT_SIZE, 0);
                        } else if self.pending_antilag_refresh || (self.plugin_config.anti_lag_enabled && self.plugin_config.pet_visibility == 1 && self.my_pet_object_id == Some(obj_id)) {
                            let base_sz = ent_opt.map(|e| e.base_size).unwrap_or(100);
                            modified |= upsert_int_stat(&mut stats, STAT_SIZE, base_sz);
                        }
                    }
                }
            }
        }

        // Write the status entry.
        w.write_compressed_int(obj_id);
        w.write_float(x);
        w.write_float(y);
        w.write_compressed_int(stats.len() as i32);
        for (sid, ival, sval, stack_count) in &stats {
            w.write_byte(*sid);
            if is_string_stat(*sid) {
                w.write_string(sval);
            } else {
                w.write_compressed_int(*ival);
            }
            w.write_compressed_int(*stack_count);
        }

        (modified, obj_id)
    }

    /// Apply glow stat rewriting: upsert STAT_GLOWING and STAT_SUPPORTER.
    fn apply_glow_rewrite(&self, stats: &mut Vec<(u8, i32, String, i32)>) -> bool {
        let mode = self.plugin_config.glow_mode;
        let mut changed = false;

        match mode {
            GlowMode::Red => {
                changed |= upsert_int_stat(stats, STAT_GLOWING, RED_GLOW_VALUE);
            }
            GlowMode::Purple => {
                let current_supporter = stats.iter()
                    .find(|(id, _, _, _)| *id == STAT_SUPPORTER)
                    .map(|(_, v, _, _)| *v)
                    .unwrap_or(0);
                let val = if current_supporter > 0 { current_supporter } else { PURPLE_GLOW_VALUE };
                changed |= upsert_int_stat(stats, STAT_SUPPORTER, val);
            }
            GlowMode::Custom(rgb) => {
                changed |= upsert_int_stat(stats, STAT_GLOWING, rgb);
            }
            GlowMode::Off => {}
        }

        changed
    }

    /// Clear debuff bits from an effects stat.
    fn apply_debuff_clear(stats: &mut Vec<(u8, i32, String, i32)>, stat_id: u8, clear_mask: u32) -> bool {
        if let Some(entry) = stats.iter_mut().find(|(id, _, _, _)| *id == stat_id) {
            let old = entry.1;
            entry.1 = old & !(clear_mask as i32);
            return entry.1 != old;
        }
        false
    }

    fn dispatch_server_packet(
        &mut self,
        id: u8,
        body: &[u8],
        events: &mut Vec<ParsedEvent>,
    ) {
        match id {
            PKT_CREATESUCCESS => self.parse_create_success(body, events),
            PKT_UPDATE => self.parse_update(body, events),
            PKT_NEWTICK => self.parse_newtick(body, events),
            PKT_MAPINFO => self.parse_mapinfo(body, events),
            PKT_RECONNECT => self.parse_reconnect(body, events),
            PKT_DEATH => self.parse_death(body, events),
            PKT_TEXT => self.parse_text(body, events),
            PKT_ENEMYSHOOT => self.parse_enemyshoot(body, events),
            PKT_AOE => self.parse_aoe(body, events),
            PKT_GOTO => self.parse_goto(body),
            PKT_DAMAGE => self.parse_damage(body, events),
            PKT_QUESTOBJID if body.len() >= 4 => {
                let mut r = PacketReader::new(body);
                self.quest_object_id = Some(r.read_i32());
            }
            PKT_REALM_HERO_LEFT_MSG if body.len() >= 4 => {
                let mut r = PacketReader::new(body);
                events.push(ParsedEvent::RealmHeroesLeft(r.read_i32()));
            }
            PKT_TRADESTART => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                LAST_TRADE_CHANGE_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
                events.push(ParsedEvent::TradeStarted);
            }
            PKT_TRADECHANGED | PKT_TRADEACCEPTED_S2C => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                LAST_TRADE_CHANGE_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
            }
            PKT_TRADEDONE => {
                LAST_TRADE_CHANGE_MS.store(0, std::sync::atomic::Ordering::Relaxed);
                events.push(ParsedEvent::TradeEnded);
            }
            PKT_VAULT_CONTENT => {
                if self.parse_vault_content(body) {
                    events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
                }
            }
            PKT_FAILURE => {
                let mut r = PacketReader::new(body);
                let err_id = if r.remaining() >= 4 { r.read_i32() } else { -1 };
                let err_desc = if r.remaining() >= 2 { r.read_string() } else { String::new() };
                crate::dlog!("[parser] S→C FAILURE errorId={} desc=\"{}\"", err_id, err_desc);
            }
            PKT_ALLYSHOOT | PKT_SHOWEFFECT | PKT_PONG | PKT_USEITEM | PKT_INVENTORYSWAP | PKT_NOTIFICATION | 69 | 114 | 120 | 165 | 169 => {}
            _ => {
                if self.player.map_name.eq_ignore_ascii_case("Vault") && body.len() >= 18 && self.parse_vault_content(body) {
                    crate::dlog!("[parser] Auto-detected VaultContent packet id={} len={}", id, body.len());
                    events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
                } else if !SEEN_UNKNOWN_S2C[id as usize].swap(true, std::sync::atomic::Ordering::Relaxed) {
                    let (hex, ascii) = format_packet_preview(body);
                    crate::dlog!("[pkt-scan S→C] NEW id={} len={} hex=[{}] ascii=\"{}\"", id, body.len(), hex, ascii);
                    events.push(ParsedEvent::NewPacketDiscovered {
                        dir: "S->C",
                        id,
                        len: body.len(),
                        hex,
                        ascii,
                    });
                }
            }
        }
    }

    // ── Packet parsers ───────────────────────────────────────────────────

    /// CREATESUCCESS (101): objectId:i32, charId:i32, stats:string
    ///
    /// This fires when the player enters a map with a character.  Switching
    /// characters goes through the char-select screen which triggers a new
    /// CREATESUCCESS, so we **fully reset** the player state here — otherwise
    /// stale backpack / inventory / stat data from the previous character bleeds
    /// through (the original Electron client creates a brand-new PlayerData per
    /// connection for the same reason).
    fn parse_create_success(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let object_id = r.read_i32();
        let char_id = r.read_i32();
        // `stats` is a string but we don't need it — the UPDATE that follows
        // has the full stat dump.

        // Keep server + map name + vault snapshots across character switches.
        let server = std::mem::take(&mut self.player.server);
        let map_name = std::mem::take(&mut self.player.map_name);
        let vault_items = std::mem::take(&mut self.player.vault_items);
        let gift_items = std::mem::take(&mut self.player.gift_items);
        let potion_items = std::mem::take(&mut self.player.potion_items);

        // Full reset — prevents stale backpack/inventory/stats from prior char
        self.player = PlayerState::default();
        self.player.object_id = object_id;
        self.player.char_id = char_id;
        self.player.alive = true;
        self.player.server = server;
        self.player.map_name = map_name;
        self.player.vault_items = vault_items;
        self.player.gift_items = gift_items;
        self.player.potion_items = potion_items;

        eprintln!("[parser] CREATESUCCESS: objectId={}, charId={} — player state reset", object_id, char_id);
        events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
    }

    /// VAULT_CONTENT: lastPacket:bool, vaultObjId:CompressedInt, giftObjId:CompressedInt,
    /// potionObjId:CompressedInt, vaultItems:CompressedInt[], giftItems:CompressedInt[],
    /// potionItems:CompressedInt[], vaultUpgradeCost:i16, potionUpgradeCost:i16, currentPotionMax:i16, nextPotionMax:i16
    pub fn parse_vault_content(&mut self, body: &[u8]) -> bool {
        if body.len() < 12 {
            return false;
        }
        let mut r = PacketReader::new(body);
        let _last_packet = r.read_bool();
        let _vault_obj_id = r.read_compressed_int();
        let _gift_obj_id = r.read_compressed_int();
        let _potion_obj_id = r.read_compressed_int();

        let read_item_vec = |rd: &mut PacketReader<'_>, max_cap: i32| -> Option<Vec<i32>> {
            if rd.remaining() < 1 {
                return None;
            }
            let len = rd.read_compressed_int();
            if len < 0 || len > max_cap || (len as usize) > rd.remaining() {
                return None;
            }
            let mut out = Vec::with_capacity(len as usize);
            for _ in 0..len {
                if rd.remaining() == 0 {
                    return None;
                }
                out.push(rd.read_compressed_int());
            }
            Some(out)
        };

        let Some(vault_items) = read_item_vec(&mut r, 1024) else { return false };
        let Some(gift_items) = read_item_vec(&mut r, 4096) else { return false };
        let Some(potion_items) = read_item_vec(&mut r, 512) else { return false };
        // Trailer is 4 x i16 (8 bytes) in standard Exalt VaultContent
        if r.remaining() < 6 || r.remaining() > 24 {
            return false;
        }
        self.player.vault_items = vault_items;
        self.player.gift_items = gift_items;
        self.player.potion_items = potion_items;
        true
    }

    /// UPDATE (42): position:Location, levelType:byte, tiles:array, newObjs:array, drops:array
    fn parse_update(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);

        // position (Location = 2 floats)
        let _px = r.read_float();
        let _py = r.read_float();
        // levelType
        let _level_type = r.read_byte();

        // tiles: array of Tile (sanity cap: 10000)
        let tile_count = r.read_compressed_int().clamp(0, 10_000);
        for _ in 0..tile_count {
            r.skip(2 + 2 + 2); // x:i16, y:i16, type:u16
        }

        // newObjs: array of Entity (sanity cap: 5000)
        let new_obj_count = r.read_compressed_int().clamp(0, 5_000);
        let mut found_self = false;
        for _ in 0..new_obj_count {
            let (obj_type, obj_id, x, y, stats) = Self::read_entity(&mut r);
            if obj_id == self.player.object_id {
                self.player.x = x;
                self.player.y = y;
                if obj_type != 0 {
                    self.player.object_type = obj_type;
                    self.player.class_name = class_name(obj_type).to_string();
                }
                for (sid, ival, sval, sc) in &stats {
                    self.player.apply_stat(*sid, *ival, sval, *sc);
                    if self.loot_gate.in_flight.is_some()
                        && ((*sid >= STAT_INV0 && *sid <= STAT_INV0 + 11)
                            || (*sid >= STAT_BACKPACK0 && *sid <= STAT_BACKPACK0 + 15)
                            || (*sid >= STAT_QUICKSLOT0 && *sid <= STAT_QUICKSLOT0 + 2))
                    {
                        self.loot_gate.confirm(now_epoch_ms());
                    }
                }
                found_self = true;
                let extra_stats: Vec<String> = stats.iter()
                    .filter(|(sid, _, _, _)| {
                        !matches!(*sid,
                            STAT_MAX_HP | STAT_HP | STAT_MAX_MP | STAT_MP | STAT_LEVEL
                            | STAT_ATTACK | STAT_DEFENSE | STAT_SPEED | STAT_VITALITY
                            | STAT_WISDOM | STAT_DEXTERITY | STAT_STARS | STAT_NAME
                            | STAT_CURRENT_FAME | STAT_MAX_HP_BOOST | STAT_MAX_MP_BOOST
                            | STAT_ATTACK_BOOST | STAT_DEFENSE_BOOST | STAT_SPEED_BOOST
                            | STAT_VITALITY_BOOST | STAT_WISDOM_BOOST | STAT_DEXTERITY_BOOST
                            | STAT_GUILD_NAME | STAT_HAS_BACKPACK | STAT_SKIN | STAT_TEXTURE
                            | STAT_SIZE | STAT_PET_INSTANCE_ID | STAT_GLOWING | STAT_SUPPORTER
                            | STAT_EFFECTS | STAT_EFFECTS2 | STAT_BACKPACK_TIER
                        )
                        && !(*sid >= STAT_INV0 && *sid <= STAT_INV0 + 11)
                        && !(*sid >= STAT_BACKPACK0 && *sid <= STAT_BACKPACK0 + 15)
                        && !(*sid >= STAT_QUICKSLOT0 && *sid <= STAT_QUICKSLOT0 + 2)
                    })
                    .map(|(sid, ival, sval, _)| {
                        if sval.is_empty() { format!("{sid}={ival}") } else { format!("{sid}=\"{sval}\"") }
                    })
                    .collect();
                if !extra_stats.is_empty() {
                    crate::dlog!("[parser] self UPDATE extra stats (skin={}): {}", self.player.skin, extra_stats.join(", "));
                }
                crate::dlog!(
                    "[parser] self UPDATE stats: hp={}/{} (+{}) mp={}/{} (+{}) atk={} (+{}) def={} (+{}) spd={} (+{}) dex={} (+{}) vit={} (+{}) wis={} (+{})",
                    self.player.hp, self.player.max_hp, self.player.max_hp_boost,
                    self.player.mp, self.player.max_mp, self.player.max_mp_boost,
                    self.player.atk, self.player.atk_boost,
                    self.player.def, self.player.def_boost,
                    self.player.spd, self.player.spd_boost,
                    self.player.dex, self.player.dex_boost,
                    self.player.vit, self.player.vit_boost,
                    self.player.wis, self.player.wis_boost,
                );
            } else {
                let mut ent = TrackedEntity {
                    object_id: obj_id,
                    object_type: obj_type,
                    x,
                    y,
                    hp: 0,
                    max_hp: 0,
                    name: String::new(),
                    guild: String::new(),
                    base_size: 100,
                    bag_slots: [-1; 8],
                    effects: 0,
                    effects2: 0,
                    spawned_at: Instant::now(),
                    is_player: false,
                    stars: 0,
                    is_pet: false,
                    is_portal: false,
                    pet_instance_id: 0,
                };
                for (sid, ival, sval, _) in &stats {
                    match *sid {
                        STAT_HP => ent.hp = *ival,
                        STAT_MAX_HP => ent.max_hp = *ival,
                        STAT_EFFECTS => ent.effects = *ival as u32,
                        STAT_EFFECTS2 => ent.effects2 = *ival as u32,
                        STAT_SIZE => ent.base_size = *ival,
                        STAT_NAME => {
                            if sval.contains("Portal") {
                                ent.is_portal = true;
                            }
                            ent.name = sval.clone();
                        }
                        STAT_GUILD_NAME => ent.guild = sval.clone(),
                        STAT_STARS => {
                            ent.is_player = true;
                            ent.stars = *ival;
                        }
                        STAT_PET_INSTANCE_ID => {
                            ent.is_pet = true;
                            ent.pet_instance_id = *ival;
                        }
                        78 | 79 | 81 => ent.is_pet = true,
                        s if s >= STAT_INV0 && s <= STAT_INV0 + 7 => {
                            ent.bag_slots[(s - STAT_INV0) as usize] = *ival;
                        }
                        _ => {}
                    }
                }
                if ent.is_pet {
                    if self.player.pet_instance_id > 0 && ent.pet_instance_id == self.player.pet_instance_id {
                        self.my_pet_object_id = Some(obj_id);
                    } else if self.my_pet_object_id.is_none() && self.player.object_id > 0 {
                        let dx = ent.x - self.player.x;
                        let dy = ent.y - self.player.y;
                        if dx * dx + dy * dy <= 6.25 {
                            self.my_pet_object_id = Some(obj_id);
                        }
                    }
                }
                if should_scale_bag(ent.object_type, 2) {
                    let is_white_or_red = matches!(ent.object_type, 0x50c | 0x510 | 0x6ac | 0x6c0);
                    let bag_label = match ent.object_type {
                        0x50c | 0x510 => "White Bag",
                        0x6ac | 0x6c0 => "Red Bag",
                        0x50f | 0x6bf => "Orange Bag (ST)",
                        0x50e | 0x6bc => "Gold Bag",
                        _ => "Blue Bag",
                    }
                    .to_string();
                    let items: Vec<String> = ent
                        .bag_slots
                        .iter()
                        .copied()
                        .filter(|&id| id > 0)
                        .map(item_name_by_id)
                        .collect();
                    events.push(ParsedEvent::RareBagSpawn {
                        bag_label,
                        is_white_or_red,
                        items,
                        map_name: self.player.map_name.clone(),
                    });
                }
                self.entities.insert(obj_id, ent);
            }
        }

        // drops: array of compressedInt (object IDs being removed, cap: 5000)
        let drop_count = r.read_compressed_int().clamp(0, 5_000);
        for _ in 0..drop_count {
            let dropped_id = r.read_compressed_int();
            self.entities.remove(&dropped_id);
        }

        if self.player.map_name.eq_ignore_ascii_case("Vault") {
            let mut chests: Vec<(i32, [i32; 8])> = self
                .entities
                .values()
                .filter(|e| !e.is_player && !e.is_pet && !e.is_portal && (e.object_type == 0x0504 || e.bag_slots.iter().any(|&x| x > 0)))
                .map(|e| (e.object_id, e.bag_slots))
                .collect();
            if !chests.is_empty() {
                chests.sort_by_key(|(id, _)| *id);
                self.player.vault_chests = chests;
            }
        }
        if found_self {
            events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
        }

        let now = Instant::now();
        let should_emit_portals = self.player.object_id > 0
            && self
                .last_portal_emit_at
                .map(|t| now.duration_since(t).as_millis() >= 500)
                .unwrap_or(true);
        if should_emit_portals {
            self.last_portal_emit_at = Some(now);
            let px = self.player.x;
            let py = self.player.y;
            let mut portals: Vec<PortalInfo> = self
                .entities
                .values()
                .filter(|e| e.is_portal && !e.name.is_empty())
                .map(|e| PortalInfo {
                    object_id: e.object_id,
                    object_type: e.object_type,
                    name: e.name.clone(),
                    x: e.x,
                    y: e.y,
                    distance: ((e.x - px).powi(2) + (e.y - py).powi(2)).sqrt(),
                })
                .collect();
            portals.sort_by(|a, b| a.distance.partial_cmp(&b.distance).unwrap_or(std::cmp::Ordering::Equal));
            events.push(ParsedEvent::PortalList(portals));
        }
    }

    /// NEWTICK (10): tickId:i32, tickTime:i32, serverRealTimeMs:u32, serverLastRttMs:u16, statuses:array
    fn parse_newtick(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let tick_id = r.read_i32();
        self.last_tick_id = tick_id;
        let _tick_time = r.read_i32();
        let _server_real_time = r.read_u32();
        let _server_last_rtt = r.read_u16();

        // statuses: array of Status — lengthType is int16, NOT compressedInt!
        let status_count = r.read_i16().max(0).min(5_000) as usize;
        let mut found_self = false;
        for _ in 0..status_count {
            let (obj_id, x, y, stats) = Self::read_status(&mut r);
            if obj_id == self.player.object_id {
                self.player.x = x;
                self.player.y = y;
                for (sid, ival, sval, sc) in &stats {
                    self.player.apply_stat(*sid, *ival, sval, *sc);
                    if self.loot_gate.in_flight.is_some()
                        && ((*sid >= STAT_INV0 && *sid <= STAT_INV0 + 11)
                            || (*sid >= STAT_BACKPACK0 && *sid <= STAT_BACKPACK0 + 15)
                            || (*sid >= STAT_QUICKSLOT0 && *sid <= STAT_QUICKSLOT0 + 2))
                    {
                        self.loot_gate.confirm(now_epoch_ms());
                    }
                }
                found_self = true;
                let extra_stats: Vec<String> = stats.iter()
                    .filter(|(sid, _, _, _)| {
                        !matches!(*sid,
                            STAT_MAX_HP | STAT_HP | STAT_MAX_MP | STAT_MP | STAT_LEVEL
                            | STAT_ATTACK | STAT_DEFENSE | STAT_SPEED | STAT_VITALITY
                            | STAT_WISDOM | STAT_DEXTERITY | STAT_STARS | STAT_NAME
                            | STAT_CURRENT_FAME | STAT_MAX_HP_BOOST | STAT_MAX_MP_BOOST
                            | STAT_ATTACK_BOOST | STAT_DEFENSE_BOOST | STAT_SPEED_BOOST
                            | STAT_VITALITY_BOOST | STAT_WISDOM_BOOST | STAT_DEXTERITY_BOOST
                            | STAT_GUILD_NAME | STAT_HAS_BACKPACK | STAT_SKIN | STAT_TEXTURE
                            | STAT_SIZE | STAT_PET_INSTANCE_ID | STAT_GLOWING | STAT_SUPPORTER
                            | STAT_EFFECTS | STAT_EFFECTS2 | STAT_BACKPACK_TIER
                        )
                        && !(*sid >= STAT_INV0 && *sid <= STAT_INV0 + 11)
                        && !(*sid >= STAT_BACKPACK0 && *sid <= STAT_BACKPACK0 + 15)
                        && !(*sid >= STAT_QUICKSLOT0 && *sid <= STAT_QUICKSLOT0 + 2)
                    })
                    .map(|(sid, ival, sval, _)| {
                        if sval.is_empty() { format!("{sid}={ival}") } else { format!("{sid}=\"{sval}\"") }
                    })
                    .collect();
                if !extra_stats.is_empty() {
                    crate::dlog!("[parser] self UPDATE extra stats (skin={}): {}", self.player.skin, extra_stats.join(", "));
                }
                crate::dlog!(
                    "[parser] self UPDATE stats: hp={}/{} (+{}) mp={}/{} (+{}) atk={} (+{}) def={} (+{}) spd={} (+{}) dex={} (+{}) vit={} (+{}) wis={} (+{})",
                    self.player.hp, self.player.max_hp, self.player.max_hp_boost,
                    self.player.mp, self.player.max_mp, self.player.max_mp_boost,
                    self.player.atk, self.player.atk_boost,
                    self.player.def, self.player.def_boost,
                    self.player.spd, self.player.spd_boost,
                    self.player.dex, self.player.dex_boost,
                    self.player.vit, self.player.vit_boost,
                    self.player.wis, self.player.wis_boost,
                );
            } else if let Some(ent) = self.entities.get_mut(&obj_id) {
                ent.x = x;
                ent.y = y;
                for (sid, ival, sval, _) in &stats {
                    match *sid {
                        STAT_HP => ent.hp = *ival,
                        STAT_MAX_HP => ent.max_hp = *ival,
                        STAT_EFFECTS => ent.effects = *ival as u32,
                        STAT_EFFECTS2 => ent.effects2 = *ival as u32,
                        STAT_NAME => ent.name = sval.clone(),
                        s if s >= STAT_INV0 && s <= STAT_INV0 + 7 => {
                            ent.bag_slots[(s - STAT_INV0) as usize] = *ival;
                        }
                        _ => {}
                    }
                }
            }
        }

        // Prune projectiles older than 12s
        let now = Instant::now();
        self.projectiles.retain(|_, p| now.duration_since(p.spawned_at).as_secs() < 12);

        events.push(ParsedEvent::NewTick);

        if self.player.map_name.eq_ignore_ascii_case("Vault") {
            let mut chests: Vec<(i32, [i32; 8])> = self
                .entities
                .values()
                .filter(|e| !e.is_player && !e.is_pet && !e.is_portal && (e.object_type == 0x0504 || e.bag_slots.iter().any(|&x| x > 0)))
                .map(|e| (e.object_id, e.bag_slots))
                .collect();
            if !chests.is_empty() {
                chests.sort_by_key(|(id, _)| *id);
                self.player.vault_chests = chests;
            }
        }
        if found_self {
            events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
        }

        let now = Instant::now();
        let should_emit_portals = self.player.object_id > 0
            && self
                .last_portal_emit_at
                .map(|t| now.duration_since(t).as_millis() >= 500)
                .unwrap_or(true);
        if should_emit_portals {
            self.last_portal_emit_at = Some(now);
            let px = self.player.x;
            let py = self.player.y;
            let mut portals: Vec<PortalInfo> = self
                .entities
                .values()
                .filter(|e| e.is_portal && !e.name.is_empty())
                .map(|e| PortalInfo {
                    object_id: e.object_id,
                    object_type: e.object_type,
                    name: e.name.clone(),
                    x: e.x,
                    y: e.y,
                    distance: ((e.x - px).powi(2) + (e.y - py).powi(2)).sqrt(),
                })
                .collect();
            portals.sort_by(|a, b| a.distance.partial_cmp(&b.distance).unwrap_or(std::cmp::Ordering::Equal));
            events.push(ParsedEvent::PortalList(portals));
        }

        self.maybe_queue_auto_loot(events);
        self.maybe_queue_auto_ability(events);
        self.maybe_queue_auto_eat(events);
    }

    fn maybe_queue_auto_eat(&mut self, events: &mut Vec<ParsedEvent>) {
        let is_quiet = (self.player.effects & 0x0000_0002) != 0;
        let quiet_just_cleared = self.was_quiet && !is_quiet;
        self.was_quiet = is_quiet;

        if self.plugin_config.auto_eat_thirsty_safe {
            return;
        }

        let quiet_mp_trigger = quiet_just_cleared
            && self.plugin_config.auto_ability_enabled
            && self.plugin_config.auto_ability_auto_drink_mp_after_quiet;

        if (!self.plugin_config.auto_eat_enabled && !quiet_mp_trigger)
            || (self.plugin_config.auto_eat_safe_zone_pause && self.in_safe_zone)
            || self.player.object_id <= 0
            || self.player.max_hp <= 0
            || self.player.max_mp <= 0
        {
            return;
        }
        let now = Instant::now();
        let cd_ms = self.plugin_config.auto_eat_cooldown_ms.max(250) as u128;
        if !quiet_mp_trigger {
            if let Some(last) = self.last_eat_at {
                if now.duration_since(last).as_millis() < cd_ms {
                    return;
                }
            }
        }

        let committed_dmg = if self.plugin_config.auto_eat_pre_eat {
            PREDICTED_INCOMING_DMG.load(std::sync::atomic::Ordering::Relaxed).max(0)
        } else {
            0
        };
        let reactive_hp = (self.player.hp * 100) <= (self.player.max_hp * self.plugin_config.auto_eat_hp_pct);
        let jit_deficit = should_jit_eat_hp(
            self.player.hp,
            self.player.max_hp,
            self.plugin_config.auto_eat_hp_pct,
            committed_dmg,
            100,
            crate::proxy::is_escaping(),
        );
        let mp_pct = (self.player.mp * 100) / self.player.max_mp;

        let is_sick = (self.player.effects & 0x0000_0008) != 0;
        let is_paused = (self.player.effects & 0x0000_0040) != 0;
        if is_paused {
            return;
        }
        let need_hp = self.plugin_config.auto_eat_enabled
            && self.plugin_config.auto_eat_hp_enabled
            && !is_sick
            && self.player.hp < self.player.max_hp
            && (reactive_hp || jit_deficit);
        let need_mp = !is_quiet
            && self.player.mp < self.player.max_mp
            && ((self.plugin_config.auto_eat_enabled
                && self.plugin_config.auto_eat_mp_enabled
                && mp_pct <= self.plugin_config.auto_eat_mp_pct)
                || (quiet_mp_trigger && mp_pct < self.plugin_config.auto_ability_mp_pct.max(25)));

        let find_slot = |want_hp: bool| -> Option<(i32, i32)> {
            let matches = |id: i32| if want_hp { is_hp_consumable(id) } else { is_mp_consumable(id) };
            if self.plugin_config.auto_eat_from_quickslots {
                for (idx, &(item_id, qty)) in self.player.quick_slots.iter().enumerate() {
                    let s = 1_000_000 + idx as i32;
                    if item_id > 0 && qty > 0 && matches(item_id) && !self.loot_gate.locked_slots.contains(&s) {
                        return Some((s, item_id));
                    }
                }
            }
            if self.plugin_config.auto_eat_from_inventory {
                for (idx, &item_id) in self.player.inventory.iter().enumerate() {
                    let s = 4 + idx as i32;
                    if item_id > 0 && matches(item_id) && !self.loot_gate.locked_slots.contains(&s) {
                        return Some((s, item_id));
                    }
                }
                if self.player.has_backpack {
                    let bp_len = (self.player.backpack_tier.clamp(0, 16) as usize).max(8);
                    for idx in 0..bp_len {
                        let s = 12 + idx as i32;
                        let item_id = self.player.backpack[idx];
                        if item_id > 0 && matches(item_id) && !self.loot_gate.locked_slots.contains(&s) {
                            return Some((s, item_id));
                        }
                    }
                }
            }
            None
        };

        let chosen = if need_hp {
            find_slot(true)
        } else if need_mp {
            find_slot(false)
        } else {
            None
        };

        if let Some((slot, item_id)) = chosen {
            self.last_eat_at = Some(now);
            crate::dlog!("[auto-eat] native UseTargeted slot={} item={} hp={}/{} mp={}/{}",
                slot, item_id, self.player.hp, self.player.max_hp, self.player.mp, self.player.max_mp);
            events.push(ParsedEvent::UseAbility(UseAbilityRequest {
                slot,
                item_id,
                x: self.player.x,
                y: self.player.y,
            }));
        }
    }

    fn maybe_queue_auto_ability(&mut self, events: &mut Vec<ParsedEvent>) {
        if !self.plugin_config.auto_ability_enabled
            || self.plugin_config.auto_ability_mundane_safe
            || (self.plugin_config.auto_ability_safe_zone_pause && self.in_safe_zone)
            || self.player.object_id <= 0
            || self.player.equipment[1] <= 0
            || self.player.max_mp <= 0
            || self.player.max_hp <= 0
            || self.player.x <= 0.0
            || self.player.y <= 0.0
            || (self.player.effects2 & 0x0001_0000) != 0 // Silenced
        {
            return;
        }
        let now = Instant::now();
        let item_id = self.player.equipment[1];

        // Detect whether the previous ability cast succeeded (MP dropped) or failed (MP unchanged).
        // Dynamically learn BOTH item MP cost and item cooldown per item_id across all classes.
        let mut failed_backoff_ms: u128 = 0;
        if let Some((prev_mp, prev_item, sent_at)) = self.last_ability_cast {
            if prev_item == item_id {
                if self.player.mp < prev_mp {
                    self.last_ability_succeeded_at = Some(now);
                    self.last_ability_cast = None;
                    if let Some(entry) = self.ability_learned_min_mp.get_mut(&item_id) {
                        if *entry > prev_mp {
                            *entry = prev_mp;
                        }
                    }
                } else if now.duration_since(sent_at).as_millis() >= 600 {
                    let elapsed_from_success = self
                        .last_ability_succeeded_at
                        .map(|t| sent_at.saturating_duration_since(t).as_millis());
                    if let Some(since_ok) = elapsed_from_success.filter(|&ms| ms < 10_000) {
                        // Failed soon after a successful cast -> item cooldown rejection
                        let learned_cd = (since_ok + 500).clamp(1500, 10_000);
                        let cd_entry = self.ability_learned_cooldown_ms.entry(item_id).or_insert(0);
                        if learned_cd > *cd_entry {
                            *cd_entry = learned_cd;
                        }
                    } else if prev_mp < self.player.max_mp {
                        // Failed without a recent cast while below max MP -> insufficient MP
                        let next_min = (prev_mp + 1).min(self.player.max_mp);
                        let mp_entry = self.ability_learned_min_mp.entry(item_id).or_insert(0);
                        if next_min > *mp_entry {
                            *mp_entry = next_min;
                        }
                    }
                    failed_backoff_ms = 2500;
                }
            } else {
                self.last_ability_cast = None;
                self.last_ability_succeeded_at = None;
            }
        }

        let learned_cd_ms = self.ability_learned_cooldown_ms.get(&item_id).copied().unwrap_or(0);
        let cd_ms = (self.plugin_config.auto_ability_cooldown_ms.max(500) as u128)
            .max(failed_backoff_ms)
            .max(learned_cd_ms);
        if let Some(last) = self.last_ability_at {
            if now.duration_since(last).as_millis() < cd_ms {
                return;
            }
        }
        let pred_dmg = PREDICTED_INCOMING_DMG.load(std::sync::atomic::Ordering::Relaxed).max(0);
        let danger_reserve = if pred_dmg > 0 { 15 } else { 0 };
        let mp_left_pct = (self.player.mp * 100) / self.player.max_mp;
        if mp_left_pct < (self.plugin_config.auto_ability_mp_pct + danger_reserve).min(95) {
            return;
        }
        if let Some(&min_mp) = self.ability_learned_min_mp.get(&item_id) {
            if self.player.mp < min_mp {
                return;
            }
        }
        let mp_pct = (self.player.mp * 100) / self.player.max_mp;
        if mp_pct < self.plugin_config.auto_ability_mp_pct {
            return;
        }

        // Resolve class preset: 0=Auto, 1=Healer, 2=Self-Buff, 3=Targeted DPS
        let preset = match self.plugin_config.auto_ability_class_preset {
            1..=3 => self.plugin_config.auto_ability_class_preset,
            _ => match self.player.object_type {
                784 | 799 | 801 => 1, // Priest (784), Paladin (799), Necromancer (801)
                768 | 796 | 797 | 806 | 818 => 2, // Rogue (768), Bard (796), Warrior (797), Ninja (806), Kensei (818)
                _ => 3, // Targeted DPS / Debuff
            },
        };

        let hp_pct = (self.player.hp * 100) / self.player.max_hp;
        let px = self.player.x;
        let py = self.player.y;

        const EFF_INVISIBLE: u32 = 0x0000_1000;
        const EFF_SPEEDY: u32 = 0x0000_4000;
        const EFF_HEALING: u32 = 0x0002_0000;
        const EFF_DAMAGING: u32 = 0x0004_0000;
        const EFF_BERSERK: u32 = 0x0008_0000;
        const EFF_NINJA_SPEEDY: u32 = 0x1000_0000;

        if preset == 1 {
            let ally_needs_heal = self.plugin_config.auto_ability_heal_allies && self.entities.values().any(|ent| {
                if !ent.is_player || ent.max_hp <= 0 || ent.hp <= 0 {
                    return false;
                }
                let dx = ent.x - px;
                let dy = ent.y - py;
                if dx * dx + dy * dy > 36.0 { // within 6 tiles
                    return false;
                }
                ((ent.hp * 100) / ent.max_hp) < self.plugin_config.auto_ability_min_heal_hp_pct
            });
            if hp_pct < self.plugin_config.auto_ability_min_heal_hp_pct || ally_needs_heal {
                // Necromancer (801) needs an enemy target to lifesteal; Priest/Paladin cast at self
                if self.player.object_type != 801 {
                    self.last_ability_at = Some(now);
                    self.last_ability_cast = Some((self.player.mp, item_id, now));
                    crate::dlog!("[auto-ability] heal cast item={} mp={}/{} hp={}/{} ally={}",
                        item_id, self.player.mp, self.player.max_mp, self.player.hp, self.player.max_hp, ally_needs_heal);
                    events.push(ParsedEvent::UseAbility(UseAbilityRequest {
                        slot: 1,
                        item_id,
                        x: px,
                        y: py,
                    }));
                    return;
                }
            } else if self.player.object_type == 784 {
                return;
            } else if self.player.object_type == 799 {
                // Paladin: refresh Damaging/Healing buff at self if expired
                if self.plugin_config.auto_ability_buff_refresh
                    && (self.player.effects & (EFF_DAMAGING | EFF_HEALING)) == (EFF_DAMAGING | EFF_HEALING)
                {
                    return;
                }
            }
        } else if preset == 2 {
            // Self-Buff classes (Warrior, Rogue, Bard, Ninja, Kensei): respect buff-duration tracking
            if self.plugin_config.auto_ability_buff_refresh {
                match self.player.object_type {
                    768 if (self.player.effects & EFF_INVISIBLE) != 0 => return,
                    797 if (self.player.effects & EFF_BERSERK) != 0 => return,
                    806 if (self.player.effects & (EFF_NINJA_SPEEDY | EFF_SPEEDY)) != 0 => return,
                    _ => {}
                }
            }
            if self.plugin_config.auto_ability_self_needs_target {
                let has_target = self.entities.values().any(|ent| {
                    if ent.is_player || ent.hp <= 0 || ent.max_hp <= 0 || is_bag_type(ent.object_type) {
                        return false;
                    }
                    if self.plugin_config.auto_ability_ignore_cubes && is_cube_entity(ent.object_type, &ent.name) {
                        return false;
                    }
                    let dx = ent.x - px;
                    let dy = ent.y - py;
                    dx * dx + dy * dy <= 110.0
                });
                if !has_target {
                    return;
                }
            }
            self.last_ability_at = Some(now);
            self.last_ability_cast = Some((self.player.mp, item_id, now));
            crate::dlog!("[auto-ability] self-buff cast class={} item={} mp={}/{} effects=0x{:08X}",
                self.player.object_type, item_id, self.player.mp, self.player.max_mp, self.player.effects);
            events.push(ParsedEvent::UseAbility(UseAbilityRequest {
                slot: 1,
                item_id,
                x: px,
                y: py,
            }));
            return;
        }

        // Mystic (803) orb self-target override
        if self.player.object_type == 803 && self.plugin_config.auto_ability_mystic_orb_target_self {
            if self.plugin_config.auto_ability_self_needs_target {
                let has_target = self.entities.values().any(|ent| {
                    !ent.is_player && ent.hp > 0 && ent.max_hp > 0 && !is_bag_type(ent.object_type)
                        && ((ent.x - px).powi(2) + (ent.y - py).powi(2)) <= 110.0
                });
                if !has_target {
                    return;
                }
            }
            self.last_ability_at = Some(now);
            self.last_ability_cast = Some((self.player.mp, item_id, now));
            crate::dlog!("[auto-ability] mystic self orb item={} mp={}/{}", item_id, self.player.mp, self.player.max_mp);
            events.push(ParsedEvent::UseAbility(UseAbilityRequest {
                slot: 1,
                item_id,
                x: px,
                y: py,
            }));
            return;
        }

        // Targeted DPS / Necromancer / Paladin offensive cast
        const ENEMY_UNTARGETABLE_MASK: u32 = 0x0020_0000 | 0x0080_0000 | 0x0100_0000; // Stasis | Invincible | Invulnerable
        let min_enemy_hp_pct = self.plugin_config.auto_ability_min_enemy_hp_pct;
        let mode = self.plugin_config.auto_ability_target_mode;
        let max_range_sq = if self.player.object_type == 798 { 25.0_f32 } else { 110.0_f32 }; // Knight 5t, others ~10.5t
        let mut best: Option<(f32, i32, f32, f32)> = None;
        for ent in self.entities.values() {
            if ent.is_player
                || ent.hp <= 0
                || ent.max_hp <= 0
                || is_bag_type(ent.object_type)
                || (ent.effects & ENEMY_UNTARGETABLE_MASK) != 0
                || (self.plugin_config.auto_ability_ignore_cubes && is_cube_entity(ent.object_type, &ent.name))
            {
                continue;
            }
            let e_hp_pct = (ent.hp * 100) / ent.max_hp;
            if e_hp_pct < min_enemy_hp_pct {
                continue;
            }
            let dx = ent.x - px;
            let dy = ent.y - py;
            let d2 = dx * dx + dy * dy;
            if d2 > max_range_sq {
                continue;
            }
            let better = match best {
                None => true,
                Some((bd2, bhp, _, _)) => match mode {
                    0 => ent.hp < bhp || (ent.hp == bhp && d2 < bd2),
                    1 => ent.hp > bhp || (ent.hp == bhp && d2 < bd2),
                    _ => d2 < bd2,
                },
            };
            if better {
                best = Some((d2, ent.hp, ent.x, ent.y));
            }
        }

        let (mut tx, mut ty) = match best {
            Some((_, _, ex, ey)) => {
                if self.plugin_config.auto_ability_min_enemy_group_size > 1 {
                    let group_count = self.entities.values().filter(|ent| {
                        !ent.is_player && ent.hp > 0 && ent.max_hp > 0 && !is_bag_type(ent.object_type)
                            && ((ent.x - ex).powi(2) + (ent.y - ey).powi(2)) <= 12.25
                    }).count() as i32;
                    if group_count < self.plugin_config.auto_ability_min_enemy_group_size {
                        return;
                    }
                }
                (ex, ey)
            }
            None => {
                if self.plugin_config.auto_ability_self_needs_target {
                    return;
                }
                (px, py)
            }
        };

        // Wizard (782) Penetrating Blast / spell-bomb half-tile alignment offset
        if self.player.object_type == 782 && self.plugin_config.auto_ability_offset_penetrating_blast {
            tx += 0.35;
            ty += 0.35;
        }

        self.last_ability_at = Some(now);
        self.last_ability_cast = Some((self.player.mp, item_id, now));
        crate::dlog!("[auto-ability] targeted cast class={} item={} mp={}/{} target=({:.2},{:.2})",
            self.player.object_type, item_id, self.player.mp, self.player.max_mp, tx, ty);
        events.push(ParsedEvent::UseAbility(UseAbilityRequest {
            slot: 1,
            item_id,
            x: tx,
            y: ty,
        }));
    }

    fn maybe_queue_auto_loot(&mut self, events: &mut Vec<ParsedEvent>) {
        if !self.plugin_config.auto_loot_enabled || self.player.object_id <= 0 || crate::proxy::is_escaping() {
            return;
        }
        // Δ2 Danger-gated looting: defer pickups when incoming threat is active & HP is below 65%
        let pred_dmg = PREDICTED_INCOMING_DMG.load(std::sync::atomic::Ordering::Relaxed);
        if pred_dmg > 0 && self.player.max_hp > 0 && (self.player.hp * 100) < (self.player.max_hp * 65) {
            return;
        }
        let now = Instant::now();
        let rtt_ms = crate::proxy::last_rtt_ms_opt().unwrap_or(crate::intelligence::LOOT_RTT_FALLBACK_MS as u32) as u64;
        let min_loot_ms = crate::intelligence::LootTransactionGate::effective_spacing_ms(rtt_ms, self.loot_sampler.next_f32()) as u128;
        if let Some(last) = self.last_loot_swap_at {
            if now.duration_since(last).as_millis() < min_loot_ms {
                return;
            }
        }
        let last_manual = LAST_MANUAL_SWAP_MS.load(std::sync::atomic::Ordering::Relaxed);
        if last_manual > 0 && now_epoch_ms().saturating_sub(last_manual) < 2000 {
            return;
        }
        self.pending_loot_dest.retain(|_, t| now.duration_since(*t).as_millis() < 2500);
        if self.player.x <= 0.0 || self.player.y <= 0.0 {
            return;
        }
        if self.player.backpack[..8].iter().any(|&x| x > 0) {
            self.backpack_rejected = false;
            self.pending_backpack_swap_at = None;
        } else if let Some(t) = self.pending_backpack_swap_at {
            if now.duration_since(t).as_millis() >= 1500 {
                self.backpack_rejected = true;
                self.pending_backpack_swap_at = None;
                eprintln!("[auto-loot] backpack slot rejected/unavailable — disabling backpack loot for this map");
            }
        }
        if self.player.backpack[8..].iter().any(|&x| x > 0) {
            self.ext_backpack_rejected = false;
            self.pending_ext_backpack_swap_at = None;
        } else if let Some(t) = self.pending_ext_backpack_swap_at {
            if now.duration_since(t).as_millis() >= 1500 {
                self.ext_backpack_rejected = true;
                self.pending_ext_backpack_swap_at = None;
                eprintln!("[auto-loot] extended backpack (slots 20..27) rejected — disabling");
            }
        }
        if self.player.quick_slots[2].0 > 0 {
            self.third_quickslot_locked = false;
            self.pending_quickslot2_swap_at = None;
        } else if let Some(t) = self.pending_quickslot2_swap_at {
            if now.duration_since(t).as_millis() >= 1500 {
                self.third_quickslot_locked = true;
                self.pending_quickslot2_swap_at = None;
                eprintln!("[auto-loot] 3rd quickslot appears locked — disabling slot 2 stacking");
            }
        }

        let px = self.player.x;
        let py = self.player.y;
        let public_delay = self.plugin_config.public_delay;

        // Collect candidate bag & slot that also has a valid destination.
        // Stay within 0.75 tiles (safely inside RotMG's 1.0-tile server pickup radius even with NEWTICK latency).
        let mut chosen: Option<(u8, f32, i32, i32, i32, i32, i32)> = None;
        let max_pickup_sq = 0.75_f32 * 0.75_f32;
        let walk_enabled = self.plugin_config.walk_to_bag_loot && !self.in_safe_zone;
        let mut best_walk_score: Option<(u8, f32)> = None;
        let max_walk_sq = self.plugin_config.walk_to_bag_max_dist.clamp(2.0, 40.0).powi(2);
        let mut walk_target: Option<(f32, f32)> = None;
        for ent in self.entities.values() {
            if !is_bag_type(ent.object_type) {
                continue;
            }
            let bag_age_ms = now.duration_since(ent.spawned_at).as_millis();
            if bag_age_ms < 500 {
                continue;
            }
            if public_delay && is_public_bag_type(ent.object_type) && bag_age_ms < 2000 {
                continue;
            }
            let dx = ent.x - px;
            let dy = ent.y - py;
            let dist_sq = dx * dx + dy * dy;
            let mut bag_best_prio: u8 = 0;
            for slot in 0..8 {
                let item_id = ent.bag_slots[slot];
                if item_id <= 0 {
                    continue;
                }
                if self.swapped_bag_slots.get(&(ent.object_id, slot as i32)) == Some(&item_id) {
                    continue;
                }
                if !should_loot_item(item_id, &self.plugin_config, Some(&self.player)) {
                    continue;
                }
                if let Some((dest_slot, dest_item)) = self.find_loot_dest(item_id) {
                    let prio = loot_item_priority(item_id, &self.plugin_config);
                    if prio > bag_best_prio {
                        bag_best_prio = prio;
                    }
                    if dist_sq <= max_pickup_sq {
                        let better = match chosen {
                            None => true,
                            Some((cp, cd, ..)) => prio > cp || (prio == cp && dist_sq < cd),
                        };
                        if better {
                            chosen = Some((prio, dist_sq, ent.object_id, slot as i32, item_id, dest_slot, dest_item));
                        }
                    }
                }
            }
            if walk_enabled && bag_best_prio > 0 && dist_sq > 0.65_f32 * 0.65_f32 && dist_sq < max_walk_sq {
                let better_walk = match best_walk_score {
                    None => true,
                    Some((wp, wd)) => bag_best_prio > wp || (bag_best_prio == wp && dist_sq < wd),
                };
                if better_walk {
                    best_walk_score = Some((bag_best_prio, dist_sq));
                    walk_target = Some((ent.x, ent.y));
                }
            }
        }
        if walk_enabled {
            events.push(ParsedEvent::WalkToBag(walk_target));
        } else {
            events.push(ParsedEvent::WalkToBag(None));
        }

        let Some((_, _, bag_id, bag_slot, bag_item, dest_slot, dest_item)) = chosen else {
            // If no nearby bag item, check if inventory/backpack consumables can stack into quickslots
            if self.plugin_config.stack_consumables {
                for i in 0..8 {
                    let slot = 4 + i as i32;
                    let id = self.player.inventory[i];
                    if id <= 0 || self.swapped_bag_slots.get(&(self.player.object_id, slot)) == Some(&id) {
                        continue;
                    }
                    if is_hp_consumable(id) || is_mp_consumable(id) {
                        if let Some((qslot, qitem)) = self.find_quickslot_dest(id) {
                            if self.try_emit_gated_loot_swap(events, LootSwapRequest {
                                x: px,
                                y: py,
                                bag_id: self.player.object_id,
                                bag_slot: slot,
                                bag_item: id,
                                dest_slot: qslot,
                                dest_item: qitem,
                                tick_id: self.last_tick_id,
                            }) {
                                if qslot == 1_000_002 && qitem <= 0 {
                                    self.pending_quickslot2_swap_at = Some(now);
                                }
                                self.swapped_bag_slots.insert((self.player.object_id, slot), id);
                                self.last_loot_swap_at = Some(now);
                                crate::dlog!("[auto-loot] quickslot stack inv slot={} item={} -> slot={}", slot, id, qslot);
                                return;
                            }
                        }
                    }
                }
                // Note: only auto-stack from main inventory (slots 4..11); backpack->quickslot
                // swaps are rejected by the server in-combat (INVRESULT=1 / FAILURE=0).
            }
            return;
        };

        if self.try_emit_gated_loot_swap(events, LootSwapRequest {
            x: px,
            y: py,
            bag_id,
            bag_slot,
            bag_item,
            dest_slot,
            dest_item,
            tick_id: self.last_tick_id,
        }) {
            self.swapped_bag_slots.insert((bag_id, bag_slot), bag_item);
            self.pending_loot_dest.insert(dest_slot, now);
            if dest_slot >= 12 && dest_slot < 20 {
                self.pending_backpack_swap_at = Some(now);
            } else if dest_slot >= 20 && dest_slot < 28 {
                self.pending_ext_backpack_swap_at = Some(now);
            }
            self.last_loot_swap_at = Some(now);
            crate::dlog!("[auto-loot] INVSWAP bag={} slot={} item={} -> player slot={}", bag_id, bag_slot, bag_item, dest_slot);
        }
    }

    fn find_loot_dest(&self, bag_item: i32) -> Option<(i32, i32)> {
        if self.plugin_config.stack_consumables && (is_hp_consumable(bag_item) || is_mp_consumable(bag_item)) {
            if let Some(d) = self.find_quickslot_dest(bag_item) {
                return Some(d);
            }
        }
        if is_hp_consumable(bag_item) && !self.plugin_config.overfill_hp_pots {
            return None;
        }
        if is_mp_consumable(bag_item) && !self.plugin_config.overfill_mp_pots {
            return None;
        }
        for i in 0..8 {
            let slot = 4 + i as i32;
            if self.player.inventory[i] <= 0 && !self.pending_loot_dest.contains_key(&slot) {
                return Some((slot, -1));
            }
        }
        if self.player.has_backpack && !self.backpack_rejected {
            let has_ext = !self.ext_backpack_rejected
                && (self.player.backpack_tier >= 16
                    || self.player.backpack_tier == 2
                    || self.player.backpack[8..].iter().any(|&x| x > 0));
            let bp_len = if has_ext { 16 } else { 8 };
            for i in 0..bp_len {
                let slot = 12 + i as i32;
                if self.player.backpack[i] <= 0 && !self.pending_loot_dest.contains_key(&slot) {
                    return Some((slot, -1));
                }
            }
        }
        // White-Bag / Needed Stat-Pot Rescue Swap: if all slots are full and the drop is
        // high-priority (>= 80), swap out the lowest-priority consumable/mark in inventory.
        if loot_item_priority(bag_item, &self.plugin_config) >= 80 {
            let mut rescue: Option<(u8, i32, i32)> = None;
            for i in 0..8 {
                let slot = 4 + i as i32;
                let existing = self.player.inventory[i];
                if existing <= 0 || self.pending_loot_dest.contains_key(&slot) {
                    continue;
                }
                let ep = loot_item_priority(existing, &self.plugin_config);
                if ep <= 40 && rescue.is_none_or(|(rp, ..)| ep < rp) {
                    rescue = Some((ep, slot, existing));
                }
            }
            if let Some((_, rslot, rexisting)) = rescue {
                return Some((rslot, rexisting));
            }
        }
        None
    }

    fn find_quickslot_dest(&self, item_id: i32) -> Option<(i32, i32)> {
        // 1. If this item is already in a quickslot, ONLY stack onto that slot if qty < 6
        // (RotMG rejects putting a duplicate item type into a second quickslot).
        for (idx, &(qid, qty)) in self.player.quick_slots.iter().enumerate() {
            if qid == item_id {
                let qslot = 1_000_000 + idx as i32;
                return if qty < 6 && !self.pending_loot_dest.contains_key(&qslot) {
                    Some((qslot, qid))
                } else {
                    None
                };
            }
        }
        // 2. Otherwise use an unlocked empty quickslot
        for (idx, &(qid, _qty)) in self.player.quick_slots.iter().enumerate() {
            if idx == 2 && self.third_quickslot_locked {
                continue;
            }
            let qslot = 1_000_000 + idx as i32;
            if qid <= 0 && !self.pending_loot_dest.contains_key(&qslot) {
                return Some((qslot, -1));
            }
        }
        None
    }

    /// MAPINFO (92): width, height, name, displayName, ...
    fn parse_mapinfo(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let width = r.read_i32();
        let height = r.read_i32();
        let name = r.read_string();
        let display_name = r.read_string();

        self.entities.clear();
        self.projectiles.clear();
        self.swapped_bag_slots.clear();
        self.pending_loot_dest.clear();
        self.my_pet_object_id = None;
        self.last_ability_cast = None;
        self.last_ability_succeeded_at = None;
        self.last_portal_emit_at = None;
        self.quest_object_id = None;
        self.backpack_rejected = false;
        self.pending_backpack_swap_at = None;
        self.ext_backpack_rejected = false;
        self.pending_ext_backpack_swap_at = None;
        self.in_safe_zone = matches!(
            name.as_str(),
            "Nexus" | "Vault" | "Pet Yard" | "Daily Quest Room" | "Daily Login Room" | "Cloth Bazaar"
        ) || name.starts_with("Guild Hall");

        self.player.map_name = if display_name.is_empty() {
            name.clone()
        } else {
            display_name.clone()
        };

        events.push(ParsedEvent::MapInfo { width, height, name, display_name });
    }

    /// ENEMYSHOOT (35): bulletId:u16, ownerId:i32, bulletType:u8, pos:Location, angle:f32, damage:i16, [numShots:u8, angleInc:f32]
    fn parse_enemyshoot(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let bullet_id = r.read_u16();
        let owner_id = r.read_i32();
        let bullet_type = r.read_byte();
        let x = r.read_float();
        let y = r.read_float();
        let angle = r.read_float();
        let damage = r.read_i16();
        let raw_num_shots = if r.remaining() >= 1 { r.read_byte() } else { 1 };
        let raw_angle_inc = if r.remaining() >= 4 { r.read_float() } else { 0.0 };
        let actual_shots = if raw_num_shots == 0 || raw_num_shots == 255 { 1 } else { raw_num_shots };
        let angle_inc = if raw_angle_inc.is_finite() { raw_angle_inc } else { 0.0 };

        let now = Instant::now();
        for i in 0..actual_shots {
            let bid = bullet_id.wrapping_add(i as u16);
            let shot_angle = angle + (i as f32) * angle_inc;
            self.projectiles.insert(
                (owner_id, bid),
                TrackedProjectile {
                    owner_id,
                    bullet_id: bid,
                    bullet_type,
                    x,
                    y,
                    angle: shot_angle,
                    damage,
                    spawned_at: now,
                },
            );
            events.push(ParsedEvent::EnemyShoot {
                owner_id,
                bullet_id: bid,
                bullet_type,
                x,
                y,
                angle: shot_angle,
                damage,
            });
        }
    }

    /// AOE (64): pos:Location, radius:f32, damage:u16, effect:u8, duration:f32, originType:u16, color:i32, armorPierce:bool
    fn parse_aoe(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let x = r.read_float();
        let y = r.read_float();
        let radius = r.read_float();
        let damage = r.read_u16();
        let effect = r.read_byte();
        let duration = r.read_float();
        events.push(ParsedEvent::Aoe { x, y, radius, damage, effect, duration });
    }

    /// GOTO (18): objectId:i32, pos:Location, unknown:i32
    fn parse_goto(&mut self, body: &[u8]) {
        let mut r = PacketReader::new(body);
        let obj_id = r.read_i32();
        let x = r.read_float();
        let y = r.read_float();
        if obj_id == self.player.object_id {
            self.player.x = x;
            self.player.y = y;
        } else if let Some(ent) = self.entities.get_mut(&obj_id) {
            ent.x = x;
            ent.y = y;
        }
    }

    /// DAMAGE (75): targetId:i32, effects:array, damageAmount:u16, kill:bool, bulletId:u16, objectId:i32
    fn parse_damage(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        if !self.plugin_config.damage_sniffer_enabled {
            return;
        }
        let mut r = PacketReader::new(body);
        let target_id = r.read_i32();
        let eff_len = r.read_compressed_int().clamp(0, 64);
        for _ in 0..eff_len {
            let _ = r.read_byte();
        }
        let dmg = r.read_u16();
        let kill = r.read_bool();
        let _bullet_id = if r.remaining() >= 2 { r.read_u16() } else { 0 };
        let attacker_id = if r.remaining() >= 4 { r.read_i32() } else { 0 };
        if target_id == self.player.object_id && self.player.object_id > 0 && dmg > 0 {
            let source = self.entities.get(&attacker_id)
                .map(|e| if e.name.is_empty() { format!("Enemy #{}", attacker_id) } else { e.name.clone() })
                .unwrap_or_else(|| if attacker_id > 0 { format!("Enemy #{}", attacker_id) } else { "Hazard".to_string() });
            if self.plugin_config.log_hits {
                crate::dlog!("[dmg-sniffer] incoming from {} dmg={} kill={}", source, dmg, kill);
            }
            events.push(ParsedEvent::IncomingDamage { source, damage: dmg, kill });
        } else if attacker_id == self.player.object_id && self.player.object_id > 0 && target_id != self.player.object_id && dmg > 0 {
            let (target_name, is_boss) = self.entities.get(&target_id)
                .map(|e| {
                    let n = if e.name.is_empty() { format!("Enemy #{}", target_id) } else { e.name.clone() };
                    (n, e.max_hp >= 5000)
                })
                .unwrap_or_else(|| (format!("Enemy #{}", target_id), false));
            events.push(ParsedEvent::OutgoingDamage {
                target_id,
                target_name,
                damage: dmg,
                kill,
                is_boss,
            });
        }
    }

    /// RECONNECT (45): name, host, port, gameId, keyTime, key
    fn parse_reconnect(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let _name = r.read_string();
        let host = r.read_string();
        let port = r.read_u16();
        let game_id = r.read_i32();
        let key_time = r.read_i32();
        let key = r.read_byte_array16();

        self.pending_reconnect = Some(ReconnectTarget {
            host: host.clone(),
            port,
            game_id,
            key_time,
            key: key.clone(),
        });

        events.push(ParsedEvent::Reconnect {
            host,
            port,
            game_id,
            key_time,
            key,
        });
    }

    /// DEATH (46): accountId, charId, killedBy, ...
    fn parse_death(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let _account_id = r.read_string();
        let _char_id = r.read_compressed_int();
        let killed_by = r.read_string();

        self.player.alive = false;
        self.player.hp = 0;
        events.push(ParsedEvent::Death { killed_by });
        events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
    }

    /// TEXT (44): name, objectId, numStars, bubbleTime, recipient, text, cleanText, ...
    fn parse_text(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let name = r.read_string();
        let _object_id = r.read_i32();
        let _num_stars = r.read_i16();
        let _bubble_time = r.read_byte();
        let _recipient = r.read_string();
        let text = r.read_string();
        // cleanText, isSupporter, starBg follow but we don't need them.

        events.push(ParsedEvent::Text { name, text });
    }

    // ── Composite data-object readers ────────────────────────────────────

    /// Read an Entity: objectType:u16, Status
    /// Returns (objectType, objectId, x, y, stats).
    fn read_entity(r: &mut PacketReader) -> (u16, i32, f32, f32, Vec<(u8, i32, String, i32)>) {
        let obj_type = r.read_u16();
        let (obj_id, x, y, stats) = Self::read_status(r);
        (obj_type, obj_id, x, y, stats)
    }

    /// Read a Status: objectId:compressedInt, position:Location, data:array of StatData
    /// Returns (objectId, x, y, stats).
    fn read_status(r: &mut PacketReader) -> (i32, f32, f32, Vec<(u8, i32, String, i32)>) {
        let obj_id = r.read_compressed_int();
        let x = r.read_float();
        let y = r.read_float();

        let stat_count = r.read_compressed_int().clamp(0, 500);
        let mut stats = Vec::with_capacity(stat_count as usize);
        for _ in 0..stat_count {
            let (sid, ival, sval, sc) = Self::read_stat_data(r);
            stats.push((sid, ival, sval, sc));
        }

        (obj_id, x, y, stats)
    }

    /// Read a StatData: id:byte, value:statValue, stackCount:compressedInt
    /// Returns (statId, intValue, stringValue, stackCount).
    fn read_stat_data(r: &mut PacketReader) -> (u8, i32, String, i32) {
        let stat_id = r.read_byte();
        let (int_val, str_val) = if is_string_stat(stat_id) {
            (0, r.read_string())
        } else {
            (r.read_compressed_int(), String::new())
        };
        let stack_count = r.read_compressed_int();
        (stat_id, int_val, str_val, stack_count)
    }

    /// Reset ciphers for a new connection (e.g. after RECONNECT).
    pub fn reset_ciphers(&mut self) {
        self.server_recv_cipher = RC4Cipher::new(SERVER_KEY);
        self.client_send_cipher = RC4Cipher::new(SERVER_KEY);
        self.server_send_cipher = RC4Cipher::new(CLIENT_KEY);
        self.server_buf.clear();
        // Note: client ciphers are NOT reset on reconnect — the client socket
        // stays open and the cipher stream continues.
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
enum Direction {
    Server,
    Client,
}

// ═══════════════════════════════════════════════════════════════════════════
// CLIENT → SERVER PACKET SESSION (independent RC4 stream for C→S task)
// ═══════════════════════════════════════════════════════════════════════════

/// Independent C→S packet processor so the c2s task never shares a mutex
/// with the s2c task on the hot path.
pub struct ClientPacketSession {
    client_recv_cipher: RC4Cipher,
    server_send_cipher: RC4Cipher,
    client_buf: Vec<u8>,
    pub last_client_time: i32,
    pub last_client_time_at: Option<Instant>,
    #[allow(dead_code)]
    seen_unknown_c2s: HashSet<u8>,
    last_move_sample_ms: u64,
}

impl ClientPacketSession {
    pub fn new() -> Self {
        Self {
            client_recv_cipher: RC4Cipher::new(CLIENT_KEY),
            server_send_cipher: RC4Cipher::new(CLIENT_KEY),
            client_buf: Vec::with_capacity(65536),
            last_client_time: 0,
            last_client_time_at: None,
            seen_unknown_c2s: HashSet::new(),
            last_move_sample_ms: 0,
        }
    }

    fn current_client_time(&self) -> Option<i32> {
        let base = self.last_client_time;
        let at = self.last_client_time_at?;
        let elapsed = at.elapsed().as_millis() as i32;
        Some(base.wrapping_add(elapsed))
    }

    /// Process raw client→server bytes: decrypt, inspect/rewrite, and re-encrypt.
    /// `killaura_origin`: `Some((ox, oy, spoof_player_pos))` when Killaura outbound rewrite is armed.
    pub fn process_client_chunk(
        &mut self,
        raw: &[u8],
        killaura_origin: Option<(f32, f32, bool)>,
        log_client: bool,
        dump_hex: bool,
        suppress_player_hit: bool,
    ) -> (Vec<u8>, Vec<ParsedEvent>) {
        self.client_buf.extend_from_slice(raw);
        let mut events = Vec::new();
        let mut out_bytes = Vec::with_capacity(raw.len());

        loop {
            if self.client_buf.len() < 4 { break; }
            let pkt_len = u32::from_be_bytes([
                self.client_buf[0], self.client_buf[1],
                self.client_buf[2], self.client_buf[3],
            ]) as usize;
            if pkt_len < 5 || pkt_len > 1_000_000 {
                self.client_buf.clear();
                break;
            }
            if self.client_buf.len() < pkt_len { break; }

            let mut pkt = self.client_buf[..pkt_len].to_vec();
            self.client_buf.drain(..pkt_len);

            self.client_recv_cipher.cipher(&mut pkt, 5);
            let pkt_id = pkt[4];
            let body = &pkt[5..];

            if log_client {
                if dump_hex {
                    let (hex, ascii) = format_packet_preview(body);
                    crate::dlog!("[pkt-log C→S] id={} len={} hex=[{}] ascii=\"{}\"", pkt_id, pkt_len, hex, ascii);
                } else {
                    crate::dlog!("[pkt-log C→S] id={} len={}", pkt_id, pkt_len);
                }
            }

            if !matches!(
                pkt_id,
                PKT_TELEPORT | PKT_PLAYERTEXT | PKT_USEITEM | PKT_PLAYERSHOOT | PKT_PONG
                | PKT_USEPORTAL | PKT_INVENTORYSWAP | 61 | PKT_MOVE | PKT_GOTOACK | PKT_HELLO
                | 81 | PKT_PLAYERHIT | PKT_ESCAPE | 122
            ) && !SEEN_UNKNOWN_C2S[pkt_id as usize].swap(true, std::sync::atomic::Ordering::Relaxed) {
                let (hex, ascii) = format_packet_preview(body);
                crate::dlog!("[pkt-scan C→S] NEW id={} len={} hex=[{}] ascii=\"{}\"", pkt_id, body.len(), hex, ascii);
                events.push(ParsedEvent::NewPacketDiscovered {
                    dir: "C->S",
                    id: pkt_id,
                    len: body.len(),
                    hex,
                    ascii,
                });
            }

            if pkt_id == PKT_HELLO {
                events.push(ParsedEvent::ClientHello);
            } else if pkt_id == PKT_PLAYERTEXT {
                let mut r = PacketReader::new(body);
                let text = r.read_string();
                let trimmed = text.trim();
                if BLOCK_IP_LEAK.load(std::sync::atomic::Ordering::Relaxed)
                    && !trimmed.starts_with('/')
                    && contains_ipv4(trimmed)
                {
                    events.push(ParsedEvent::BlockedIpLeak);
                    continue;
                }
                if trimmed.starts_with('/') {
                    let cmd = trimmed.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                    if matches!(cmd.as_str(), "/con" | "/goto" | "/tp" | "/pq" | "/loc" | "/recon" | "/follow" | "/enter" | "/enterid") {
                        events.push(ParsedEvent::ChatCommand(trimmed.to_string()));
                        continue;
                    }
                }
            } else if (pkt_id == PKT_PLAYERSHOOT || pkt_id == PKT_USEITEM || pkt_id == PKT_INVENTORYSWAP || pkt_id == PKT_GOTOACK) && body.len() >= 4 {
                let mut r = PacketReader::new(body);
                self.last_client_time = r.read_i32();
                self.last_client_time_at = Some(Instant::now());
                if pkt_id == PKT_INVENTORYSWAP {
                    LAST_MANUAL_SWAP_MS.store(now_epoch_ms(), std::sync::atomic::Ordering::Relaxed);
                }
            } else if pkt_id == PKT_PONG && body.len() >= 8 {
                let mut r = PacketReader::new(body);
                let _serial = r.read_i32();
                self.last_client_time = r.read_i32();
                self.last_client_time_at = Some(Instant::now());
                events.push(ParsedEvent::PongSample);
            }
            if crate::behavior_profile::RECORD_BEHAVIOR.load(std::sync::atomic::Ordering::Relaxed) {
                match pkt_id {
                    PKT_USEITEM => events.push(ParsedEvent::BehaviorSample { action: "USEITEM", detail: format!("len={}", body.len()) }),
                    PKT_USEPORTAL => events.push(ParsedEvent::BehaviorSample { action: "USEPORTAL", detail: String::new() }),
                    PKT_ESCAPE => events.push(ParsedEvent::BehaviorSample { action: "ESCAPE", detail: String::new() }),
                    PKT_ACCEPTTRADE => events.push(ParsedEvent::BehaviorSample { action: "ACCEPTTRADE", detail: String::new() }),
                    PKT_MOVE if body.len() >= 16 => {
                        let now_ms = now_epoch_ms();
                        if now_ms.saturating_sub(self.last_move_sample_ms) >= crate::behavior_profile::MOVE_SAMPLE_INTERVAL_MS {
                            self.last_move_sample_ms = now_ms;
                            let mut mr = PacketReader::new(&body[8..16]);
                            let mx = f32::from_bits(mr.read_i32() as u32);
                            let my = f32::from_bits(mr.read_i32() as u32);
                            events.push(ParsedEvent::BehaviorSample { action: "MOVE_SAMPLE", detail: format!("x={mx:.2},y={my:.2}") });
                        }
                    }
                    _ => {}
                }
            }
            if pkt_id == PKT_PLAYERHIT && body.len() >= 6 {
                let mut r = PacketReader::new(body);
                let bullet_id = r.read_u16();
                let owner_id = r.read_i32();
                events.push(ParsedEvent::PlayerHit { bullet_id, owner_id });
                if suppress_player_hit {
                    continue;
                }
            } else if pkt_id == PKT_ACCEPTTRADE {
                if TRADE_GUARD_ENABLED.load(std::sync::atomic::Ordering::Relaxed)
                    && crate::proxy::current_connection_phase() == crate::proxy::ConnectionPhase::Trade
                {
                    let last = LAST_TRADE_CHANGE_MS.load(std::sync::atomic::Ordering::Relaxed);
                    let cd = TRADE_GUARD_MS.load(std::sync::atomic::Ordering::Relaxed);
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    if last > 0 && now_ms.saturating_sub(last) < cd {
                        events.push(ParsedEvent::TradeGuardBlocked);
                        continue;
                    }
                }
            } else if pkt_id == PKT_PLAYERSHOOT {
                if let Some((ox, oy, spoof_player_pos)) = killaura_origin {
                    if let Some(new_body) = Self::rewrite_playershoot(body, ox, oy, spoof_player_pos) {
                        let new_len = (5 + new_body.len()) as u32;
                        let mut out_pkt = Vec::with_capacity(new_len as usize);
                        out_pkt.extend_from_slice(&new_len.to_be_bytes());
                        out_pkt.push(pkt_id);
                        out_pkt.extend_from_slice(&new_body);
                        self.server_send_cipher.cipher(&mut out_pkt, 5);
                        out_bytes.extend_from_slice(&out_pkt);
                        continue;
                    }
                }
            }

            self.server_send_cipher.cipher(&mut pkt, 5);
            out_bytes.extend_from_slice(&pkt);
        }

        (out_bytes, events)
    }

    /// Rewrite PLAYERSHOOT (30) projectilePosition (and playerPosition for consistent frame).
    /// Layout: time:i32(0..4), shotId:u16(4..6), containerType:i16(6..8), attackIndex:i8(8),
    ///         projectilePosition:(f32,f32)(9..17), angle:f32(17..21), bulletId:u8(21),
    ///         unknownShort:i16(22..24), playerPosition:(f32,f32)(24..32)
    fn rewrite_playershoot(body: &[u8], ox: f32, oy: f32, spoof_player_pos: bool) -> Option<Vec<u8>> {
        if body.len() < 32 {
            return None;
        }
        let mut out = body.to_vec();
        out[9..13].copy_from_slice(&ox.to_be_bytes());
        out[13..17].copy_from_slice(&oy.to_be_bytes());
        if spoof_player_pos {
            out[24..28].copy_from_slice(&ox.to_be_bytes());
            out[28..32].copy_from_slice(&oy.to_be_bytes());
        }
        Some(out)
    }

    /// Build an encrypted INVENTORYSWAP (55) packet for Auto-Loot.
    pub fn build_inventory_swap_packet(&mut self, req: &LootSwapRequest, player_id: i32) -> Option<Vec<u8>> {
        let client_time = self.current_client_time()?;
        let mut w = PacketWriter::new();
        w.write_i32(client_time);
        w.write_float(req.x);
        w.write_float(req.y);
        // slotObject1 (bag)
        w.write_i32(req.bag_id);
        w.write_i32(req.bag_slot);
        w.write_i32(req.bag_item);
        // slotObject2 (player destination)
        w.write_i32(player_id);
        w.write_i32(req.dest_slot);
        w.write_i32(req.dest_item);

        let body = w.finish();
        let total_len = (5 + body.len()) as u32;
        let mut pkt = Vec::with_capacity(total_len as usize);
        pkt.extend_from_slice(&total_len.to_be_bytes());
        pkt.push(PKT_INVENTORYSWAP);
        pkt.extend_from_slice(&body);
        self.server_send_cipher.cipher(&mut pkt, 5);
        Some(pkt)
    }

    /// Build an encrypted USEITEM (13) packet for Auto-Ability.
    pub fn build_use_item_packet(&mut self, req: &UseAbilityRequest, player_id: i32) -> Option<Vec<u8>> {
        let client_time = self.current_client_time()?;
        let mut w = PacketWriter::new();
        w.write_i32(client_time);
        // slotObject
        w.write_i32(player_id);
        w.write_i32(req.slot);
        w.write_i32(req.item_id);
        // itemUsePos
        w.write_float(req.x);
        w.write_float(req.y);
        // useType (1 for ability slot 1, 0 for consumables) + unknownInt
        w.write_byte(if req.slot == 1 { 1 } else { 0 });
        w.write_i32(0);

        let body = w.finish();
        let total_len = (5 + body.len()) as u32;
        let mut pkt = Vec::with_capacity(total_len as usize);
        pkt.extend_from_slice(&total_len.to_be_bytes());
        pkt.push(PKT_USEITEM);
        pkt.extend_from_slice(&body);
        self.server_send_cipher.cipher(&mut pkt, 5);
        Some(pkt)
    }

    /// Build a 5-byte encrypted ESCAPE (105) packet (0 body bytes).
    pub fn build_escape_packet(&mut self) -> Vec<u8> {
        let mut pkt = vec![0u8, 0, 0, 5, PKT_ESCAPE];
        self.server_send_cipher.cipher(&mut pkt, 5);
        pkt
    }

    /// Build an encrypted TELEPORT (1) packet to a target player.
    pub fn build_teleport_packet(&mut self, object_id: i32, name: &str) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.write_i32(object_id);
        w.write_string(name);
        let body = w.finish();
        let total_len = (5 + body.len()) as u32;
        let mut pkt = Vec::with_capacity(total_len as usize);
        pkt.extend_from_slice(&total_len.to_be_bytes());
        pkt.push(PKT_TELEPORT);
        pkt.extend_from_slice(&body);
        self.server_send_cipher.cipher(&mut pkt, 5);
        pkt
    }
    /// Build an encrypted USEPORTAL (47) packet to enter a portal by object ID.
    pub fn build_use_portal_packet(&mut self, object_id: i32) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.write_i32(object_id);
        let body = w.finish();
        let total_len = (5 + body.len()) as u32;
        let mut pkt = Vec::with_capacity(total_len as usize);
        pkt.extend_from_slice(&total_len.to_be_bytes());
        pkt.push(PKT_USEPORTAL);
        pkt.extend_from_slice(&body);
        self.server_send_cipher.cipher(&mut pkt, 5);
        pkt
    }
}

fn contains_ipv4(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .any(|tok| tok.trim_matches('.').parse::<std::net::Ipv4Addr>().is_ok())
}

fn is_bag_type(obj_type: u16) -> bool {
    matches!(
        obj_type,
        1280 | 1281 | 1283 | 1286 | 1287 | 1288 | 1289 | 1291 | 1292 | 1294 | 1295 | 1296
        | 1708 | 1709 | 1710 | 1722 | 1723 | 1724 | 1725 | 1726 | 1727 | 1728 | 7390 | 8239 | 43144
    )
}

fn is_public_bag_type(obj_type: u16) -> bool {
    matches!(obj_type, 1280 | 1281 | 1286 | 1709 | 1710 | 7390 | 8239)
}

fn should_scale_bag(obj_type: u16, filter: i32) -> bool {
    if !is_bag_type(obj_type) {
        return false;
    }
    match filter {
        1 => !is_public_bag_type(obj_type), // Soulbound+ (Purple, Egg, Cyan, Blue, White, Gold, Orange, Red, Soulbound)
        2 => matches!(
            obj_type,
            0x50b | 0x6be // Blue (DarkBlue)
            | 0x50c | 0x510 // White
            | 0x50e | 0x6bc // Gold
            | 0x50f | 0x6bf // Orange
            | 0x6ac | 0x6c0 // Red
        ),
        3 => matches!(obj_type, 0x50c | 0x510 | 0x6ac | 0x6c0), // White & Red only
        _ => true, // All Bags
    }
}

fn format_packet_preview(body: &[u8]) -> (String, String) {
    let slice = &body[..body.len().min(64)];
    let mut hex = String::with_capacity(slice.len() * 3);
    let mut ascii = String::with_capacity(slice.len());
    for (i, &b) in slice.iter().enumerate() {
        if i > 0 {
            hex.push(' ');
        }
        use std::fmt::Write;
        let _ = write!(hex, "{:02X}", b);
        ascii.push(if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' });
    }
    if body.len() > 64 {
        hex.push_str(" ...");
    }
    (hex, ascii)
}

pub fn item_name_by_id(item_id: i32) -> String {
    item_catalog()
        .get(&item_id)
        .map(|(name, _)| name.clone())
        .unwrap_or_else(|| format!("Item #{}", item_id))
}

fn item_catalog() -> &'static HashMap<i32, (String, u8)> {
    static CATALOG: std::sync::OnceLock<HashMap<i32, (String, u8)>> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut map = HashMap::new();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(include_str!("../ui/public/game-data.json")) {
            if let Some(items) = val.get("items").and_then(|v| v.as_object()) {
                for (k, v) in items {
                    if let (Ok(id), Some(arr)) = (k.parse::<i32>(), v.as_array()) {
                        let name = arr.first().and_then(|x| x.as_str()).unwrap_or("").to_string();
                        let bag_type = arr.get(3).and_then(|x| x.as_u64()).unwrap_or(0) as u8;
                        map.insert(id, (name, bag_type));
                    }
                }
            }
        }
        map
    })
}

fn is_cube_entity(obj_type: u16, name: &str) -> bool {
    obj_type == 0x0916
        || (0x0d59..=0x0d5c).contains(&obj_type)
        || (0x562d..=0x5632).contains(&obj_type)
        || name.contains("Cube")
}

fn is_hp_consumable(item_id: i32) -> bool {
    if matches!(
        item_id,
        2594 | 2736 | 2795 // Health, Minor Health, Greater Health
        | 1799 | 3090 | 2623 | 3105 // Healing Ichor, Coral Juice, Snake Oil, Holy Water
        | 2836 | 2837 | 2838 | 2839 | 2632 | 2633 | 2689 // Elixir of Health 1..7
        | 3171 | 3174 // Red Gumball, Green Gumball
        | 3268 | 3269 | 3270 | 3271 | 3272 | 3273 | 3274 | 3275 // Food consumables
        | 16874 | 2868 | 2870 | 2872 | 2874 | 2876 | 3163 | 3164 | 3265 | 3267 // Seasonal/special HP consumables
        | 9077 | 10243 | 10244 | 48156..=48159 | 28901 | 48095 | 23863 | 44495 // Additional valid HP pots
    ) {
        return true;
    }
    if let Some((name, _)) = item_catalog().get(&item_id) {
        return name.contains("Health Potion")
            || name.contains("Elixir of Health")
            || name.contains("Healing Ichor")
            || name.contains("Coral Juice");
    }
    false
}

fn is_mp_consumable(item_id: i32) -> bool {
    if matches!(
        item_id,
        2595 | 2781 | 2796 // Magic, Minor Magic, Greater Magic
        | 2640 | 3109 // Pirate Rum, Ghost Pirate Rum
        | 2840 | 2841 | 2842 | 2843 | 2634 | 2797 | 2798 // Elixir of Magic 1..7
        | 3172 | 3173 // Purple Gumball, Blue Gumball
    ) {
        return true;
    }
    if let Some((name, _)) = item_catalog().get(&item_id) {
        return name.contains("Magic Potion") || name.contains("Elixir of Magic");
    }
    false
}

fn item_matches_list(item_id: i32, name_opt: Option<&str>, list: &[String]) -> bool {
    if list.is_empty() {
        return false;
    }
    let id_str = item_id.to_string();
    let lower_name = name_opt.map(|n| n.to_ascii_lowercase());
    for pat in list {
        if pat == &id_str {
            return true;
        }
        if let Some(ref ln) = lower_name {
            if ln.contains(pat.as_str()) {
                return true;
            }
        }
    }
    false
}

/// Returns `[max_hp, max_mp, atk, def, spd, dex, vit, wis]` base caps for all 18 classes.
fn class_max_stats(object_type: u16) -> Option<[i32; 8]> {
    Some(match object_type {
        768 => [720, 252, 55, 25, 65, 75, 40, 50], // Rogue
        775 => [700, 252, 75, 25, 55, 50, 40, 50], // Archer
        782 => [670, 385, 75, 25, 50, 75, 40, 60], // Wizard
        784 => [670, 385, 55, 25, 55, 60, 40, 75], // Priest
        797 => [770, 252, 75, 25, 50, 50, 75, 50], // Warrior
        798 => [770, 252, 50, 40, 50, 50, 75, 50], // Knight
        799 => [770, 252, 55, 30, 55, 55, 60, 75], // Paladin
        800 => [720, 305, 65, 25, 65, 75, 40, 60], // Assassin
        801 => [670, 385, 75, 25, 50, 60, 40, 75], // Necromancer
        802 => [700, 305, 65, 25, 55, 60, 40, 50], // Huntress
        803 => [670, 385, 65, 25, 60, 65, 40, 75], // Mystic
        804 => [720, 252, 65, 25, 75, 75, 40, 60], // Trickster
        805 => [670, 385, 70, 25, 60, 60, 75, 60], // Sorcerer
        806 => [720, 252, 70, 25, 60, 70, 60, 70], // Ninja
        817 => [770, 252, 75, 30, 55, 55, 60, 60], // Samurai
        818 => [670, 385, 55, 25, 55, 70, 45, 75], // Bard
        819 => [670, 385, 60, 25, 60, 75, 40, 75], // Summoner
        820 => [745, 252, 65, 25, 60, 65, 60, 50], // Kensei
        _ => return None,
    })
}

fn stat_pot_is_needed(item_name: &str, player: &PlayerState) -> bool {
    let Some(caps) = class_max_stats(player.object_type) else {
        return true;
    };
    let lower = item_name.to_ascii_lowercase();
    if lower.contains("life") { return player.max_hp < caps[0]; }
    if lower.contains("mana") { return player.max_mp < caps[1]; }
    if lower.contains("attack") { return player.atk < caps[2]; }
    if lower.contains("defense") { return player.def < caps[3]; }
    if lower.contains("speed") { return player.spd < caps[4]; }
    if lower.contains("dexterity") { return player.dex < caps[5]; }
    if lower.contains("vitality") { return player.vit < caps[6]; }
    if lower.contains("wisdom") { return player.wis < caps[7]; }
    true
}

fn loot_item_priority(item_id: i32, cfg: &ProxyPluginConfig) -> u8 {
    if is_hp_consumable(item_id) || is_mp_consumable(item_id) || matches!(item_id, 2595 | 2781 | 2796) {
        return 10;
    }
    if matches!(
        item_id,
        2591 | 2592 | 2593 | 2612 | 2613 | 2636
        | 5465 | 5466 | 5467 | 5468 | 5469 | 5470
        | 9064 | 9065 | 9066 | 9067 | 9068 | 9069
        | 5094 | 2793 | 2794 | 5471 | 5472 | 9070 | 9071
    ) {
        return 80;
    }
    if let Some((name, bag_type)) = item_catalog().get(&item_id) {
        if item_matches_list(item_id, Some(name.as_str()), &cfg.loot_wishlist) {
            return 100;
        }
        if name.contains("Mark of ") || name.ends_with(" Egg") {
            return 40;
        }
        if classify_tiered_item(name).is_some() {
            return 60;
        }
        if *bag_type >= 5 && !is_non_ut_loot(name) {
            return 100;
        }
    }
    20
}

fn should_loot_item(item_id: i32, cfg: &ProxyPluginConfig, player: Option<&PlayerState>) -> bool {
    let catalog_entry = item_catalog().get(&item_id);
    let item_name = catalog_entry.map(|(n, _)| n.as_str());
    if item_matches_list(item_id, item_name, &cfg.loot_blacklist) {
        return false;
    }
    if item_matches_list(item_id, item_name, &cfg.loot_wishlist) {
        return true;
    }
    // HP potions
    if matches!(item_id, 2594 | 2736 | 2795) {
        return cfg.loot_hp_pots;
    }
    // MP potions
    if matches!(item_id, 2595 | 2781 | 2796) {
        return cfg.loot_mp_pots;
    }
    // Stat potions (Attack, Defense, Speed, Vitality, Wisdom, Dexterity + SB + Greater + Mystery)
    // and Life / Mana potions (regular, SB, Greater)
    if matches!(
        item_id,
        2591 | 2592 | 2593 | 2612 | 2613 | 2636
        | 5465 | 5466 | 5467 | 5468 | 5469 | 5470
        | 9064 | 9065 | 9066 | 9067 | 9068 | 9069
        | 5094
        | 2793 | 2794 | 5471 | 5472 | 9070 | 9071
    ) {
        if !cfg.loot_stat_pots {
            return false;
        }
        if cfg.only_needed_stat_pots {
            if let (Some(name), Some(p)) = (item_name, player) {
                return stat_pot_is_needed(name, p);
            }
        }
        return true;
    }
    if let Some((name, bag_type)) = item_catalog().get(&item_id) {
        if cfg.loot_marks && name.contains("Mark of ") {
            return true;
        }
        if cfg.loot_eggs && name.ends_with(" Egg") {
            return true;
        }
        // Exact tiered gear check (strips " SB" suffix): never lets T10-T13/T5-T6 leak into UT filter!
        if let Some((cat, tier)) = classify_tiered_item(name) {
            return match cat {
                GearCategory::Weapon => tier >= cfg.min_weapon_tier,
                GearCategory::Ability => tier >= cfg.min_ability_tier,
                GearCategory::Armor => tier >= cfg.min_armor_tier,
                GearCategory::Ring => tier >= cfg.min_ring_tier,
            };
        }
        if (cfg.loot_uts || cfg.loot_sts) && *bag_type >= 5 && !is_non_ut_loot(name) {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy)]
enum GearCategory {
    Weapon,
    Ability,
    Armor,
    Ring,
}

fn is_non_ut_loot(name: &str) -> bool {
    name.contains("Key")
        || name.contains("Skin")
        || name.contains("Dye")
        || name.contains("Cloth")
        || name.contains("Mystery")
        || name.contains("Blueprint")
        || name.contains("Schematic")
        || name.contains("Egg")
        || name.contains("Mark of ")
        || name.contains("Elixir")
        || name.contains("Tincture")
        || name.contains("Effusion")
        || name.contains("Gumball")
        || name.contains("Pet Food")
        || name.contains("Shard")
        || name == "Unknown Item"
}

fn classify_tiered_item(raw_name: &str) -> Option<(GearCategory, i32)> {
    let name = raw_name.strip_suffix(" SB").unwrap_or(raw_name);
    // Tiered Weapons (T8..T14 + common mid/low)
    let weapon_tier = match name {
        "Short Sword" | "Steel Dagger" | "Shortbow" | "Energy Staff" | "Fire Wand" | "Rusty Katana" => Some(0),
        "Broad Sword" | "Dirk" | "Reinforced Bow" | "Force Wand" | "Staff of Magic" | "Kendo Stick" => Some(1),
        "Saber" | "Blue Steel Dagger" | "Crossbow" | "Power Wand" | "Firebrand Staff" | "Plain Katana" => Some(2),
        "Long Sword" | "Dusky Rose Dagger" | "Greywood Bow" | "Missile Wand" | "Comet Staff" | "Thunder Katana" => Some(3),
        "Falchion" | "Silver Dagger" | "Ironwood Bow" | "Eldritch Wand" | "Serpentine Staff" | "Lineage Katana" => Some(4),
        "Fire Sword" | "Golden Dagger" | "Fire Bow" | "Hell's Fire Wand" | "Meteor Staff" | "Night Edge" => Some(5),
        "Glass Sword" | "Obsidian Dagger" | "Double Bow" | "Wand of Dark Magic" | "Slayer Staff" | "Sky Edge" => Some(6),
        "Golden Sword" | "Poison Fang Dagger" | "Heavy Crossbow" | "Wand of Arcane Flame" | "Avenger Staff" | "Buster Katana"
        | "Gilded Flail" | "Royal Blades" | "Hunter's Longbow" | "Morning Star of Mystic Light" | "Spellblade of Decimation" | "Cloudstrike Tachi" => Some(7),
        "Ravenheart Sword" | "Mithril Dagger" | "Golden Bow" | "Wand of Death" | "Staff of Destruction" | "Demon Edge"
        | "Champion's Flail" | "Blazing Blades" | "Gilded Longbow" | "Morning Star of Silent Mourning" | "Spellblade of Nightmares" | "Devilbane Tachi" => Some(8),
        "Dragonsoul Sword" | "Fire Dagger" | "Verdant Bow" | "Wand of Deep Sorcery" | "Staff of Horror" | "Jewel Eye Katana"
        | "Drakerider's Flail" | "Garnet Blades" | "Emerald Longbow" | "Morning Star of Hidden Secrets" | "Spellblade of Arcane Magic" | "Darksteel Tachi" => Some(9),
        "Archon Sword" | "Emeraldshard Dagger" | "Bow of Fey Magic" | "Wand of Shadow" | "Staff of Diabolic Secrets" | "Muramasa"
        | "Infernal Flail" | "Verdant Blades" | "Mystic Longbow" | "Morning Star of the Night" | "Spellblade of Corrupt Premonitions" | "Dragonbone Tachi" => Some(10),
        "Skysplitter Sword" | "Agateclaw Dagger" | "Bow of Innocent Blood" | "Wand of Ancient Warning" | "Staff of the Astral Knowledge" | "Ichimonji"
        | "Mithril Flail" | "Occult Blades" | "Crimson Longbow" | "Morning Star of Harrowing Memories" | "Spellblade of Starry Insight" | "Accursed Tachi" => Some(11),
        "Sword of Acclaim" | "Dagger of Foul Malevolence" | "Bow of Covert Havoc" | "Wand of Recompense" | "Staff of the Cosmic Whole" | "Masamune"
        | "Celebrant Flail" | "Bloodshed Blades" | "Longbow of the Endless Sky" | "Morning Star of Repentance" | "Spellblade of the Sun" | "Skyslash Tachi" => Some(12),
        "Sword of Splendor" | "Dagger of Sinister Deeds" | "Bow of Eternal Frost" | "Wand of Evocation" | "Staff of the Fundamental Core" | "Sadamune"
        | "Divine Flail" | "Moonstone Blades" | "Longbow of the Morning Spirit" | "Morning Star of Conjuration" | "Spellblade of the Heavens Light" | "Sunset Tachi" => Some(13),
        "Sword of Majesty" | "Dagger of Dire Hatred" | "Bow of Mystical Energy" | "Wand of the Fallen" | "Staff of the Vital Unity" | "Kusanagi"
        | "Gravelord's Flail" | "Soulforged Blades" | "Longbow of the Midnight Diamond" | "Morning Star of Reckoning" | "Spellblade of the Everlasting Death" | "Godslayer Tachi" => Some(14),
        _ => None,
    };
    if let Some(t) = weapon_tier {
        return Some((GearCategory::Weapon, t));
    }

    // Tiered Armors (T7..T15)
    let armor_tier = match name {
        "Mithril Chainmail" | "Studded Leather Armor" | "Robe of the Apprentice" => Some(7),
        "Dragonscale Armor" | "Drake Hide Armor" | "Robe of the Acolyte" => Some(8),
        "Desolation Armor" | "Roc Leather Armor" | "Robe of the Student" => Some(9),
        "Vengeance Armor" | "Hippogriff Hide Armor" | "Robe of the Conjurer" => Some(10),
        "Abyssal Armor" | "Griffon Hide Armor" | "Robe of the Adept" => Some(11),
        "Acropolis Armor" | "Hydra Skin Armor" | "Robe of the Shadow Magus" => Some(12),
        "Dominion Armor" | "Wyrmhide Armor" | "Robe of the Grand Sorcerer" => Some(13),
        "Annihilation Armor" | "Leviathan Armor" | "Robe of the Star Mother" => Some(14),
        "Mercy's Bane" | "Tenacious Armor" | "Robe of the Eldritch Warlock" => Some(15),
        _ => None,
    };
    if let Some(t) = armor_tier {
        return Some((GearCategory::Armor, t));
    }

    // Tiered Rings (T1..T7)
    if name.starts_with("Ring of Minor ") { return Some((GearCategory::Ring, 1)); }
    if name.starts_with("Ring of ") && !name.contains("Greater") && !name.contains("Superior") && !name.contains("Paramount") && !name.contains("Exalted") && !name.contains("Unbound") && !name.contains("Boundless") && !name.contains("Decades") && !name.contains("the ") {
        if matches!(name, "Ring of Attack" | "Ring of Defense" | "Ring of Speed" | "Ring of Vitality" | "Ring of Wisdom" | "Ring of Dexterity" | "Ring of Health" | "Ring of Magic") {
            return Some((GearCategory::Ring, 1));
        }
    }
    if name.starts_with("Ring of Greater ") { return Some((GearCategory::Ring, 2)); }
    if name.starts_with("Ring of Superior ") { return Some((GearCategory::Ring, 3)); }
    if name.starts_with("Ring of Paramount ") { return Some((GearCategory::Ring, 4)); }
    if name.starts_with("Ring of Exalted ") { return Some((GearCategory::Ring, 5)); }
    if name.starts_with("Ring of Unbound ") { return Some((GearCategory::Ring, 6)); }
    if name.starts_with("Ring of Boundless ") { return Some((GearCategory::Ring, 7)); }

    // Tiered Abilities (T4..T7)
    let ability_tier = match name {
        "Golden Quiver" | "Golden Helm" | "Golden Shield" | "Seal of the Holy Warrior" | "Cloak of Endless Twilight" | "Nightwing Venom" | "Lifedrinker Skull" | "Dragonstalker Trap" | "Banishment Orb" | "Prism of Phantoms" | "Scepter of Skybolts" | "Ice Star" | "Jade Storm" | "Heroic Lute" | "Regal Mace" | "Imperial Sheath" | "Magic Nova Spell" | "Tome of Divine Favor" => Some(5),
        "Quiver of Elvish Mastery" | "Helm of the Great General" | "Mithril Shield" | "Seal of the Blessed Champion" | "Cloak of Ghostly Concealment" | "Baneserpent Poison" | "Bloodsucker Skull" | "Giantcatcher Trap" | "Planefetter Orb" | "Prism of Apparitions" | "Scepter of Storms" | "Nightmare Star" | "Ryu's Blade" | "Warchief Lute" | "Mythril Mace" | "Kitsune Sheath" | "Elemental Detonation Spell" | "Tome of Holy Guidance" => Some(6),
        "Quiver of the Shadows" | "Helm of the Dominator" | "Colossus Shield" | "Seal of the Divine" | "Cloak of the Darkened Sun" | "Toxin of the Viper" | "Skull of the Undead King" | "Trap of the Vile Spirit" | "Orb of Aether" | "Prism of Deception" | "Scepter of Fulmination" | "Star of Enlightenment" | "Wakizashi of Crossing Fires" | "Lute of the High Heavens" | "Mace of the Depths" | "Sheath of the Bloodied" | "Penetrating Blast Spell" | "Tome of the Ancients" => Some(7),
        _ => None,
    };
    if let Some(t) = ability_tier {
        return Some((GearCategory::Ability, t));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jit_window_scales_with_rtt() {
        assert_eq!(jit_effective_window_ms(95.0, 50.0, 25.0), 95.0);
        assert_eq!(jit_effective_window_ms(95.0, 100.0, 25.0), 125.0);
        assert_eq!(jit_effective_window_ms(95.0, 200.0, 25.0), 225.0);
        assert_eq!(jit_effective_window_ms(160.0, 300.0, 25.0), 325.0);
    }

    #[test]
    fn jit_eat_respects_escape_and_overheal() {
        // Escaping suppresses JIT eat so potion cooldown is preserved
        assert!(!should_jit_eat_hp(200, 800, 40, 250, 100, true));
        // Full HP with non-lethal 200 dmg -> post-impact 600 > 320 (40%) -> no eat
        assert!(!should_jit_eat_hp(800, 800, 40, 200, 100, false));
        // Overheal guard: missing only 20 HP (< 0.6 * 100 = 60) and non-lethal -> no eat
        assert!(!should_jit_eat_hp(780, 800, 40, 500, 100, false));
        // Lethal hit overrides overheal guard
        assert!(should_jit_eat_hp(780, 800, 40, 800, 100, false));
        // Normal JIT deficit (missing 200 >= 60, post-impact 200 <= 320) -> eat!
        assert!(should_jit_eat_hp(600, 800, 40, 400, 100, false));
    }

    #[test]
    fn perf_smoke_newtick_storm() {
        let mut session = ProxySession::new();
        let mut enc = RC4Cipher::new(SERVER_KEY);
        let t0 = std::time::Instant::now();
        for i in 0..5_000i32 {
            // Minimal valid NEWTICK frame: 4-byte length (9) + pkt_id (10) + tick_id (i)
            let mut frame = Vec::with_capacity(9);
            frame.extend_from_slice(&9i32.to_be_bytes());
            frame.push(PKT_NEWTICK);
            frame.extend_from_slice(&i.to_be_bytes());
            enc.cipher(&mut frame, 5);
            let (out, _ev) = session.process_server_chunk(&frame);
            assert_eq!(out.len(), frame.len());
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!("PERF_SMOKE_NEWTICK_NOOP_MS={elapsed_ms:.2}");
        assert!(elapsed_ms < 500.0, "5k NEWTICK storm exceeded 500ms budget ({elapsed_ms:.2}ms)");
    }

    #[test]
    fn perf_smoke_newtick_with_stat_rewrite() {
        let mut session = ProxySession::new();
        session.plugin_config.anti_debuff_effects1_mask = 0x0000_0002; // Quiet strip active
        let mut enc = RC4Cipher::new(SERVER_KEY);
        let t0 = std::time::Instant::now();
        for i in 0..5_000i32 {
            let mut frame = Vec::with_capacity(9);
            frame.extend_from_slice(&9i32.to_be_bytes());
            frame.push(PKT_NEWTICK);
            frame.extend_from_slice(&i.to_be_bytes());
            enc.cipher(&mut frame, 5);
            let (out, _ev) = session.process_server_chunk(&frame);
            assert_eq!(out.len(), frame.len());
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!("PERF_SMOKE_NEWTICK_REWRITE_MS={elapsed_ms:.2}");
        assert!(elapsed_ms < 600.0, "5k NEWTICK+rewrite storm exceeded 600ms budget ({elapsed_ms:.2}ms)");
    }

    #[test]
    fn packet_reader_decodes_be_float_and_string_exact() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&1234.5f32.to_bits().to_be_bytes());
        let msg = b"WTS Deca 10GL";
        buf.extend_from_slice(&(msg.len() as u16).to_be_bytes());
        buf.extend_from_slice(msg);
        let mut r = PacketReader::new(&buf);
        let f = f32::from_bits(r.read_i32() as u32);
        let s = r.read_string();
        assert_eq!(f, 1234.5f32);
        assert_eq!(s, "WTS Deca 10GL");
    }
}
