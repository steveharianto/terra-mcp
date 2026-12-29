use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::history;
use crate::twld::sync_cleared_tiles;
use crate::wld::{EditableWorld, RawTile, LIQUID_NONE};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Blueprint {
    pub name: String,
    pub width: usize,
    pub height: usize,
    /// Row-major `y * width + x`
    pub tiles: Vec<RawTile>,
}

#[derive(Serialize)]
pub struct ExportBlueprintResult {
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub tile_count: usize,
    pub saved_to: Option<String>,
    pub blueprint_json: Option<String>,
}

#[derive(Serialize)]
pub struct ImportBlueprintResult {
    pub name: String,
    pub dst_x: usize,
    pub dst_y: usize,
    pub width: usize,
    pub height: usize,
    pub tiles_modified: usize,
    pub skipped_chests: usize,
    pub twld_synced: bool,
    pub summary: String,
}

fn sibling_twld(wld: &Path) -> Option<std::path::PathBuf> {
    let p = wld.with_extension("twld");
    p.is_file().then_some(p)
}

pub fn export_blueprint(
    wld_path: &Path,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    name: &str,
    out_file: Option<&Path>,
) -> Result<ExportBlueprintResult, String> {
    if width == 0 || height == 0 {
        return Err("Blueprint width and height must be > 0".to_string());
    }
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let x0 = x.min(w.meta.width.saturating_sub(1));
    let y0 = y.min(w.meta.height.saturating_sub(1));
    let x1 = (x0 + width).min(w.meta.width);
    let y1 = (y0 + height).min(w.meta.height);
    let rw = x1.saturating_sub(x0);
    let rh = y1.saturating_sub(y0);

    let mut tiles = Vec::with_capacity(rw * rh);
    for yy in y0..y1 {
        for xx in x0..x1 {
            let cell = w.tile_at(xx, yy).copied().unwrap_or_else(RawTile::empty);
            tiles.push(cell);
        }
    }

    let bp = Blueprint {
        name: name.to_string(),
        width: rw,
        height: rh,
        tiles,
    };
    let json = serde_json::to_string(&bp).map_err(|e| e.to_string())?;

    let saved_to = if let Some(out) = out_file {
        if let Some(parent) = out.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(out, &json).map_err(|e| format!("Failed to write blueprint file: {e}"))?;
        Some(out.to_string_lossy().into_owned())
    } else {
        None
    };

    let inline_json = if saved_to.is_none() || (rw <= 40 && rh <= 40) {
        if rw <= 40 && rh <= 40 {
            Some(json)
        } else if saved_to.is_none() {
            return Err(format!(
                "Blueprint {rw}x{rh} is too large to return inline (max 40x40). Provide 'out_file' to save it to disk."
            ));
        } else {
            None
        }
    } else {
        None
    };

    Ok(ExportBlueprintResult {
        name: bp.name,
        width: rw,
        height: rh,
        tile_count: rw * rh,
        saved_to,
        blueprint_json: inline_json,
    })
}

fn flip_tile_horizontal(mut tile: RawTile) -> RawTile {
    // Flip slope shape bits (0x70) horizontally:
    // 2 (down-right) <-> 3 (down-left), 4 (up-right) <-> 5 (up-left)
    let shape = (tile.b2_extra & 0x70) >> 4;
    let flipped = match shape {
        2 => 3,
        3 => 2,
        4 => 5,
        5 => 4,
        other => other,
    };
    tile.b2_extra = (tile.b2_extra & !0x70) | ((flipped << 4) & 0x70);
    tile
}

pub fn import_blueprint(
    wld_path: &Path,
    blueprint_path_or_json: &str,
    dst_x: usize,
    dst_y: usize,
    flip_x: bool,
    skip_air: bool,
) -> Result<ImportBlueprintResult, String> {
    let raw_json = {
        let trimmed = blueprint_path_or_json.trim();
        if trimmed.starts_with('{') {
            trimmed.to_string()
        } else {
            fs::read_to_string(trimmed)
                .map_err(|e| format!("Failed to read blueprint file '{trimmed}': {e}"))?
        }
    };

    let bp: Blueprint =
        serde_json::from_str(&raw_json).map_err(|e| format!("Invalid blueprint JSON: {e}"))?;
    if bp.tiles.len() != bp.width * bp.height {
        return Err(format!(
            "Blueprint tile count mismatch: got {}, expected {} ({}x{})",
            bp.tiles.len(),
            bp.width * bp.height,
            bp.width,
            bp.height
        ));
    }

    let _ = history::push_snapshot(
        wld_path,
        &format!("import_blueprint '{}' at ({dst_x},{dst_y})", bp.name),
    )?;

    let mut w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let protected = w.protected_chest_cells();
    let mut touched = HashSet::new();
    let mut skipped_chests = 0usize;

    for sy in 0..bp.height {
        let ty = dst_y + sy;
        if ty >= w.meta.height {
            break;
        }
        for sx in 0..bp.width {
            let tx = dst_x + if flip_x { bp.width - 1 - sx } else { sx };
            if tx >= w.meta.width {
                continue;
            }
            let mut tile = bp.tiles[sy * bp.width + sx];
            let is_empty = !tile.active
                && tile.wall_id == 0
                && (tile.liquid_type == LIQUID_NONE || tile.liquid_amount == 0)
                && tile.b2_extra == 0
                && tile.b3_extra == 0
                && tile.b4 == 0;
            if skip_air && is_empty {
                continue;
            }
            if protected.contains(&(tx, ty)) {
                skipped_chests += 1;
                continue;
            }
            if flip_x {
                tile = flip_tile_horizontal(tile);
            }
            if let Some(cell) = w.tile_at_mut(tx, ty) {
                *cell = tile;
                touched.insert((tx, ty));
            }
        }
    }

    let _ = w.save(wld_path, true).map_err(|e| e.to_string())?;
    let mut twld_synced = false;
    if let Some(twld) = sibling_twld(wld_path) {
        let _ = sync_cleared_tiles(&twld, w.meta.width, w.meta.height, &touched, true, true)
            .map_err(|e| e.to_string())?;
        twld_synced = true;
    }

    Ok(ImportBlueprintResult {
        name: bp.name.clone(),
        dst_x,
        dst_y,
        width: bp.width,
        height: bp.height,
        tiles_modified: touched.len(),
        skipped_chests,
        twld_synced,
        summary: format!(
            "Imported blueprint '{}' ({}x{}) at ({dst_x},{dst_y}){}",
            bp.name,
            bp.width,
            bp.height,
            if flip_x { " [flipped]" } else { "" }
        ),
    })
}
