use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use aes::Aes128;
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use serde::{Deserialize, Serialize};

use crate::history;
use crate::twld::{
    load_nbt_file, save_nbt_file, NbtTag, TwldChestItem,
};

type Aes128CbcDec = cbc::Decryptor<Aes128>;
type Aes128CbcEnc = cbc::Encryptor<Aes128>;

/// Terraria player encryption key/IV: UTF-16LE bytes of "h3y_gUyZ" (16 bytes).
const PLR_KEY: [u8; 16] = [
    b'h', 0, b'3', 0, b'y', 0, b'_', 0, b'g', 0, b'U', 0, b'y', 0, b'Z', 0,
];

fn sibling_tplr(plr: &Path) -> Option<PathBuf> {
    let p = plr.with_extension("tplr");
    p.is_file().then_some(p)
}

fn read_7bit_string<R: Read>(r: &mut R) -> Result<String, String> {
    let mut len: usize = 0;
    let mut shift: u32 = 0;
    loop {
        let b = r.read_u8().map_err(|e| e.to_string())?;
        len |= ((b & 0x7F) as usize) << shift;
        if (b & 0x80) == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err("Invalid 7-bit string length in .plr".to_string());
        }
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).map_err(|e| e.to_string())?;
    String::from_utf8(buf).map_err(|_| "Invalid UTF-8 string in .plr".to_string())
}

fn write_7bit_string<W: Write>(w: &mut W, s: &str) -> Result<(), String> {
    let bytes = s.as_bytes();
    let mut n = bytes.len();
    while n >= 0x80 {
        w.write_u8(((n as u8) & 0x7F) | 0x80).map_err(|e| e.to_string())?;
        n >>= 7;
    }
    w.write_u8(n as u8).map_err(|e| e.to_string())?;
    w.write_all(bytes).map_err(|e| e.to_string())?;
    Ok(())
}

fn decrypt_plr(path: &Path) -> Result<Vec<u8>, String> {
    let mut enc = fs::read(path).map_err(|e| format!("Failed to read .plr: {e}"))?;
    let dec = Aes128CbcDec::new(&PLR_KEY.into(), &PLR_KEY.into())
        .decrypt_padded_mut::<Pkcs7>(&mut enc)
        .map_err(|_| "Failed to decrypt .plr (invalid key or corrupt file)".to_string())?;
    Ok(dec.to_vec())
}

