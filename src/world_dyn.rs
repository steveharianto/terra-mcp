use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::history;
use crate::twld::{read_all_storage, sync_cleared_tiles, TwldChestItem, TwldStorageNetwork};
use crate::wld::{
    EditableWorld, NpcEntry, RawTile, LIQUID_HONEY, LIQUID_LAVA, LIQUID_NONE, LIQUID_SHIMMER,
    LIQUID_WATER,
};

fn sibling_twld(wld: &Path) -> Option<PathBuf> {
    let p = wld.with_extension("twld");
    p.is_file().then_some(p)
}

fn parse_liquid_name(s: &str) -> Result<u8, String> {
    match s.to_ascii_lowercase().as_str() {
        "none" | "air" | "empty" => Ok(LIQUID_NONE),
        "water" => Ok(LIQUID_WATER),
        "lava" => Ok(LIQUID_LAVA),
        "honey" => Ok(LIQUID_HONEY),
        "shimmer" => Ok(LIQUID_SHIMMER),
        other => Err(format!("Unknown liquid '{other}' (expected none, water, lava, honey, shimmer)")),
    }
}

fn liquid_name(t: u8) -> &'static str {
    match t {
        LIQUID_WATER => "water",
        LIQUID_LAVA => "lava",
        LIQUID_HONEY => "honey",
        LIQUID_SHIMMER => "shimmer",
        _ => "none",
    }
}

fn wire_bit_matches(tile: &RawTile, color: &str) -> bool {
    match color.to_ascii_lowercase().as_str() {
        "red" => (tile.b2_extra & 0x02) != 0,
        "blue" => (tile.b2_extra & 0x04) != 0,
        "green" => (tile.b2_extra & 0x08) != 0,
        "yellow" => (tile.b3_extra & 0x20) != 0,
        "any" => (tile.b2_extra & 0x0E) != 0 || (tile.b3_extra & 0x20) != 0,
        _ => false,
    }
}

#[derive(Serialize)]
pub struct FoundTile {
    pub x: usize,
    pub y: usize,
    pub tile_id: Option<u16>,
    pub wall_id: u16,
    pub liquid: &'static str,
    pub paint: u8,
}

#[derive(Serialize)]
pub struct FindTilesResult {
    pub total_matches: usize,
    pub returned: usize,
    pub matches: Vec<FoundTile>,
}

#[allow(clippy::too_many_arguments)]
pub fn find_tiles(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    tile_id: Option<u16>,
    wall_id: Option<u16>,
    liquid_type: Option<&str>,
    wire_color: Option<&str>,
    paint: Option<u8>,
    limit: usize,
) -> Result<FindTilesResult, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let liq_filter = match liquid_type {
        Some(s) => Some(parse_liquid_name(s)?),
        None => None,
    };
    let x0 = x.min(w.meta.width);
    let y0 = y.min(w.meta.height);
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let cap = limit.clamp(1, 500);

    let mut total = 0usize;
    let mut matches = Vec::new();
    for yy in y0..y1 {
        for xx in x0..x1 {
            let Some(c) = w.tile_at(xx, yy) else { continue };
            if let Some(tid) = tile_id {
                if !c.active || c.tile_id != tid {
                    continue;
                }
            }
            if let Some(wid) = wall_id {
                if c.wall_id != wid {
                    continue;
                }
            }
            if let Some(lt) = liq_filter {
                if c.liquid_type != lt || (lt != LIQUID_NONE && c.liquid_amount == 0) {
                    continue;
                }
            }
            if let Some(wc) = wire_color {
                if !wire_bit_matches(c, wc) {
                    continue;
                }
            }
            if let Some(p) = paint {
                if c.tile_color != p && c.wall_color != p {
                    continue;
                }
            }
            total += 1;
            if matches.len() < cap {
                matches.push(FoundTile {
                    x: xx,
                    y: yy,
                    tile_id: c.active.then_some(c.tile_id),
                    wall_id: c.wall_id,
                    liquid: liquid_name(c.liquid_type),
                    paint: c.tile_color,
                });
            }
        }
    }

    Ok(FindTilesResult {
        total_matches: total,
        returned: matches.len(),
        matches,
    })
}

