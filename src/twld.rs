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
pub enum NbtTag {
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
    pub fn tag_id(&self) -> u8 {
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

    pub fn as_compound_mut(&mut self) -> Option<&mut Vec<(String, NbtTag)>> {
        match self {
            NbtTag::Compound(v) => Some(v),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&NbtTag> {
        match self {
            NbtTag::Compound(v) => v.iter().find(|(k, _)| k == key).map(|(_, val)| val),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            NbtTag::Byte(v) => Some(*v as i32),
            NbtTag::Short(v) => Some(*v as i32),
            NbtTag::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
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
    let mut tes_removed = 0usize;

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

        // Prune any tileEntities whose anchor (X, Y) was cleared.
        if let Some((_, NbtTag::List(_, tes))) =
            root_fields.iter_mut().find(|(k, _)| k == "tileEntities")
        {
            let before = tes.len();
            tes.retain(|te| {
                let tx = te.get("X").or_else(|| te.get("x")).and_then(NbtTag::as_i32);
                let ty = te.get("Y").or_else(|| te.get("y")).and_then(NbtTag::as_i32);
                match (tx, ty) {
                    (Some(x), Some(y)) if x >= 0 && y >= 0 => {
                        !cleared.contains(&(x as usize, y as usize))
                    }
                    _ => true,
                }
            });
            tes_removed = before.saturating_sub(tes.len());
        }
    }

    if tiles_zeroed == 0 && walls_zeroed == 0 && tes_removed == 0 {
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

fn load_twld_root(twld_path: &Path) -> Result<(String, NbtTag, usize), TwldError> {
    let mut raw = Vec::new();
    GzDecoder::new(File::open(twld_path)?).read_to_end(&mut raw)?;
    let mut cur = Cursor::new(raw.as_slice());
    let root_tag = cur.read_u8()?;
    if root_tag != 10 {
        return Err(TwldError::InvalidRoot(root_tag));
    }
    let root_name = read_nbt_str(&mut cur)?;
    let root = read_payload(&mut cur, 10)?;
    Ok((root_name, root, raw.len()))
}

fn save_twld_root(
    twld_path: &Path,
    root_name: &str,
    root: &NbtTag,
    capacity_hint: usize,
) -> Result<(), TwldError> {
    let mut out_bytes = Vec::with_capacity(capacity_hint);
    out_bytes.write_u8(10)?;
    write_nbt_str(&mut out_bytes, root_name)?;
    write_payload(&mut out_bytes, root)?;

    let tmp_path = twld_path.with_extension("twld.tmp");
    {
        let mut gz = GzEncoder::new(File::create(&tmp_path)?, Compression::fast());
        gz.write_all(&out_bytes)?;
        gz.finish()?;
    }
    std::fs::remove_file(twld_path)?;
    std::fs::rename(&tmp_path, twld_path)?;
    Ok(())
}

/// List all modded tiles `(mod, name, framed)` and modded walls `(mod, name)` registered in `.twld`.
pub fn list_modded_palette(
    twld_path: &Path,
) -> Result<(Vec<(String, String, bool)>, Vec<(String, String)>), TwldError> {
    let (_, root, _) = load_twld_root(twld_path)?;
    let mut tiles = Vec::new();
    let mut walls = Vec::new();
    if let Some(tiles_tag) = root.get("tiles") {
        if let Some(NbtTag::List(_, entries)) = tiles_tag.get("tileMap") {
            for e in entries {
                let m = e.get("mod").and_then(NbtTag::as_str).unwrap_or("").to_string();
                let n = e.get("name").and_then(NbtTag::as_str).unwrap_or("").to_string();
                let framed = e.get("framed").and_then(NbtTag::as_i32).unwrap_or(0) != 0;
                if !m.is_empty() && !n.is_empty() {
                    tiles.push((m, n, framed));
                }
            }
        }
        if let Some(NbtTag::List(_, entries)) = tiles_tag.get("wallMap") {
            for e in entries {
                let m = e.get("mod").and_then(NbtTag::as_str).unwrap_or("").to_string();
                let n = e.get("name").and_then(NbtTag::as_str).unwrap_or("").to_string();
                if !m.is_empty() && !n.is_empty() {
                    walls.push((m, n));
                }
            }
        }
    }
    tiles.sort();
    walls.sort();
    Ok((tiles, walls))
}

fn find_or_add_tile_entry(
    fields: &mut Vec<(String, NbtTag)>,
    mod_name: &str,
    tile_name: &str,
    framed: bool,
) -> (u16, bool) {
    let pos = fields.iter().position(|(k, _)| k == "tileMap");
    let Some(idx) = pos else {
        let entry = NbtTag::Compound(vec![
            ("<type>".to_string(), NbtTag::String("Terraria.ModLoader.IO.TileEntry".to_string())),
            ("value".to_string(), NbtTag::Short(1)),
            ("mod".to_string(), NbtTag::String(mod_name.to_string())),
            ("name".to_string(), NbtTag::String(tile_name.to_string())),
            ("framed".to_string(), NbtTag::Byte(i8::from(framed))),
            ("fallbackID".to_string(), NbtTag::Short(0)),
            ("uType".to_string(), NbtTag::String("ModLoader/UnloadedSolidTile".to_string())),
        ]);
        fields.push(("tileMap".to_string(), NbtTag::List(10, vec![entry])));
        return (1, framed);
    };

    if let NbtTag::List(_, entries) = &mut fields[idx].1 {
        let mut max_val: u16 = 0;
        for e in entries.iter() {
            let val = e.get("value").and_then(NbtTag::as_i32).unwrap_or(0) as u16;
            if val > max_val {
                max_val = val;
            }
            if e.get("mod").and_then(NbtTag::as_str) == Some(mod_name)
                && e.get("name").and_then(NbtTag::as_str) == Some(tile_name)
            {
                let f = e.get("framed").and_then(NbtTag::as_i32).unwrap_or(0) != 0;
                return (val, f);
            }
        }
        let new_val = max_val.saturating_add(1);
        let new_entry = if let Some(NbtTag::Compound(template)) = entries.first() {
            let mut cloned = template.clone();
            let set_field = |c: &mut Vec<(String, NbtTag)>, key: &str, v: NbtTag| {
                if let Some((_, existing)) = c.iter_mut().find(|(k, _)| k == key) {
                    *existing = v;
                } else {
                    c.push((key.to_string(), v));
                }
            };
            set_field(&mut cloned, "value", NbtTag::Short(new_val as i16));
            set_field(&mut cloned, "mod", NbtTag::String(mod_name.to_string()));
            set_field(&mut cloned, "name", NbtTag::String(tile_name.to_string()));
            set_field(&mut cloned, "framed", NbtTag::Byte(i8::from(framed)));
            set_field(&mut cloned, "fallbackID", NbtTag::Short(0));
            set_field(
                &mut cloned,
                "uType",
                NbtTag::String("ModLoader/UnloadedSolidTile".to_string()),
            );
            NbtTag::Compound(cloned)
        } else {
            NbtTag::Compound(vec![
                ("<type>".to_string(), NbtTag::String("Terraria.ModLoader.IO.TileEntry".to_string())),
                ("value".to_string(), NbtTag::Short(new_val as i16)),
                ("mod".to_string(), NbtTag::String(mod_name.to_string())),
                ("name".to_string(), NbtTag::String(tile_name.to_string())),
                ("framed".to_string(), NbtTag::Byte(i8::from(framed))),
                ("fallbackID".to_string(), NbtTag::Short(0)),
                ("uType".to_string(), NbtTag::String("ModLoader/UnloadedSolidTile".to_string())),
            ])
        };
        entries.push(new_entry);
        (new_val, framed)
    } else {
        (1, framed)
    }
}

fn find_or_add_wall_entry(
    fields: &mut Vec<(String, NbtTag)>,
    mod_name: &str,
    wall_name: &str,
) -> u16 {
    let pos = fields.iter().position(|(k, _)| k == "wallMap");
    let Some(idx) = pos else {
        let entry = NbtTag::Compound(vec![
            ("<type>".to_string(), NbtTag::String("Terraria.ModLoader.IO.WallEntry".to_string())),
            ("value".to_string(), NbtTag::Short(1)),
            ("mod".to_string(), NbtTag::String(mod_name.to_string())),
            ("name".to_string(), NbtTag::String(wall_name.to_string())),
            ("fallbackID".to_string(), NbtTag::Short(0)),
            ("uType".to_string(), NbtTag::String("ModLoader/UnloadedWall".to_string())),
        ]);
        fields.push(("wallMap".to_string(), NbtTag::List(10, vec![entry])));
        return 1;
    };

    if let NbtTag::List(_, entries) = &mut fields[idx].1 {
        let mut max_val: u16 = 0;
        for e in entries.iter() {
            let val = e.get("value").and_then(NbtTag::as_i32).unwrap_or(0) as u16;
            if val > max_val {
                max_val = val;
            }
            if e.get("mod").and_then(NbtTag::as_str) == Some(mod_name)
                && e.get("name").and_then(NbtTag::as_str) == Some(wall_name)
            {
                return val;
            }
        }
        let new_val = max_val.saturating_add(1);
        let new_entry = if let Some(NbtTag::Compound(template)) = entries.first() {
            let mut cloned = template.clone();
            let set_field = |c: &mut Vec<(String, NbtTag)>, key: &str, v: NbtTag| {
                if let Some((_, existing)) = c.iter_mut().find(|(k, _)| k == key) {
                    *existing = v;
                } else {
                    c.push((key.to_string(), v));
                }
            };
            set_field(&mut cloned, "value", NbtTag::Short(new_val as i16));
            set_field(&mut cloned, "mod", NbtTag::String(mod_name.to_string()));
            set_field(&mut cloned, "name", NbtTag::String(wall_name.to_string()));
            set_field(&mut cloned, "fallbackID", NbtTag::Short(0));
            set_field(
                &mut cloned,
                "uType",
                NbtTag::String("ModLoader/UnloadedWall".to_string()),
            );
            NbtTag::Compound(cloned)
        } else {
            NbtTag::Compound(vec![
                ("<type>".to_string(), NbtTag::String("Terraria.ModLoader.IO.WallEntry".to_string())),
                ("value".to_string(), NbtTag::Short(new_val as i16)),
                ("mod".to_string(), NbtTag::String(mod_name.to_string())),
                ("name".to_string(), NbtTag::String(wall_name.to_string())),
                ("fallbackID".to_string(), NbtTag::Short(0)),
                ("uType".to_string(), NbtTag::String("ModLoader/UnloadedWall".to_string())),
            ])
        };
        entries.push(new_entry);
        new_val
    } else {
        1
    }
}

/// Place modded tiles into `.twld` (`tileMap` + `tileData`) using exact `(save_type, paint, [fx, fy if framed])` byte order.
pub fn place_modded_tiles(
    twld_path: &Path,
    width: usize,
    height: usize,
    mod_name: &str,
    tile_name: &str,
    framed: bool,
    frame_x: i16,
    frame_y: i16,
    paint: u8,
    coords: &HashSet<(usize, usize)>,
) -> Result<(u16, usize), TwldError> {
    if coords.is_empty() {
        return Ok((0, 0));
    }
    let (root_name, mut root, raw_len) = load_twld_root(twld_path)?;
    let mut save_type = 0u16;
    let mut placed = 0usize;

    if let Some(root_fields) = root.as_compound_mut() {
        if let Some((_, tiles_tag)) = root_fields.iter_mut().find(|(k, _)| k == "tiles") {
            if let Some(fields) = tiles_tag.as_compound_mut() {
                let (st, is_framed) = find_or_add_tile_entry(fields, mod_name, tile_name, framed);
                save_type = st;
                let mut framed_map: HashMap<u16, bool> = HashMap::new();
                if let Some((_, NbtTag::List(_, entries))) = fields.iter().find(|(k, _)| k == "tileMap") {
                    for entry in entries {
                        let val = entry.get("value").and_then(NbtTag::as_i32).unwrap_or(0) as u16;
                        let fr = entry.get("framed").and_then(NbtTag::as_i32).unwrap_or(0) != 0;
                        framed_map.insert(val, fr);
                    }
                }
                framed_map.insert(save_type, is_framed);

                if let Some((_, NbtTag::ByteArray(tile_bytes))) =
                    fields.iter_mut().find(|(k, _)| k == "tileData")
                {
                    let mut tc = Cursor::new(tile_bytes.as_slice());
                    let mut new_td = Vec::with_capacity(tile_bytes.len() + coords.len() * 7);
                    for x in 0..width {
                        for y in 0..height {
                            let cur_st = tc.read_u16::<LittleEndian>()?;
                            let (cur_paint, cur_fr, cur_fx, cur_fy) = if cur_st == 0 {
                                (0u8, false, 0i16, 0i16)
                            } else {
                                let p = tc.read_u8()?;
                                let fr = framed_map.get(&cur_st).copied().unwrap_or(false);
                                let (fx, fy) = if fr {
                                    (tc.read_i16::<LittleEndian>()?, tc.read_i16::<LittleEndian>()?)
                                } else {
                                    (0, 0)
                                };
                                (p, fr, fx, fy)
                            };

                            if coords.contains(&(x, y)) {
                                new_td.write_u16::<LittleEndian>(save_type)?;
                                new_td.write_u8(paint)?;
                                if is_framed {
                                    new_td.write_i16::<LittleEndian>(frame_x)?;
                                    new_td.write_i16::<LittleEndian>(frame_y)?;
                                }
                                placed += 1;
                            } else if cur_st == 0 {
                                new_td.write_u16::<LittleEndian>(0)?;
                            } else {
                                new_td.write_u16::<LittleEndian>(cur_st)?;
                                new_td.write_u8(cur_paint)?;
                                if cur_fr {
                                    new_td.write_i16::<LittleEndian>(cur_fx)?;
                                    new_td.write_i16::<LittleEndian>(cur_fy)?;
                                }
                            }
                        }
                    }
                    *tile_bytes = new_td;
                }
            }
        }
    }

    if placed > 0 {
        save_twld_root(twld_path, &root_name, &root, raw_len + coords.len() * 7)?;
    }
    Ok((save_type, placed))
}

/// Place modded walls into `.twld` (`wallMap` + `wallData`).
pub fn place_modded_walls(
    twld_path: &Path,
    width: usize,
    height: usize,
    mod_name: &str,
    wall_name: &str,
    paint: u8,
    coords: &HashSet<(usize, usize)>,
) -> Result<(u16, usize), TwldError> {
    if coords.is_empty() {
        return Ok((0, 0));
    }
    let (root_name, mut root, raw_len) = load_twld_root(twld_path)?;
    let mut save_type = 0u16;
    let mut placed = 0usize;

    if let Some(root_fields) = root.as_compound_mut() {
        if let Some((_, tiles_tag)) = root_fields.iter_mut().find(|(k, _)| k == "tiles") {
            if let Some(fields) = tiles_tag.as_compound_mut() {
                save_type = find_or_add_wall_entry(fields, mod_name, wall_name);
                if let Some((_, NbtTag::ByteArray(wall_bytes))) =
                    fields.iter_mut().find(|(k, _)| k == "wallData")
                {
                    let mut wc = Cursor::new(wall_bytes.as_slice());
                    let mut new_wd = Vec::with_capacity(wall_bytes.len() + coords.len() * 3);
                    for x in 0..width {
                        for y in 0..height {
                            let cur_st = wc.read_u16::<LittleEndian>()?;
                            let cur_paint = if cur_st == 0 { 0u8 } else { wc.read_u8()? };
                            if coords.contains(&(x, y)) {
                                new_wd.write_u16::<LittleEndian>(save_type)?;
                                new_wd.write_u8(paint)?;
                                placed += 1;
                            } else if cur_st == 0 {
                                new_wd.write_u16::<LittleEndian>(0)?;
                            } else {
                                new_wd.write_u16::<LittleEndian>(cur_st)?;
                                new_wd.write_u8(cur_paint)?;
                            }
                        }
                    }
                    *wall_bytes = new_wd;
                }
            }
        }
    }

    if placed > 0 {
        save_twld_root(twld_path, &root_name, &root, raw_len + coords.len() * 3)?;
    }
    Ok((save_type, placed))
}

/// Read Calamity `DownedBossSystem.downedFlags` strings from `.twld`.
pub fn read_calamity_boss_flags(twld_path: &Path) -> Vec<String> {
    let Ok((_, root, _)) = load_twld_root(twld_path) else {
        return Vec::new();
    };
    let Some(NbtTag::List(_, mod_data)) = root.get("modData") else {
        return Vec::new();
    };
    for entry in mod_data {
        if entry.get("mod").and_then(NbtTag::as_str) == Some("CalamityMod")
            && entry.get("name").and_then(NbtTag::as_str) == Some("DownedBossSystem")
        {
            if let Some(NbtTag::List(_, flags)) = entry.get("data").and_then(|d| d.get("downedFlags")) {
                return flags
                    .iter()
                    .filter_map(NbtTag::as_str)
                    .map(ToString::to_string)
                    .collect();
            }
        }
    }
    Vec::new()
}

pub fn load_nbt_file(path: &Path) -> Result<(String, NbtTag, usize), TwldError> {
    load_twld_root(path)
}

pub fn save_nbt_file(
    path: &Path,
    root_name: &str,
    root: &NbtTag,
    capacity_hint: usize,
) -> Result<(), TwldError> {
    save_twld_root(path, root_name, root, capacity_hint)
}

#[derive(Clone, Debug)]
pub struct TwldChestItem {
    pub slot: u8,
    pub mod_name: String,
    pub item_id: Option<i32>,
    pub item_name: String,
    pub stack: i32,
    pub prefix: u8,
}

#[derive(Clone, Debug)]
pub struct TwldStorageNetwork {
    pub name: String,
    pub heart_x: i32,
    pub heart_y: i32,
    pub items: Vec<TwldChestItem>,
}

fn parse_nbt_item_entry(tag: &NbtTag, fallback_slot: u8) -> Option<TwldChestItem> {
    let mod_name = tag.get("mod").and_then(NbtTag::as_str).unwrap_or("Terraria").to_string();
    let stack = tag.get("stack").and_then(NbtTag::as_i32).unwrap_or(1);
    if stack <= 0 {
        return None;
    }
    let prefix = tag.get("prefix").and_then(NbtTag::as_i32).unwrap_or(0) as u8;
    let slot = tag.get("slot").and_then(NbtTag::as_i32).unwrap_or(fallback_slot as i32) as u8;
    if mod_name.eq_ignore_ascii_case("Terraria") {
        let id = tag.get("id").and_then(NbtTag::as_i32).unwrap_or(0);
        if id <= 0 { return None; }
        Some(TwldChestItem {
            slot,
            mod_name,
            item_id: Some(id),
            item_name: format!("Item_{id}"),
            stack,
            prefix,
        })
    } else {
        let name = tag.get("name").and_then(NbtTag::as_str).unwrap_or("Unknown").to_string();
        Some(TwldChestItem {
            slot,
            mod_name,
            item_id: None,
            item_name: name,
            stack,
            prefix,
        })
    }
}

/// Read all `.twld` chests and Magic Storage networks (`TEStorageHeart` + `TEStorageUnit`).
pub fn read_all_storage(
    twld_path: &Path,
) -> (Vec<(i32, i32, Vec<TwldChestItem>)>, Vec<TwldStorageNetwork>) {
    let Ok((_, root, _)) = load_twld_root(twld_path) else {
        return (Vec::new(), Vec::new());
    };
    let mut chests = Vec::new();
    if let Some(NbtTag::List(_, list)) = root.get("chests") {
        for c in list {
            let cx = c.get("x").and_then(NbtTag::as_i32).unwrap_or(-1);
            let cy = c.get("y").and_then(NbtTag::as_i32).unwrap_or(-1);
            let mut items = Vec::new();
            if let Some(NbtTag::List(_, ilist)) = c.get("items") {
                for (i, it) in ilist.iter().enumerate() {
                    if let Some(parsed) = parse_nbt_item_entry(it, i as u8) {
                        items.push(parsed);
                    }
                }
            }
            if !items.is_empty() {
                chests.push((cx, cy, items));
            }
        }
    }

    let mut hearts: Vec<(i32, i32, String, Vec<(i32, i32)>)> = Vec::new();
    let mut units: Vec<(i32, i32, Option<(i32, i32)>, Vec<TwldChestItem>)> = Vec::new();
    if let Some(NbtTag::List(_, tes)) = root.get("tileEntities") {
        for te in tes {
            if te.get("mod").and_then(NbtTag::as_str) != Some("MagicStorage") {
                continue;
            }
            let name = te.get("name").and_then(NbtTag::as_str).unwrap_or("");
            let tx = te.get("X").and_then(NbtTag::as_i32).unwrap_or(0);
            let ty = te.get("Y").and_then(NbtTag::as_i32).unwrap_or(0);
            let data = te.get("data");
            match name {
                "TEStorageHeart" => {
                    let hname = data
                        .and_then(|d| d.get("name"))
                        .and_then(NbtTag::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let mut upos = Vec::new();
                    if let Some(NbtTag::List(_, ulist)) = data.and_then(|d| d.get("StorageUnits")) {
                        for p in ulist {
                            let ux = p.get("X").or_else(|| p.get("x")).and_then(NbtTag::as_i32);
                            let uy = p.get("Y").or_else(|| p.get("y")).and_then(NbtTag::as_i32);
                            if let (Some(ux), Some(uy)) = (ux, uy) {
                                upos.push((ux, uy));
                            }
                        }
                    }
                    hearts.push((tx, ty, hname, upos));
                }
                "TEStorageUnit" => {
                    let center = data.and_then(|d| d.get("Center")).and_then(|p| {
                        let ux = p.get("X").or_else(|| p.get("x")).and_then(NbtTag::as_i32)?;
                        let uy = p.get("Y").or_else(|| p.get("y")).and_then(NbtTag::as_i32)?;
                        Some((ux, uy))
                    });
                    let mut items = Vec::new();
                    if let Some(NbtTag::List(_, ilist)) = data.and_then(|d| d.get("Items")) {
                        for it in ilist {
                            if let Some(parsed) = parse_nbt_item_entry(it, 0) {
                                items.push(parsed);
                            }
                        }
                    }
                    units.push((tx, ty, center, items));
                }
                _ => {}
            }
        }
    }

    let mut nets = Vec::new();
    for (idx, (hx, hy, hname, upos)) in hearts.into_iter().enumerate() {
        let mut agg: HashMap<(String, String, u8), TwldChestItem> = HashMap::new();
        for (ux, uy, center, uitems) in &units {
            if *center == Some((hx, hy)) || upos.iter().any(|&p| p == (*ux, *uy)) {
                for it in uitems {
                    let k = (it.mod_name.clone(), it.item_name.clone(), it.prefix);
                    if let Some(existing) = agg.get_mut(&k) {
                        existing.stack = existing.stack.saturating_add(it.stack);
                    } else {
                        agg.insert(k, it.clone());
                    }
                }
            }
        }
        nets.push(TwldStorageNetwork {
            name: if hname.is_empty() { format!("Storage Heart #{}", idx + 1) } else { hname },
            heart_x: hx,
            heart_y: hy,
            items: agg.into_values().collect(),
        });
    }

    (chests, nets)
}

#[derive(Clone, Debug)]
pub struct ModdedChestSlot {
    pub slot: u8,
    pub mod_name: String,
    pub item_name: String,
    pub stack: i32,
    pub prefix: u8,
}

fn build_modded_item_tag(item: &ModdedChestSlot) -> NbtTag {
    let mut fields = vec![
        ("mod".to_string(), NbtTag::String(item.mod_name.clone())),
        ("name".to_string(), NbtTag::String(item.item_name.clone())),
    ];
    if item.stack > 1 {
        fields.push(("stack".to_string(), NbtTag::Int(item.stack)));
    }
    if item.prefix != 0 {
        fields.push(("prefix".to_string(), NbtTag::Byte(item.prefix as i8)));
    }
    fields.push(("slot".to_string(), NbtTag::Short(item.slot as i16)));
    NbtTag::Compound(fields)
}

/// Insert, replace, or clear modded item slots in `.twld`'s `chests` list.
/// Creates missing chest entries (`{ x, y, items }`) automatically.
pub fn upsert_chest_items(
    twld_path: &Path,
    chest_updates: &[(i32, i32, Vec<ModdedChestSlot>)],
    clear_slots: &[(i32, i32, Vec<u8>)],
) -> Result<usize, TwldError> {
    if chest_updates.is_empty() && clear_slots.is_empty() {
        return Ok(0);
    }
    let (root_name, mut root, raw_len) = load_twld_root(twld_path)?;
    let mut items_written = 0usize;

    if let Some(root_fields) = root.as_compound_mut() {
        let chests_idx = match root_fields.iter().position(|(k, _)| k == "chests") {
            Some(i) => i,
            None => {
                root_fields.push(("chests".to_string(), NbtTag::List(10, Vec::new())));
                root_fields.len() - 1
            }
        };

        if let NbtTag::List(elem_tag, chests) = &mut root_fields[chests_idx].1 {
            *elem_tag = 10;
            // Index existing chests by (x, y)
            let mut by_pos: HashMap<(i32, i32), usize> = HashMap::with_capacity(chests.len());
            for (idx, c) in chests.iter().enumerate() {
                if let (Some(cx), Some(cy)) = (
                    c.get("x").and_then(NbtTag::as_i32),
                    c.get("y").and_then(NbtTag::as_i32),
                ) {
                    by_pos.insert((cx, cy), idx);
                }
            }

            // Apply clears first
            for &(cx, cy, ref slots) in clear_slots {
                if let Some(&idx) = by_pos.get(&(cx, cy)) {
                    if let Some(cf) = chests[idx].as_compound_mut() {
                        if let Some((_, NbtTag::List(_, items))) =
                            cf.iter_mut().find(|(k, _)| k == "items")
                        {
                            items.retain(|it| {
                                let s = it.get("slot").and_then(NbtTag::as_i32).unwrap_or(-1) as u8;
                                !slots.contains(&s)
                            });
                        }
                    }
                }
            }

            // Apply upserts
            for &(cx, cy, ref new_slots) in chest_updates {
                if new_slots.is_empty() {
                    continue;
                }
                let idx = match by_pos.get(&(cx, cy)).copied() {
                    Some(i) => i,
                    None => {
                        let i = chests.len();
                        chests.push(NbtTag::Compound(vec![
                            ("items".to_string(), NbtTag::List(10, Vec::new())),
                            ("x".to_string(), NbtTag::Int(cx)),
                            ("y".to_string(), NbtTag::Int(cy)),
                        ]));
                        by_pos.insert((cx, cy), i);
                        i
                    }
                };
                if let Some(cf) = chests[idx].as_compound_mut() {
                    let items_idx = match cf.iter().position(|(k, _)| k == "items") {
                        Some(i) => i,
                        None => {
                            cf.push(("items".to_string(), NbtTag::List(10, Vec::new())));
                            cf.len() - 1
                        }
                    };
                    if let NbtTag::List(it_tag, items) = &mut cf[items_idx].1 {
                        *it_tag = 10;
                        let target_slots: HashSet<u8> = new_slots.iter().map(|s| s.slot).collect();
                        items.retain(|it| {
                            let s = it.get("slot").and_then(NbtTag::as_i32).unwrap_or(-1);
                            !(s >= 0 && target_slots.contains(&(s as u8)))
                        });
                        for slot_entry in new_slots {
                            items.push(build_modded_item_tag(slot_entry));
                            items_written += 1;
                        }
                    }
                }
            }

            // Drop any empty chest entries we might have cleared out
            chests.retain(|c| match c.get("items") {
                Some(NbtTag::List(_, items)) => !items.is_empty(),
                _ => false,
            });
        }
    }

    save_twld_root(twld_path, &root_name, &root, raw_len + items_written * 64)?;
    Ok(items_written)
}

/// Remove chest entries from `.twld`. If `remove_coords` is `None`, clears all chests.
#[allow(dead_code)]
pub fn clear_twld_chests(
    twld_path: &Path,
    remove_coords: Option<&HashSet<(i32, i32)>>,
) -> Result<usize, TwldError> {
    let (root_name, mut root, raw_len) = load_twld_root(twld_path)?;
    let mut removed = 0usize;
    if let Some(root_fields) = root.as_compound_mut() {
        if let Some((_, NbtTag::List(_, chests))) =
            root_fields.iter_mut().find(|(k, _)| k == "chests")
        {
            let before = chests.len();
            match remove_coords {
                None => chests.clear(),
                Some(set) => chests.retain(|c| {
                    let cx = c.get("x").and_then(NbtTag::as_i32).unwrap_or(-1);
                    let cy = c.get("y").and_then(NbtTag::as_i32).unwrap_or(-1);
                    !set.contains(&(cx, cy))
                }),
            }
            removed = before.saturating_sub(chests.len());
        }
    }
    if removed > 0 {
        save_twld_root(twld_path, &root_name, &root, raw_len)?;
    }
    Ok(removed)
}

/// Fast full-world reset of `.twld` `tileData` (and optionally `wallData` and `chests`),
/// plus clearing orphaned `tileEntities` so tModLoader does not crash on load.
/// Preserves `0header`, `modData`, `tileMap`/`wallMap`, and `npcs`.
pub fn clear_all_twld_tiles(
    twld_path: &Path,
    width: usize,
    height: usize,
    clear_walls: bool,
    clear_chests: bool,
) -> Result<(), TwldError> {
    let (root_name, mut root, _raw_len) = load_twld_root(twld_path)?;
    let empty_len = width * height * 2;

    if let Some(root_fields) = root.as_compound_mut() {
        if let Some((_, tiles_tag)) = root_fields.iter_mut().find(|(k, _)| k == "tiles") {
            if let Some(fields) = tiles_tag.as_compound_mut() {
                if let Some((_, NbtTag::ByteArray(tile_bytes))) =
                    fields.iter_mut().find(|(k, _)| k == "tileData")
                {
                    *tile_bytes = vec![0u8; empty_len];
                }
                if clear_walls {
                    if let Some((_, NbtTag::ByteArray(wall_bytes))) =
                        fields.iter_mut().find(|(k, _)| k == "wallData")
                    {
                        *wall_bytes = vec![0u8; empty_len];
                    }
                }
            }
        }
        if clear_chests {
            if let Some((_, NbtTag::List(_, chests))) =
                root_fields.iter_mut().find(|(k, _)| k == "chests")
            {
                chests.clear();
            }
        }
        if let Some((_, NbtTag::List(_, tes))) =
            root_fields.iter_mut().find(|(k, _)| k == "tileEntities")
        {
            tes.clear();
        }
    }

    save_twld_root(twld_path, &root_name, &root, empty_len * 2 + 1024 * 64)?;
    Ok(())
}

/// Set or clear a Calamity `DownedBossSystem.downedFlags` entry. Returns `Ok(true)` if changed.
pub fn set_calamity_boss_flag(
    twld_path: &Path,
    flag: &str,
    downed: bool,
) -> Result<bool, TwldError> {
    let (root_name, mut root, raw_len) = load_twld_root(twld_path)?;
    let mut changed = false;
    let mut found_sys = false;

    if let Some(root_fields) = root.as_compound_mut() {
        if let Some((_, NbtTag::List(_, mod_data))) =
            root_fields.iter_mut().find(|(k, _)| k == "modData")
        {
            for entry in mod_data.iter_mut() {
                let is_cal_boss = entry.get("mod").and_then(NbtTag::as_str) == Some("CalamityMod")
                    && entry.get("name").and_then(NbtTag::as_str) == Some("DownedBossSystem");
                if !is_cal_boss {
                    continue;
                }
                found_sys = true;
                if let Some(efields) = entry.as_compound_mut() {
                    if let Some((_, NbtTag::Compound(dfields))) =
                        efields.iter_mut().find(|(k, _)| k == "data")
                    {
                        if let Some((_, NbtTag::List(elem_tag, list))) =
                            dfields.iter_mut().find(|(k, _)| k == "downedFlags")
                        {
                            *elem_tag = 8; // String
                            let exists = list.iter().any(|v| v.as_str() == Some(flag));
                            if downed && !exists {
                                list.push(NbtTag::String(flag.to_string()));
                                changed = true;
                            } else if !downed && exists {
                                list.retain(|v| v.as_str() != Some(flag));
                                changed = true;
                            }
                        } else if downed {
                            dfields.push((
                                "downedFlags".to_string(),
                                NbtTag::List(8, vec![NbtTag::String(flag.to_string())]),
                            ));
                            changed = true;
                        }
                    }
                }
                break;
            }
        }
    }

    if !found_sys {
        return Err(TwldError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "CalamityMod DownedBossSystem not found in .twld modData",
        )));
    }
    if changed {
        save_twld_root(twld_path, &root_name, &root, raw_len + 64)?;
    }
    Ok(changed)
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
