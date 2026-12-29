use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use byteorder::{BigEndian, LittleEndian, ReadBytesExt, WriteBytesExt};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use thiserror::Error;

use crate::wld::backup_file_once;

#[derive(Error, Debug)]
pub enum TwldError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Unknown NBT tag type {0}")]
    UnknownTag(u8),
    #[error("Invalid UTF-8 in .twld NBT")]
    InvalidUtf8,
    #[error("Invalid NBT root tag {0} (expected 10)")]
    InvalidRoot(u8),
}

/// Lossless NBT representation preserving exact compound field order and list element tags.
#[derive(Clone, Debug)]
enum NbtTag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<u8>),
    String(String),
    List(u8, Vec<NbtTag>),
    Compound(Vec<(String, NbtTag)>),
    IntArray(Vec<i32>),
}

impl NbtTag {
    fn tag_id(&self) -> u8 {
        match self {
            NbtTag::Byte(_) => 1,
            NbtTag::Short(_) => 2,
            NbtTag::Int(_) => 3,
            NbtTag::Long(_) => 4,
            NbtTag::Float(_) => 5,
            NbtTag::Double(_) => 6,
            NbtTag::ByteArray(_) => 7,
            NbtTag::String(_) => 8,
            NbtTag::List(_, _) => 9,
            NbtTag::Compound(_) => 10,
            NbtTag::IntArray(_) => 11,
        }
    }