fn encrypt_and_save_plr(path: &Path, plain: &[u8]) -> Result<(), String> {
    let mut buf = vec![0u8; plain.len() + 16];
    buf[..plain.len()].copy_from_slice(plain);
    let enc = Aes128CbcEnc::new(&PLR_KEY.into(), &PLR_KEY.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len())
        .map_err(|_| "Failed to encrypt .plr".to_string())?;
    let tmp = PathBuf::from(format!("{}.tmp", path.to_string_lossy()));
    File::create(&tmp)
        .and_then(|mut f| f.write_all(enc))
        .map_err(|e| format!("Failed to write .plr: {e}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlrItem {
    pub slot: usize,
    pub item_id: i32,
    pub stack: i32,
    pub prefix: u8,
    pub favorited: bool,
    #[serde(default)]
    pub mod_name: Option<String>,
    #[serde(default)]
    pub item_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayerData {
    pub version: i32,
    pub revision: u32,
    pub favorite: u64,
    pub name: String,
    pub difficulty: u8,
    pub playtime: i64,
    pub hair: i32,
    pub hair_dye: u8,
    pub hide_visible_accessory: [u8; 2],
    pub hide_misc: u8,
    pub skin_variant: u8,
    pub stat_life: i32,
    pub stat_life_max: i32,
    pub stat_mana: i32,
    pub stat_mana_max: i32,
    pub extra_accessory: bool,
    pub unlocked_biome_torches: bool,
    pub using_biome_torches: bool,
    pub ate_artisan_bread: bool,
    pub used_aegis_crystal: bool,
    pub used_aegis_fruit: bool,
    pub used_arcane_crystal: bool,
    pub used_galaxy_pearl: bool,
    pub used_gummy_worm: bool,
    pub used_ambrosia: bool,
    pub downed_dd2: bool,
    pub tax_money: i32,
    pub deaths_pve: i32,
    pub deaths_pvp: i32,
    /// 7 RGB colors: hair, skin, eye, shirt, under_shirt, pants, shoe
    pub colors: [[u8; 3]; 7],
    pub armor: Vec<PlrItem>,
    pub dye: Vec<PlrItem>,
    pub inventory: Vec<PlrItem>,
    pub misc_equips: Vec<PlrItem>,
    pub misc_dyes: Vec<PlrItem>,
    pub bank: Vec<PlrItem>,
    pub bank2: Vec<PlrItem>,
    pub bank3: Vec<PlrItem>,
    pub bank4: Vec<PlrItem>,
    #[serde(skip)]
    pub raw_tail: Vec<u8>,
}

impl PlayerData {
    pub fn load(path: &Path) -> Result<Self, String> {
        let plain = decrypt_plr(path)?;
        let mut cur = Cursor::new(plain.as_slice());

        let version = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let mut magic = [0u8; 7];
        cur.read_exact(&mut magic).map_err(|e| e.to_string())?;
        if &magic != b"relogic" {
            return Err("Invalid .plr magic header (expected 'relogic')".to_string());
        }
        let file_type = cur.read_u8().map_err(|e| e.to_string())?;
        if file_type != 3 {
            return Err(format!("Unsupported .plr file type {file_type} (expected 3)"));
        }
        let revision = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
        let favorite = cur.read_u64::<LittleEndian>().map_err(|e| e.to_string())?;

        let name = read_7bit_string(&mut cur)?;
        let difficulty = cur.read_u8().map_err(|e| e.to_string())?;
        let playtime = cur.read_i64::<LittleEndian>().map_err(|e| e.to_string())?;
        let hair = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let hair_dye = cur.read_u8().map_err(|e| e.to_string())?;
        let mut hide_visible_accessory = [0u8; 2];
        cur.read_exact(&mut hide_visible_accessory).map_err(|e| e.to_string())?;
        let hide_misc = cur.read_u8().map_err(|e| e.to_string())?;
        let skin_variant = cur.read_u8().map_err(|e| e.to_string())?;
        let stat_life = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let stat_life_max = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let stat_mana = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let stat_mana_max = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let extra_accessory = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let unlocked_biome_torches = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let using_biome_torches = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let ate_artisan_bread = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let used_aegis_crystal = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let used_aegis_fruit = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let used_arcane_crystal = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let used_galaxy_pearl = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let used_gummy_worm = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let used_ambrosia = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let downed_dd2 = cur.read_u8().map_err(|e| e.to_string())? != 0;
        let tax_money = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let deaths_pve = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
        let deaths_pvp = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;

        let mut colors = [[0u8; 3]; 7];
        for c in &mut colors {
            cur.read_exact(c).map_err(|e| e.to_string())?;
        }

        let read_id_prefix = |c: &mut Cursor<&[u8]>, count: usize| -> Result<Vec<PlrItem>, String> {
            let mut items = Vec::with_capacity(count);
            for slot in 0..count {
                let item_id = c.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
                let prefix = c.read_u8().map_err(|e| e.to_string())?;
                items.push(PlrItem {
                    slot,
                    item_id,
                    stack: if item_id > 0 { 1 } else { 0 },
                    prefix,
                    favorited: false,
                    mod_name: None,
                    item_name: None,
                });
            }
            Ok(items)
        };

        let read_inv = |c: &mut Cursor<&[u8]>, count: usize, has_fav: bool| -> Result<Vec<PlrItem>, String> {
            let mut items = Vec::with_capacity(count);
            for slot in 0..count {
                let item_id = c.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
                let stack = c.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
                let prefix = c.read_u8().map_err(|e| e.to_string())?;
                let favorited = if has_fav {
                    c.read_u8().map_err(|e| e.to_string())? != 0
                } else {
                    false
                };
                items.push(PlrItem {
                    slot,
                    item_id,
                    stack,
                    prefix,
                    favorited,
                    mod_name: None,
                    item_name: None,
                });
            }
            Ok(items)
        };

        let armor = read_id_prefix(&mut cur, 20)?;
        let dye = read_id_prefix(&mut cur, 10)?;
        let inventory = read_inv(&mut cur, 58, true)?;
        let misc_equips = read_id_prefix(&mut cur, 5)?;
        let misc_dyes = read_id_prefix(&mut cur, 5)?;
        let bank = read_inv(&mut cur, 40, false)?;
        let bank2 = read_inv(&mut cur, 40, false)?;
        let bank3 = read_inv(&mut cur, 40, false)?;
        let bank4 = read_inv(&mut cur, 40, false)?;

        let tail_start = cur.position() as usize;
        let raw_tail = plain[tail_start..].to_vec();

        Ok(Self {
            version,
            revision,
            favorite,
            name,
            difficulty,
            playtime,
            hair,
            hair_dye,
            hide_visible_accessory,
            hide_misc,
            skin_variant,
            stat_life,
            stat_life_max,
            stat_mana,
            stat_mana_max,
            extra_accessory,
            unlocked_biome_torches,
            using_biome_torches,
            ate_artisan_bread,
            used_aegis_crystal,
            used_aegis_fruit,
            used_arcane_crystal,
            used_galaxy_pearl,
            used_gummy_worm,
            used_ambrosia,
            downed_dd2,
            tax_money,
            deaths_pve,
            deaths_pvp,
            colors,
            armor,
            dye,
            inventory,
            misc_equips,
            misc_dyes,
            bank,
            bank2,
            bank3,
            bank4,
            raw_tail,
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut out = Vec::with_capacity(4096);
        out.write_i32::<LittleEndian>(self.version).map_err(|e| e.to_string())?;
        out.write_all(b"relogic").map_err(|e| e.to_string())?;
        out.write_u8(3).map_err(|e| e.to_string())?;
        out.write_u32::<LittleEndian>(self.revision).map_err(|e| e.to_string())?;
        out.write_u64::<LittleEndian>(self.favorite).map_err(|e| e.to_string())?;
        write_7bit_string(&mut out, &self.name)?;
        out.write_u8(self.difficulty).map_err(|e| e.to_string())?;
        out.write_i64::<LittleEndian>(self.playtime).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.hair).map_err(|e| e.to_string())?;
        out.write_u8(self.hair_dye).map_err(|e| e.to_string())?;
        out.write_all(&self.hide_visible_accessory).map_err(|e| e.to_string())?;
        out.write_u8(self.hide_misc).map_err(|e| e.to_string())?;
        out.write_u8(self.skin_variant).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.stat_life).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.stat_life_max).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.stat_mana).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.stat_mana_max).map_err(|e| e.to_string())?;
        for b in [
            self.extra_accessory,
            self.unlocked_biome_torches,
            self.using_biome_torches,
            self.ate_artisan_bread,
            self.used_aegis_crystal,
            self.used_aegis_fruit,
            self.used_arcane_crystal,
            self.used_galaxy_pearl,
            self.used_gummy_worm,
            self.used_ambrosia,
            self.downed_dd2,
        ] {
            out.write_u8(u8::from(b)).map_err(|e| e.to_string())?;
        }
        out.write_i32::<LittleEndian>(self.tax_money).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.deaths_pve).map_err(|e| e.to_string())?;
        out.write_i32::<LittleEndian>(self.deaths_pvp).map_err(|e| e.to_string())?;
        for c in &self.colors {
            out.write_all(c).map_err(|e| e.to_string())?;
        }

        let write_id_prefix = |w: &mut Vec<u8>, items: &[PlrItem], count: usize| -> Result<(), String> {
            for slot in 0..count {
                let (id, pf) = items.get(slot).map(|i| (i.item_id, i.prefix)).unwrap_or((0, 0));
                w.write_i32::<LittleEndian>(id).map_err(|e| e.to_string())?;
                w.write_u8(pf).map_err(|e| e.to_string())?;
            }
            Ok(())
        };
        let write_inv = |w: &mut Vec<u8>, items: &[PlrItem], count: usize, has_fav: bool| -> Result<(), String> {
            for slot in 0..count {
                let (id, st, pf, fav) = items
                    .get(slot)
                    .map(|i| (i.item_id, i.stack, i.prefix, i.favorited))
                    .unwrap_or((0, 0, 0, false));
                w.write_i32::<LittleEndian>(id).map_err(|e| e.to_string())?;
                w.write_i32::<LittleEndian>(st).map_err(|e| e.to_string())?;
                w.write_u8(pf).map_err(|e| e.to_string())?;
                if has_fav {
                    w.write_u8(u8::from(fav)).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        };

        write_id_prefix(&mut out, &self.armor, 20)?;
        write_id_prefix(&mut out, &self.dye, 10)?;
        write_inv(&mut out, &self.inventory, 58, true)?;
        write_id_prefix(&mut out, &self.misc_equips, 5)?;
        write_id_prefix(&mut out, &self.misc_dyes, 5)?;
        write_inv(&mut out, &self.bank, 40, false)?;
        write_inv(&mut out, &self.bank2, 40, false)?;
        write_inv(&mut out, &self.bank3, 40, false)?;
        write_inv(&mut out, &self.bank4, 40, false)?;
        out.extend_from_slice(&self.raw_tail);

        encrypt_and_save_plr(path, &out)
    }

    pub fn container_mut(&mut self, name: &str) -> Result<&mut Vec<PlrItem>, String> {
        match name.to_ascii_lowercase().as_str() {
            "inventory" | "inv" => Ok(&mut self.inventory),
            "armor" | "equips" => Ok(&mut self.armor),
            "dye" | "dyes" => Ok(&mut self.dye),
            "misc_equips" | "misc" => Ok(&mut self.misc_equips),
            "misc_dyes" => Ok(&mut self.misc_dyes),
            "bank" | "piggy" | "piggy_bank" => Ok(&mut self.bank),
            "bank2" | "safe" => Ok(&mut self.bank2),
            "bank3" | "defender" | "defenders_forge" => Ok(&mut self.bank3),
            "bank4" | "void" | "void_vault" => Ok(&mut self.bank4),
            other => Err(format!(
                "Unknown container '{other}' (expected inventory, armor, dye, misc_equips, misc_dyes, piggy_bank, safe, defenders_forge, void_vault)"
            )),
        }
    }

    pub fn container_ref(&self, name: &str) -> Result<&Vec<PlrItem>, String> {
        match name.to_ascii_lowercase().as_str() {
            "inventory" | "inv" => Ok(&self.inventory),
            "armor" | "equips" => Ok(&self.armor),
            "dye" | "dyes" => Ok(&self.dye),
            "misc_equips" | "misc" => Ok(&self.misc_equips),
            "misc_dyes" => Ok(&self.misc_dyes),
            "bank" | "piggy" | "piggy_bank" => Ok(&self.bank),
            "bank2" | "safe" => Ok(&self.bank2),
            "bank3" | "defender" | "defenders_forge" => Ok(&self.bank3),
            "bank4" | "void" | "void_vault" => Ok(&self.bank4),
            other => Err(format!("Unknown container '{other}'")),
        }
    }
}

fn tplr_key_for_container(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "inventory" | "inv" => Some("inventory"),
        "armor" | "equips" => Some("armor"),
        "misc_equips" | "misc" => Some("miscEquips"),
        "bank" | "piggy" | "piggy_bank" => Some("bank"),
        "bank2" | "safe" => Some("bank2"),
        "bank3" | "defender" | "defenders_forge" => Some("bank3"),
        "bank4" | "void" | "void_vault" => Some("bank4"),
        _ => None,
    }
}