#[derive(Serialize)]
pub struct DynamicEditResult {
    pub wld_path: String,
    pub twld_synced: bool,
    pub tiles_modified: usize,
    pub skipped_chests: usize,
    pub summary: String,
}

#[allow(clippy::too_many_arguments)]
pub fn replace_region(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    match_tile: Option<u16>,
    match_wall: Option<u16>,
    match_liquid: Option<&str>,
    set_tile: Option<i32>,
    set_frame_x: i16,
    set_frame_y: i16,
    set_wall: Option<u16>,
    set_liquid_type: Option<&str>,
    set_liquid_amount: u8,
    set_tile_paint: Option<u8>,
    set_wall_paint: Option<u8>,
) -> Result<DynamicEditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("replace_region {width}x{height} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let m_liq = match match_liquid {
        Some(s) => Some(parse_liquid_name(s)?),
        None => None,
    };
    let s_liq = match set_liquid_type {
        Some(s) => Some(parse_liquid_name(s)?),
        None => None,
    };

    let x0 = x.min(w.meta.width);
    let y0 = y.min(w.meta.height);
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for yy in y0..y1 {
        for xx in x0..x1 {
            let Some(c) = w.tile_at_mut(xx, yy) else { continue };
            if let Some(mt) = match_tile {
                if !c.active || c.tile_id != mt {
                    continue;
                }
            }
            if let Some(mw) = match_wall {
                if c.wall_id != mw {
                    continue;
                }
            }
            if let Some(ml) = m_liq {
                if c.liquid_type != ml {
                    continue;
                }
            }
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(st) = set_tile {
                if st < 0 {
                    c.active = false;
                    c.tile_id = 0;
                    c.frame_x = 0;
                    c.frame_y = 0;
                } else {
                    c.active = true;
                    c.tile_id = st as u16;
                    c.frame_x = set_frame_x;
                    c.frame_y = set_frame_y;
                }
            }
            if let Some(sw) = set_wall {
                c.wall_id = sw;
            }
            if let Some(sl) = s_liq {
                c.liquid_type = sl;
                c.liquid_amount = if sl == LIQUID_NONE { 0 } else { set_liquid_amount };
            }
            if let Some(tp) = set_tile_paint {
                if c.active {
                    c.tile_color = tp;
                }
            }
            if let Some(wp) = set_wall_paint {
                if c.wall_id != 0 {
                    c.wall_color = wp;
                }
            }
            touched.insert((xx, yy));
        }
    }

    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if set_tile.is_some() || set_wall.is_some() {
        if let Some(twld) = sibling_twld(wld_path) {
            let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, set_wall.is_some(), true)
                .map_err(|e| e.to_string())?;
            twld_synced = true;
        }
    }

    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Replaced {} tile(s) in {width}x{height} region at ({x},{y})", touched.len()),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn set_tile_rect(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    tile_id: Option<i32>,
    frame_x: i16,
    frame_y: i16,
    wall_id: Option<u16>,
    liquid_type: Option<&str>,
    liquid_amount: u8,
    tile_paint: Option<u8>,
    wall_paint: Option<u8>,
    shape: Option<u8>,
    wire_color: Option<&str>,
    has_actuator: Option<bool>,
    inactive: bool,
    echo_block: Option<bool>,
    echo_wall: Option<bool>,
    illuminant_block: Option<bool>,
    illuminant_wall: Option<bool>,
) -> Result<DynamicEditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("set_tile_rect {width}x{height} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let s_liq = match liquid_type {
        Some(s) => Some(parse_liquid_name(s)?),
        None => None,
    };

    let x0 = x.min(w.meta.width);
    let y0 = y.min(w.meta.height);
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for yy in y0..y1 {
        for xx in x0..x1 {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            let Some(c) = w.tile_at_mut(xx, yy) else { continue };
            if let Some(tid) = tile_id {
                if tid < 0 {
                    c.active = false;
                    c.tile_id = 0;
                    c.frame_x = 0;
                    c.frame_y = 0;
                } else {
                    c.active = true;
                    c.tile_id = tid as u16;
                    c.frame_x = frame_x;
                    c.frame_y = frame_y;
                }
            }
            if let Some(wid) = wall_id {
                c.wall_id = wid;
            }
            if let Some(lt) = s_liq {
                c.liquid_type = lt;
                c.liquid_amount = if lt == LIQUID_NONE { 0 } else { liquid_amount };
            }
            if let Some(tp) = tile_paint {
                c.tile_color = tp;
            }
            if let Some(wp) = wall_paint {
                c.wall_color = wp;
            }
            if let Some(sh) = shape {
                c.set_shape(sh)?;
            }
            if let Some(wc) = wire_color {
                c.set_wire(wc, true)?;
            }
            if let Some(act) = has_actuator {
                c.set_actuator(act, inactive);
            }
            c.set_coating(echo_block, echo_wall, illuminant_block, illuminant_wall);
            touched.insert((xx, yy));
        }
    }

    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if tile_id.is_some() || wall_id.is_some() {
        if let Some(twld) = sibling_twld(wld_path) {
            let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, wall_id.is_some(), true)
                .map_err(|e| e.to_string())?;
            twld_synced = true;
        }
    }

    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Updated {} tile(s) in {width}x{height} rect at ({x},{y})", touched.len()),
    })
}

