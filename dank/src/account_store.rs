//! DPAPI-encrypted account store, /char/list XML parser & sync, and Daily Login runner.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ManagedAccount {
    pub id: String,
    pub group: String,
    pub label: String,
    pub email: String,
    #[serde(default)]
    pub password: String,
    pub method: String,
    pub server: String,
    pub daily_login: bool,
    pub last_login: String,
    pub last_state: String,
    #[serde(default)]
    pub fame: Option<i32>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DailyLoginRun {
    pub finished: bool,
    pub start_time: String,
    pub end_time: String,
    pub duration_sec: u64,
    pub accounts: usize,
    pub failed: usize,
    pub successful: usize,
}

#[cfg(windows)]
mod dpapi {
    use std::ffi::c_void;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let in_blob = DataBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0x1, // CRYPTPROTECT_UI_FORBIDDEN
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err("CryptProtectData failed".into());
        }
        let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
        let res = slice.to_vec();
        unsafe { LocalFree(out_blob.pb_data as *mut c_void) };
        Ok(res)
    }

    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        let in_blob = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0x1, // CRYPTPROTECT_UI_FORBIDDEN
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err("CryptUnprotectData failed".into());
        }
        let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
        let res = slice.to_vec();
        unsafe { LocalFree(out_blob.pb_data as *mut c_void) };
        Ok(res)
    }
}

#[cfg(not(windows))]
mod dpapi {
    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        Ok(plain.to_vec())
    }
    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        Ok(cipher.to_vec())
    }
}

pub fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    dpapi::protect(plain)
}

pub fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    dpapi::unprotect(cipher)
}

fn accounts_dat_path() -> Result<PathBuf, String> {
    Ok(crate::config_dir().map_err(|e| e.to_string())?.join("accounts.dat"))
}

fn daily_logins_path() -> Result<PathBuf, String> {
    Ok(crate::config_dir().map_err(|e| e.to_string())?.join("daily_logins.json"))
}

pub fn load_accounts_internal() -> Vec<ManagedAccount> {
    let Ok(path) = accounts_dat_path() else { return Vec::new() };
    let Ok(bytes) = std::fs::read(&path) else { return Vec::new() };
    if bytes.is_empty() {
        return Vec::new();
    }
    let Ok(plain) = dpapi_unprotect(&bytes) else { return Vec::new() };
    serde_json::from_slice(&plain).unwrap_or_default()
}

pub fn save_accounts_internal(accounts: &[ManagedAccount]) -> Result<(), String> {
    let path = accounts_dat_path()?;
    let json = serde_json::to_vec(accounts).map_err(|e| e.to_string())?;
    let cipher = dpapi_protect(&json)?;
    crate::write_atomic(&path, &cipher).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_managed_accounts() -> Vec<ManagedAccount> {
    load_accounts_internal()
}

#[tauri::command]
pub fn save_managed_accounts(accounts: Vec<ManagedAccount>) -> Result<(), String> {
    save_accounts_internal(&accounts)
}

#[tauri::command]
pub fn get_daily_login_history() -> Vec<DailyLoginRun> {
    let Ok(path) = daily_logins_path() else { return Vec::new() };
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub struct ParsedCharXml {
    pub char_id: i32,
    pub class_name: String,
    pub level: i32,
    pub fame: i32,
    pub seasonal: bool,
    pub skin_id: i32,
    pub pet: Option<crate::StashPetInfo>,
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
    pub equipment: Vec<i32>,
    pub inventory: Vec<i32>,
    pub backpack: Vec<i32>,
}

#[derive(Debug, Clone)]
pub struct ParsedCharList {
    pub account_name: String,
    pub stars: i32,
    pub chars: Vec<ParsedCharXml>,
    pub vault_items: Vec<i32>,
    pub seasonal_vault_items: Vec<i32>,
    pub gift_items: Vec<i32>,
    pub seasonal_gift_items: Vec<i32>,
    pub potion_items: Vec<i32>,
    pub material_items: Vec<i32>,
    pub owned_skins: Vec<i32>,
    pub pet_yard_type: i32,
}

fn extract_tag_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

fn extract_tag_i32(xml: &str, tag: &str) -> i32 {
    extract_tag_text(xml, tag).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0)
}

fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(&tag[start..end])
}