fn overlay_tplr_items(tplr_path: &Path, key: &str, items: &mut [PlrItem]) {
    let Ok((_, root, _)) = load_nbt_file(tplr_path) else {
        return;
    };
    let Some(NbtTag::List(_, list)) = root.get(key) else {
        return;
    };
    for tag in list {
        let mod_name = tag.get("mod").and_then(NbtTag::as_str).unwrap_or("Terraria");
        let slot = tag.get("slot").and_then(NbtTag::as_i32).unwrap_or(-1);
        if slot < 0 || slot as usize >= items.len() {
            continue;
        }
        let s = slot as usize;
        if mod_name.eq_ignore_ascii_case("Terraria") {
            continue;
        }
        let name = tag.get("name").and_then(NbtTag::as_str).unwrap_or("Unknown");
        let stack = tag.get("stack").and_then(NbtTag::as_i32).unwrap_or(1);
        let prefix = tag.get("prefix").and_then(NbtTag::as_i32).unwrap_or(0) as u8;
        items[s].mod_name = Some(mod_name.to_string());
        items[s].item_name = Some(name.to_string());
        items[s].stack = stack;
        items[s].prefix = prefix;
        items[s].item_id = 0;
    }
}

fn upsert_tplr_items(
    tplr_path: &Path,
    key: &str,
    upserts: &[(usize, String, String, i32, u8)],
    clears: &[usize],
) -> Result<(), String> {
    if upserts.is_empty() && clears.is_empty() {
        return Ok(());
    }
    let (root_name, mut root, raw_len) = load_nbt_file(tplr_path).map_err(|e| e.to_string())?;
    if let Some(root_fields) = root.as_compound_mut() {
        let idx = match root_fields.iter().position(|(k, _)| k == key) {
            Some(i) => i,
            None => {
                root_fields.push((key.to_string(), NbtTag::List(10, Vec::new())));
                root_fields.len() - 1
            }
        };
        if let NbtTag::List(et, list) = &mut root_fields[idx].1 {
            *et = 10;
            let clear_set: std::collections::HashSet<i32> = clears
                .iter()
                .map(|&s| s as i32)
                .chain(upserts.iter().map(|u| u.0 as i32))
                .collect();
            list.retain(|it| {
                let s = it.get("slot").and_then(NbtTag::as_i32).unwrap_or(-1);
                !clear_set.contains(&s)
            });
            for (slot, mod_name, item_name, stack, prefix) in upserts {
                let mut fields = vec![
                    ("mod".to_string(), NbtTag::String(mod_name.clone())),
                    ("name".to_string(), NbtTag::String(item_name.clone())),
                ];
                if *stack > 1 {
                    fields.push(("stack".to_string(), NbtTag::Int(*stack)));
                }
                if *prefix != 0 {
                    fields.push(("prefix".to_string(), NbtTag::Byte(*prefix as i8)));
                }
                fields.push(("slot".to_string(), NbtTag::Short(*slot as i16)));
                list.push(NbtTag::Compound(fields));
            }
        }
    }
    save_nbt_file(tplr_path, &root_name, &root, raw_len + upserts.len() * 64)
        .map_err(|e| e.to_string())
}