pub fn fill_liquid(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    liquid_type: &str,
    amount: u8,
) -> Result<DynamicEditResult, String> {
    let liq = parse_liquid_name(liquid_type)?;
    let _ = history::push_snapshot(wld_path, &format!("fill_liquid {liquid_type} {width}x{height} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x0 = x.min(w.meta.width);
    let y0 = y.min(w.meta.height);
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let mut count = 0usize;

    for yy in y0..y1 {
        for xx in x0..x1 {
            if let Some(c) = w.tile_at_mut(xx, yy) {
                if !c.active || liq == LIQUID_NONE {
                    c.liquid_type = liq;
                    c.liquid_amount = if liq == LIQUID_NONE { 0 } else { amount };
                    count += 1;
                }
            }
        }
    }
    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        tiles_modified: count,
        skipped_chests: 0,
        summary: format!("Set {liquid_type} (amount={amount}) across {count} tile(s) at ({x},{y})"),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn draw_shape(
    wld_path: &Path,
    shape_kind: &str,
    x: i32,
    y: i32,
    rx: i32,
    ry: i32,
    x2: Option<i32>,
    y2: Option<i32>,
    tile_id: Option<i32>,
    wall_id: Option<u16>,
    filled: bool,
    thickness: i32,
    clear_interior: bool,
) -> Result<DynamicEditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("draw_shape {shape_kind} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let thick = thickness.max(1) as f64;
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    let mut apply = |tx: i32, ty: i32, is_border: bool| {
        if tx < 0 || ty < 0 || tx as usize >= w.meta.width || ty as usize >= w.meta.height {
            return;
        }
        let ux = tx as usize;
        let uy = ty as usize;
        if protected.contains(&(ux, uy)) {
            skipped_chests += 1;
            return;
        }
        if let Some(c) = w.tile_at_mut(ux, uy) {
            if is_border || filled {
                if let Some(tid) = tile_id {
                    if tid < 0 {
                        c.active = false;
                        c.tile_id = 0;
                        c.frame_x = 0;
                        c.frame_y = 0;
                    } else {
                        c.active = true;
                        c.tile_id = tid as u16;
                        c.frame_x = 0;
                        c.frame_y = 0;
                    }
                }
                if let Some(wid) = wall_id {
                    c.wall_id = wid;
                }
            } else if clear_interior {
                c.active = false;
                c.tile_id = 0;
                c.frame_x = 0;
                c.frame_y = 0;
                if let Some(wid) = wall_id {
                    c.wall_id = wid;
                }
            }
            touched.insert((ux, uy));
        }
    };

    match shape_kind.to_ascii_lowercase().as_str() {
        "circle" | "ellipse" | "arch" => {
            let arx = rx.max(1) as f64;
            let ary = if shape_kind.eq_ignore_ascii_case("circle") {
                arx
            } else {
                ry.max(1) as f64
            };
            let is_arch = shape_kind.eq_ignore_ascii_case("arch");
            let inner_rx = (arx - thick).max(0.0);
            let inner_ry = (ary - thick).max(0.0);
            for dy in -(ary as i32)..=(ary as i32) {
                if is_arch && dy > 0 {
                    continue;
                }
                for dx in -(arx as i32)..=(arx as i32) {
                    let outer_d = (dx as f64 * dx as f64) / (arx * arx)
                        + (dy as f64 * dy as f64) / (ary * ary);
                    if outer_d > 1.0 {
                        continue;
                    }
                    let inner_d = if inner_rx > 0.0 && inner_ry > 0.0 {
                        (dx as f64 * dx as f64) / (inner_rx * inner_rx)
                            + (dy as f64 * dy as f64) / (inner_ry * inner_ry)
                    } else {
                        2.0
                    };
                    let is_border = inner_d >= 1.0;
                    if is_border || filled || clear_interior {
                        apply(x + dx, y + dy, is_border);
                    }
                }
            }
        }
        "rect" => {
            let rw = rx.max(1);
            let rh = ry.max(1);
            let t = thick as i32;
            for dy in 0..rh {
                for dx in 0..rw {
                    let is_border = dx < t || dx >= rw - t || dy < t || dy >= rh - t;
                    if is_border || filled || clear_interior {
                        apply(x + dx, y + dy, is_border);
                    }
                }
            }
        }
        "line" => {
            let tx2 = x2.unwrap_or(x + rx);
            let ty2 = y2.unwrap_or(y + ry);
            let dx = (tx2 - x).abs();
            let sx = if x < tx2 { 1 } else { -1 };
            let dy = -(ty2 - y).abs();
            let sy = if y < ty2 { 1 } else { -1 };
            let mut err = dx + dy;
            let (mut cx, mut cy) = (x, y);
            let half = (thick as i32 - 1) / 2;
            loop {
                for oy in -half..=half {
                    for ox in -half..=half {
                        apply(cx + ox, cy + oy, true);
                    }
                }
                if cx == tx2 && cy == ty2 {
                    break;
                }
                let e2 = 2 * err;
                if e2 >= dy { err += dy; cx += sx; }
                if e2 <= dx { err += dx; cy += sy; }
            }
        }
        other => return Err(format!("Unknown shape_kind '{other}' (expected circle, ellipse, arch, rect, line)")),
    }

    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, wall_id.is_some(), true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Drew {shape_kind} at ({x},{y}) touching {} tile(s)", touched.len()),
    })
}

pub fn convert_biome(
    wld_path: &Path,
    target_biome: &str,
    x: Option<usize>,
    y: Option<usize>,
    width: Option<usize>,
    height: Option<usize>,
) -> Result<DynamicEditResult, String> {
    let target = target_biome.to_ascii_lowercase();
    let (stone, grass, sand, ice, hsand, sstone, thorn) = match target.as_str() {
        "pure" | "purity" | "clean" => (1u16, 2u16, 53u16, 161u16, 397u16, 396u16, 0u16),
        "crimson" => (203, 199, 234, 200, 399, 401, 352),
        "corruption" | "corrupt" => (25, 23, 112, 163, 398, 400, 32),
        "hallow" | "hallowed" => (117, 109, 116, 164, 402, 403, 0),
        other => return Err(format!("Unknown target_biome '{other}' (expected pure, crimson, corruption, hallow)")),
    };

    let _ = history::push_snapshot(wld_path, &format!("convert_biome -> {target}"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x0 = x.unwrap_or(0).min(w.meta.width);
    let y0 = y.unwrap_or(0).min(w.meta.height);
    let x1 = width.map(|wd| (x0 + wd).min(w.meta.width)).unwrap_or(w.meta.width);
    let y1 = height.map(|ht| (y0 + ht).min(w.meta.height)).unwrap_or(w.meta.height);
    let mut changed = 0usize;

    for yy in y0..y1 {
        for xx in x0..x1 {
            let Some(c) = w.tile_at_mut(xx, yy) else { continue };
            if c.active {
                let new_id = match c.tile_id {
                    1 | 25 | 203 | 117 => Some(stone),
                    2 | 23 | 199 | 109 => Some(grass),
                    53 | 112 | 234 | 116 => Some(sand),
                    161 | 163 | 200 | 164 => Some(ice),
                    397 | 398 | 399 | 402 => Some(hsand),
                    396 | 400 | 401 | 403 => Some(sstone),
                    32 | 352 => Some(thorn),
                    _ => None,
                };
                if let Some(nid) = new_id {
                    if nid != c.tile_id {
                        if nid == 0 {
                            c.active = false;
                            c.tile_id = 0;
                        } else {
                            c.tile_id = nid;
                        }
                        changed += 1;
                    }
                }
            }
        }
    }

    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        tiles_modified: changed,
        skipped_chests: 0,
        summary: format!("Converted {changed} tile(s) to '{target}' biome"),
    })
}

#[derive(Serialize)]
pub struct StorageHit {
    pub source: String,
    pub chest_index: Option<usize>,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub slot: Option<u8>,
    pub mod_name: String,
    pub item_id: Option<i32>,
    pub item_name: String,
    pub stack: i32,
    pub prefix: u8,
}

#[derive(Serialize)]
pub struct SearchStorageResult {
    pub total_matches: usize,
    pub returned: usize,
    pub magic_storage_networks: usize,
    pub matches: Vec<StorageHit>,
}

pub fn search_all_storage(
    wld_path: &Path,
    query: Option<&str>,
    item_id: Option<i32>,
    mod_name: Option<&str>,
    item_name: Option<&str>,
    limit: usize,
) -> Result<SearchStorageResult, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let q_low = query.map(|s| s.to_ascii_lowercase());
    let m_low = mod_name.map(|s| s.to_ascii_lowercase());
    let n_low = item_name.map(|s| s.to_ascii_lowercase());
    let cap = limit.clamp(1, 500);

    let matches_item = |im: &str, iid: Option<i32>, iname: &str| -> bool {
        if let Some(target_id) = item_id {
            if iid != Some(target_id) {
                return false;
            }
        }
        if let Some(ref mf) = m_low {
            if !im.to_ascii_lowercase().contains(mf) {
                return false;
            }
        }
        if let Some(ref nf) = n_low {
            if !iname.to_ascii_lowercase().contains(nf) {
                return false;
            }
        }
        if let Some(ref qf) = q_low {
            let hit = iname.to_ascii_lowercase().contains(qf)
                || im.to_ascii_lowercase().contains(qf)
                || iid.map(|id| id.to_string() == *qf).unwrap_or(false);
            if !hit {
                return false;
            }
        }
        true
    };

    let mut total = 0usize;
    let mut hits = Vec::new();
    let mut push_hit = |h: StorageHit| {
        total += 1;
        if hits.len() < cap {
            hits.push(h);
        }
    };

    // 1. Vanilla chest items from .wld
    for (idx, c) in w.chests.iter().enumerate() {
        for (slot, &(stack, iid, prefix)) in c.items.iter().enumerate() {
            if stack <= 0 {
                continue;
            }
            let iname = format!("Item_{iid}");
            if matches_item("Terraria", Some(iid), &iname) {
                push_hit(StorageHit {
                    source: "chest".to_string(),
                    chest_index: Some(idx),
                    name: c.name.clone(),
                    x: c.x,
                    y: c.y,
                    slot: Some(slot as u8),
                    mod_name: "Terraria".to_string(),
                    item_id: Some(iid),
                    item_name: iname,
                    stack: stack as i32,
                    prefix,
                });
            }
        }
    }

    // 2. Modded chest items + Magic Storage networks from .twld
    let mut ms_count = 0usize;
    if let Some(twld) = sibling_twld(wld_path) {
        let (twld_chests, ms_nets): (Vec<(i32, i32, Vec<TwldChestItem>)>, Vec<TwldStorageNetwork>) =
            read_all_storage(&twld);
        ms_count = ms_nets.len();

        let by_pos: std::collections::HashMap<(i32, i32), (usize, String)> = w
            .chests
            .iter()
            .enumerate()
            .map(|(i, c)| ((c.x, c.y), (i, c.name.clone())))
            .collect();

        for (cx, cy, items) in twld_chests {
            let (cidx, cname) = by_pos
                .get(&(cx, cy))
                .cloned()
                .unwrap_or((0, String::new()));
            for it in items {
                if it.mod_name.eq_ignore_ascii_case("Terraria") {
                    continue; // already counted from .wld
                }
                if matches_item(&it.mod_name, it.item_id, &it.item_name) {
                    push_hit(StorageHit {
                        source: "chest_modded".to_string(),
                        chest_index: Some(cidx),
                        name: cname.clone(),
                        x: cx,
                        y: cy,
                        slot: Some(it.slot),
                        mod_name: it.mod_name,
                        item_id: it.item_id,
                        item_name: it.item_name,
                        stack: it.stack,
                        prefix: it.prefix,
                    });
                }
            }
        }

        for net in ms_nets {
            for it in net.items {
                if matches_item(&it.mod_name, it.item_id, &it.item_name) {
                    push_hit(StorageHit {
                        source: "magic_storage".to_string(),
                        chest_index: None,
                        name: net.name.clone(),
                        x: net.heart_x,
                        y: net.heart_y,
                        slot: None,
                        mod_name: it.mod_name,
                        item_id: it.item_id,
                        item_name: it.item_name,
                        stack: it.stack,
                        prefix: it.prefix,
                    });
                }
            }
        }
    }

    Ok(SearchStorageResult {
        total_matches: total,
        returned: hits.len(),
        magic_storage_networks: ms_count,
        matches: hits,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn edit_world_header(
    wld_path: &Path,
    name: Option<&str>,
    game_mode: Option<i32>,
    is_crimson: Option<bool>,
    spawn_x: Option<i32>,
    spawn_y: Option<i32>,
    time: Option<f64>,
    day_time: Option<bool>,
    moon_phase: Option<i32>,
    blood_moon: Option<bool>,
    eclipse: Option<bool>,
) -> Result<DynamicEditResult, String> {
    let _ = history::push_snapshot(wld_path, "edit_world_header")?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let mut changed = 0usize;

    if let Some(n) = name {
        w.rename_world(n).map_err(|e| e.to_string())?;
        changed += 1;
    }
    changed += w.edit_header_fields(game_mode, is_crimson, spawn_x, spawn_y, time, day_time, moon_phase, blood_moon, eclipse)?;
    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;

    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        tiles_modified: changed,
        skipped_chests: 0,
        summary: format!("Updated {changed} world header field(s)"),
    })
}

pub fn list_npcs(wld_path: &Path) -> Result<Vec<NpcEntry>, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    w.parse_npcs()
}

pub fn move_npc(
    wld_path: &Path,
    npc_index: usize,
    home_x: i32,
    home_y: i32,
    move_position: bool,
    homeless: Option<bool>,
) -> Result<DynamicEditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("move_npc #{npc_index} -> ({home_x},{home_y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let npc_name = w.move_npc(npc_index, home_x, home_y, move_position, homeless)?;
    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    Ok(DynamicEditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        tiles_modified: 1,
        skipped_chests: 0,
        summary: format!("Moved NPC #{npc_index} '{npc_name}' to ({home_x},{home_y})"),
    })
}
