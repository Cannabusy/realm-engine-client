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
}

/// Configuration for proxy-side plugins that modify packets in-flight.
/// Updated by the UI via Tauri commands; read by the packet parser during rewriting.
#[derive(Debug, Clone)]
pub struct ProxyPluginConfig {
    pub glow_mode: GlowMode,
    // Anti-debuff flags (each bit = one debuff type to block)
    pub anti_debuff_effects1_mask: u32,  // mask for STAT_EFFECTS (29)
    pub anti_debuff_effects2_mask: u32,  // mask for STAT_EFFECTS2 (95)
}

impl Default for ProxyPluginConfig {
    fn default() -> Self {
        ProxyPluginConfig {
            glow_mode: GlowMode::Red,
            anti_debuff_effects1_mask: 0,
            anti_debuff_effects2_mask: 0,
        }
    }
}

// Glow stat IDs (used by rewrite engine — currently disabled)
#[allow(dead_code)] const STAT_GLOWING: u8 = 59;
#[allow(dead_code)] const STAT_SUPPORTER: u8 = 99;
#[allow(dead_code)] const RED_GLOW_VALUE: i32 = 100;
#[allow(dead_code)] const PURPLE_GLOW_VALUE: i32 = 1;
#[allow(dead_code)] const STAT_EFFECTS: u8 = 29;
#[allow(dead_code)] const STAT_EFFECTS2: u8 = 95;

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
const STAT_GUILD_NAME: u8 = 62;
const STAT_HAS_BACKPACK: u8 = 75;
const STAT_SKIN: u8 = 76;
const STAT_BACKPACK_TIER: u8 = 130;
const STAT_BACKPACK0: u8 = 131;

// ═══════════════════════════════════════════════════════════════════════════
// PACKET IDS
// ═══════════════════════════════════════════════════════════════════════════

const PKT_FAILURE: u8 = 0;
const PKT_NEWTICK: u8 = 10;
const PKT_UPDATE: u8 = 42;
const PKT_TEXT: u8 = 44;
const PKT_RECONNECT: u8 = 45;
const PKT_DEATH: u8 = 46;
const PKT_MAPINFO: u8 = 92;
const PKT_CREATESUCCESS: u8 = 101;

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
    pub skin: i32,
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
            skin: 0,
            alive: false,
            object_type: 0,
            server: String::new(),
        }
    }
}

impl PlayerState {
    /// Apply a single stat update.
    fn apply_stat(&mut self, id: u8, int_val: i32, str_val: &str) {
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
            STAT_STARS => self.stars = int_val,
            STAT_NAME => self.name = str_val.to_string(),
            STAT_CURRENT_FAME => self.fame = int_val,
            STAT_GUILD_NAME => self.guild = str_val.to_string(),
            // Note: STAT_TEXTURE (25) is the visual skin texture, NOT the class
            // object type. Class type comes from the Entity objectType in UPDATE.
            // We store it separately for cosmetics but do NOT overwrite object_type.
            STAT_TEXTURE => { /* skin texture — not class type */ }
            STAT_HAS_BACKPACK => {
                self.has_backpack = int_val != 0;
                eprintln!("[parser] HasBackpack = {} (raw={})", self.has_backpack, int_val);
            }
            STAT_SKIN => self.skin = int_val,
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
                if !self.has_backpack {
                    self.has_backpack = true;
                    eprintln!("[parser] Backpack detected from slot stat {}", s);
                }
                // Determine tier from which slots are populated
                if s >= STAT_BACKPACK0 + 8 {
                    self.backpack_tier = self.backpack_tier.max(2);
                } else {
                    self.backpack_tier = self.backpack_tier.max(1);
                }
            }
            _ => {} // Ignore other stats
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PARSED EVENTS
// ═══════════════════════════════════════════════════════════════════════════

/// Events emitted when packets are parsed. The proxy forwards these to AppState.
#[derive(Debug, Clone)]
pub enum ParsedEvent {
    /// Player stats changed (emitted on every UPDATE/NEWTICK that touches our object).
    PlayerUpdate(PlayerState),
    /// Entered a new map.
    MapInfo {
        name: String,
        display_name: String,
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
}

/// Upsert an integer stat in a stats list. Returns true if modified.
#[allow(dead_code)]
fn upsert_int_stat(stats: &mut Vec<(u8, i32, String)>, stat_id: u8, value: i32) -> bool {
    if let Some(entry) = stats.iter_mut().find(|(id, _, _)| *id == stat_id) {
        if entry.1 != value {
            entry.1 = value;
            return true;
        }
        return false;
    }
    // Stat not present — append it.
    stats.push((stat_id, value, String::new()));
    true
}

// ═══════════════════════════════════════════════════════════════════════════
// PROXY SESSION — packet accumulator + parser
// ═══════════════════════════════════════════════════════════════════════════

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