// === Public MCP API ===

#[derive(Serialize)]
pub struct PlayerFileEntry {
    pub name: String,
    pub source: String,
    pub plr_path: String,
    pub tplr_path: Option<String>,
    pub has_tplr: bool,
}

pub fn list_players() -> Vec<PlayerFileEntry> {
    let mut out = Vec::new();
    let Some(docs) = dirs::document_dir() else {
        return out;
    };
    let dirs_to_scan = [
        ("tModLoader", docs.join("My Games").join("Terraria").join("tModLoader").join("Players")),
        ("Vanilla", docs.join("My Games").join("Terraria").join("Players")),
    ];
    for (source, dir) in dirs_to_scan {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("plr")) != Some(true) {
                continue;
            }
            let tplr = sibling_tplr(&p).map(|t| t.to_string_lossy().into_owned());
            out.push(PlayerFileEntry {
                name: p.file_stem().and_then(|s| s.to_str()).unwrap_or("Player").to_string(),
                source: source.to_string(),
                plr_path: p.to_string_lossy().into_owned(),
                has_tplr: tplr.is_some(),
                tplr_path: tplr,
            });
        }
    }
    out.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

#[derive(Serialize)]
pub struct PlayerInfo {
    pub name: String,
    pub version: i32,
    pub difficulty: &'static str,
    pub stat_life: i32,
    pub stat_life_max: i32,
    pub stat_mana: i32,
    pub stat_mana_max: i32,
    pub hair: i32,
    pub extra_accessory: bool,
    pub permanent_buffs: Vec<&'static str>,
    pub has_tplr: bool,
    pub used_mods: Vec<String>,
    pub mod_data_systems: Vec<String>,
}