fn parse_chests_tag(xml: &str, tag: &str) -> Vec<i32> {
    let mut items = Vec::new();
    let Some(block) = extract_tag_text(xml, tag) else {
        return items;
    };
    let mut scan = block;
    let mut found_chest = false;
    while let Some(s) = scan.find("<Chest>") {
        found_chest = true;
        let after = &scan[s + 7..];
        let Some(e) = after.find("</Chest>") else { break };
        let mut chest_ids = parse_csv_ids(&after[..e]);
        while chest_ids.len() < 8 {
            chest_ids.push(-1);
        }
        items.extend(chest_ids);
        scan = &after[e + 8..];
    }
    if !found_chest && !block.trim().is_empty() && !block.contains('<') {
        items.extend(parse_csv_ids(block));
    }
    items
}

fn parse_pet_node(body: &str) -> Option<crate::StashPetInfo> {
    let pstart = body.find("<Pet ")?;
    let after = &body[pstart..];
    let gt = after.find('>')?;
    let header = &after[..gt];
    let name = extract_attr(header, "name").unwrap_or("Pet").to_string();
    let rarity = extract_attr(header, "rarity").and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    let skin_id = extract_attr(header, "skin").and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    let max_ability_power = extract_attr(header, "maxAbilityPower").and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    let mut abilities = Vec::new();
    for idx in 1..=3 {
        let t = extract_attr(header, &format!("ability{idx}type")).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        let p = extract_attr(header, &format!("ability{idx}power")).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        if t > 0 || p > 0 {
            abilities.push((t, p));
        }
    }
    Some(crate::StashPetInfo {
        name,
        rarity,
        skin_id,
        max_ability_power,
        abilities,
    })
}

fn parse_csv_ids(raw: &str) -> Vec<i32> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    raw.split(',')
        .map(|s| s.trim().split('#').next().unwrap_or(s.trim()).parse::<i32>().unwrap_or(-1))
        .collect()
}

fn class_name_from_type(obj_type: i32) -> String {
    match obj_type {
        0x0300 => "Rogue",
        0x0307 => "Archer",
        0x030e => "Wizard",
        0x0310 => "Priest",
        0x031d => "Warrior",
        0x031e => "Knight",
        0x031f => "Paladin",
        0x0320 => "Assassin",
        0x0321 => "Necromancer",
        0x0322 => "Huntress",
        0x0323 => "Mystic",
        0x0324 => "Trickster",
        0x0325 => "Sorcerer",
        0x0326 => "Ninja",
        0x0311 => "Samurai",
        0x0332 => "Bard",
        0x0333 => "Summoner",
        0x0335 => "Kensei",
        _ => "Hero",
    }
    .to_string()
}