    /// Proxy-side plugin config — controls glow, anti-debuffs, etc.
    pub plugin_config: ProxyPluginConfig,

    /// Pending reconnect target — set when a RECONNECT packet is rewritten.
    /// The proxy reads this to know where to connect the next incoming session.
    pub pending_reconnect: Option<ReconnectTarget>,
}

/// Target server for a pending RECONNECT.
#[derive(Debug, Clone)]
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
            plugin_config: ProxyPluginConfig::default(),
            pending_reconnect: None,
        }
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
    /// NOTE: Currently unused (passthrough mode). Will be re-enabled when
    /// the rewrite architecture is finalized.
    #[allow(dead_code)]
    fn rewrite_server_packet(&mut self, pkt_id: u8, body: &[u8]) -> Option<Vec<u8>> {
        match pkt_id {
            PKT_RECONNECT => self.rewrite_reconnect(body),
            PKT_UPDATE => self.rewrite_update(body),
            PKT_NEWTICK => self.rewrite_newtick(body),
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
            let did_modify = self.read_and_rewrite_status(&mut r, &mut w);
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
        w.write_i16(status_count);
        let mut modified = false;
        for _ in 0..status_count {
            let did_modify = self.read_and_rewrite_status(&mut r, &mut w);
            if did_modify { modified = true; }
        }

        // Copy remaining
        if r.pos < r.buf.len() {
            w.write_raw(&r.buf[r.pos..]);
        }

        if modified { Some(w.finish()) } else { None }
    }

    /// Read a Status from `r`, write it (possibly modified) to `w`.
    /// Returns true if any modifications were applied.
    #[allow(dead_code)]
    fn read_and_rewrite_status(&self, r: &mut PacketReader, w: &mut PacketWriter) -> bool {
        let obj_id = r.read_compressed_int();
        let x = r.read_float();
        let y = r.read_float();
        let stat_count = r.read_compressed_int().clamp(0, 500);

        // Read all stats for this entity.
        let mut stats: Vec<(u8, i32, String)> = Vec::with_capacity(stat_count as usize);
        for _ in 0..stat_count {
            let stat_id = r.read_byte();
            let (int_val, str_val) = if is_string_stat(stat_id) {
                (0, r.read_string())
            } else {
                (r.read_compressed_int(), String::new())
            };
            let stack_count = r.read_compressed_int();
            stats.push((stat_id, int_val, str_val));
            // Note: we drop stack_count in rewrite but that's fine — stack_count
            // is always 0 for the stats we care about. For non-modified entities
            // we won't reach here (see below).
            let _ = stack_count;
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
        }

        // Write the status entry.
        w.write_compressed_int(obj_id);
        w.write_float(x);
        w.write_float(y);
        w.write_compressed_int(stats.len() as i32);
        for (sid, ival, sval) in &stats {
            w.write_byte(*sid);
            if is_string_stat(*sid) {
                w.write_string(sval);
            } else {
                w.write_compressed_int(*ival);
            }
            w.write_compressed_int(0); // stackCount — always 0
        }

        modified
    }

    /// Apply glow stat rewriting: upsert STAT_GLOWING and STAT_SUPPORTER.
    #[allow(dead_code)]
    fn apply_glow_rewrite(&self, stats: &mut Vec<(u8, i32, String)>) -> bool {
        let mode = self.plugin_config.glow_mode;
        let mut changed = false;

        match mode {
            GlowMode::Red => {
                changed |= upsert_int_stat(stats, STAT_GLOWING, RED_GLOW_VALUE);
            }
            GlowMode::Purple => {
                // Purple: set supporter flag, keep original glow
                let current_supporter = stats.iter()
                    .find(|(id, _, _)| *id == STAT_SUPPORTER)
                    .map(|(_, v, _)| *v)
                    .unwrap_or(0);
                let val = if current_supporter > 0 { current_supporter } else { PURPLE_GLOW_VALUE };
                changed |= upsert_int_stat(stats, STAT_SUPPORTER, val);
            }
            GlowMode::Off => {}
        }

        changed
    }

    /// Clear debuff bits from an effects stat.
    #[allow(dead_code)]
    fn apply_debuff_clear(stats: &mut Vec<(u8, i32, String)>, stat_id: u8, clear_mask: u32) -> bool {
        if let Some(entry) = stats.iter_mut().find(|(id, _, _)| *id == stat_id) {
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
            PKT_FAILURE => { /* TODO: handle failure messages */ }
            _ => {} // Ignore unknown packets.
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

        // Keep server + map name across character switches (MapInfo arrives before CREATESUCCESS).
        let server = std::mem::take(&mut self.player.server);
        let map_name = std::mem::take(&mut self.player.map_name);

        // Full reset — prevents stale backpack/inventory/stats from prior char
        self.player = PlayerState::default();
        self.player.object_id = object_id;
        self.player.char_id = char_id;
        self.player.alive = true;
        self.player.server = server;
        self.player.map_name = map_name;

        eprintln!("[parser] CREATESUCCESS: objectId={}, charId={} — player state reset", object_id, char_id);
        events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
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
                for (sid, ival, sval) in &stats {
                    self.player.apply_stat(*sid, *ival, sval);
                }
                found_self = true;
            }
        }

        // drops: array of compressedInt (object IDs being removed, cap: 5000)
        let drop_count = r.read_compressed_int().clamp(0, 5_000);
        for _ in 0..drop_count {
            let dropped_id = r.read_compressed_int();
            if dropped_id == self.player.object_id {
                // We were removed from the map (nexused, realm-changed, etc.)
                // Don't set alive=false — DEATH handles that.
            }
        }

        if found_self {
            events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
        }
    }

    /// NEWTICK (10): tickId:i32, tickTime:i32, serverRealTimeMs:u32, serverLastRttMs:u16, statuses:array
    fn parse_newtick(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let _tick_id = r.read_i32();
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
                for (sid, ival, sval) in &stats {
                    self.player.apply_stat(*sid, *ival, sval);
                }
                found_self = true;
            }
        }

        if found_self {
            events.push(ParsedEvent::PlayerUpdate(self.player.clone()));
        }
    }

    /// MAPINFO (92): width, height, name, displayName, ... (we only need name fields)
    fn parse_mapinfo(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let _width = r.read_i32();
        let _height = r.read_i32();
        let name = r.read_string();
        let display_name = r.read_string();

        self.player.map_name = if display_name.is_empty() {
            name.clone()
        } else {
            display_name.clone()
        };

        events.push(ParsedEvent::MapInfo { name, display_name });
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
    fn read_entity(r: &mut PacketReader) -> (u16, i32, f32, f32, Vec<(u8, i32, String)>) {
        let obj_type = r.read_u16();
        let (obj_id, x, y, stats) = Self::read_status(r);
        (obj_type, obj_id, x, y, stats)
    }

    /// Read a Status: objectId:compressedInt, position:Location, data:array of StatData
    /// Returns (objectId, x, y, stats).
    fn read_status(r: &mut PacketReader) -> (i32, f32, f32, Vec<(u8, i32, String)>) {
        let obj_id = r.read_compressed_int();
        let x = r.read_float();
        let y = r.read_float();

        let stat_count = r.read_compressed_int().clamp(0, 500);
        let mut stats = Vec::with_capacity(stat_count as usize);
        for _ in 0..stat_count {
            let (sid, ival, sval) = Self::read_stat_data(r);
            stats.push((sid, ival, sval));
        }

        (obj_id, x, y, stats)
    }

    /// Read a StatData: id:byte, value:statValue, stackCount:compressedInt
    /// Returns (statId, intValue, stringValue).
    fn read_stat_data(r: &mut PacketReader) -> (u8, i32, String) {
        let stat_id = r.read_byte();
        let (int_val, str_val) = if is_string_stat(stat_id) {
            (0, r.read_string())
        } else {
            (r.read_compressed_int(), String::new())
        };
        let _stack_count = r.read_compressed_int();
        (stat_id, int_val, str_val)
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

#[derive(Clone, Copy)]
enum Direction {
    Server,
    Client,
}