pub fn get_player_info(plr_path: &Path) -> Result<PlayerInfo, String> {
    let p = PlayerData::load(plr_path)?;
    let difficulty = match p.difficulty {
        0 => "Classic",
        1 => "Mediumcore",
        2 => "Hardcore",
        3 => "Journey",
        _ => "Unknown",
    };
    let mut buffs = Vec::new();
    if p.extra_accessory { buffs.push("Demon Heart"); }
    if p.unlocked_biome_torches { buffs.push("Torch God's Favor"); }
    if p.ate_artisan_bread { buffs.push("Artisan Loaf"); }
    if p.used_aegis_crystal { buffs.push("Vital Crystal"); }
    if p.used_aegis_fruit { buffs.push("Aegis Fruit"); }
    if p.used_arcane_crystal { buffs.push("Arcane Crystal"); }
    if p.used_galaxy_pearl { buffs.push("Galaxy Pearl"); }
    if p.used_gummy_worm { buffs.push("Gummy Worm"); }
    if p.used_ambrosia { buffs.push("Ambrosia"); }

    let mut used_mods = Vec::new();
    let mut mod_data_systems = Vec::new();
    let tplr = sibling_tplr(plr_path);
    if let Some(ref tp) = tplr {
        if let Ok((_, root, _)) = load_nbt_file(tp) {
            if let Some(NbtTag::List(_, um)) = root.get("usedMods") {
                used_mods = um.iter().filter_map(NbtTag::as_str).map(ToString::to_string).collect();
            }
            if let Some(NbtTag::List(_, md)) = root.get("modData") {
                for e in md {
                    let m = e.get("mod").and_then(NbtTag::as_str).unwrap_or("");
                    let n = e.get("name").and_then(NbtTag::as_str).unwrap_or("");
                    if !m.is_empty() && !n.is_empty() {
                        mod_data_systems.push(format!("{m}:{n}"));
                    }
                }
            }
        }
    }

    Ok(PlayerInfo {
        name: p.name,
        version: p.version,
        difficulty,
        stat_life: p.stat_life,
        stat_life_max: p.stat_life_max,
        stat_mana: p.stat_mana,
        stat_mana_max: p.stat_mana_max,
        hair: p.hair,
        extra_accessory: p.extra_accessory,
        permanent_buffs: buffs,
        has_tplr: tplr.is_some(),
        used_mods,
        mod_data_systems,
    })
}

