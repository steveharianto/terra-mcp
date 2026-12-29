use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const LIQUID_NONE: u8 = 0;
pub const LIQUID_WATER: u8 = 1;
pub const LIQUID_LAVA: u8 = 2;
pub const LIQUID_HONEY: u8 = 3;
pub const LIQUID_SHIMMER: u8 = 4;

#[derive(Error, Debug)]
pub enum WldError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid .wld magic header (expected 'relogic')")]
    InvalidMagic,
    #[error("Unsupported .wld file type: {0} (expected 2)")]
    InvalidFileType(u8),
    #[error("Invalid UTF-8 string in .wld file")]
    InvalidUtf8,
    #[error("Missing section offsets (found {0})")]
    MissingSections(usize),
    #[error("Tile section mismatch: read cursor {actual}, expected {expected}")]
    TileSectionMismatch { actual: u64, expected: u64 },
    #[error("Chest section mismatch: read cursor {actual}, expected {expected}")]
    ChestSectionMismatch { actual: u64, expected: u64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditableChest {
    pub x: i32,
    pub y: i32,
    pub name: String,
    pub max_items: usize,
    /// Per-slot `(stack, item_id, prefix)`. Empty slot has `stack == 0`.
    pub items: Vec<(i16, i32, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawTile {
    pub active: bool,
    pub tile_id: u16,
    pub frame_x: i16,
    pub frame_y: i16,
    pub tile_color: u8,
    pub wall_id: u16,
    pub wall_color: u8,
    pub liquid_amount: u8,
    pub liquid_type: u8,
    /// Preserved non-length flags from `b2` (wires, actuator, slopes, etc.)
    pub b2_extra: u8,
    /// Preserved non-length flags from `b3` (yellow wire, actuator/etc.)
    pub b3_extra: u8,
    /// Preserved `b4` coating flags (1.4.4+ / v >= 269)
    pub b4: u8,
}

impl RawTile {
    pub const fn empty() -> Self {
        Self {
            active: false,
            tile_id: 0,
            frame_x: 0,
            frame_y: 0,
            tile_color: 0,
            wall_id: 0,
            wall_color: 0,
            liquid_amount: 0,
            liquid_type: LIQUID_NONE,
            b2_extra: 0,
            b3_extra: 0,
            b4: 0,
        }
    }

    pub const fn framed(tile_id: u16, frame_x: i16, frame_y: i16, wall_id: u16, wall_color: u8) -> Self {
        Self {
            active: true,
            tile_id,
            frame_x,
            frame_y,
            tile_color: 0,
            wall_id,
            wall_color,
            liquid_amount: 0,
            liquid_type: LIQUID_NONE,
            b2_extra: 0,
            b3_extra: 0,
            b4: 0,
        }
    }

    pub const fn solid(tile_id: u16, wall_id: u16, wall_color: u8) -> Self {
        Self {
            active: true,
            tile_id,
            frame_x: 0,
            frame_y: 0,
            tile_color: 0,
            wall_id,
            wall_color,
            liquid_amount: 0,
            liquid_type: LIQUID_NONE,
            b2_extra: 0,
            b3_extra: 0,
            b4: 0,
        }
    }

    pub fn set_wire(&mut self, color: &str, enabled: bool) -> Result<(), String> {
        match color.to_ascii_lowercase().as_str() {
            "red" => {
                if enabled { self.b2_extra |= 0x02; } else { self.b2_extra &= !0x02; }
            }
            "blue" => {
                if enabled { self.b2_extra |= 0x04; } else { self.b2_extra &= !0x04; }
            }
            "green" => {
                if enabled { self.b2_extra |= 0x08; } else { self.b2_extra &= !0x08; }
            }
            "yellow" => {
                if enabled { self.b3_extra |= 0x20; } else { self.b3_extra &= !0x20; }
            }
            other => return Err(format!("Unknown wire color '{other}' (expected red, blue, green, yellow)")),
        }
        Ok(())
    }

    pub fn set_actuator(&mut self, has_actuator: bool, inactive: bool) {
        if has_actuator {
            self.b3_extra |= 0x02;
        } else {
            self.b3_extra &= !0x02;
        }
        if inactive {
            self.b3_extra |= 0x04;
        } else {
            self.b3_extra &= !0x04;
        }
    }

    /// `shape`: 0=normal, 1=half, 2=down-right, 3=down-left, 4=up-right, 5=up-left
    pub fn set_shape(&mut self, shape: u8) -> Result<(), String> {
        if shape > 5 {
            return Err(format!("Invalid tile shape {shape} (expected 0..=5)"));
        }
        self.b2_extra = (self.b2_extra & !0x70) | ((shape << 4) & 0x70);
        Ok(())
    }

    pub fn set_coating(
        &mut self,
        echo_block: Option<bool>,
        echo_wall: Option<bool>,
        illuminant_block: Option<bool>,
        illuminant_wall: Option<bool>,
    ) {
        if let Some(v) = echo_block {
            if v { self.b4 |= 0x02; } else { self.b4 &= !0x02; }
        }
        if let Some(v) = echo_wall {
            if v { self.b4 |= 0x04; } else { self.b4 &= !0x04; }
        }
        if let Some(v) = illuminant_block {
            if v { self.b4 |= 0x08; } else { self.b4 &= !0x08; }
        }
        if let Some(v) = illuminant_wall {
            if v { self.b4 |= 0x10; } else { self.b4 &= !0x10; }
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorldMeta {
    pub name: String,
    pub seed: String,
    pub version: i32,
    pub width: usize,
    pub height: usize,
    pub game_mode: i32,
    pub spawn_x: i32,
    pub spawn_y: i32,
    pub dungeon_x: i32,
    pub dungeon_y: i32,
    pub surface_layer: f64,
    pub rock_layer: f64,
    pub is_crimson: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct NpcEntry {
    pub index: usize,
    pub sprite_id: i32,
    pub display_name: String,
    pub tile_x: i32,
    pub tile_y: i32,
    pub homeless: bool,
    pub home_x: i32,
    pub home_y: i32,
}

pub struct EditableWorld {
    pub meta: WorldMeta,
    revision: u32,
    favorite: u64,
    section_offsets: Vec<i32>,
    frame_important: Vec<bool>,
    importance_raw: Vec<u8>,
    section_0_raw: Vec<u8>,
    boss_flags_offset: usize,
    header_spawn_offset: usize,
    header_game_mode_offset: usize,
    header_is_crimson_offset: usize,
    /// Row-major `y * width + x`
    pub tiles: Vec<RawTile>,
    global_max_items: Option<i16>,
    pub chests: Vec<EditableChest>,
    sections_3_plus_raw: Vec<u8>,
    /// Signs (section 3): (text, x, y). Only editable when `signs_present`.
    pub signs: Vec<(String, i32, i32)>,
    signs_present: bool,
    old_signs_len: usize,
    pub chest_positions: Vec<(i32, i32)>,
}

fn read_7bit_string<R: Read>(r: &mut R) -> Result<String, WldError> {
    let mut len: usize = 0;
    let mut shift: u32 = 0;
    loop {
        let b = r.read_u8()?;
        len |= ((b & 0x7F) as usize) << shift;
        if (b & 0x80) == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err(WldError::InvalidUtf8);
        }
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| WldError::InvalidUtf8)
}

fn write_7bit_string<W: Write>(w: &mut W, s: &str) -> Result<(), WldError> {
    let bytes = s.as_bytes();
    let mut n = bytes.len();
    while n >= 0x80 {
        w.write_u8(((n as u8) & 0x7F) | 0x80)?;
        n >>= 7;
    }
    w.write_u8(n as u8)?;
    w.write_all(bytes)?;
    Ok(())
}

fn read_bool<R: Read>(r: &mut R) -> Result<bool, WldError> {
    Ok(r.read_u8()? != 0)
}

pub fn backup_file_once(path: &Path) -> Result<Option<PathBuf>, std::io::Error> {
    if !path.is_file() {
        return Ok(None);
    }
    let bak = PathBuf::from(format!("{}.terra-mcp.bak", path.to_string_lossy()));
    if !bak.exists() {
        fs::copy(path, &bak)?;
        Ok(Some(bak))
    } else {
        Ok(None)
    }
}

impl EditableWorld {
    pub fn load(path: &Path) -> Result<Self, WldError> {
        let mut data = Vec::new();
        File::open(path)?.read_to_end(&mut data)?;
        let mut cur = Cursor::new(data.as_slice());

        let version = cur.read_i32::<LittleEndian>()?;
        let mut magic = [0u8; 7];
        cur.read_exact(&mut magic)?;
        if &magic != b"relogic" {
            return Err(WldError::InvalidMagic);
        }
        let file_type = cur.read_u8()?;
        if file_type != 2 {
            return Err(WldError::InvalidFileType(file_type));
        }
        let revision = cur.read_u32::<LittleEndian>()?;
        let favorite = cur.read_u64::<LittleEndian>()?;

        let section_count = cur.read_i16::<LittleEndian>()? as usize;
        if section_count < 3 {
            return Err(WldError::MissingSections(section_count));
        }
        let mut section_offsets = Vec::with_capacity(section_count);
        for _ in 0..section_count {
            section_offsets.push(cur.read_i32::<LittleEndian>()?);
        }

        let importance_count = cur.read_i16::<LittleEndian>()? as usize;
        let importance_bytes = (importance_count + 7) / 8;
        let mut importance_raw = vec![0u8; importance_bytes];
        cur.read_exact(&mut importance_raw)?;
        let mut frame_important = Vec::with_capacity(importance_count);
        for i in 0..importance_count {
            frame_important.push(((importance_raw[i / 8] >> (i % 8)) & 1) != 0);
        }

        let s0 = section_offsets[0] as usize;
        let s1 = section_offsets[1] as usize;
        let s3 = if section_offsets.len() >= 4 {
            section_offsets[3] as usize
        } else {
            data.len()
        };
        let section_0_raw = data[s0..s1].to_vec();
        let mut sections_3_plus_raw = data[s3..].to_vec();
        let mut signs: Vec<(String, i32, i32)> = Vec::new();
        let mut signs_present = false;
        let mut old_signs_len = 0usize;
        if section_offsets.len() >= 5 {
            let len = (section_offsets[4] - section_offsets[3]) as usize;
            if len <= sections_3_plus_raw.len() {
                let mut sc = Cursor::new(&sections_3_plus_raw[..len]);
                let parsed: Result<Vec<(String, i32, i32)>, WldError> = (|| {
                    let n = sc.read_i16::<LittleEndian>()?.max(0) as usize;
                    let mut v = Vec::with_capacity(n);
                    for _ in 0..n {
                        let t = read_7bit_string(&mut sc)?;
                        let sx = sc.read_i32::<LittleEndian>()?;
                        let sy = sc.read_i32::<LittleEndian>()?;
                        v.push((t, sx, sy));
                    }
                    Ok(v)
                })();
                if let Ok(v) = parsed {
                    if sc.position() as usize == len {
                        signs = v;
                        signs_present = true;
                        old_signs_len = len;
                        sections_3_plus_raw = sections_3_plus_raw[len..].to_vec();
                    }
                }
            }
        }

        // Parse Section 0 metadata (supports v279 & v329)
        cur.seek(SeekFrom::Start(section_offsets[0] as u64))?;
        let name = read_7bit_string(&mut cur)?;
        let seed = if version >= 179 {
            read_7bit_string(&mut cur)?
        } else {
            String::new()
        };
        if version >= 179 {
            let _ = cur.read_u64::<LittleEndian>()?;
        }
        if version >= 181 {
            let mut guid = [0u8; 16];
            cur.read_exact(&mut guid)?;
        }
        let _world_id = cur.read_i32::<LittleEndian>()?;
        for _ in 0..4 {
            let _ = cur.read_i32::<LittleEndian>()?;
        }
        let height = cur.read_i32::<LittleEndian>()? as usize;
        let width = cur.read_i32::<LittleEndian>()? as usize;
        let header_game_mode_offset = (cur.position() - section_offsets[0] as u64) as usize;
        let game_mode = if version >= 209 {
            cur.read_i32::<LittleEndian>()?
        } else if read_bool(&mut cur)? {
            1
        } else {
            0
        };
        for min_ver in [222, 227, 238, 239, 241, 249, 266, 267] {
            if version >= min_ver {
                let _ = read_bool(&mut cur)?;
            }
        }
        if version >= 280 {
            let mut v145_flags = [0u8; 9];
            cur.read_exact(&mut v145_flags)?;
        }
        if version >= 141 {
            let _ = cur.read_i64::<LittleEndian>()?;
        }
        let _moon_type = cur.read_u8()?;
        for _ in 0..17 {
            let _ = cur.read_i32::<LittleEndian>()?; // treeX(3)+treeStyle(4)+caveBackX(3)+caveBackStyle(4)+ice/jungle/hell(3)
        }
        let header_spawn_offset = (cur.position() - section_offsets[0] as u64) as usize;
        let spawn_x = cur.read_i32::<LittleEndian>()?;
        let spawn_y = cur.read_i32::<LittleEndian>()?;
        let surface_layer = cur.read_f64::<LittleEndian>()?;
        let rock_layer = cur.read_f64::<LittleEndian>()?;
        let _temp_time = cur.read_f64::<LittleEndian>()?;
        let _day_time = read_bool(&mut cur)?;
        let _moon_phase = cur.read_i32::<LittleEndian>()?;
        let _blood_moon = read_bool(&mut cur)?;
        let _eclipse = read_bool(&mut cur)?;
        let dungeon_x = cur.read_i32::<LittleEndian>()?;
        let dungeon_y = cur.read_i32::<LittleEndian>()?;
        let header_is_crimson_offset = (cur.position() - section_offsets[0] as u64) as usize;
        let is_crimson = read_bool(&mut cur)?;
        let boss_flags_offset = (cur.position() - section_offsets[0] as u64) as usize;

        // Parse Section 1 Tiles (column-major on disk -> row-major in memory)
        cur.seek(SeekFrom::Start(section_offsets[1] as u64))?;
        let mut tiles = vec![RawTile::empty(); width * height];
        for x in 0..width {
            let mut y = 0usize;
            while y < height {
                let b1 = cur.read_u8()?;
                let mut b2 = 0u8;
                let mut b3 = 0u8;
                let mut b4 = 0u8;
                if (b1 & 0x01) != 0 {
                    b2 = cur.read_u8()?;
                    if (b2 & 0x01) != 0 {
                        b3 = cur.read_u8()?;
                        if version >= 269 && (b3 & 0x01) != 0 {
                            b4 = cur.read_u8()?;
                        }
                    }
                }

                let mut cell = RawTile::empty();
                cell.b2_extra = b2 & !0x01;
                cell.b3_extra = b3 & !(0x01 | 0x08 | 0x10 | 0x40 | 0x80);
                cell.b4 = b4;

                if (b1 & 0x02) != 0 {
                    cell.active = true;
                    cell.tile_id = if (b1 & 0x20) != 0 {
                        cur.read_u16::<LittleEndian>()?
                    } else {
                        cur.read_u8()? as u16
                    };
                    if frame_important.get(cell.tile_id as usize).copied().unwrap_or(false) {
                        cell.frame_x = cur.read_i16::<LittleEndian>()?;
                        cell.frame_y = cur.read_i16::<LittleEndian>()?;
                    }
                    if (b3 & 0x08) != 0 {
                        cell.tile_color = cur.read_u8()?;
                    }
                }

                if (b1 & 0x04) != 0 {
                    cell.wall_id = cur.read_u8()? as u16;
                    if (b3 & 0x10) != 0 {
                        cell.wall_color = cur.read_u8()?;
                    }
                }

                let liq = (b1 & 0x18) >> 3;
                if liq != 0 {
                    cell.liquid_amount = cur.read_u8()?;
                    cell.liquid_type = if (b3 & 0x80) != 0 {
                        LIQUID_SHIMMER
                    } else {
                        match liq {
                            1 => LIQUID_WATER,
                            2 => LIQUID_LAVA,
                            3 => LIQUID_HONEY,
                            _ => LIQUID_NONE,
                        }
                    };
                }

                if version >= 222 && (b3 & 0x40) != 0 {
                    let wall_hi = cur.read_u8()? as u16;
                    cell.wall_id |= wall_hi << 8;
                }

                let rle = match (b1 & 0xC0) >> 6 {
                    0 => 0usize,
                    1 => cur.read_u8()? as usize,
                    _ => cur.read_u16::<LittleEndian>()? as usize,
                };

                let end_y = (y + 1 + rle).min(height);
                for yy in y..end_y {
                    tiles[yy * width + x] = cell;
                }
                y = end_y;
            }
        }

        let actual_pos = cur.position();
        if actual_pos != section_offsets[2] as u64 {
            return Err(WldError::TileSectionMismatch {
                actual: actual_pos,
                expected: section_offsets[2] as u64,
            });
        }

        // Parse Section 2 chests losslessly (supports both v < 294 and v >= 294)
        cur.seek(SeekFrom::Start(section_offsets[2] as u64))?;
        let chest_count = cur.read_i16::<LittleEndian>()? as usize;
        let global_max_items = if version < 294 {
            Some(cur.read_i16::<LittleEndian>()?)
        } else {
            None
        };
        let mut chests = Vec::with_capacity(chest_count);
        let mut chest_positions = Vec::with_capacity(chest_count);
        for _ in 0..chest_count {
            let cx = cur.read_i32::<LittleEndian>()?;
            let cy = cur.read_i32::<LittleEndian>()?;
            let cname = read_7bit_string(&mut cur)?;
            let max_items = match global_max_items {
                Some(m) => m.max(0) as usize,
                None => cur.read_i32::<LittleEndian>()?.max(0) as usize,
            };
            let mut items = Vec::with_capacity(max_items);
            for _ in 0..max_items {
                let stack = cur.read_i16::<LittleEndian>()?;
                if stack > 0 {
                    let item_id = cur.read_i32::<LittleEndian>()?;
                    let prefix = cur.read_u8()?;
                    items.push((stack, item_id, prefix));
                } else {
                    items.push((0, 0, 0));
                }
            }
            chest_positions.push((cx, cy));
            chests.push(EditableChest {
                x: cx,
                y: cy,
                name: cname,
                max_items,
                items,
            });
        }

        if section_offsets.len() >= 4 {
            let actual_c = cur.position();
            if actual_c != section_offsets[3] as u64 {
                return Err(WldError::ChestSectionMismatch {
                    actual: actual_c,
                    expected: section_offsets[3] as u64,
                });
            }
        }

        Ok(Self {
            meta: WorldMeta {
                name,
                seed,
                version,
                width,
                height,
                game_mode,
                spawn_x,
                spawn_y,
                dungeon_x,
                dungeon_y,
                surface_layer,
                rock_layer,
                is_crimson,
            },
            revision,
            favorite,
            section_offsets,
            frame_important,
            importance_raw,
            section_0_raw,
            boss_flags_offset,
            header_spawn_offset,
            header_game_mode_offset,
            header_is_crimson_offset,
            tiles,
            global_max_items,
            chests,
            sections_3_plus_raw,
            signs,
            signs_present,
            old_signs_len,
            chest_positions,
        })
    }

    pub fn protected_chest_cells(&self) -> HashSet<(usize, usize)> {
        let mut set = HashSet::with_capacity(self.chest_positions.len() * 4);
        for &(cx, cy) in &self.chest_positions {
            if cx >= 0 && cy >= 0 {
                let ux = cx as usize;
                let uy = cy as usize;
                set.insert((ux, uy));
                set.insert((ux + 1, uy));
                set.insert((ux, uy + 1));
                set.insert((ux + 1, uy + 1));
            }
        }
        set
    }

    /// Place a `2x2` Chest tile (`Tile 21`) at `(x, y)` and register a new `EditableChest` (40 slots).
    pub fn add_chest(
        &mut self,
        x: i32,
        y: i32,
        name: String,
        style: i16,
    ) -> Result<usize, String> {
        if self.chests.len() >= 8000 {
            return Err("Chest limit reached (8000 max chests per world).".to_string());
        }
        if x < 0 || y < 0 || (x as usize) + 1 >= self.meta.width || (y as usize) + 1 >= self.meta.height {
            return Err(format!("Chest coordinates ({x},{y}) out of world bounds."));
        }
        if self.chests.iter().any(|c| c.x == x && c.y == y) {
            return Err(format!("A chest already exists at ({x},{y})."));
        }
        let max_items = if self.meta.version < 294 {
            self.global_max_items.unwrap_or(40).max(1) as usize
        } else {
            40usize
        };
        let safe_style = style.max(0);
        for row in 0..2usize {
            for col in 0..2usize {
                let tx = x as usize + col;
                let ty = y as usize + row;
                let fx = safe_style * 36 + (col as i16) * 18;
                let fy = (row as i16) * 18;
                if let Some(cell) = self.tile_at_mut(tx, ty) {
                    *cell = RawTile::framed(21, fx, fy, cell.wall_id, cell.wall_color);
                }
            }
        }
        let idx = self.chests.len();
        self.chests.push(EditableChest {
            x,
            y,
            name,
            max_items,
            items: vec![(0, 0, 0); max_items],
        });
        self.chest_positions.push((x, y));
        Ok(idx)
    }

    /// Remove any chest whose top-left `(x, y)` lies in `[x0, x1) x [y0, y1)`.
    #[allow(dead_code)]
    pub fn remove_chests_in_rect(
        &mut self,
        x0: usize,
        y0: usize,
        x1: usize,
        y1: usize,
    ) -> Vec<(i32, i32)> {
        let mut removed = Vec::new();
        self.chests.retain(|c| {
            let inside = c.x >= 0
                && c.y >= 0
                && (c.x as usize) >= x0
                && (c.x as usize) < x1
                && (c.y as usize) >= y0
                && (c.y as usize) < y1;
            if inside {
                removed.push((c.x, c.y));
            }
            !inside
        });
        if !removed.is_empty() {
            let rm_set: HashSet<(i32, i32)> = removed.iter().copied().collect();
            self.chest_positions.retain(|p| !rm_set.contains(p));
        }
        removed
    }

    pub fn is_frame_important(&self, tile_id: u16) -> bool {
        self.frame_important.get(tile_id as usize).copied().unwrap_or(false)
    }

    pub fn rename_world(&mut self, new_name: &str) -> Result<(), WldError> {
        // Replace the leading 7-bit UTF-8 string in section_0_raw
        let mut cur = Cursor::new(self.section_0_raw.as_slice());
        let _old_name = read_7bit_string(&mut cur)?;
        let rest_start = cur.position() as usize;
        let mut new_s0 = Vec::with_capacity(self.section_0_raw.len() + new_name.len());
        write_7bit_string(&mut new_s0, new_name)?;
        let new_prefix_len = new_s0.len();
        new_s0.extend_from_slice(&self.section_0_raw[rest_start..]);
        let delta = new_prefix_len as isize - rest_start as isize;
        self.boss_flags_offset = (self.boss_flags_offset as isize + delta) as usize;
        self.header_spawn_offset = (self.header_spawn_offset as isize + delta) as usize;
        self.header_game_mode_offset = (self.header_game_mode_offset as isize + delta) as usize;
        self.header_is_crimson_offset = (self.header_is_crimson_offset as isize + delta) as usize;
        self.section_0_raw = new_s0;
        self.meta.name = new_name.to_string();

        // Also update the footer world name (last section: bool(1) + 7-bit string(name) + world_id(i32))
        // so Terraria's WorldFile.LoadFooter() check passes.
        if self.section_offsets.len() >= 5 {
            let tail_base = if self.signs_present {
                self.section_offsets[4] as usize
            } else {
                self.section_offsets[3] as usize
            };
            let footer_off = self.section_offsets[self.section_offsets.len() - 1] as usize;
            if footer_off >= tail_base {
                let rel = footer_off - tail_base;
                if rel < self.sections_3_plus_raw.len() && self.sections_3_plus_raw[rel] != 0 {
                    let mut cur = Cursor::new(&self.sections_3_plus_raw[rel + 1..]);
                    if let Ok(_old_footer_name) = read_7bit_string(&mut cur) {
                        let after_name = rel + 1 + cur.position() as usize;
                        let mut new_tail = Vec::with_capacity(
                            rel + 1 + new_name.len() + 2 + self.sections_3_plus_raw.len().saturating_sub(after_name),
                        );
                        new_tail.extend_from_slice(&self.sections_3_plus_raw[..rel + 1]);
                        write_7bit_string(&mut new_tail, new_name)?;
                        if after_name <= self.sections_3_plus_raw.len() {
                            new_tail.extend_from_slice(&self.sections_3_plus_raw[after_name..]);
                        }
                        self.sections_3_plus_raw = new_tail;
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn edit_header_fields(
        &mut self,
        game_mode: Option<i32>,
        is_crimson: Option<bool>,
        spawn_x: Option<i32>,
        spawn_y: Option<i32>,
        time: Option<f64>,
        day_time: Option<bool>,
        moon_phase: Option<i32>,
        blood_moon: Option<bool>,
        eclipse: Option<bool>,
    ) -> Result<usize, String> {
        let mut changed = 0usize;
        if let Some(gm) = game_mode {
            if self.meta.version >= 209 {
                let off = self.header_game_mode_offset;
                self.section_0_raw[off..off + 4].copy_from_slice(&gm.to_le_bytes());
            } else {
                self.section_0_raw[self.header_game_mode_offset] = u8::from(gm > 0);
            }
            self.meta.game_mode = gm;
            changed += 1;
        }
        if let Some(ic) = is_crimson {
            self.section_0_raw[self.header_is_crimson_offset] = u8::from(ic);
            self.meta.is_crimson = ic;
            changed += 1;
        }
        let sp = self.header_spawn_offset;
        if let Some(sx) = spawn_x {
            let clamped = sx.clamp(10, self.meta.width as i32 - 10);
            self.section_0_raw[sp..sp + 4].copy_from_slice(&clamped.to_le_bytes());
            self.meta.spawn_x = clamped;
            changed += 1;
        }
        if let Some(sy) = spawn_y {
            let clamped = sy.clamp(10, self.meta.height as i32 - 10);
            self.section_0_raw[sp + 4..sp + 8].copy_from_slice(&clamped.to_le_bytes());
            self.meta.spawn_y = clamped;
            changed += 1;
        }
        if let Some(t) = time {
            self.section_0_raw[sp + 24..sp + 32].copy_from_slice(&t.to_le_bytes());
            changed += 1;
        }
        if let Some(dt) = day_time {
            self.section_0_raw[sp + 32] = u8::from(dt);
            changed += 1;
        }
        if let Some(mp) = moon_phase {
            self.section_0_raw[sp + 33..sp + 37].copy_from_slice(&mp.clamp(0, 7).to_le_bytes());
            changed += 1;
        }
        if let Some(bm) = blood_moon {
            self.section_0_raw[sp + 37] = u8::from(bm);
            changed += 1;
        }
        if let Some(ec) = eclipse {
            self.section_0_raw[sp + 38] = u8::from(ec);
            changed += 1;
        }
        Ok(changed)
    }

    pub fn parse_npcs(&self) -> Result<Vec<NpcEntry>, String> {
        if self.section_offsets.len() < 5 {
            return Ok(Vec::new());
        }
        let s4 = self.section_offsets[4] as usize;
        let base = if self.signs_present { 0 } else { s4 - self.section_offsets[3] as usize };
        let end = if self.section_offsets.len() >= 6 {
            let s5 = self.section_offsets[5] as usize;
            base + (s5 - s4)
        } else {
            self.sections_3_plus_raw.len()
        };
        let slice = &self.sections_3_plus_raw[base..end.min(self.sections_3_plus_raw.len())];
        let mut cur = Cursor::new(slice);
        if self.meta.version >= 268 {
            let count = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
            for _ in 0..count {
                let _ = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            }
        }
        let mut out = Vec::new();
        let mut idx = 0usize;
        while cur.position() < slice.len() as u64 {
            let active = cur.read_u8().map_err(|e| e.to_string())?;
            if active == 0 {
                break;
            }
            let sprite_id = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            let display_name = read_7bit_string(&mut cur).map_err(|e| e.to_string())?;
            let px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let homeless = cur.read_u8().map_err(|e| e.to_string())? != 0;
            let home_x = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            let home_y = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            if self.meta.version >= 213 && cur.read_u8().map_err(|e| e.to_string())? != 0 {
                let _ = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            }
            out.push(NpcEntry {
                index: idx,
                sprite_id,
                display_name,
                tile_x: (px / 16.0).round() as i32,
                tile_y: (py / 16.0).round() as i32,
                homeless,
                home_x,
                home_y,
            });
            idx += 1;
        }
        Ok(out)
    }

    pub fn move_npc(
        &mut self,
        target_index: usize,
        home_x: i32,
        home_y: i32,
        move_position: bool,
        homeless: Option<bool>,
    ) -> Result<String, String> {
        if self.section_offsets.len() < 5 {
            return Err("World has no NPC section.".to_string());
        }
        let s4 = self.section_offsets[4] as usize;
        let base = if self.signs_present { 0 } else { s4 - self.section_offsets[3] as usize };
        let end = if self.section_offsets.len() >= 6 {
            let s5 = self.section_offsets[5] as usize;
            (base + (s5 - s4)).min(self.sections_3_plus_raw.len())
        } else {
            self.sections_3_plus_raw.len()
        };
        let mut cur = Cursor::new(&self.sections_3_plus_raw[base..end]);
        if self.meta.version >= 268 {
            let count = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
            for _ in 0..count {
                let _ = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            }
        }
        let mut idx = 0usize;
        while cur.position() < (end - base) as u64 {
            let active = cur.read_u8().map_err(|e| e.to_string())?;
            if active == 0 {
                break;
            }
            let _sprite_id = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            let display_name = read_7bit_string(&mut cur).map_err(|e| e.to_string())?;
            let pos_off = base + cur.position() as usize;
            let _px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let homeless_off = base + cur.position() as usize;
            let _hm = cur.read_u8().map_err(|e| e.to_string())?;
            let home_off = base + cur.position() as usize;
            let _hx = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _hy = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            if self.meta.version >= 213 && cur.read_u8().map_err(|e| e.to_string())? != 0 {
                let _ = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            }
            if idx == target_index {
                if move_position {
                    let px = (home_x as f32) * 16.0;
                    let py = ((home_y - 2) as f32) * 16.0;
                    self.sections_3_plus_raw[pos_off..pos_off + 4].copy_from_slice(&px.to_le_bytes());
                    self.sections_3_plus_raw[pos_off + 4..pos_off + 8].copy_from_slice(&py.to_le_bytes());
                }
                if let Some(hl) = homeless {
                    self.sections_3_plus_raw[homeless_off] = u8::from(hl);
                }
                self.sections_3_plus_raw[home_off..home_off + 4].copy_from_slice(&home_x.to_le_bytes());
                self.sections_3_plus_raw[home_off + 4..home_off + 8].copy_from_slice(&home_y.to_le_bytes());
                return Ok(display_name);
            }
            idx += 1;
        }
        Err(format!("NPC index {target_index} not found (total {idx})"))
    }

    fn boss_flag_rel_offset(&self, name: &str) -> Result<usize, String> {
        let slime_shift = if self.meta.version >= 118 { 1usize } else { 0usize };
        let rel = match name.to_ascii_lowercase().as_str() {
            "eye_of_cthulhu" | "eoc" => 0,
            "evil_boss" | "eow" | "boc" => 1,
            "skeletron" => 2,
            "queen_bee" => 3,
            "destroyer" | "mech_1" => 4,
            "twins" | "mech_2" => 5,
            "skeletron_prime" | "mech_3" => 6,
            "plantera" => 8,
            "golem" => 9,
            "king_slime" if self.meta.version >= 118 => 10,
            "hardmode" | "wall_of_flesh" | "wof" => 24 + slime_shift,
            other => {
                return Err(format!(
                    "Unknown vanilla boss flag '{other}' (expected eye_of_cthulhu, evil_boss, skeletron, queen_bee, destroyer, twins, skeletron_prime, plantera, golem, king_slime, hardmode)"
                ))
            }
        };
        Ok(rel)
    }

    pub fn get_vanilla_boss_flags(&self) -> Vec<(String, bool)> {
        let b = self.boss_flags_offset;
        let read = |rel: usize| self.section_0_raw.get(b + rel).copied().unwrap_or(0) != 0;
        let slime_shift = if self.meta.version >= 118 { 1usize } else { 0usize };
        let mut flags = vec![
            ("eye_of_cthulhu".to_string(), read(0)),
            ("evil_boss".to_string(), read(1)),
            ("skeletron".to_string(), read(2)),
            ("queen_bee".to_string(), read(3)),
            ("destroyer".to_string(), read(4)),
            ("twins".to_string(), read(5)),
            ("skeletron_prime".to_string(), read(6)),
            ("plantera".to_string(), read(8)),
            ("golem".to_string(), read(9)),
        ];
        if self.meta.version >= 118 {
            flags.push(("king_slime".to_string(), read(10)));
        }
        flags.push(("hardmode".to_string(), read(24 + slime_shift)));
        flags
    }

    pub fn set_vanilla_boss_flag(&mut self, name: &str, value: bool) -> Result<(), String> {
        let rel = self.boss_flag_rel_offset(name)?;
        let idx = self.boss_flags_offset + rel;
        if idx >= self.section_0_raw.len() {
            return Err("Boss flag offset out of bounds in section 0".to_string());
        }
        self.section_0_raw[idx] = u8::from(value);
        // Keep downed_mech_boss_any (+7) in sync when toggling any mech boss
        if matches!(rel, 4 | 5 | 6) {
            let b = self.boss_flags_offset;
            let any = self.section_0_raw.get(b + 4).copied().unwrap_or(0) != 0
                || self.section_0_raw.get(b + 5).copied().unwrap_or(0) != 0
                || self.section_0_raw.get(b + 6).copied().unwrap_or(0) != 0;
            if b + 7 < self.section_0_raw.len() {
                self.section_0_raw[b + 7] = u8::from(any);
            }
        }
        Ok(())
    }

    fn encode_chests(&self) -> Result<Vec<u8>, WldError> {
        let mut out = Vec::new();
        out.write_i16::<LittleEndian>(self.chests.len() as i16)?;
        if self.meta.version < 294 {
            out.write_i16::<LittleEndian>(self.global_max_items.unwrap_or(40))?;
        }
        for chest in &self.chests {
            out.write_i32::<LittleEndian>(chest.x)?;
            out.write_i32::<LittleEndian>(chest.y)?;
            write_7bit_string(&mut out, &chest.name)?;
            if self.meta.version >= 294 {
                out.write_i32::<LittleEndian>(chest.max_items as i32)?;
            }
            for i in 0..chest.max_items {
                let (stack, item_id, prefix) = chest.items.get(i).copied().unwrap_or((0, 0, 0));
                if stack > 0 {
                    out.write_i16::<LittleEndian>(stack)?;
                    out.write_i32::<LittleEndian>(item_id)?;
                    out.write_u8(prefix)?;
                } else {
                    out.write_i16::<LittleEndian>(0)?;
                }
            }
        }
        Ok(out)
    }

    pub fn signs_supported(&self) -> bool {
        self.signs_present
    }

    fn encode_signs(&self) -> Result<Vec<u8>, WldError> {
        let mut out = Vec::new();
        out.write_i16::<LittleEndian>(self.signs.len() as i16)?;
        for (t, x, y) in &self.signs {
            write_7bit_string(&mut out, t)?;
            out.write_i32::<LittleEndian>(*x)?;
            out.write_i32::<LittleEndian>(*y)?;
        }
        Ok(out)
    }

    #[inline]
    pub fn tile_at(&self, x: usize, y: usize) -> Option<&RawTile> {
        if x >= self.meta.width || y >= self.meta.height {
            return None;
        }
        self.tiles.get(y * self.meta.width + x)
    }

    #[inline]
    pub fn tile_at_mut(&mut self, x: usize, y: usize) -> Option<&mut RawTile> {
        if x >= self.meta.width || y >= self.meta.height {
            return None;
        }
        let w = self.meta.width;
        self.tiles.get_mut(y * w + x)
    }

    fn encode_tiles(&self) -> Result<Vec<u8>, WldError> {
        let width = self.meta.width;
        let height = self.meta.height;
        let version = self.meta.version;
        let mut out = Vec::with_capacity(width * height);

        for x in 0..width {
            let mut y = 0usize;
            while y < height {
                let cell = self.tiles[y * width + x];
                let mut rle = 0usize;
                while y + 1 + rle < height && rle < 65535 && self.tiles[(y + 1 + rle) * width + x] == cell {
                    rle += 1;
                }

                let mut b1 = 0u8;
                let mut b2 = cell.b2_extra & !0x01;
                let mut b3 = cell.b3_extra & !(0x01 | 0x08 | 0x10 | 0x40 | 0x80);
                let b4 = if version >= 269 { cell.b4 } else { 0 };

                if cell.active {
                    b1 |= 0x02;
                    if cell.tile_id > 255 {
                        b1 |= 0x20;
                    }
                    if cell.tile_color != 0 {
                        b3 |= 0x08;
                    }
                }
                if cell.wall_id != 0 {
                    b1 |= 0x04;
                    if cell.wall_color != 0 {
                        b3 |= 0x10;
                    }
                    if version >= 222 && cell.wall_id > 255 {
                        b3 |= 0x40;
                    }
                }
                if cell.liquid_type != LIQUID_NONE && cell.liquid_amount > 0 {
                    let liq_bits = match cell.liquid_type {
                        LIQUID_WATER => 1u8,
                        LIQUID_LAVA => 2u8,
                        LIQUID_HONEY => 3u8,
                        LIQUID_SHIMMER => {
                            b3 |= 0x80;
                            1u8
                        }
                        _ => 0u8,
                    };
                    b1 |= liq_bits << 3;
                }

                if b4 != 0 {
                    b3 |= 0x01;
                }
                if b3 != 0 {
                    b2 |= 0x01;
                }
                if b2 != 0 {
                    b1 |= 0x01;
                }

                if rle > 255 {
                    b1 |= 0x80;
                } else if rle > 0 {
                    b1 |= 0x40;
                }

                out.write_u8(b1)?;
                if (b1 & 0x01) != 0 {
                    out.write_u8(b2)?;
                    if (b2 & 0x01) != 0 {
                        out.write_u8(b3)?;
                        if version >= 269 && (b3 & 0x01) != 0 {
                            out.write_u8(b4)?;
                        }
                    }
                }

                if cell.active {
                    if cell.tile_id > 255 {
                        out.write_u16::<LittleEndian>(cell.tile_id)?;
                    } else {
                        out.write_u8(cell.tile_id as u8)?;
                    }
                    if self.is_frame_important(cell.tile_id) {
                        out.write_i16::<LittleEndian>(cell.frame_x)?;
                        out.write_i16::<LittleEndian>(cell.frame_y)?;
                    }
                    if (b3 & 0x08) != 0 {
                        out.write_u8(cell.tile_color)?;
                    }
                }

                if cell.wall_id != 0 {
                    out.write_u8((cell.wall_id & 0xFF) as u8)?;
                    if (b3 & 0x10) != 0 {
                        out.write_u8(cell.wall_color)?;
                    }
                }

                if cell.liquid_type != LIQUID_NONE && cell.liquid_amount > 0 {
                    out.write_u8(cell.liquid_amount)?;
                }

                if version >= 222 && (b3 & 0x40) != 0 {
                    out.write_u8((cell.wall_id >> 8) as u8)?;
                }

                if rle > 255 {
                    out.write_u16::<LittleEndian>(rle as u16)?;
                } else if rle > 0 {
                    out.write_u8(rle as u8)?;
                }

                y += 1 + rle;
            }
        }

        Ok(out)
    }

    pub fn save(&self, path: &Path, create_backup: bool) -> Result<Option<PathBuf>, WldError> {
        let bak = if create_backup {
            backup_file_once(path)?
        } else {
            None
        };

        let sec1 = self.encode_tiles()?;
        let sec2 = self.encode_chests()?;
        let sec3 = if self.signs_present { self.encode_signs()? } else { Vec::new() };
        let sign_delta = if self.signs_present { sec3.len() as i64 - self.old_signs_len as i64 } else { 0 };
        let old_s0_len = (self.section_offsets[1] - self.section_offsets[0]) as i64;
        let old_s1_len = (self.section_offsets[2] - self.section_offsets[1]) as i64;
        let old_s2_len = if self.section_offsets.len() >= 4 {
            (self.section_offsets[3] - self.section_offsets[2]) as i64
        } else {
            sec2.len() as i64
        };
        let sec0_delta = self.section_0_raw.len() as i64 - old_s0_len;
        let sec1_delta = sec1.len() as i64 - old_s1_len;
        let sec2_delta = sec2.len() as i64 - old_s2_len;

        let mut new_offsets = self.section_offsets.clone();
        new_offsets[1] = (new_offsets[1] as i64 + sec0_delta) as i32;
        new_offsets[2] = (new_offsets[2] as i64 + sec0_delta + sec1_delta) as i32;
        if new_offsets.len() >= 4 {
            for (i, off) in new_offsets.iter_mut().enumerate().skip(3) {
                let extra = if i >= 4 { sign_delta } else { 0 };
                *off = (*off as i64 + sec0_delta + sec1_delta + sec2_delta + extra) as i32;
            }
        }

        let mut buf = Vec::with_capacity(
            new_offsets[0] as usize
                + self.section_0_raw.len()
                + sec1.len()
                + sec2.len()
                + sec3.len()
                + self.sections_3_plus_raw.len(),
        );
        buf.write_i32::<LittleEndian>(self.meta.version)?;
        buf.write_all(b"relogic")?;
        buf.write_u8(2)?;
        buf.write_u32::<LittleEndian>(self.revision)?;
        buf.write_u64::<LittleEndian>(self.favorite)?;
        buf.write_i16::<LittleEndian>(new_offsets.len() as i16)?;
        for off in &new_offsets {
            buf.write_i32::<LittleEndian>(*off)?;
        }
        buf.write_i16::<LittleEndian>(self.frame_important.len() as i16)?;
        buf.write_all(&self.importance_raw)?;
        buf.write_all(&self.section_0_raw)?;
        buf.write_all(&sec1)?;
        buf.write_all(&sec2)?;
        buf.write_all(&sec3)?;
        buf.write_all(&self.sections_3_plus_raw)?;

        // Atomic-ish write via temp sibling then rename
        let tmp = PathBuf::from(format!("{}.tmp", path.to_string_lossy()));
        File::create(&tmp)?.write_all(&buf)?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        fs::rename(&tmp, path)?;
        Ok(bak)
    }
}
