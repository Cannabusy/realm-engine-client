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
            STAT_HAS_BACKPACK => self.has_backpack = int_val != 0,
            STAT_SKIN => self.skin = int_val,
            STAT_BACKPACK_TIER => self.backpack_tier = int_val,
            // Equipment slots 0-3 (stats 8-11)
            s if s >= STAT_INV0 && s <= STAT_INV0 + 3 => {
                self.equipment[(s - STAT_INV0) as usize] = int_val;
            }
            // Inventory slots 0-7 (stats 12-19)
            s if s >= STAT_INV0 + 4 && s <= STAT_INV0 + 11 => {
                self.inventory[(s - STAT_INV0 - 4) as usize] = int_val;
            }
            // Backpack slots 0-15 (stats 131-146)
            s if s >= STAT_BACKPACK0 && s <= STAT_BACKPACK0 + 15 => {
                self.backpack[(s - STAT_BACKPACK0) as usize] = int_val;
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

// ═══════════════════════════════════════════════════════════════════════════
// PROXY SESSION — packet accumulator + parser
// ═══════════════════════════════════════════════════════════════════════════

/// Holds the per-connection RC4 cipher state and accumulated player data.
/// One `ProxySession` per TCP connection pair (client ↔ server).
pub struct ProxySession {
    /// Decrypt data FROM the game client.
    client_recv_cipher: RC4Cipher,
    /// Encrypt data TO the game client.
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
        }
    }

    /// Feed raw TCP bytes received FROM THE GAME SERVER.
    /// Returns parsed events (player updates, map info, etc.).
    /// The raw bytes are decrypted in-place for parsing but the caller
    /// should forward the ORIGINAL (still-encrypted) bytes to the client.
    pub fn on_server_data(&mut self, raw: &[u8]) -> Vec<ParsedEvent> {
        self.server_buf.extend_from_slice(raw);
        let mut events = Vec::new();
        self.drain_packets(Direction::Server, &mut events);
        events
    }

    /// Feed raw TCP bytes received FROM THE GAME CLIENT.
    /// Currently only advances the cipher state (keeps ciphers in sync).
    pub fn on_client_data(&mut self, raw: &[u8]) -> Vec<ParsedEvent> {
        self.client_buf.extend_from_slice(raw);
        let mut events = Vec::new();
        self.drain_packets(Direction::Client, &mut events);
        events
    }

    /// Extract complete packets from the buffer and dispatch them.
    fn drain_packets(&mut self, dir: Direction, events: &mut Vec<ParsedEvent>) {
        loop {
            let buf = match dir {
                Direction::Server => &self.server_buf,
                Direction::Client => &self.client_buf,
            };

            // Need at least 4 bytes for the length header.
            if buf.len() < 4 {
                break;
            }

            let pkt_len =
                u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;

            // Sanity: length includes the 4-byte header itself.
            if pkt_len < 5 || pkt_len > 1_000_000 {
                // Corrupted stream — clear buffer.
                match dir {
                    Direction::Server => self.server_buf.clear(),
                    Direction::Client => self.client_buf.clear(),
                };
                break;
            }

            if buf.len() < pkt_len {
                break; // Wait for more data.
            }

            // Extract the complete packet.
            let mut pkt = match dir {
                Direction::Server => {
                    let p = self.server_buf[..pkt_len].to_vec();
                    self.server_buf.drain(..pkt_len);
                    p
                }
                Direction::Client => {
                    let p = self.client_buf[..pkt_len].to_vec();
                    self.client_buf.drain(..pkt_len);
                    p
                }
            };

            // Decrypt body in-place (offset 5 = after length + id).
            match dir {
                Direction::Server => self.server_recv_cipher.cipher(&mut pkt, 5),
                Direction::Client => self.client_recv_cipher.cipher(&mut pkt, 5),
            };

            let pkt_id = pkt[4];

            // Only parse server packets for game state.
            if matches!(dir, Direction::Server) {
                let body = &pkt[5..];
                self.dispatch_server_packet(pkt_id, body, events);
            }
        }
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
    fn parse_create_success(&mut self, body: &[u8], events: &mut Vec<ParsedEvent>) {
        let mut r = PacketReader::new(body);
        let object_id = r.read_i32();
        let char_id = r.read_i32();
        // `stats` is a string but we don't need it — the UPDATE that follows
        // has the full stat dump.

        self.player.object_id = object_id;
        self.player.char_id = char_id;
        self.player.alive = true;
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