pub fn get_player_inventory(
    plr_path: &Path,
    container: Option<&str>,
) -> Result<HashMap<String, Vec<PlrItem>>, String> {
    let p = PlayerData::load(plr_path)?;
    let tplr = sibling_tplr(plr_path);
    let keys: Vec<&str> = match container {
        Some(c) => vec![c],
        None => vec![
            "inventory",
            "armor",
            "dye",
            "misc_equips",
            "misc_dyes",
            "piggy_bank",
            "safe",
            "defenders_forge",
            "void_vault",
        ],
    };

    let mut map = HashMap::new();
    for k in keys {
        let mut items = p.container_ref(k)?.clone();
        if let (Some(ref tp), Some(tk)) = (&tplr, tplr_key_for_container(k)) {
            overlay_tplr_items(tp, tk, &mut items);
        }
        let non_empty: Vec<PlrItem> = items
            .into_iter()
            .filter(|i| i.item_id > 0 || i.mod_name.is_some())
            .collect();
        map.insert(k.to_string(), non_empty);
    }
    Ok(map)
}

#[derive(Serialize)]
pub struct PlayerEditResult {
    pub plr_path: String,
    pub tplr_synced: bool,
    pub summary: String,
}

#[allow(clippy::too_many_arguments)]
pub fn edit_player_stats(
    plr_path: &Path,
    name: Option<&str>,
    difficulty: Option<u8>,
    stat_life: Option<i32>,
    stat_life_max: Option<i32>,
    stat_mana: Option<i32>,
    stat_mana_max: Option<i32>,
    hair: Option<i32>,
    extra_accessory: Option<bool>,
    unlocked_biome_torches: Option<bool>,
) -> Result<PlayerEditResult, String> {
    let _ = history::push_snapshot(plr_path, "edit_player_stats")?;
    let mut p = PlayerData::load(plr_path)?;
    let mut changed = 0usize;
    if let Some(n) = name { p.name = n.to_string(); changed += 1; }
    if let Some(d) = difficulty { p.difficulty = d.min(3); changed += 1; }
    if let Some(v) = stat_life { p.stat_life = v; changed += 1; }
    if let Some(v) = stat_life_max { p.stat_life_max = v; changed += 1; }
    if let Some(v) = stat_mana { p.stat_mana = v; changed += 1; }
    if let Some(v) = stat_mana_max { p.stat_mana_max = v; changed += 1; }
    if let Some(v) = hair { p.hair = v; changed += 1; }
    if let Some(v) = extra_accessory { p.extra_accessory = v; changed += 1; }
    if let Some(v) = unlocked_biome_torches { p.unlocked_biome_torches = v; changed += 1; }
    p.save(plr_path)?;
    Ok(PlayerEditResult {
        plr_path: plr_path.to_string_lossy().into_owned(),
        tplr_synced: false,
        summary: format!("Updated {changed} player stat/profile field(s) for '{}'", p.name),
    })
}

#[derive(Clone, Debug, Deserialize)]
pub struct PlayerItemEdit {
    pub slot: usize,
    #[serde(default)]
    pub item_id: i32,
    #[serde(default = "default_stack_one")]
    pub stack: i32,
    #[serde(default)]
    pub prefix: u8,
    #[serde(default)]
    pub favorited: bool,
    #[serde(default)]
    pub mod_name: Option<String>,
    #[serde(default)]
    pub item_name: Option<String>,
}

fn default_stack_one() -> i32 { 1 }

pub fn edit_player_items(
    plr_path: &Path,
    container: &str,
    edits: &[PlayerItemEdit],
) -> Result<PlayerEditResult, String> {
    let _ = history::push_snapshot(plr_path, &format!("edit_player_items ({container})"))?;
    let mut p = PlayerData::load(plr_path)?;
    let list = p.container_mut(container)?;
    let mut modded_upserts = Vec::new();
    let mut modded_clears = Vec::new();

    for e in edits {
        if e.slot >= list.len() {
            return Err(format!("Slot {} out of range for '{container}' (max {})", e.slot, list.len()));
        }
        let is_modded = e
            .mod_name
            .as_deref()
            .map(|m| !m.is_empty() && !m.eq_ignore_ascii_case("Terraria"))
            .unwrap_or(false)
            && e.item_name.as_deref().map(|n| !n.is_empty()).unwrap_or(false);

        if e.stack <= 0 {
            list[e.slot] = PlrItem { slot: e.slot, item_id: 0, stack: 0, prefix: 0, favorited: false, mod_name: None, item_name: None };
            modded_clears.push(e.slot);
        } else if is_modded {
            list[e.slot] = PlrItem { slot: e.slot, item_id: 0, stack: 0, prefix: 0, favorited: e.favorited, mod_name: None, item_name: None };
            modded_upserts.push((e.slot, e.mod_name.clone().unwrap(), e.item_name.clone().unwrap(), e.stack, e.prefix));
        } else {
            list[e.slot] = PlrItem { slot: e.slot, item_id: e.item_id, stack: e.stack, prefix: e.prefix, favorited: e.favorited, mod_name: None, item_name: None };
            modded_clears.push(e.slot);
        }
    }

    p.save(plr_path)?;
    let mut tplr_synced = false;
    if !modded_upserts.is_empty() || !modded_clears.is_empty() {
        if let (Some(tp), Some(tk)) = (sibling_tplr(plr_path), tplr_key_for_container(container)) {
            upsert_tplr_items(&tp, tk, &modded_upserts, &modded_clears)?;
            tplr_synced = true;
        } else if !modded_upserts.is_empty() {
            return Err("Modded player items require a matching .tplr file.".to_string());
        }
    }

    Ok(PlayerEditResult {
        plr_path: plr_path.to_string_lossy().into_owned(),
        tplr_synced,
        summary: format!("Edited {} slot(s) in '{container}'", edits.len()),
    })
}

