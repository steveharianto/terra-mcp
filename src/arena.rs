use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::twld::sync_cleared_tiles;
use crate::wld::{EditableWorld, RawTile, LIQUID_NONE};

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
