use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::catalog;
use crate::history;
use crate::twld::{
    clear_all_twld_tiles, list_modded_palette as twld_list_palette,
    place_modded_tiles as twld_place_tiles, place_modded_walls as twld_place_walls,
    read_calamity_boss_flags, set_calamity_boss_flag, sync_cleared_tiles, upsert_chest_items,
    ModdedChestSlot,
};
use crate::wld::{EditableWorld, RawTile, LIQUID_HONEY, LIQUID_NONE};

#[derive(Serialize)]
pub struct WorldFileEntry {
    pub name: String,
    pub source: String,
    pub wld_path: String,
    pub twld_path: Option<String>,
    pub has_twld: bool,
}

#[derive(Serialize)]
pub struct WorldInfo {
    pub name: String,
    pub seed: String,
    pub version: i32,
    pub game_mode: i32,
    pub width: usize,
    pub height: usize,
    pub spawn_x: i32,
    pub spawn_y: i32,
    pub dungeon_x: i32,
    pub dungeon_y: i32,
    pub surface_layer: f64,
    pub rock_layer: f64,
    pub is_crimson: bool,
    pub chest_count: usize,
    pub has_twld: bool,
}

#[derive(Serialize)]
pub struct RegionReport {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub solid_tiles: usize,
    pub platforms: usize,
    pub walls: usize,
    pub liquid_tiles: usize,
    pub chests_in_region: usize,
    pub ascii_preview: String,
}

#[derive(Serialize)]
pub struct EditResult {
    pub wld_path: String,
    pub twld_synced: bool,
    pub backup_created: bool,
    pub tiles_modified: usize,
    pub skipped_chests: usize,
    pub summary: String,
}

fn sibling_twld(wld: &Path) -> Option<PathBuf> {
    let p = wld.with_extension("twld");
    p.is_file().then_some(p)
}

pub fn list_worlds() -> Vec<WorldFileEntry> {
    let mut out = Vec::new();
    let Some(docs) = dirs::document_dir() else {
        return out;
    };
    let dirs_to_scan = [
        ("tModLoader", docs.join("My Games").join("Terraria").join("tModLoader").join("Worlds")),
        ("Vanilla", docs.join("My Games").join("Terraria").join("Worlds")),
    ];
    for (source, dir) in dirs_to_scan {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("wld")) != Some(true) {
                continue;
            }
            let twld = sibling_twld(&p).map(|t| t.to_string_lossy().into_owned());
            out.push(WorldFileEntry {
                name: p.file_stem().and_then(|s| s.to_str()).unwrap_or("World").to_string(),
                source: source.to_string(),
                wld_path: p.to_string_lossy().into_owned(),
                has_twld: twld.is_some(),
                twld_path: twld,
            });
        }
    }
    out.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

pub fn get_world_info(wld_path: &Path) -> Result<WorldInfo, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    Ok(WorldInfo {
        name: w.meta.name,
        seed: w.meta.seed,
        version: w.meta.version,
        game_mode: w.meta.game_mode,
        width: w.meta.width,
        height: w.meta.height,
        spawn_x: w.meta.spawn_x,
        spawn_y: w.meta.spawn_y,
        dungeon_x: w.meta.dungeon_x,
        dungeon_y: w.meta.dungeon_y,
        surface_layer: w.meta.surface_layer,
        rock_layer: w.meta.rock_layer,
        is_crimson: w.meta.is_crimson,
        chest_count: w.chest_positions.len(),
        has_twld: sibling_twld(wld_path).is_some(),
    })
}

pub fn inspect_region(wld_path: &Path, x: usize, y: usize, width: usize, height: usize) -> Result<RegionReport, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x0 = x.min(w.meta.width.saturating_sub(1));
    let y0 = y.min(w.meta.height.saturating_sub(1));
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let rw = x1.saturating_sub(x0);
    let rh = y1.saturating_sub(y0);
    let chests = w.protected_chest_cells();

    let mut solid_tiles = 0usize;
    let mut platforms = 0usize;
    let mut walls = 0usize;
    let mut liquid_tiles = 0usize;
    let mut chests_in_region = 0usize;

    for yy in y0..y1 {
        for xx in x0..x1 {
            if let Some(c) = w.tile_at(xx, yy) {
                if c.active {
                    if c.tile_id == 19 {
                        platforms += 1;
                    } else {
                        solid_tiles += 1;
                    }
                }
                if c.wall_id != 0 {
                    walls += 1;
                }
                if c.liquid_type != LIQUID_NONE && c.liquid_amount > 0 {
                    liquid_tiles += 1;
                }
                if chests.contains(&(xx, yy)) {
                    chests_in_region += 1;
                }
            }
        }
    }

    // Downsampled ASCII preview (max 80x40)
    let sx = ((rw + 79) / 80).max(1);
    let sy = ((rh + 39) / 40).max(1);
    let mut preview = String::new();
    for yy in (y0..y1).step_by(sy) {
        for xx in (x0..x1).step_by(sx) {
            let mut ch = '.';
            'cell: for dy in 0..sy {
                for dx in 0..sx {
                    let cx = xx + dx;
                    let cy = yy + dy;
                    if cx >= x1 || cy >= y1 {
                        continue;
                    }
                    if chests.contains(&(cx, cy)) {
                        ch = 'C';
                        break 'cell;
                    }
                    if let Some(t) = w.tile_at(cx, cy) {
                        if t.active {
                            if t.tile_id == 19 {
                                ch = '=';
                            } else {
                                ch = '#';
                                break 'cell;
                            }
                        } else if t.liquid_type != LIQUID_NONE && t.liquid_amount > 0 && ch == '.' {
                            ch = '~';
                        }
                    }
                }
            }
            preview.push(ch);
        }
        preview.push('\n');
    }

    Ok(RegionReport {
        x: x0,
        y: y0,
        width: rw,
        height: rh,
        solid_tiles,
        platforms,
        walls,
        liquid_tiles,
        chests_in_region: chests_in_region / 4,
        ascii_preview: preview,
    })
}