pub fn clone_player(source_plr: &Path, new_name: &str) -> Result<PlayerFileEntry, String> {
    let parent = source_plr.parent().ok_or("Source player has no parent folder")?;
    let safe_stem: String = new_name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if safe_stem.is_empty() {
        return Err("Invalid player name".to_string());
    }
    let dst_plr = parent.join(format!("{safe_stem}.plr"));
    let mut p = PlayerData::load(source_plr)?;
    p.name = new_name.trim().to_string();
    p.save(&dst_plr)?;

    let mut dst_tplr = None;
    if let Some(src_tplr) = sibling_tplr(source_plr) {
        let dt = parent.join(format!("{safe_stem}.tplr"));
        fs::copy(&src_tplr, &dt).map_err(|e| e.to_string())?;
        dst_tplr = Some(dt.to_string_lossy().into_owned());
    }

    Ok(PlayerFileEntry {
        name: safe_stem,
        source: "Cloned".to_string(),
        plr_path: dst_plr.to_string_lossy().into_owned(),
        has_tplr: dst_tplr.is_some(),
        tplr_path: dst_tplr,
    })
}

pub fn export_player_preset(plr_path: &Path, out_file: Option<&Path>) -> Result<serde_json::Value, String> {
    let p = PlayerData::load(plr_path)?;
    let inv = get_player_inventory(plr_path, None)?;
    let preset = serde_json::json!({
        "name": p.name,
        "stat_life_max": p.stat_life_max,
        "stat_mana_max": p.stat_mana_max,
        "extra_accessory": p.extra_accessory,
        "containers": inv,
    });
    if let Some(out) = out_file {
        if let Some(parent) = out.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(out, serde_json::to_string_pretty(&preset).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({ "saved_to": out.to_string_lossy(), "name": p.name }))
    } else {
        Ok(preset)
    }
}

pub fn import_player_preset(plr_path: &Path, preset_path_or_json: &str) -> Result<PlayerEditResult, String> {
    let raw = if preset_path_or_json.trim().starts_with('{') {
        preset_path_or_json.to_string()
    } else {
        fs::read_to_string(preset_path_or_json.trim())
            .map_err(|e| format!("Failed to read preset: {e}"))?
    };
    let val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("Invalid preset JSON: {e}"))?;
    let containers = val
        .get("containers")
        .and_then(|c| c.as_object())
        .ok_or_else(|| "Preset missing 'containers' object".to_string())?;

    let mut applied = 0usize;
    for (cname, arr_val) in containers {
        let Some(arr) = arr_val.as_array() else { continue };
        let mut edits = Vec::new();
        for item in arr {
            if let Ok(parsed) = serde_json::from_value::<PlrItem>(item.clone()) {
                edits.push(PlayerItemEdit {
                    slot: parsed.slot,
                    item_id: parsed.item_id,
                    stack: parsed.stack,
                    prefix: parsed.prefix,
                    favorited: parsed.favorited,
                    mod_name: parsed.mod_name,
                    item_name: parsed.item_name,
                });
            }
        }
        if !edits.is_empty() {
            let _ = edit_player_items(plr_path, cname, &edits)?;
            applied += edits.len();
        }
    }
    Ok(PlayerEditResult {
        plr_path: plr_path.to_string_lossy().into_owned(),
        tplr_synced: sibling_tplr(plr_path).is_some(),
        summary: format!("Imported {applied} item(s) from player preset"),
    })
}