    fn as_compound_mut(&mut self) -> Option<&mut Vec<(String, NbtTag)>> {
        match self {
            NbtTag::Compound(v) => Some(v),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&NbtTag> {
        match self {
            NbtTag::Compound(v) => v.iter().find(|(k, _)| k == key).map(|(_, val)| val),
            _ => None,
        }
    }

    fn as_i32(&self) -> Option<i32> {
        match self {
            NbtTag::Byte(v) => Some(*v as i32),
            NbtTag::Short(v) => Some(*v as i32),
            NbtTag::Int(v) => Some(*v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            NbtTag::String(s) => Some(s),
            _ => None,
        }
    }
}

fn read_nbt_str(cur: &mut Cursor<&[u8]>) -> Result<String, TwldError> {
    let len = cur.read_u16::<BigEndian>()? as usize;
    let mut buf = vec![0u8; len];
    cur.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| TwldError::InvalidUtf8)
}

fn write_nbt_str<W: Write>(w: &mut W, s: &str) -> Result<(), TwldError> {
    let b = s.as_bytes();
    w.write_u16::<BigEndian>(b.len() as u16)?;
    w.write_all(b)?;
    Ok(())
}

fn read_payload(cur: &mut Cursor<&[u8]>, tag: u8) -> Result<NbtTag, TwldError> {
    match tag {
        1 => Ok(NbtTag::Byte(cur.read_i8()?)),
        2 => Ok(NbtTag::Short(cur.read_i16::<BigEndian>()?)),
        3 => Ok(NbtTag::Int(cur.read_i32::<BigEndian>()?)),
        4 => Ok(NbtTag::Long(cur.read_i64::<BigEndian>()?)),
        5 => Ok(NbtTag::Float(cur.read_f32::<BigEndian>()?)),
        6 => Ok(NbtTag::Double(cur.read_f64::<BigEndian>()?)),
        7 => {
            let len = cur.read_i32::<BigEndian>()? as usize;
            let mut buf = vec![0u8; len];
            cur.read_exact(&mut buf)?;
            Ok(NbtTag::ByteArray(buf))
        }
        8 => Ok(NbtTag::String(read_nbt_str(cur)?)),
        9 => {
            let elem_tag = cur.read_u8()?;
            let len = cur.read_i32::<BigEndian>()? as usize;
            let mut items = Vec::with_capacity(len);
            for _ in 0..len {
                items.push(read_payload(cur, elem_tag)?);
            }
            Ok(NbtTag::List(elem_tag, items))
        }
        10 => {
            let mut fields = Vec::new();
            loop {
                let ct = cur.read_u8()?;
                if ct == 0 {
                    break;
                }
                let k = read_nbt_str(cur)?;
                let v = read_payload(cur, ct)?;
                fields.push((k, v));
            }
            Ok(NbtTag::Compound(fields))
        }
        11 => {
            let len = cur.read_i32::<BigEndian>()? as usize;
            let mut items = Vec::with_capacity(len);
            for _ in 0..len {
                items.push(cur.read_i32::<BigEndian>()?);
            }
            Ok(NbtTag::IntArray(items))
        }
        other => Err(TwldError::UnknownTag(other)),
    }
}

fn write_payload<W: Write>(w: &mut W, tag: &NbtTag) -> Result<(), TwldError> {
    match tag {
        NbtTag::Byte(v) => w.write_i8(*v)?,
        NbtTag::Short(v) => w.write_i16::<BigEndian>(*v)?,
        NbtTag::Int(v) => w.write_i32::<BigEndian>(*v)?,
        NbtTag::Long(v) => w.write_i64::<BigEndian>(*v)?,
        NbtTag::Float(v) => w.write_f32::<BigEndian>(*v)?,
        NbtTag::Double(v) => w.write_f64::<BigEndian>(*v)?,
        NbtTag::ByteArray(b) => {
            w.write_i32::<BigEndian>(b.len() as i32)?;
            w.write_all(b)?;
        }
        NbtTag::String(s) => write_nbt_str(w, s)?,
        NbtTag::List(elem_tag, items) => {
            w.write_u8(*elem_tag)?;
            w.write_i32::<BigEndian>(items.len() as i32)?;
            for item in items {
                write_payload(w, item)?;
            }
        }
        NbtTag::Compound(fields) => {
            for (k, v) in fields {
                w.write_u8(v.tag_id())?;
                write_nbt_str(w, k)?;
                write_payload(w, v)?;
            }
            w.write_u8(0)?;
        }
        NbtTag::IntArray(items) => {
            w.write_i32::<BigEndian>(items.len() as i32)?;
            for &v in items {
                w.write_i32::<BigEndian>(v)?;
            }
        }
    }
    Ok(())
}

/// Zero out modded tiles (and optionally modded walls) in `.twld` for coordinates modified in `.wld`.
/// Preserves all other `.twld` sections (`0header`, `chests`, `tileEntities`, `modData`, etc.) losslessly.
pub fn sync_cleared_tiles(
    twld_path: &Path,
    width: usize,
    height: usize,
    cleared: &HashSet<(usize, usize)>,
    clear_walls: bool,
    create_backup: bool,
) -> Result<(usize, usize), TwldError> {
    if cleared.is_empty() || !twld_path.is_file() {
        return Ok((0, 0));
    }
    if create_backup {
        let _ = backup_file_once(twld_path)?;
    }

    let mut raw = Vec::new();
    GzDecoder::new(File::open(twld_path)?).read_to_end(&mut raw)?;
    let mut cur = Cursor::new(raw.as_slice());
    let root_tag = cur.read_u8()?;
    if root_tag != 10 {
        return Err(TwldError::InvalidRoot(root_tag));
    }
    let root_name = read_nbt_str(&mut cur)?;
    let mut root = read_payload(&mut cur, 10)?;

    let mut tiles_zeroed = 0usize;
    let mut walls_zeroed = 0usize;

    if let Some(root_fields) = root.as_compound_mut() {
        if let Some((_, tiles_tag)) = root_fields.iter_mut().find(|(k, _)| k == "tiles") {
            let mut framed_map: HashMap<u16, bool> = HashMap::new();
            if let Some(NbtTag::List(_, entries)) = tiles_tag.get("tileMap") {
                for entry in entries {
                    let val = entry.get("value").and_then(NbtTag::as_i32).unwrap_or(0) as u16;
                    let framed = entry.get("framed").and_then(NbtTag::as_i32).unwrap_or(0) != 0;
                    framed_map.insert(val, framed);
                }
            }

            if let Some(fields) = tiles_tag.as_compound_mut() {
                // Rewrite tileData
                if let Some((_, NbtTag::ByteArray(tile_bytes))) =
                    fields.iter_mut().find(|(k, _)| k == "tileData")
                {
                    let mut tc = Cursor::new(tile_bytes.as_slice());
                    let mut new_td = Vec::with_capacity(tile_bytes.len());
                    for x in 0..width {
                        for y in 0..height {
                            let st = tc.read_u16::<LittleEndian>()?;
                            if st == 0 {
                                new_td.write_u16::<LittleEndian>(0)?;
                                continue;
                            }
                            let paint = tc.read_u8()?;
                            let framed = framed_map.get(&st).copied().unwrap_or(false);
                            let (fx, fy) = if framed {
                                (
                                    tc.read_i16::<LittleEndian>()?,
                                    tc.read_i16::<LittleEndian>()?,
                                )
                            } else {
                                (0, 0)
                            };
                            if cleared.contains(&(x, y)) {
                                new_td.write_u16::<LittleEndian>(0)?;
                                tiles_zeroed += 1;
                            } else {
                                new_td.write_u16::<LittleEndian>(st)?;
                                new_td.write_u8(paint)?;
                                if framed {
                                    new_td.write_i16::<LittleEndian>(fx)?;
                                    new_td.write_i16::<LittleEndian>(fy)?;
                                }
                            }
                        }
                    }
                    *tile_bytes = new_td;
                }

                // Rewrite wallData if clearing walls
                if clear_walls {
                    if let Some((_, NbtTag::ByteArray(wall_bytes))) =
                        fields.iter_mut().find(|(k, _)| k == "wallData")
                    {
                        let mut wc = Cursor::new(wall_bytes.as_slice());
                        let mut new_wd = Vec::with_capacity(wall_bytes.len());
                        for x in 0..width {
                            for y in 0..height {
                                let st = wc.read_u16::<LittleEndian>()?;
                                if st == 0 {
                                    new_wd.write_u16::<LittleEndian>(0)?;
                                    continue;
                                }
                                let paint = wc.read_u8()?;
                                if cleared.contains(&(x, y)) {
                                    new_wd.write_u16::<LittleEndian>(0)?;
                                    walls_zeroed += 1;
                                } else {
                                    new_wd.write_u16::<LittleEndian>(st)?;
                                    new_wd.write_u8(paint)?;
                                }
                            }
                        }
                        *wall_bytes = new_wd;
                    }
                }
            }
        }
    }

    if tiles_zeroed == 0 && walls_zeroed == 0 {
        return Ok((0, 0));
    }

    let mut out_bytes = Vec::with_capacity(raw.len());
    out_bytes.write_u8(10)?;
    write_nbt_str(&mut out_bytes, &root_name)?;
    write_payload(&mut out_bytes, &root)?;

    let tmp_path = twld_path.with_extension("twld.tmp");
    {
        let mut gz = GzEncoder::new(File::create(&tmp_path)?, Compression::fast());
        gz.write_all(&out_bytes)?;
        gz.finish()?;
    }
    std::fs::remove_file(twld_path)?;
    std::fs::rename(&tmp_path, twld_path)?;

    Ok((tiles_zeroed, walls_zeroed))
}

#[allow(dead_code)]
pub fn read_used_mods(twld_path: &Path) -> Vec<String> {
    let Ok(f) = File::open(twld_path) else {
        return Vec::new();
    };
    let mut raw = Vec::new();
    if GzDecoder::new(f).read_to_end(&mut raw).is_err() {
        return Vec::new();
    }
    let mut cur = Cursor::new(raw.as_slice());
    if cur.read_u8().ok() != Some(10) {
        return Vec::new();
    }
    let _ = read_nbt_str(&mut cur);
    let Ok(root) = read_payload(&mut cur, 10) else {
        return Vec::new();
    };
    root.get("0header")
        .and_then(|h| h.get("usedMods"))
        .and_then(|m| match m {
            NbtTag::List(_, items) => Some(
                items
                    .iter()
                    .filter_map(NbtTag::as_str)
                    .map(ToString::to_string)
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

pub struct CalamityLabCoords {
    pub lab_centers: Vec<(String, i32, i32)>,
    pub abyss_side_left: Option<bool>,
}

/// Read Calamity `MiscWorldStateSystem` lab centers (converted to tile coordinates) from `.twld`.
pub fn read_calamity_labs(twld_path: &Path) -> Option<CalamityLabCoords> {
    let mut raw = Vec::new();
    GzDecoder::new(File::open(twld_path).ok()?)
        .read_to_end(&mut raw)
        .ok()?;
    let mut cur = Cursor::new(raw.as_slice());
    if cur.read_u8().ok()? != 10 {
        return None;
    }
    let _ = read_nbt_str(&mut cur).ok()?;
    let root = read_payload(&mut cur, 10).ok()?;
    let NbtTag::List(_, mod_data) = root.get("modData")? else {
        return None;
    };

    let mut lab_centers = Vec::new();
    let mut abyss_side_left = None;

    for entry in mod_data {
        if entry.get("mod").and_then(NbtTag::as_str) != Some("CalamityMod")
            || entry.get("name").and_then(NbtTag::as_str) != Some("MiscWorldStateSystem")
        {
            continue;
        }
        let Some(data) = entry.get("data") else {
            continue;
        };
        if let Some(NbtTag::List(_, downed)) = data.get("downed") {
            abyss_side_left = Some(downed.iter().any(|v| v.as_str() == Some("abyssSide")));
        }
        let keys = [
            ("SunkenSeaLabCenter", "Sunken Sea Lab"),
            ("PlanetoidLabCenter", "Planetoid Lab"),
            ("JungleLabCenter", "Jungle Lab"),
            ("HellLabCenter", "Underworld Lab"),
            ("IceLabCenter", "Ice Lab"),
            ("CavernLabCenter", "Cavern Lab"),
        ];
        for (key, label) in keys {
            if let Some(pos) = data.get(key) {
                let px = as_f64(pos.get("x")?).unwrap_or(0.0);
                let py = as_f64(pos.get("y")?).unwrap_or(0.0);
                if px > 0.0 && py > 0.0 {
                    lab_centers.push((
                        label.to_string(),
                        (px / 16.0).round() as i32,
                        (py / 16.0).round() as i32,
                    ));
                }
            }
        }
    }

    if lab_centers.is_empty() && abyss_side_left.is_none() {
        None
    } else {
        Some(CalamityLabCoords {
            lab_centers,
            abyss_side_left,
        })
    }
}

fn as_f64(tag: &NbtTag) -> Option<f64> {
    match tag {
        NbtTag::Byte(v) => Some(*v as f64),
        NbtTag::Short(v) => Some(*v as f64),
        NbtTag::Int(v) => Some(*v as f64),
        NbtTag::Float(v) => Some(*v as f64),
        NbtTag::Double(v) => Some(*v),
        _ => None,
    }
}