pub fn clear_rect(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    clear_walls: bool,
    clear_liquids: bool,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("clear_rect {width}x{height} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let x1 = (x + width).min(w.meta.width);
    let y1 = (y + height).min(w.meta.height);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for yy in y.min(w.meta.height)..y1 {
        for xx in x.min(w.meta.width)..x1 {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(cell) = w.tile_at_mut(xx, yy) {
                cell.active = false;
                cell.tile_id = 0;
                cell.frame_x = 0;
                cell.frame_y = 0;
                cell.tile_color = 0;
                cell.b2_extra = 0;
                cell.b3_extra = 0;
                cell.b4 = 0;
                if clear_walls {
                    cell.wall_id = 0;
                    cell.wall_color = 0;
                }
                if clear_liquids {
                    cell.liquid_amount = 0;
                    cell.liquid_type = LIQUID_NONE;
                }
                touched.insert((xx, yy));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, clear_walls, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Cleared {}x{} rect at ({}, {})", x1.saturating_sub(x), y1.saturating_sub(y), x, y),
    })
}

pub fn place_platforms(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    rows: usize,
    spacing: usize,
    style: i16,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("place_platforms {rows}x{width} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;
    let fy = style.max(0) * 18;

    for r in 0..rows {
        let py = y + r * spacing.max(1);
        if py >= w.meta.height {
            break;
        }
        for xx in x.min(w.meta.width)..(x + width).min(w.meta.width) {
            if protected.contains(&(xx, py)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(cell) = w.tile_at_mut(xx, py) {
                let wall_id = cell.wall_id;
                let wall_color = cell.wall_color;
                *cell = RawTile::framed(19, 0, fy, wall_id, wall_color);
                touched.insert((xx, py));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Placed {rows} platform row(s) of width {width} starting at ({x}, {y})"),
    })
}

fn stamp_buffs(
    w: &mut EditableWorld,
    protected: &HashSet<(usize, usize)>,
    touched: &mut HashSet<(usize, usize)>,
    x: usize,
    y: usize,
    width: usize,
    rows: usize,
    spacing: usize,
) {
    let campfire_step = 48usize;
    for r in 0..rows {
        let py = y + r * spacing.max(1);
        if py < 2 || py >= w.meta.height {
            continue;
        }
        // Place Campfires (Tile 215, 3x2) + Bast Statues (Tile 506, 2x3) + Peace Candles (Tile 372, 1x1) sitting on each platform row
        let mut cx = x + 12;
        while cx + 4 < x + width && cx + 2 < w.meta.width {
            let mut blocked = false;
            for dy in 1..=2 {
                for dx in 0..3 {
                    if protected.contains(&(cx + dx, py - dy)) {
                        blocked = true;
                    }
                }
            }
            if !blocked {
                for row in 0..2usize {
                    for col in 0..3usize {
                        let tx = cx + col;
                        let ty = (py - 2) + row;
                        if let Some(cell) = w.tile_at_mut(tx, ty) {
                            let (wid, wc) = (cell.wall_id, cell.wall_color);
                            *cell = RawTile::framed(215, (col * 18) as i16, (row * 18) as i16, wid, wc);
                            touched.insert((tx, ty));
                        }
                    }
                }
            }
            // Place a Torch every 24 tiles between campfires
            let torch_x = cx + 24;
            if torch_x + 4 < x + width && torch_x < w.meta.width && !protected.contains(&(torch_x, py - 1)) {
                if let Some(cell) = w.tile_at_mut(torch_x, py - 1) {
                    let (wid, wc) = (cell.wall_id, cell.wall_color);
                    *cell = RawTile::framed(4, 0, 0, wid, wc);
                    touched.insert((torch_x, py - 1));
                }
            }
            // Place a Bast Statue (Tile 506, 2x3) every 96 tiles on top of the platform
            if (cx - x) % 96 == 12 && py >= 3 && cx + 8 < x + width && cx + 7 < w.meta.width {
                let bx = cx + 5;
                let mut b_blocked = false;
                for dy in 1..=3 {
                    for dx in 0..2 {
                        if protected.contains(&(bx + dx, py - dy)) {
                            b_blocked = true;
                        }
                    }
                }
                if !b_blocked {
                    for row in 0..3usize {
                        for col in 0..2usize {
                            let tx = bx + col;
                            let ty = (py - 3) + row;
                            if let Some(cell) = w.tile_at_mut(tx, ty) {
                                let (wid, wc) = (cell.wall_id, cell.wall_color);
                                *cell = RawTile::framed(506, (col * 18) as i16, (row * 18) as i16, wid, wc);
                                touched.insert((tx, ty));
                            }
                        }
                    }
                }
            }
            // Place a Peace Candle (Tile 372, 1x1) every 96 tiles
            if (cx - x) % 96 == 12 && cx + 10 < x + width && cx + 9 < w.meta.width && !protected.contains(&(cx + 9, py - 1)) {
                if let Some(cell) = w.tile_at_mut(cx + 9, py - 1) {
                    let (wid, wc) = (cell.wall_id, cell.wall_color);
                    *cell = RawTile::framed(372, 0, 0, wid, wc);
                    touched.insert((cx + 9, py - 1));
                }
            }
            cx += campfire_step;
        }

        // Place Heart Lanterns (Tile 42, style 9 -> 324/342) and Stars in a Bottle (Tile 42, style 10 -> 360/378) beneath upper rows
        if r + 1 < rows && py + 2 < w.meta.height {
            let mut lx = x + 36;
            let mut toggle = false;
            while lx + 4 < x + width && lx < w.meta.width {
                if !protected.contains(&(lx, py + 1)) && !protected.contains(&(lx, py + 2)) {
                    let base_fy = if toggle { 360 } else { 324 };
                    for row in 0..2usize {
                        let ty = py + 1 + row;
                        if let Some(cell) = w.tile_at_mut(lx, ty) {
                            let (wid, wc) = (cell.wall_id, cell.wall_color);
                            *cell = RawTile::framed(42, 0, (base_fy + row * 18) as i16, wid, wc);
                            touched.insert((lx, ty));
                        }
                    }
                    toggle = !toggle;
                }
                lx += 48;
            }
        }
    }
}

pub fn place_arena_buffs(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    rows: usize,
    spacing: usize,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("place_arena_buffs {rows} rows at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let mut touched = HashSet::new();
    stamp_buffs(&mut w, &protected, &mut touched, x, y, width, rows, spacing);
    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests: 0,
        summary: format!("Placed campfires, torches, and heart lanterns across {rows} row(s)"),
    })
}

pub fn build_arena(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    platform_spacing: usize,
    clear_walls: bool,
    place_buffs: bool,
    border_tile: Option<u16>,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("build_arena {width}x{height} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let x0 = x.min(w.meta.width);
    let y0 = y.min(w.meta.height);
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let spacing = platform_spacing.max(6);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    // 1. Excavate arena box
    for yy in y0..y1 {
        for xx in x0..x1 {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(cell) = w.tile_at_mut(xx, yy) {
                cell.active = false;
                cell.tile_id = 0;
                cell.frame_x = 0;
                cell.frame_y = 0;
                cell.tile_color = 0;
                cell.b2_extra = 0;
                cell.b3_extra = 0;
                cell.b4 = 0;
                cell.liquid_amount = 0;
                cell.liquid_type = LIQUID_NONE;
                if clear_walls {
                    cell.wall_id = 0;
                    cell.wall_color = 0;
                }
                touched.insert((xx, yy));
            }
        }
    }

    // 2. Optional solid border frame
    if let Some(btid) = border_tile {
        for xx in x0..x1 {
            for &by in &[y0, y1.saturating_sub(1)] {
                if !protected.contains(&(xx, by)) {
                    if let Some(c) = w.tile_at_mut(xx, by) {
                        *c = RawTile::solid(btid, c.wall_id, c.wall_color);
                        touched.insert((xx, by));
                    }
                }
            }
        }
        for yy in y0..y1 {
            for &bx in &[x0, x1.saturating_sub(1)] {
                if !protected.contains(&(bx, yy)) {
                    if let Some(c) = w.tile_at_mut(bx, yy) {
                        *c = RawTile::solid(btid, c.wall_id, c.wall_color);
                        touched.insert((bx, yy));
                    }
                }
            }
        }
    }

    // 3. Multi-tier platforms inside the box
    let inner_x = x0 + usize::from(border_tile.is_some());
    let inner_x1 = x1.saturating_sub(usize::from(border_tile.is_some()));
    let inner_w = inner_x1.saturating_sub(inner_x);
    let first_row_y = y0 + spacing;
    let mut rows = 0usize;
    let mut py = first_row_y;
    while py + 2 < y1 {
        for xx in inner_x..inner_x1 {
            if protected.contains(&(xx, py)) {
                continue;
            }
            if let Some(c) = w.tile_at_mut(xx, py) {
                *c = RawTile::framed(19, 0, 0, c.wall_id, c.wall_color);
                touched.insert((xx, py));
            }
        }
        rows += 1;
        py += spacing;
    }

    // 4. Buff stations (Campfires, Torches, Heart Lanterns)
    if place_buffs && rows > 0 {
        stamp_buffs(&mut w, &protected, &mut touched, inner_x, first_row_y, inner_w, rows, spacing);
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, clear_walls, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!(
            "Built {}x{} arena at ({}, {}) with {} platform row(s){}",
            x1.saturating_sub(x0),
            y1.saturating_sub(y0),
            x0,
            y0,
            rows,
            if place_buffs { " + buff stations" } else { "" }
        ),
    })
}

pub fn clone_world(source_wld: &Path, new_name: &str) -> Result<WorldFileEntry, String> {
    if !source_wld.is_file() {
        return Err(format!("Source world not found: {}", source_wld.display()));
    }
    let safe_stem: String = new_name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if safe_stem.is_empty() {
        return Err("Invalid target world name".into());
    }
    let parent = source_wld.parent().ok_or("Source world has no parent folder")?;
    let dst_wld = parent.join(format!("{safe_stem}.wld"));

    let mut w = EditableWorld::load(source_wld).map_err(|e| e.to_string())?;
    w.rename_world(new_name.trim()).map_err(|e| e.to_string())?;
    w.save(&dst_wld, false).map_err(|e| e.to_string())?;

    let mut dst_twld_str = None;
    if let Some(src_twld) = sibling_twld(source_wld) {
        let dst_twld = parent.join(format!("{safe_stem}.twld"));
        fs::copy(&src_twld, &dst_twld).map_err(|e| e.to_string())?;
        dst_twld_str = Some(dst_twld.to_string_lossy().into_owned());
    }

    Ok(WorldFileEntry {
        name: safe_stem,
        source: "Cloned".to_string(),
        wld_path: dst_wld.to_string_lossy().into_owned(),
        has_twld: dst_twld_str.is_some(),
        twld_path: dst_twld_str,
    })
}

/// Restore a world (and sibling `.twld` if backed up) from its `.terra-mcp.bak` backup.
pub fn restore_backup(wld_path: &Path) -> Result<EditResult, String> {
    let wld_bak = PathBuf::from(format!("{}.terra-mcp.bak", wld_path.to_string_lossy()));
    if !wld_bak.is_file() {
        return Err(format!("No backup found at {}", wld_bak.display()));
    }
    fs::copy(&wld_bak, wld_path).map_err(|e| e.to_string())?;

    let twld = wld_path.with_extension("twld");
    let twld_bak = PathBuf::from(format!("{}.terra-mcp.bak", twld.to_string_lossy()));
    let mut twld_synced = false;
    if twld_bak.is_file() {
        fs::copy(&twld_bak, &twld).map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: false,
        tiles_modified: 0,
        skipped_chests: 0,
        summary: "Restored world from .terra-mcp.bak backup".to_string(),
    })
}

/// Dig a vertical hellevator shaft with optional side walls and a rope/platform drop.
pub fn dig_hellevator(
    wld_path: &Path,
    x: usize,
    y_start: usize,
    y_end: Option<usize>,
    shaft_width: usize,
    line_walls: bool,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("dig_hellevator at X={x} Y={y_start}"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let sw = shaft_width.clamp(2, 12);
    let x0 = x.min(w.meta.width.saturating_sub(sw));
    let y0 = y_start.min(w.meta.height);
    let y1 = y_end.unwrap_or(w.meta.height.saturating_sub(150)).min(w.meta.height);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for yy in y0..y1 {
        for xx in x0..x0 + sw {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(c) = w.tile_at_mut(xx, yy) {
                c.active = false;
                c.tile_id = 0;
                c.frame_x = 0;
                c.frame_y = 0;
                c.tile_color = 0;
                c.liquid_amount = 0;
                c.liquid_type = LIQUID_NONE;
                c.b2_extra = 0;
                c.b3_extra = 0;
                c.b4 = 0;
                touched.insert((xx, yy));
            }
        }
        if line_walls {
            if x0 > 0 && !protected.contains(&(x0 - 1, yy)) {
                if let Some(c) = w.tile_at_mut(x0 - 1, yy) {
                    *c = RawTile::solid(38, c.wall_id, c.wall_color);
                    touched.insert((x0 - 1, yy));
                }
            }
            if x0 + sw < w.meta.width && !protected.contains(&(x0 + sw, yy)) {
                if let Some(c) = w.tile_at_mut(x0 + sw, yy) {
                    *c = RawTile::solid(38, c.wall_id, c.wall_color);
                    touched.insert((x0 + sw, yy));
                }
            }
        }
        // Subtle lighting every 20 tiles on the left wall side
        if yy % 20 == 0 && !protected.contains(&(x0, yy)) {
            if let Some(c) = w.tile_at_mut(x0, yy) {
                *c = RawTile::framed(4, 0, 0, c.wall_id, c.wall_color);
                touched.insert((x0, yy));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Dug {sw}-wide hellevator at X={x0} from Y={y0} to Y={y1}"),
    })
}

/// Build an asphalt skybridge (`Tile 198`) or platform skybridge (`Tile 19`) with clear headroom & optional buffs.
pub fn build_skybridge(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    use_asphalt: bool,
    clear_headroom: usize,
    place_buffs: bool,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("build_skybridge width={width} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let x0 = x.min(w.meta.width);
    let x1 = (x0 + width).min(w.meta.width);
    let py = y.min(w.meta.height.saturating_sub(1));
    let y_top = py.saturating_sub(clear_headroom);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for xx in x0..x1 {
        for yy in y_top..py {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(c) = w.tile_at_mut(xx, yy) {
                c.active = false;
                c.tile_id = 0;
                c.frame_x = 0;
                c.frame_y = 0;
                c.tile_color = 0;
                c.liquid_amount = 0;
                c.liquid_type = LIQUID_NONE;
                touched.insert((xx, yy));
            }
        }
        if !protected.contains(&(xx, py)) {
            if let Some(c) = w.tile_at_mut(xx, py) {
                *c = if use_asphalt {
                    RawTile::solid(198, c.wall_id, c.wall_color)
                } else {
                    RawTile::framed(19, 0, 0, c.wall_id, c.wall_color)
                };
                touched.insert((xx, py));
            }
        }
    }

    if place_buffs {
        stamp_buffs(&mut w, &protected, &mut touched, x0, py, x1.saturating_sub(x0), 1, 16);
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!(
            "Built {} skybridge (width {}) at ({}, {})",
            if use_asphalt { "asphalt" } else { "platform" },
            x1.saturating_sub(x0),
            x0,
            py
        ),
    })
}

/// Build a row of compact valid Terraria NPC houses (Wood walls, door, work bench, chair, torch).
pub fn build_npc_houses(
    wld_path: &Path,
    x: usize,
    y: usize,
    count: usize,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("build_npc_houses count={count} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let house_w = 10usize;
    let house_h = 6usize; // 5 interior + floor/ceiling inclusive => total height 7
    let total_h = house_h + 1;
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for i in 0..count.max(1).min(30) {
        let hx = x + i * (house_w - 1);
        if hx + house_w >= w.meta.width || y + total_h >= w.meta.height {
            break;
        }
        for dy in 0..total_h {
            for dx in 0..house_w {
                let tx = hx + dx;
                let ty = y + dy;
                if protected.contains(&(tx, ty)) {
                    skipped_chests += 1;
                    continue;
                }
                let is_border = dy == 0 || dy == house_h || dx == 0 || dx == house_w - 1;
                let is_door = dx == 0 && (dy == house_h - 3 || dy == house_h - 2 || dy == house_h - 1);
                if let Some(c) = w.tile_at_mut(tx, ty) {
                    if is_door {
                        let drow = dy - (house_h - 3);
                        *c = RawTile::framed(10, 0, (drow * 18) as i16, 4, 0);
                    } else if is_border {
                        *c = RawTile::solid(30, 0, 0);
                    } else {
                        let mut empty = RawTile::empty();
                        empty.wall_id = 4; // Wood Wall
                        *c = empty;
                    }
                    touched.insert((tx, ty));
                }
            }
        }
        // Work Bench (Tile 18, 2x1) at dx=4,5 dy=house_h-1
        for col in 0..2usize {
            let (tx, ty) = (hx + 4 + col, y + house_h - 1);
            if !protected.contains(&(tx, ty)) {
                if let Some(c) = w.tile_at_mut(tx, ty) {
                    *c = RawTile::framed(18, (col * 18) as i16, 0, 4, 0);
                }
            }
        }
        // Wooden Chair (Tile 15, 1x2) at dx=7 dy=house_h-2..house_h-1
        for row in 0..2usize {
            let (tx, ty) = (hx + 7, y + house_h - 2 + row);
            if !protected.contains(&(tx, ty)) {
                if let Some(c) = w.tile_at_mut(tx, ty) {
                    *c = RawTile::framed(15, 0, (row * 18) as i16, 4, 0);
                }
            }
        }
        // Torch (Tile 4) at dx=5 dy=2
        let (tx, ty) = (hx + 5, y + 2);
        if !protected.contains(&(tx, ty)) {
            if let Some(c) = w.tile_at_mut(tx, ty) {
                *c = RawTile::framed(4, 0, 0, 4, 0);
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, true, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Built {count} NPC house(s) starting at ({x}, {y})"),
    })
}

// === v0.2.0: Modded tiles/walls (#2) ===

#[derive(Serialize)]
pub struct ModdedTileEntry {
    pub mod_name: String,
    pub tile_name: String,
    pub framed: bool,
}

#[derive(Serialize)]
pub struct ModdedWallEntry {
    pub mod_name: String,
    pub wall_name: String,
}

#[derive(Serialize)]
pub struct ModdedPalette {
    pub tile_count: usize,
    pub wall_count: usize,
    pub tiles: Vec<ModdedTileEntry>,
    pub walls: Vec<ModdedWallEntry>,
}

pub fn list_modded_palette(wld_path: &Path) -> Result<ModdedPalette, String> {
    let twld = sibling_twld(wld_path)
        .ok_or_else(|| "No matching .twld file found for this world.".to_string())?;
    let (raw_tiles, raw_walls) = twld_list_palette(&twld).map_err(|e| e.to_string())?;
    let tiles: Vec<ModdedTileEntry> = raw_tiles
        .into_iter()
        .map(|(mod_name, tile_name, framed)| ModdedTileEntry { mod_name, tile_name, framed })
        .collect();
    let walls: Vec<ModdedWallEntry> = raw_walls
        .into_iter()
        .map(|(mod_name, wall_name)| ModdedWallEntry { mod_name, wall_name })
        .collect();
    Ok(ModdedPalette {
        tile_count: tiles.len(),
        wall_count: walls.len(),
        tiles,
        walls,
    })
}

pub fn place_modded_tiles(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    mod_name: &str,
    tile_name: &str,
    framed: bool,
    frame_x: i16,
    frame_y: i16,
    paint: u8,
) -> Result<EditResult, String> {
    let twld = sibling_twld(wld_path)
        .ok_or_else(|| "No matching .twld file found; cannot place modded tiles.".to_string())?;
    let _ = history::push_snapshot(
        wld_path,
        &format!("place_modded_tiles {mod_name}:{tile_name} {width}x{height} at ({x},{y})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let x1 = (x + width).min(w.meta.width);
    let y1 = (y + height).min(w.meta.height);
    let mut coords = HashSet::new();
    let mut skipped_chests = 0usize;

    for yy in y.min(w.meta.height)..y1 {
        for xx in x.min(w.meta.width)..x1 {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(c) = w.tile_at_mut(xx, yy) {
                c.active = false;
                c.tile_id = 0;
                c.frame_x = 0;
                c.frame_y = 0;
                c.tile_color = 0;
                coords.insert((xx, yy));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let (save_type, placed) = twld_place_tiles(
        &twld,
        w.meta.width,
        w.meta.height,
        mod_name,
        tile_name,
        framed,
        frame_x,
        frame_y,
        paint,
        &coords,
    )
    .map_err(|e| e.to_string())?;

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: true,
        backup_created: bak.is_some(),
        tiles_modified: placed,
        skipped_chests,
        summary: format!(
            "Placed {placed} modded tile(s) of {mod_name}:{tile_name} (saveType={save_type}) at ({x},{y})"
        ),
    })
}

pub fn place_modded_walls(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    mod_name: &str,
    wall_name: &str,
    paint: u8,
) -> Result<EditResult, String> {
    let twld = sibling_twld(wld_path)
        .ok_or_else(|| "No matching .twld file found; cannot place modded walls.".to_string())?;
    let _ = history::push_snapshot(
        wld_path,
        &format!("place_modded_walls {mod_name}:{wall_name} {width}x{height} at ({x},{y})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x1 = (x + width).min(w.meta.width);
    let y1 = (y + height).min(w.meta.height);
    let mut coords = HashSet::new();

    for yy in y.min(w.meta.height)..y1 {
        for xx in x.min(w.meta.width)..x1 {
            if let Some(c) = w.tile_at_mut(xx, yy) {
                c.wall_id = 0;
                c.wall_color = 0;
                coords.insert((xx, yy));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let (save_type, placed) = twld_place_walls(
        &twld,
        w.meta.width,
        w.meta.height,
        mod_name,
        wall_name,
        paint,
        &coords,
    )
    .map_err(|e| e.to_string())?;

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: true,
        backup_created: bak.is_some(),
        tiles_modified: placed,
        skipped_chests: 0,
        summary: format!(
            "Placed {placed} modded wall(s) of {mod_name}:{wall_name} (saveType={save_type}) at ({x},{y})"
        ),
    })
}

// === v0.2.0: Chest & Boss flag editing (#3) ===

#[derive(Serialize)]
pub struct ChestSlotInfo {
    pub slot: usize,
    pub item_id: i32,
    pub stack: i16,
    pub prefix: u8,
}

#[derive(Serialize)]
pub struct ChestSummary {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub name: String,
    pub max_items: usize,
    pub non_empty_slots: usize,
    pub items: Vec<ChestSlotInfo>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChestSlotEdit {
    pub slot: usize,
    #[serde(default)]
    pub item_id: i32,
    pub stack: i16,
    #[serde(default)]
    pub prefix: u8,
    #[serde(default)]
    pub mod_name: Option<String>,
    #[serde(default)]
    pub item_name: Option<String>,
}

pub fn list_chests(
    wld_path: &Path,
    query: Option<&str>,
    limit: usize,
) -> Result<Vec<ChestSummary>, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let q = query.map(|s| s.to_ascii_lowercase());
    let mut out = Vec::new();
    for (idx, chest) in w.chests.iter().enumerate() {
        if let Some(ref needle) = q {
            let name_hit = chest.name.to_ascii_lowercase().contains(needle);
            let coord_hit = format!("{},{}", chest.x, chest.y).contains(needle);
            if !name_hit && !coord_hit {
                continue;
            }
        }
        let items: Vec<ChestSlotInfo> = chest
            .items
            .iter()
            .enumerate()
            .filter_map(|(slot, &(stack, item_id, prefix))| {
                (stack > 0).then_some(ChestSlotInfo {
                    slot,
                    item_id,
                    stack,
                    prefix,
                })
            })
            .collect();
        out.push(ChestSummary {
            index: idx,
            x: chest.x,
            y: chest.y,
            name: chest.name.clone(),
            max_items: chest.max_items,
            non_empty_slots: items.len(),
            items,
        });
        if out.len() >= limit.max(1) {
            break;
        }
    }
    Ok(out)
}

pub fn edit_chest(
    wld_path: &Path,
    chest_index: usize,
    rename: Option<&str>,
    set_slots: &[ChestSlotEdit],
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("edit_chest #{chest_index}"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let total_chests = w.chests.len();
    let chest = w
        .chests
        .get_mut(chest_index)
        .ok_or_else(|| format!("Chest index {chest_index} out of range (total {total_chests})"))?;
    if let Some(new_name) = rename {
        chest.name = new_name.to_string();
    }
    let mut changed_slots = 0usize;
    let mut modded_upserts: Vec<ModdedChestSlot> = Vec::new();
    let mut twld_clear_slots: Vec<u8> = Vec::new();
    for edit in set_slots {
        if edit.slot >= chest.max_items {
            return Err(format!(
                "Slot {} out of range for chest #{chest_index} (max_items={})",
                edit.slot, chest.max_items
            ));
        }
        let is_modded = edit
            .mod_name
            .as_deref()
            .map(|m| !m.is_empty() && !m.eq_ignore_ascii_case("Terraria"))
            .unwrap_or(false)
            && edit.item_name.as_deref().map(|n| !n.is_empty()).unwrap_or(false);

        if edit.stack <= 0 {
            chest.items[edit.slot] = (0, 0, 0);
            twld_clear_slots.push(edit.slot as u8);
        } else if is_modded {
            // Modded items live in .twld chests; clear vanilla slot in .wld.
            chest.items[edit.slot] = (0, 0, 0);
            modded_upserts.push(ModdedChestSlot {
                slot: edit.slot as u8,
                mod_name: edit.mod_name.clone().unwrap(),
                item_name: edit.item_name.clone().unwrap(),
                stack: edit.stack as i32,
                prefix: edit.prefix,
            });
        } else if edit.item_id <= 0 {
            chest.items[edit.slot] = (0, 0, 0);
            twld_clear_slots.push(edit.slot as u8);
        } else {
            chest.items[edit.slot] = (edit.stack, edit.item_id, edit.prefix);
            twld_clear_slots.push(edit.slot as u8);
        }
        changed_slots += 1;
    }
    let (cx, cy) = (chest.x, chest.y);
    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if !modded_upserts.is_empty() || !twld_clear_slots.is_empty() {
        if let Some(twld) = sibling_twld(wld_path) {
            let updates = if modded_upserts.is_empty() {
                Vec::new()
            } else {
                vec![(cx, cy, modded_upserts)]
            };
            let clears = if twld_clear_slots.is_empty() {
                Vec::new()
            } else {
                vec![(cx, cy, twld_clear_slots)]
            };
            let _ = upsert_chest_items(&twld, &updates, &clears).map_err(|e| e.to_string())?;
            twld_synced = true;
        } else if !modded_upserts.is_empty() {
            return Err("Modded chest items require a matching .twld file.".to_string());
        }
    }
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: changed_slots,
        skipped_chests: 0,
        summary: format!(
            "Updated chest #{chest_index} at ({cx},{cy}): {changed_slots} slot(s) edited{}",
            if rename.is_some() { " + renamed" } else { "" }
        ),
    })
}

#[derive(Serialize)]
pub struct BossFlagsReport {
    pub vanilla: Vec<(String, bool)>,
    pub calamity_downed_flags: Vec<String>,
}

pub fn get_boss_flags(wld_path: &Path) -> Result<BossFlagsReport, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let calamity_downed_flags = sibling_twld(wld_path)
        .map(|t| read_calamity_boss_flags(&t))
        .unwrap_or_default();
    Ok(BossFlagsReport {
        vanilla: w.get_vanilla_boss_flags(),
        calamity_downed_flags,
    })
}

pub fn set_boss_flag(wld_path: &Path, boss: &str, downed: bool) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("set_boss_flag {boss}={downed}"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    match w.set_vanilla_boss_flag(boss, downed) {
        Ok(()) => {
            let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
            Ok(EditResult {
                wld_path: wld_path.to_string_lossy().into_owned(),
                twld_synced: false,
                backup_created: bak.is_some(),
                tiles_modified: 1,
                skipped_chests: 0,
                summary: format!("Set vanilla boss flag '{boss}' = {downed}"),
            })
        }
        Err(_) => {
            // Fall back to Calamity DownedBossSystem flag in .twld
            let twld = sibling_twld(wld_path).ok_or_else(|| {
                format!("Unknown vanilla boss flag '{boss}' and no .twld file present for Calamity flags.")
            })?;
            let changed = set_calamity_boss_flag(&twld, boss, downed).map_err(|e| e.to_string())?;
            Ok(EditResult {
                wld_path: wld_path.to_string_lossy().into_owned(),
                twld_synced: true,
                backup_created: false,
                tiles_modified: usize::from(changed),
                skipped_chests: 0,
                summary: format!(
                    "{} Calamity boss flag '{boss}' = {downed}",
                    if changed { "Updated" } else { "Unchanged" }
                ),
            })
        }
    }
}

// === v0.2.0: Wiring, Actuators & Teleporters (#4) ===

fn bresenham(x0: isize, y0: isize, x1: isize, y1: isize) -> Vec<(isize, isize)> {
    let mut pts = Vec::new();
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        pts.push((x, y));
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
    pts
}

pub fn place_wire_line(
    wld_path: &Path,
    x1: usize,
    y1: usize,
    x2: usize,
    y2: usize,
    color: &str,
    add_actuators: bool,
    set_inactive: bool,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(
        wld_path,
        &format!("place_wire_line {color} ({x1},{y1})->({x2},{y2})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let mut count = 0usize;
    for (px, py) in bresenham(x1 as isize, y1 as isize, x2 as isize, y2 as isize) {
        if px < 0 || py < 0 {
            continue;
        }
        if let Some(c) = w.tile_at_mut(px as usize, py as usize) {
            c.set_wire(color, true)?;
            if add_actuators {
                c.set_actuator(true, set_inactive);
            }
            count += 1;
        }
    }
    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        backup_created: bak.is_some(),
        tiles_modified: count,
        skipped_chests: 0,
        summary: format!("Placed {count} {color} wire tile(s) from ({x1},{y1}) to ({x2},{y2})"),
    })
}

pub fn place_teleporter_pair(
    wld_path: &Path,
    x1: usize,
    y1: usize,
    x2: usize,
    y2: usize,
    wire_color: &str,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(
        wld_path,
        &format!("place_teleporter_pair ({x1},{y1})<->({x2},{y2})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for &(tx, ty) in &[(x1, y1), (x2, y2)] {
        if tx + 2 >= w.meta.width || ty >= w.meta.height {
            return Err(format!("Teleporter position ({tx},{ty}) out of bounds"));
        }
        // Teleporter: Tile 235 (3x1, frameX=0/18/36, frameY=0)
        for col in 0..3usize {
            let cx = tx + col;
            if protected.contains(&(cx, ty)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(c) = w.tile_at_mut(cx, ty) {
                let mut t = RawTile::framed(235, (col * 18) as i16, 0, c.wall_id, c.wall_color);
                t.set_wire(wire_color, true)?;
                *c = t;
                touched.insert((cx, ty));
            }
        }
        // Switch: Tile 136 (1x1) on center-left above teleporter
        if ty > 0 && !protected.contains(&(tx, ty - 1)) {
            if let Some(c) = w.tile_at_mut(tx, ty - 1) {
                let mut s = RawTile::framed(136, 0, 0, c.wall_id, c.wall_color);
                s.set_wire(wire_color, true)?;
                *c = s;
                touched.insert((tx, ty - 1));
            }
        }
    }

    // Orthogonal wire run: (x1,y1) -> (x2,y1) -> (x2,y2)
    let mut wire_count = 0usize;
    let x_lo = x1.min(x2);
    let x_hi = x1.max(x2);
    for xx in x_lo..=x_hi {
        if let Some(c) = w.tile_at_mut(xx, y1) {
            c.set_wire(wire_color, true)?;
            wire_count += 1;
        }
    }
    let y_lo = y1.min(y2);
    let y_hi = y1.max(y2);
    for yy in y_lo..=y_hi {
        if let Some(c) = w.tile_at_mut(x2, yy) {
            c.set_wire(wire_color, true)?;
            wire_count += 1;
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len() + wire_count,
        skipped_chests,
        summary: format!(
            "Placed linked teleporter pair at ({x1},{y1}) <-> ({x2},{y2}) with {wire_color} wire ({wire_count} wire tiles)"
        ),
    })
}

// === v0.2.0: Slopes, Half-blocks, Paints & Coatings (#5) ===

pub fn set_tile_shape(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    shape: u8,
) -> Result<EditResult, String> {
    if shape > 5 {
        return Err(format!("Invalid shape {shape} (0=normal,1=half,2=down-right,3=down-left,4=up-right,5=up-left)"));
    }
    let _ = history::push_snapshot(
        wld_path,
        &format!("set_tile_shape shape={shape} {width}x{height} at ({x},{y})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x1 = (x + width).min(w.meta.width);
    let y1 = (y + height).min(w.meta.height);
    let mut count = 0usize;
    for yy in y.min(w.meta.height)..y1 {
        for xx in x.min(w.meta.width)..x1 {
            if let Some(c) = w.tile_at_mut(xx, yy) {
                if c.active {
                    c.set_shape(shape)?;
                    count += 1;
                }
            }
        }
    }
    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        backup_created: bak.is_some(),
        tiles_modified: count,
        skipped_chests: 0,
        summary: format!("Set shape={shape} on {count} active tile(s) at ({x},{y})"),
    })
}

pub fn paint_region(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    tile_paint: Option<u8>,
    wall_paint: Option<u8>,
    echo_block: Option<bool>,
    echo_wall: Option<bool>,
    illuminant_block: Option<bool>,
    illuminant_wall: Option<bool>,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("paint_region {width}x{height} at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x1 = (x + width).min(w.meta.width);
    let y1 = (y + height).min(w.meta.height);
    let mut count = 0usize;
    for yy in y.min(w.meta.height)..y1 {
        for xx in x.min(w.meta.width)..x1 {
            if let Some(c) = w.tile_at_mut(xx, yy) {
                let mut touched = false;
                if let Some(tp) = tile_paint {
                    if c.active {
                        c.tile_color = tp;
                        touched = true;
                    }
                }
                if let Some(wp) = wall_paint {
                    if c.wall_id != 0 {
                        c.wall_color = wp;
                        touched = true;
                    }
                }
                if echo_block.is_some()
                    || echo_wall.is_some()
                    || illuminant_block.is_some()
                    || illuminant_wall.is_some()
                {
                    c.set_coating(echo_block, echo_wall, illuminant_block, illuminant_wall);
                    touched = true;
                }
                if touched {
                    count += 1;
                }
            }
        }
    }
    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced: false,
        backup_created: bak.is_some(),
        tiles_modified: count,
        skipped_chests: 0,
        summary: format!("Painted/coated {count} tile(s) in {width}x{height} region at ({x},{y})"),
    })
}

// === v0.2.0: Honey pockets, Sunflowers & Minecart tracks (#6) ===

pub fn place_honey_pocket(
    wld_path: &Path,
    x: usize,
    y: usize,
    inner_width: usize,
    inner_height: usize,
) -> Result<EditResult, String> {
    let iw = inner_width.max(1);
    let ih = inner_height.max(1);
    let _ = history::push_snapshot(
        wld_path,
        &format!("place_honey_pocket {iw}x{ih} at ({x},{y})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let total_w = iw + 2;
    let total_h = ih + 2;
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for dy in 0..total_h {
        for dx in 0..total_w {
            let tx = x + dx;
            let ty = y + dy;
            if tx >= w.meta.width || ty >= w.meta.height {
                continue;
            }
            if protected.contains(&(tx, ty)) {
                skipped_chests += 1;
                continue;
            }
            let is_border = dy == 0 || dy == total_h - 1 || dx == 0 || dx == total_w - 1;
            if let Some(c) = w.tile_at_mut(tx, ty) {
                if is_border {
                    // Bubble Block: Tile 379
                    *c = RawTile::solid(379, c.wall_id, c.wall_color);
                } else {
                    let mut h = RawTile::empty();
                    h.wall_id = c.wall_id;
                    h.wall_color = c.wall_color;
                    h.liquid_type = LIQUID_HONEY;
                    h.liquid_amount = 255;
                    *c = h;
                }
                touched.insert((tx, ty));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Placed {iw}x{ih} Bubble-enclosed Honey pocket at ({x},{y})"),
    })
}

pub fn place_sunflower(wld_path: &Path, x: usize, y: usize) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("place_sunflower at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    if y < 3 || x + 1 >= w.meta.width || y + 1 >= w.meta.height {
        return Err(format!("Sunflower position ({x},{y}) out of bounds (needs y >= 3)"));
    }
    let protected = w.protected_chest_cells();
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    // 2 Grass blocks (Tile 2) underneath at y+1
    for col in 0..2usize {
        let (tx, ty) = (x + col, y + 1);
        if protected.contains(&(tx, ty)) {
            skipped_chests += 1;
            continue;
        }
        if let Some(c) = w.tile_at_mut(tx, ty) {
            *c = RawTile::solid(2, c.wall_id, c.wall_color);
            touched.insert((tx, ty));
        }
    }
    // Sunflower (Tile 27, 2x4) at (x..=x+1, y-3..=y)
    for row in 0..4usize {
        for col in 0..2usize {
            let (tx, ty) = (x + col, y - 3 + row);
            if protected.contains(&(tx, ty)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(c) = w.tile_at_mut(tx, ty) {
                *c = RawTile::framed(27, (col * 18) as i16, (row * 18) as i16, c.wall_id, c.wall_color);
                touched.insert((tx, ty));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!("Placed Sunflower on Grass base at ({x},{y})"),
    })
}

pub fn place_minecart_track(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    clear_headroom: usize,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(
        wld_path,
        &format!("place_minecart_track width={width} at ({x},{y})"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let x1 = (x + width).min(w.meta.width);
    let y_top = y.saturating_sub(clear_headroom);
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for xx in x.min(w.meta.width)..x1 {
        for yy in y_top..y {
            if protected.contains(&(xx, yy)) {
                skipped_chests += 1;
                continue;
            }
            if let Some(c) = w.tile_at_mut(xx, yy) {
                c.active = false;
                c.tile_id = 0;
                c.frame_x = 0;
                c.frame_y = 0;
                c.tile_color = 0;
                c.liquid_amount = 0;
                c.liquid_type = LIQUID_NONE;
                touched.insert((xx, yy));
            }
        }
        if y < w.meta.height && !protected.contains(&(xx, y)) {
            if let Some(c) = w.tile_at_mut(xx, y) {
                // Minecart Track: Tile 314 (horizontal frameX=0, frameY=0)
                *c = RawTile::framed(314, 0, 0, c.wall_id, c.wall_color);
                touched.insert((xx, y));
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests,
        summary: format!(
            "Placed {} minecart track tile(s) at ({x},{y}) with headroom={clear_headroom}",
            x1.saturating_sub(x)
        ),
    })
}

// === v0.3.0: Clear World, Place Chest & All-Items Storage Hall Builder ===

pub fn clear_world(
    wld_path: &Path,
    clear_walls: bool,
    clear_liquids: bool,
    clear_chests: bool,
    keep_spawn_platform: bool,
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, "clear_world")?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let total = w.meta.width * w.meta.height;
    let protected = if clear_chests {
        HashSet::new()
    } else {
        w.protected_chest_cells()
    };

    for y in 0..w.meta.height {
        for x in 0..w.meta.width {
            if protected.contains(&(x, y)) {
                continue;
            }
            if let Some(cell) = w.tile_at_mut(x, y) {
                cell.active = false;
                cell.tile_id = 0;
                cell.frame_x = 0;
                cell.frame_y = 0;
                cell.tile_color = 0;
                cell.b2_extra = 0;
                cell.b3_extra = 0;
                cell.b4 = 0;
                if clear_walls {
                    cell.wall_id = 0;
                    cell.wall_color = 0;
                }
                if clear_liquids {
                    cell.liquid_amount = 0;
                    cell.liquid_type = LIQUID_NONE;
                }
            }
        }
    }

    if clear_chests {
        w.chests.clear();
        w.chest_positions.clear();
    }

    if keep_spawn_platform {
        let sx = w.meta.spawn_x.max(10) as usize;
        let sy = w.meta.spawn_y.max(2) as usize;
        let x0 = sx.saturating_sub(10);
        let x1 = (sx + 10).min(w.meta.width.saturating_sub(1));
        for xx in x0..=x1 {
            if let Some(c) = w.tile_at_mut(xx, sy) {
                *c = RawTile::solid(30, c.wall_id, c.wall_color);
            }
        }
        for tx in [x0, sx, x1] {
            if sy > 0 {
                if let Some(c) = w.tile_at_mut(tx, sy - 1) {
                    *c = RawTile::framed(4, 0, 0, c.wall_id, c.wall_color);
                }
            }
        }
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        clear_all_twld_tiles(&twld, w.meta.width, w.meta.height, clear_walls, clear_chests)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: total,
        skipped_chests: protected.len() / 4,
        summary: format!(
            "Cleared entire {}x{} world (walls={}, liquids={}, chests={}, spawn_platform={})",
            w.meta.width, w.meta.height, clear_walls, clear_liquids, clear_chests, keep_spawn_platform
        ),
    })
}

pub fn place_chest(
    wld_path: &Path,
    x: usize,
    y: usize,
    name: &str,
    style: i16,
    items: &[ChestSlotEdit],
) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, &format!("place_chest '{name}' at ({x},{y})"))?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;

    // Ensure 2 solid support tiles underneath the chest if air
    if y + 2 < w.meta.height {
        for dx in 0..2usize {
            let tx = x + dx;
            if let Some(c) = w.tile_at_mut(tx, y + 2) {
                if !c.active {
                    *c = RawTile::solid(30, c.wall_id, c.wall_color);
                }
            }
        }
    }

    let chest_idx = w.add_chest(x as i32, y as i32, name.to_string(), style)?;
    let max_items = w.chests[chest_idx].max_items;
    let mut modded_upserts = Vec::new();
    let mut vanilla_count = 0usize;

    for edit in items {
        if edit.slot >= max_items || edit.stack <= 0 {
            continue;
        }
        let is_modded = edit
            .mod_name
            .as_deref()
            .map(|m| !m.is_empty() && !m.eq_ignore_ascii_case("Terraria"))
            .unwrap_or(false)
            && edit.item_name.as_deref().map(|n| !n.is_empty()).unwrap_or(false);

        if is_modded {
            modded_upserts.push(ModdedChestSlot {
                slot: edit.slot as u8,
                mod_name: edit.mod_name.clone().unwrap(),
                item_name: edit.item_name.clone().unwrap(),
                stack: edit.stack as i32,
                prefix: edit.prefix,
            });
        } else if edit.item_id > 0 {
            w.chests[chest_idx].items[edit.slot] = (edit.stack, edit.item_id, edit.prefix);
            vanilla_count += 1;
        }
    }

    let mut footprint = HashSet::new();
    for dy in 0..2usize {
        for dx in 0..2usize {
            footprint.insert((x + dx, y + dy));
        }
    }
    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &footprint, false, true)
            .map_err(|e| e.to_string())?;
        if !modded_upserts.is_empty() {
            let _ = upsert_chest_items(&twld, &[(x as i32, y as i32, modded_upserts.clone())], &[])
                .map_err(|e| e.to_string())?;
        }
        twld_synced = true;
    } else if !modded_upserts.is_empty() {
        return Err("Modded chest items require a matching .twld file.".to_string());
    }

    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: 4 + vanilla_count + modded_upserts.len(),
        skipped_chests: 0,
        summary: format!(
            "Placed chest #{chest_idx} '{name}' at ({x},{y}) with {vanilla_count} vanilla + {} modded item(s)",
            modded_upserts.len()
        ),
    })
}

#[derive(Serialize)]
pub struct StorageHallResult {
    pub wld_path: String,
    pub twld_synced: bool,
    pub chests_created: usize,
    pub vanilla_items_placed: usize,
    pub modded_items_placed: usize,
    pub floors: usize,
    pub hall_x: usize,
    pub hall_y: usize,
    pub hall_width: usize,
    pub hall_height: usize,
    pub categories: Vec<String>,
    pub summary: String,
}

enum HallItem {
    Vanilla(i32),
    Modded { mod_name: String, item_name: String },
}

pub fn build_all_items_storage(
    wld_path: &Path,
    x: Option<usize>,
    y: Option<usize>,
    include_vanilla: bool,
    mods: &[String],
    stack_size: i32,
    chests_per_row: usize,
    floor_tile: u16,
    wall_id: u16,
    chest_style: i16,
    include_debug: bool,
) -> Result<StorageHallResult, String> {
    let twld_opt = sibling_twld(wld_path);
    if !mods.is_empty() && twld_opt.is_none() {
        return Err("Cannot populate modded items without a matching .twld file.".to_string());
    }

    let stack = stack_size.clamp(1, 9999);
    let mut batches: Vec<(String, Vec<HallItem>)> = Vec::new();
    let mut category_labels: Vec<String> = Vec::new();
    let mut vanilla_items_placed = 0usize;
    let mut modded_items_placed = 0usize;

    // 1. Collect vanilla items in chunks of 40
    if include_vanilla {
        let v_items = catalog::load_vanilla_items(Some(wld_path));
        vanilla_items_placed = v_items.len();
        category_labels.push(format!("Terraria Vanilla ({vanilla_items_placed} items)"));
        for chunk in v_items.chunks(40) {
            let first = chunk.first().and_then(|c| c.item_id).unwrap_or(1);
            let last = chunk.last().and_then(|c| c.item_id).unwrap_or(first);
            let label = format!("Vanilla {first:04}-{last:04}");
            let items: Vec<HallItem> = chunk
                .iter()
                .filter_map(|c| c.item_id.map(HallItem::Vanilla))
                .collect();
            batches.push((label, items));
        }
    }

    // 2. Collect modded items grouped by category in chunks of 40
    for mod_name in mods {
        let m_items = catalog::load_mod_items(mod_name)?;
        let mut by_cat: std::collections::BTreeMap<String, Vec<catalog::CatalogItem>> =
            std::collections::BTreeMap::new();
        for it in m_items {
            if !include_debug && it.category.eq_ignore_ascii_case("Debug") {
                continue;
            }
            by_cat.entry(it.category.clone()).or_default().push(it);
        }
        let mut mod_total = 0usize;
        for (cat, list) in by_cat {
            mod_total += list.len();
            category_labels.push(format!("{mod_name}: {cat} ({})", list.len()));
            for (ci, chunk) in list.chunks(40).enumerate() {
                let label = format!("{mod_name}: {cat} #{}", ci + 1);
                let items: Vec<HallItem> = chunk
                    .iter()
                    .map(|it| HallItem::Modded {
                        mod_name: it.mod_name.clone(),
                        item_name: it.item_name.clone(),
                    })
                    .collect();
                batches.push((label, items));
            }
        }
        modded_items_placed += mod_total;
    }

    if batches.is_empty() {
        return Err("No items selected (set include_vanilla=true and/or pass mods like ['CalamityMod']).".to_string());
    }

    let chests_created = batches.len();
    let per_row = chests_per_row.clamp(4, 60);
    let floors = (chests_created + per_row - 1) / per_row;
    let floor_h = 6usize; // 1 floor slab + 5 open tiles (2 chest + 3 headroom)
    let margin_x = 4usize;
    let inner_w = per_row * 3 - 1; // 2-wide chest + 1-tile gap
    let hall_w = inner_w + margin_x * 2 + 2; // +2 outer border walls
    let hall_h = floors * floor_h + 2; // +1 ceiling + 1 bottom floor

    let _ = history::push_snapshot(
        wld_path,
        &format!("build_all_items_storage ({chests_created} chests)"),
    )?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;

    if w.chests.len() + chests_created > 8000 {
        return Err(format!(
            "World already has {} chests; adding {chests_created} would exceed the 8000-chest limit.",
            w.chests.len()
        ));
    }

    let hall_x = x.unwrap_or_else(|| (w.meta.spawn_x.max(20) as usize).saturating_sub(hall_w / 2));
    let hall_y = y.unwrap_or_else(|| (w.meta.spawn_y.max(40) as usize).saturating_sub(hall_h.saturating_sub(floor_h)));
    let hall_x = hall_x.min(w.meta.width.saturating_sub(hall_w + 1));
    let hall_y = hall_y.min(w.meta.height.saturating_sub(hall_h + 1));

    let mut touched = HashSet::new();

    // Excavate interior + build border & background walls
    for dy in 0..hall_h {
        for dx in 0..hall_w {
            let tx = hall_x + dx;
            let ty = hall_y + dy;
            let is_outer = dx == 0 || dx == hall_w - 1 || dy == 0 || dy == hall_h - 1;
            let is_floor_slab = dy > 0 && dy % floor_h == 0;
            if let Some(c) = w.tile_at_mut(tx, ty) {
                if is_outer || is_floor_slab {
                    *c = RawTile::solid(floor_tile, wall_id, 0);
                } else {
                    let mut air = RawTile::empty();
                    air.wall_id = wall_id;
                    *c = air;
                }
                touched.insert((tx, ty));
            }
        }
    }

    // Add side stair/platform drop shafts and periodic torches on each floor
    for f in 0..floors {
        let floor_slab_y = hall_y + (f + 1) * floor_h;
        // Openings at left & right interior margins so player can drop/fly between floors
        if f + 1 < floors {
            for gap_dx in [2usize, hall_w - 3] {
                let gx = hall_x + gap_dx;
                if let Some(c) = w.tile_at_mut(gx, floor_slab_y) {
                    *c = RawTile::framed(19, 0, 0, wall_id, 0);
                }
            }
        }
        // Torches along the ceiling of each floor
        let torch_y = hall_y + f * floor_h + 2;
        for dx in (margin_x..hall_w - margin_x).step_by(9) {
            let tx = hall_x + dx;
            if let Some(c) = w.tile_at_mut(tx, torch_y) {
                *c = RawTile::framed(4, 0, 0, wall_id, 0);
            }
        }
    }

    // Place all chests and populate vanilla (.wld) + modded (.twld) slots
    let mut modded_updates: Vec<(i32, i32, Vec<ModdedChestSlot>)> = Vec::new();
    for (idx, (label, items)) in batches.into_iter().enumerate() {
        let row = idx / per_row;
        let col = idx % per_row;
        let cx = hall_x + 1 + margin_x + col * 3;
        let cy = hall_y + (row + 1) * floor_h - 2; // sits cleanly on floor_slab_y

        let chest_idx = w.add_chest(cx as i32, cy as i32, label, chest_style)?;
        let max_items = w.chests[chest_idx].max_items;
        let mut mod_slots = Vec::new();

        for (slot, it) in items.into_iter().enumerate().take(max_items) {
            match it {
                HallItem::Vanilla(id) => {
                    w.chests[chest_idx].items[slot] = (stack.min(i16::MAX as i32) as i16, id, 0);
                }
                HallItem::Modded { mod_name, item_name } => {
                    mod_slots.push(ModdedChestSlot {
                        slot: slot as u8,
                        mod_name,
                        item_name,
                        stack,
                        prefix: 0,
                    });
                }
            }
        }

        if !mod_slots.is_empty() {
            modded_updates.push((cx as i32, cy as i32, mod_slots));
        }
    }

    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = twld_opt {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, true, true)
            .map_err(|e| e.to_string())?;
        if !modded_updates.is_empty() {
            let _ = upsert_chest_items(&twld, &modded_updates, &[]).map_err(|e| e.to_string())?;
        }
        twld_synced = true;
    }

    Ok(StorageHallResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        chests_created,
        vanilla_items_placed,
        modded_items_placed,
        floors,
        hall_x,
        hall_y,
        hall_width: hall_w,
        hall_height: hall_h,
        categories: category_labels,
        summary: format!(
            "Built {hall_w}x{hall_h} storage hall ({floors} floor(s)) at ({hall_x},{hall_y}) with {chests_created} chest(s): {vanilla_items_placed} vanilla + {modded_items_placed} modded item(s) at stack {stack}"
        ),
    })
}


// === v0.3.1: Chest label signs ===

/// Place a 2x2 readable Sign (Tile 55) directly above every named chest, with the chest's name as text.
/// Stale signs (no sign tile at their position) are dropped. Signs are skipped when the space is occupied.
pub fn label_chests(wld_path: &Path, query: Option<&str>) -> Result<EditResult, String> {
    let _ = history::push_snapshot(wld_path, "label_chests")?;
    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    if !w.signs_supported() {
        return Err("This world's sign section could not be parsed; refusing to edit signs.".to_string());
    }

    // Drop stale signs whose tile no longer exists
    let old: Vec<(String, i32, i32)> = std::mem::take(&mut w.signs);
    for (t, sx, sy) in old {
        let ok = w
            .tile_at(sx.max(0) as usize, sy.max(0) as usize)
            .map(|c| c.active && matches!(c.tile_id, 55 | 85 | 425))
            .unwrap_or(false);
        if ok {
            w.signs.push((t, sx, sy));
        }
    }

    let q = query.map(|s| s.to_ascii_lowercase());
    let chests: Vec<(i32, i32, String)> = w.chests.iter().map(|c| (c.x, c.y, c.name.clone())).collect();
    let mut touched = HashSet::new();
    let mut placed = 0usize;
    let mut skipped = 0usize;

    for (cx, cy, name) in chests {
        if name.trim().is_empty() || cx < 0 || cy < 2 {
            continue;
        }
        if let Some(q) = &q {
            if !name.to_ascii_lowercase().contains(q) {
                continue;
            }
        }
        let (sx, sy) = (cx as usize, (cy - 2) as usize);
        let mut free = true;
        for dy in 0..2usize {
            for dx in 0..2usize {
                match w.tile_at(sx + dx, sy + dy) {
                    Some(c) if !c.active => {}
                    _ => free = false,
                }
            }
        }
        if !free {
            skipped += 1;
            continue;
        }
        for dy in 0..2usize {
            for dx in 0..2usize {
                if let Some(c) = w.tile_at_mut(sx + dx, sy + dy) {
                    let (wid, wc) = (c.wall_id, c.wall_color);
                    *c = RawTile::framed(55, (dx * 18) as i16, (dy * 18) as i16, wid, wc);
                    touched.insert((sx + dx, sy + dy));
                }
            }
        }
        w.signs.retain(|(_, x, y)| !(*x == sx as i32 && *y == sy as i32));
        w.signs.push((name, sx as i32, sy as i32));
        placed += 1;
    }

    let bak = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, false, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }
    Ok(EditResult {
        wld_path: wld_path.to_string_lossy().into_owned(),
        twld_synced,
        backup_created: bak.is_some(),
        tiles_modified: touched.len(),
        skipped_chests: skipped,
        summary: format!("Placed {placed} label sign(s) above chests ({skipped} skipped, space occupied)"),
    })
}