pub fn parse_char_list_xml(xml: &str) -> Result<ParsedCharList, String> {
    if xml.contains("<Error>") {
        let msg = extract_tag_text(xml, "Error").unwrap_or("AppEngine error");
        return Err(msg.to_string());
    }
    if !xml.contains("<Chars") && !xml.contains("<Account") {
        return Err("Invalid char/list XML response".into());
    }
    let account_name = extract_tag_text(xml, "Name").unwrap_or("").to_string();
    let mut stars = 0i32;
    if let Some(stats_block) = extract_tag_text(xml, "Stats") {
        let mut rest = stats_block;
        while let Some(pos) = rest.find("<BestFame>") {
            let after = &rest[pos + 10..];
            if let Some(end) = after.find("</BestFame>") {
                let bf = after[..end].trim().parse::<i32>().unwrap_or(0);
                stars += match bf {
                    15000.. => 5,
                    5000.. => 4,
                    1500.. => 3,
                    500.. => 2,
                    20.. => 1,
                    _ => 0,
                };
                rest = &after[end..];
            } else {
                break;
            }
        }
    }

    let mut chars = Vec::new();
    let mut scan = xml;
    while let Some(cstart) = scan.find("<Char ") {
        let after_open = &scan[cstart..];
        let Some(gt) = after_open.find('>') else { break };
        let header = &after_open[..gt];
        let char_id = header
            .split("id=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let Some(cend) = after_open.find("</Char>") else { break };
        let body = &after_open[gt + 1..cend];
        let obj_type = extract_tag_i32(body, "ObjectType");
        let all_eq = extract_tag_text(body, "Equipment").map(parse_csv_ids).unwrap_or_default();
        let eq = all_eq.iter().take(4).copied().collect::<Vec<_>>();
        let inv = all_eq.iter().skip(4).take(8).copied().collect::<Vec<_>>();
        let bp = if all_eq.len() > 12 {
            all_eq.iter().skip(12).copied().collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let seasonal = extract_tag_text(body, "Seasonal")
            .map(|s| s.eq_ignore_ascii_case("true") || s == "1")
            .unwrap_or(false);
        let skin_id = extract_tag_i32(body, "Texture");
        let pet = parse_pet_node(body);
        chars.push(ParsedCharXml {
            char_id,
            class_name: class_name_from_type(obj_type),
            level: extract_tag_i32(body, "Level"),
            fame: extract_tag_i32(body, "CurrentFame"),
            seasonal,
            skin_id,
            pet,
            hp: extract_tag_i32(body, "HitPoints"),
            max_hp: extract_tag_i32(body, "MaxHitPoints"),
            mp: extract_tag_i32(body, "MagicPoints"),
            max_mp: extract_tag_i32(body, "MaxMagicPoints"),
            atk: extract_tag_i32(body, "Attack"),
            def: extract_tag_i32(body, "Defense"),
            spd: extract_tag_i32(body, "Speed"),
            dex: extract_tag_i32(body, "Dexterity"),
            vit: extract_tag_i32(body, "HpRegen"),
            wis: extract_tag_i32(body, "MpRegen"),
            equipment: eq,
            inventory: inv,
            backpack: bp,
        });
        scan = &after_open[cend + 7..];
    }

    let vault_items = parse_chests_tag(xml, "Vault");
    let seasonal_vault_items = parse_chests_tag(xml, "SeasonalVault");
    let gift_items = extract_tag_text(xml, "Gifts").map(parse_csv_ids).unwrap_or_default();
    let mut seasonal_gift_items = extract_tag_text(xml, "TemporaryGifts").map(parse_csv_ids).unwrap_or_default();
    if let Some(sg) = extract_tag_text(xml, "SeasonalGifts") {
        seasonal_gift_items.extend(parse_csv_ids(sg));
    }
    let potion_items = extract_tag_text(xml, "Potions").map(parse_csv_ids).unwrap_or_default();
    let material_items = parse_chests_tag(xml, "MaterialStorage");
    let owned_skins = extract_tag_text(xml, "OwnedSkins")
        .map(parse_csv_ids)
        .unwrap_or_default()
        .into_iter()
        .filter(|&id| id > 0)
        .collect();
    let pet_yard_type = extract_tag_i32(xml, "PetYardType");

    Ok(ParsedCharList {
        account_name,
        stars,
        chars,
        vault_items,
        seasonal_vault_items,
        gift_items,
        seasonal_gift_items,
        potion_items,
        material_items,
        owned_skins,
        pet_yard_type,
    })
}

fn fetch_char_list_xml(email: &str, password: &str) -> Result<String, String> {
    if email.trim().is_empty() || password.is_empty() {
        return Err("Account email and password are required for /char/list sync".into());
    }
    // Step 1: /account/verify to obtain Unity accessToken (Exalt /char/list requires accessToken).
    let client_token = format!("{:016x}{:016x}", 0x64616e6b7265616cu64, email.len() as u64);
    let verify_out = std::process::Command::new("curl.exe")
        .args([
            "-sS",
            "--max-time",
            "15",
            "-X",
            "POST",
            "https://www.realmofthemadgod.com/account/verify",
            "--data-urlencode",
            &format!("guid={email}"),
            "--data-urlencode",
            &format!("password={password}"),
            "-d",
            &format!("clientToken={client_token}"),
            "-d",
            "game_net=Unity",
            "-d",
            "play_platform=Unity",
            "-d",
            "game_net_user_id=",
            "-d",
            "muleDump=true",
        ])
        .output()
        .map_err(|e| format!("Failed to invoke curl.exe: {e}"))?;
    if !verify_out.status.success() {
        return Err(String::from_utf8_lossy(&verify_out.stderr).trim().to_string());
    }
    let verify_xml = String::from_utf8_lossy(&verify_out.stdout).to_string();
    if verify_xml.contains("<Error>") {
        let msg = extract_tag_text(&verify_xml, "Error").unwrap_or("Account verify failed");
        return Err(msg.to_string());
    }
    let access_token = extract_tag_text(&verify_xml, "AccessToken")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing AccessToken in /account/verify response".to_string())?;

    // Step 2: /char/list using the obtained accessToken.
    let out = std::process::Command::new("curl.exe")
        .args([
            "-sS",
            "--max-time",
            "15",
            "-X",
            "POST",
            "https://www.realmofthemadgod.com/char/list",
            "--data-urlencode",
            &format!("accessToken={access_token}"),
            "-d",
            "game_net=Unity",
            "-d",
            "play_platform=Unity",
            "-d",
            "game_net_user_id=",
            "-d",
            "muleDump=true",
        ])
        .output()
        .map_err(|e| format!("Failed to invoke curl.exe: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn merge_char_list_into_stash(parsed: &ParsedCharList, fallback_name: &str) {
    let Some(path) = crate::logger::dankrealm_dir().map(|d| d.join("stash_cache.json")) else { return };
    let mut cache_file = std::fs::read_to_string(&path)
        .ok()
        .map(|raw| crate::migrate_stash_cache(&raw))
        .unwrap_or_default();
    let clean_name = if !parsed.account_name.trim().is_empty() {
        parsed.account_name.trim().to_string()
    } else {
        fallback_name.trim().to_string()
    };
    if clean_name.is_empty() {
        return;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let to_named = |ids: &[i32]| -> Vec<(i32, String)> {
        ids.iter()
            .map(|&id| {
                if id > 0 {
                    (id, crate::packet_parser::item_name_by_id(id))
                } else {
                    (-1, String::new())
                }
            })
            .collect()
    };

    let mut chars_map = BTreeMap::new();
    for ch in &parsed.chars {
        let free_inv = ch.inventory.iter().filter(|&&id| id <= 0).count()
            + ch.backpack.iter().filter(|&&id| id <= 0).count();
        chars_map.insert(
            ch.char_id,
            crate::StashCharacterEntry {
                char_id: ch.char_id,
                class_name: ch.class_name.clone(),
                level: ch.level,
                fame: ch.fame,
                seasonal: ch.seasonal,
                skin_id: ch.skin_id,
                pet: ch.pet.clone(),
                hp: ch.hp,
                max_hp: ch.max_hp,
                mp: ch.mp,
                max_mp: ch.max_mp,
                atk: ch.atk,
                def: ch.def,
                spd: ch.spd,
                dex: ch.dex,
                vit: ch.vit,
                wis: ch.wis,
                equipment: to_named(&ch.equipment),
                inventory: to_named(&ch.inventory),
                backpack: to_named(&ch.backpack),
                quick_slots: Vec::new(),
                free_inv_slots: free_inv,
                updated_at_ms: now_ms,
            },
        );
    }
    let primary = parsed.chars.first();
    let vault_items = to_named(&parsed.vault_items);
    let seasonal_vault_items = to_named(&parsed.seasonal_vault_items);
    let gift_items = to_named(&parsed.gift_items);
    let seasonal_gift_items = to_named(&parsed.seasonal_gift_items);
    let potion_items = to_named(&parsed.potion_items);
    let material_items = to_named(&parsed.material_items);
    let vault_total_slots = vault_items.len();
    let vault_free_slots = vault_items.iter().filter(|(id, _)| *id <= 0).count();

    cache_file.accounts.insert(
        clean_name.clone(),
        crate::StashAccountEntry {
            name: clean_name,
            class_name: primary.map(|c| c.class_name.clone()).unwrap_or_default(),
            level: primary.map(|c| c.level).unwrap_or(0),
            fame: primary.map(|c| c.fame).unwrap_or(0),
            stars: parsed.stars,
            map_name: "CharList".to_string(),
            hp: primary.map(|c| c.hp).unwrap_or(0),
            max_hp: primary.map(|c| c.max_hp).unwrap_or(0),
            mp: primary.map(|c| c.mp).unwrap_or(0),
            max_mp: primary.map(|c| c.max_mp).unwrap_or(0),
            atk: primary.map(|c| c.atk).unwrap_or(0),
            def: primary.map(|c| c.def).unwrap_or(0),
            spd: primary.map(|c| c.spd).unwrap_or(0),
            dex: primary.map(|c| c.dex).unwrap_or(0),
            vit: primary.map(|c| c.vit).unwrap_or(0),
            wis: primary.map(|c| c.wis).unwrap_or(0),
            equipment: primary.map(|c| to_named(&c.equipment)).unwrap_or_default(),
            inventory: primary.map(|c| to_named(&c.inventory)).unwrap_or_default(),
            backpack: primary.map(|c| to_named(&c.backpack)).unwrap_or_default(),
            quick_slots: Vec::new(),
            vault_chests: Vec::new(),
            vault_chest_details: Vec::new(),
            vault_items,
            seasonal_vault_items,
            gift_items,
            seasonal_gift_items,
            potion_items,
            material_items,
            owned_skins: parsed.owned_skins.clone(),
            pet_yard_type: parsed.pet_yard_type,
            characters: chars_map,
            free_inv_slots: primary.map(|c| c.inventory.iter().filter(|&&id| id <= 0).count() + c.backpack.iter().filter(|&&id| id <= 0).count()).unwrap_or(0),
            vault_free_slots,
            vault_total_slots,
            updated_at_ms: now_ms,
        },
    );
    if let Ok(json) = serde_json::to_string_pretty(&cache_file) {
        let _ = crate::write_atomic(&path, json.as_bytes());
    }
}

#[tauri::command]
pub fn sync_account_char_list(account_id: String) -> Result<String, String> {
    let mut accounts = load_accounts_internal();
    let idx = accounts.iter().position(|a| a.id == account_id).ok_or("Account not found")?;
    let email = accounts[idx].email.clone();
    let password = accounts[idx].password.clone();
    let label = accounts[idx].label.clone();
    let xml = fetch_char_list_xml(&email, &password)?;
    let parsed = parse_char_list_xml(&xml)?;
    merge_char_list_into_stash(&parsed, &label);
    accounts[idx].last_state = "Success".to_string();
    if let Some(first) = parsed.chars.first() {
        accounts[idx].fame = Some(first.fame);
    }
    let _ = save_accounts_internal(&accounts);
    Ok(format!(
        "Synced {} char(s), {} vault slots, {} gifts, {} seasonal/spoils, {} potions, {} skins",
        parsed.chars.len(),
        parsed.vault_items.len(),
        parsed.gift_items.iter().filter(|&&id| id > 0).count(),
        parsed.seasonal_vault_items.iter().filter(|&&id| id > 0).count() + parsed.seasonal_gift_items.iter().filter(|&&id| id > 0).count(),
        parsed.potion_items.iter().filter(|&&id| id > 0).count(),
        parsed.owned_skins.len(),
    ))
}

#[tauri::command]
pub fn run_daily_logins() -> Result<DailyLoginRun, String> {
    let start_instant = std::time::Instant::now();
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut accounts = load_accounts_internal();
    let mut total = 0usize;
    let mut ok = 0usize;
    let mut fail = 0usize;
    for acc in &mut accounts {
        if !acc.daily_login {
            continue;
        }
        total += 1;
        match fetch_char_list_xml(&acc.email, &acc.password).and_then(|x| parse_char_list_xml(&x)) {
            Ok(parsed) => {
                merge_char_list_into_stash(&parsed, &acc.label);
                acc.last_state = "Success".to_string();
                acc.last_login = format!("{now_s}");
                ok += 1;
            }
            Err(_) => {
                acc.last_state = "Failed".to_string();
                fail += 1;
            }
        }
    }
    let _ = save_accounts_internal(&accounts);
    let run = DailyLoginRun {
        finished: fail == 0,
        start_time: format!("{now_s}"),
        end_time: format!("{}", now_s + start_instant.elapsed().as_secs()),
        duration_sec: start_instant.elapsed().as_secs(),
        accounts: total,
        failed: fail,
        successful: ok,
    };
    if let Ok(path) = daily_logins_path() {
        let mut hist = get_daily_login_history();
        hist.insert(0, run.clone());
        hist.truncate(50);
        if let Ok(bytes) = serde_json::to_vec_pretty(&hist) {
            let _ = crate::write_atomic(&path, &bytes);
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_protect_unprotect_roundtrip() {
        let secret = br#"[{"id":"1","email":"test@example.com","password":"pw"}]"#;
        let enc = dpapi_protect(secret).expect("dpapi_protect");
        let dec = dpapi_unprotect(&enc).expect("dpapi_unprotect");
        assert_eq!(dec, secret);
    }

    #[test]
    fn parse_char_list_xml_extracts_chars_vault_gifts_potions() {
        let xml = r#"
        <Chars>
          <Account>
            <Name>UndeadKilo</Name>
            <Stats><BestFame>5200</BestFame></Stats>
            <Vault><Chest>2750,2594,-1,-1,-1,-1,-1,-1</Chest></Vault>
            <SeasonalVault><Chest>2751,-1,-1,-1,-1,-1,-1,-1</Chest></SeasonalVault>
            <Gifts>2750,2594</Gifts>
            <TemporaryGifts>2752</TemporaryGifts>
            <Potions>2594</Potions>
            <MaterialStorage><Chest>2753,-1,-1,-1,-1,-1,-1,-1</Chest></MaterialStorage>
            <OwnedSkins>9001,9002</OwnedSkins>
            <PetYardType>4</PetYardType>
          </Account>
          <Char id="42">
            <ObjectType>784</ObjectType>
            <Level>20</Level>
            <CurrentFame>1760</CurrentFame>
            <Seasonal>True</Seasonal>
            <Texture>9001</Texture>
            <Pet name="Lil' Oryx" rarity="3" skin="32001" maxAbilityPower="90" ability1type="402" ability1power="90" ability2type="404" ability2power="88" ability3type="407" ability3power="76" />
            <MaxHitPoints>700</MaxHitPoints><HitPoints>700</HitPoints>
            <MaxMagicPoints>300</MaxMagicPoints><MagicPoints>300</MagicPoints>
            <Attack>50</Attack><Defense>25</Defense><Speed>55</Speed><Dexterity>55</Dexterity>
            <HpRegen>40</HpRegen><MpRegen>60</MpRegen>
            <Equipment>2750,2751,2752,2753,2594,-1,-1,-1,-1,-1,-1,-1</Equipment>
          </Char>
        </Chars>"#;
        let parsed = parse_char_list_xml(xml).expect("parse_char_list_xml");
        assert_eq!(parsed.account_name, "UndeadKilo");
        assert_eq!(parsed.stars, 4);
        assert_eq!(parsed.chars.len(), 1);
        assert_eq!(parsed.chars[0].char_id, 42);
        assert!(parsed.chars[0].seasonal);
        assert_eq!(parsed.chars[0].skin_id, 9001);
        assert_eq!(parsed.chars[0].pet.as_ref().map(|p| p.name.as_str()), Some("Lil' Oryx"));
        assert_eq!(parsed.chars[0].equipment, vec![2750, 2751, 2752, 2753]);
        assert_eq!(parsed.chars[0].inventory.len(), 8);
        assert_eq!(parsed.vault_items.len(), 8);
        assert_eq!(parsed.seasonal_vault_items.len(), 8);
        assert_eq!(parsed.gift_items, vec![2750, 2594]);
        assert_eq!(parsed.seasonal_gift_items, vec![2752]);
        assert_eq!(parsed.potion_items, vec![2594]);
        assert_eq!(parsed.material_items.len(), 8);
        assert_eq!(parsed.owned_skins, vec![9001, 9002]);
        assert_eq!(parsed.pet_yard_type, 4);
    }
}