/// Transfer items between a world chest and a player container (`direction`: `"chest_to_player"` or `"player_to_chest"`).
pub fn transfer_items(
    wld_path: &Path,
    plr_path: &Path,
    direction: &str,
    chest_index: usize,
    container: &str,
    slots: &[usize],
    remove_from_source: bool,
) -> Result<String, String> {
    use crate::arena::{edit_chest, ChestSlotEdit};
    use crate::wld::EditableWorld;

    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let chest = w
        .chests
        .get(chest_index)
        .ok_or_else(|| format!("Chest index {chest_index} out of range"))?;

    match direction {
        "chest_to_player" => {
            let mut twld_map: HashMap<u8, TwldChestItem> = HashMap::new();
            let twld = wld_path.with_extension("twld");
            if twld.is_file() {
                let (tc, _) = crate::twld::read_all_storage(&twld);
                if let Some((_, _, items)) = tc.into_iter().find(|(x, y, _)| *x == chest.x && *y == chest.y) {
                    for it in items {
                        if !it.mod_name.eq_ignore_ascii_case("Terraria") {
                            twld_map.insert(it.slot, it);
                        }
                    }
                }
            }
            let p_inv = get_player_inventory(plr_path, Some(container))?;
            let occupied: std::collections::HashSet<usize> = p_inv
                .get(container)
                .map(|v| v.iter().map(|i| i.slot).collect())
                .unwrap_or_default();
            let mut next_free = 0usize;
            let mut p_edits = Vec::new();
            let mut c_clears = Vec::new();

            for &s in slots {
                while occupied.contains(&next_free) {
                    next_free += 1;
                }
                if let Some(mi) = twld_map.get(&(s as u8)) {
                    p_edits.push(PlayerItemEdit {
                        slot: next_free,
                        item_id: 0,
                        stack: mi.stack,
                        prefix: mi.prefix,
                        favorited: false,
                        mod_name: Some(mi.mod_name.clone()),
                        item_name: Some(mi.item_name.clone()),
                    });
                    c_clears.push(ChestSlotEdit { slot: s, item_id: 0, stack: 0, prefix: 0, mod_name: None, item_name: None });
                    next_free += 1;
                } else if let Some(&(st, iid, pf)) = chest.items.get(s) {
                    if st > 0 && iid > 0 {
                        p_edits.push(PlayerItemEdit {
                            slot: next_free,
                            item_id: iid,
                            stack: st as i32,
                            prefix: pf,
                            favorited: false,
                            mod_name: None,
                            item_name: None,
                        });
                        c_clears.push(ChestSlotEdit { slot: s, item_id: 0, stack: 0, prefix: 0, mod_name: None, item_name: None });
                        next_free += 1;
                    }
                }
            }
            let moved = p_edits.len();
            if moved == 0 {
                return Err("No non-empty items found in the requested chest slots.".to_string());
            }
            edit_player_items(plr_path, container, &p_edits)?;
            if remove_from_source {
                edit_chest(wld_path, chest_index, None, &c_clears)?;
            }
            Ok(format!("Transferred {moved} item(s) from chest #{chest_index} to player '{container}'"))
        }
        "player_to_chest" => {
            let p_inv = get_player_inventory(plr_path, Some(container))?;
            let src_items = p_inv.get(container).cloned().unwrap_or_default();
            let mut chest_occupied = std::collections::HashSet::new();
            for (s, &(st, _, _)) in chest.items.iter().enumerate() {
                if st > 0 { chest_occupied.insert(s); }
            }
            let mut next_free = 0usize;
            let mut c_edits = Vec::new();
            let mut p_clears = Vec::new();

            for &s in slots {
                let Some(it) = src_items.iter().find(|i| i.slot == s) else { continue };
                while chest_occupied.contains(&next_free) && next_free < chest.max_items {
                    next_free += 1;
                }
                if next_free >= chest.max_items {
                    break;
                }
                c_edits.push(ChestSlotEdit {
                    slot: next_free,
                    item_id: it.item_id,
                    stack: it.stack.min(i16::MAX as i32) as i16,
                    prefix: it.prefix,
                    mod_name: it.mod_name.clone(),
                    item_name: it.item_name.clone(),
                });
                p_clears.push(PlayerItemEdit { slot: s, item_id: 0, stack: 0, prefix: 0, favorited: false, mod_name: None, item_name: None });
                chest_occupied.insert(next_free);
                next_free += 1;
            }
            let moved = c_edits.len();
            if moved == 0 {
                return Err("No non-empty items found in the requested player slots.".to_string());
            }
            edit_chest(wld_path, chest_index, None, &c_edits)?;
            if remove_from_source {
                edit_player_items(plr_path, container, &p_clears)?;
            }
            Ok(format!("Transferred {moved} item(s) from player '{container}' to chest #{chest_index}"))
        }
        other => Err(format!("Unknown direction '{other}' (expected 'chest_to_player' or 'player_to_chest')")),
    }
}
