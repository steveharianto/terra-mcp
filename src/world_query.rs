use std::path::Path;

use serde::Serialize;

use crate::twld::read_calamity_labs;
use crate::wld::{EditableWorld, LIQUID_SHIMMER};

#[derive(Serialize)]
pub struct BiomeInfo {
    pub id: String,
    pub name: String,
    pub center_x: i32,
    pub center_y: i32,
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
}

#[derive(Serialize)]
pub struct MarkerInfo {
    pub name: String,
    pub category: String,
    pub x: i32,
    pub y: i32,
    pub detail: String,
}

struct Accum {
    count: u64,
    sx: u64,
    sy: u64,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
}

impl Accum {
    fn new() -> Self {
        Self {
            count: 0,
            sx: 0,
            sy: 0,
            min_x: i32::MAX,
            min_y: i32::MAX,
            max_x: 0,
            max_y: 0,
        }
    }

    #[inline]
    fn add(&mut self, x: i32, y: i32) {
        self.count += 1;
        self.sx += x as u64;
        self.sy += y as u64;
        self.min_x = self.min_x.min(x);
        self.max_x = self.max_x.max(x);
        self.min_y = self.min_y.min(y);
        self.max_y = self.max_y.max(y);
    }

    fn finish(self, id: &str, name: &str, min_count: u64) -> Option<BiomeInfo> {
        if self.count < min_count {
            return None;
        }
        Some(BiomeInfo {
            id: id.into(),
            name: name.into(),
            center_x: (self.sx / self.count) as i32,
            center_y: (self.sy / self.count) as i32,
            min_x: self.min_x,
            min_y: self.min_y,
            max_x: self.max_x,
            max_y: self.max_y,
        })
    }
}

fn push_dedup(list: &mut Vec<(i32, i32)>, x: i32, y: i32, radius: i32) {
    if list
        .iter()
        .any(|&(ex, ey)| (ex - x).abs() <= radius && (ey - y).abs() <= radius)
    {
        return;
    }
    list.push((x, y));
}

pub fn find_biomes(wld_path: &Path) -> Result<Vec<BiomeInfo>, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let twld = wld_path.with_extension("twld");
    let cal = if twld.is_file() {
        read_calamity_labs(&twld)
    } else {
        None
    };

    let width = w.meta.width;
    let height = w.meta.height;
    let surface = w.meta.surface_layer as i32;
    let underworld_y = (height as i32) - 200;

    let mut snow = Accum::new();
    let mut desert = Accum::new();
    let mut jungle = Accum::new();
    let mut evil = Accum::new();
    let mut hallow = Accum::new();
    let mut dungeon = Accum::new();
    let mut temple = Accum::new();
    let mut mushroom = Accum::new();
    let mut aether = Accum::new();

    for y in (0..height).step_by(4) {
        let yi = y as i32;
        for x in (0..width).step_by(4) {
            let xi = x as i32;
            let Some(c) = w.tile_at(x, y) else { continue };
            if c.liquid_type == LIQUID_SHIMMER || (c.active && (c.tile_id == 657 || c.tile_id == 658)) {
                aether.add(xi, yi);
            }
            if !c.active {
                continue;
            }
            match c.tile_id {
                147 | 161 | 162 | 224 => snow.add(xi, yi),
                53 | 396 | 397 | 404 if x > 400 && x + 400 < width => desert.add(xi, yi),
                60 | 59 => jungle.add(xi, yi),
                23 | 25 | 112 | 163 | 199 | 200 | 203 | 234 | 398 | 399 | 400 | 401 => {
                    evil.add(xi, yi)
                }
                109 | 116 | 117 | 164 | 402 | 403 => hallow.add(xi, yi),
                41 | 43 | 44 | 481 | 482 | 483 => dungeon.add(xi, yi),
                226 => temple.add(xi, yi),
                70 => mushroom.add(xi, yi),
                _ => {}
            }
        }
    }

    let mut biomes = Vec::new();
    let abyss_left = cal.as_ref().and_then(|c| c.abyss_side_left);
    let ocean_y = (surface - 30).max(120);

    biomes.push(BiomeInfo {
        id: "ocean_west".into(),
        name: if abyss_left == Some(true) {
            "Sulphurous Sea / Abyss".into()
        } else {
            "West Ocean".into()
        },
        center_x: 200,
        center_y: ocean_y,
        min_x: 0,
        min_y: 0,
        max_x: 380,
        max_y: surface + 180,
    });
    biomes.push(BiomeInfo {
        id: "ocean_east".into(),
        name: if abyss_left == Some(false) {
            "Sulphurous Sea / Abyss".into()
        } else {
            "East Ocean".into()
        },
        center_x: (width as i32) - 200,
        center_y: ocean_y,
        min_x: (width as i32) - 380,
        min_y: 0,
        max_x: width as i32,
        max_y: surface + 180,
    });
    biomes.push(BiomeInfo {
        id: "forest_spawn".into(),
        name: "Forest (Spawn)".into(),
        center_x: w.meta.spawn_x,
        center_y: w.meta.spawn_y,
        min_x: w.meta.spawn_x - 300,
        min_y: w.meta.spawn_y - 200,
        max_x: w.meta.spawn_x + 300,
        max_y: w.meta.spawn_y + 120,
    });
    biomes.push(BiomeInfo {
        id: "underworld".into(),
        name: "Underworld".into(),
        center_x: (width / 2) as i32,
        center_y: underworld_y + 90,
        min_x: 0,
        min_y: underworld_y,
        max_x: width as i32,
        max_y: height as i32,
    });

    if let Some(b) = snow.finish("snow", "Snow / Tundra", 200) {
        biomes.push(b);
    }
    if let Some(b) = desert.finish("desert", "Desert", 200) {
        biomes.push(b);
    }
    if let Some(b) = jungle.finish("jungle", "Jungle", 250) {
        biomes.push(b);
    }
    let (eid, ename) = if w.meta.is_crimson {
        ("crimson", "Crimson")
    } else {
        ("corruption", "Corruption")
    };
    if let Some(b) = evil.finish(eid, ename, 80) {
        biomes.push(b);
    }
    if let Some(b) = hallow.finish("hallow", "Hallow", 60) {
        biomes.push(b);
    }
    if let Some(b) = dungeon.finish("dungeon", "Dungeon", 60) {
        biomes.push(b);
    }
    if let Some(b) = temple.finish("temple", "Lihzahrd Temple", 40) {
        biomes.push(b);
    }
    if let Some(b) = mushroom.finish("mushroom", "Glowing Mushroom", 30) {
        biomes.push(b);
    }
    if let Some(b) = aether.finish("aether", "Aether (Shimmer)", 8) {
        biomes.push(b);
    }

    biomes.sort_by_key(|b| b.center_x);
    Ok(biomes)
}

pub fn find_markers(wld_path: &Path, category_filter: Option<&str>) -> Result<Vec<MarkerInfo>, String> {
    let w = EditableWorld::load(wld_path).map_err(|e| e.to_string())?;
    let twld = wld_path.with_extension("twld");
    let cal = if twld.is_file() {
        read_calamity_labs(&twld)
    } else {
        None
    };

    let mut altars_l = Vec::new();
    let mut larvae = Vec::new();
    let mut orbs = Vec::new();
    let mut bulbs = Vec::new();
    let mut demon_altars = Vec::new();

    for y in 0..w.meta.height {
        let yi = y as i32;
        for x in 0..w.meta.width {
            let Some(c) = w.tile_at(x, y) else { continue };
            if !c.active {
                continue;
            }
            let xi = x as i32;
            match c.tile_id {
                237 => push_dedup(&mut altars_l, xi, yi, 6),
                231 => push_dedup(&mut larvae, xi, yi, 6),
                31 => push_dedup(&mut orbs, xi, yi, 6),
                238 => push_dedup(&mut bulbs, xi, yi, 6),
                26 => push_dedup(&mut demon_altars, xi, yi, 6),
                _ => {}
            }
        }
    }

    let mut markers = Vec::new();
    markers.push(MarkerInfo {
        name: "World Spawn".into(),
        category: "Spawn".into(),
        x: w.meta.spawn_x,
        y: w.meta.spawn_y,
        detail: "Player spawn point".into(),
    });
    if w.meta.dungeon_x >= 0 && w.meta.dungeon_y >= 0 {
        markers.push(MarkerInfo {
            name: "Dungeon (Skeletron)".into(),
            category: "Dungeon".into(),
            x: w.meta.dungeon_x,
            y: w.meta.dungeon_y,
            detail: "Skeletron spawn / Dungeon entrance".into(),
        });
    }
    for (x, y) in altars_l {
        markers.push(MarkerInfo {
            name: "Lihzahrd Altar (Golem)".into(),
            category: "Boss Spawn".into(),
            x,
            y,
            detail: "Summon Golem with Lihzahrd Power Cell".into(),
        });
    }
    for (x, y) in larvae {
        markers.push(MarkerInfo {
            name: "Bee Hive Larva".into(),
            category: "Boss Spawn".into(),
            x,
            y,
            detail: "Breaking summons Queen Bee".into(),
        });
    }
    let orb_name = if w.meta.is_crimson {
        "Crimson Heart"
    } else {
        "Shadow Orb"
    };
    for (x, y) in orbs {
        markers.push(MarkerInfo {
            name: orb_name.into(),
            category: "Orbs / Hearts".into(),
            x,
            y,
            detail: "Every 3rd broken summons evil boss".into(),
        });
    }
    for (x, y) in bulbs {
        markers.push(MarkerInfo {
            name: "Plantera's Bulb".into(),
            category: "Boss Spawn".into(),
            x,
            y,
            detail: "Breaking summons Plantera".into(),
        });
    }
    let d_name = if w.meta.is_crimson {
        "Crimson Altar"
    } else {
        "Demon Altar"
    };
    for (x, y) in demon_altars {
        markers.push(MarkerInfo {
            name: d_name.into(),
            category: "Altar".into(),
            x,
            y,
            detail: "Crafting & Hardmode ores".into(),
        });
    }
    if let Some(cal) = cal {
        for (label, lx, ly) in cal.lab_centers {
            markers.push(MarkerInfo {
                name: label,
                category: "Draedon Lab".into(),
                x: lx,
                y: ly,
                detail: "Calamity Bio-Center Lab".into(),
            });
        }
    }

    if let Some(cat) = category_filter.filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all")) {
        let q = cat.to_ascii_lowercase();
        markers.retain(|m| m.category.to_ascii_lowercase().contains(&q) || m.name.to_ascii_lowercase().contains(&q));
    }

    Ok(markers)
}
