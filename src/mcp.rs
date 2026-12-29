use std::io::{self, BufRead, Write};
use std::path::Path;

use serde_json::{json, Value};

use crate::arena;
use crate::blueprint;
use crate::catalog;
use crate::history;
use crate::world_query;

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_worlds",
            "description": "Auto-scan Terraria and tModLoader world directories and list available .wld files (and whether a matching .twld exists).",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "get_world_info",
            "description": "Read metadata for a .wld world file (name, size, spawn, dungeon, surface/rock layers, evil, chest count, version).",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "inspect_region",
            "description": "Inspect a rectangular tile region and return counts plus a compact ASCII terrain preview (.=air, #=solid, ==platform, ~=liquid, C=chest).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "clear_rect",
            "description": "Excavate a rectangular area in a .wld world (skips protected chests, creates a .terra-mcp.bak backup, and syncs .twld if present).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "clear_walls": { "type": "boolean", "default": false },
                    "clear_liquids": { "type": "boolean", "default": true }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "place_platforms",
            "description": "Place horizontal rows of flat platforms (Tile 19) with exact vertical spacing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "spacing": { "type": "integer" },
                    "style": { "type": "integer", "default": 0 }
                },
                "required": ["wld_path", "x", "y", "width", "rows", "spacing"]
            }
        },
        {
            "name": "place_arena_buffs",
            "description": "Place properly framed Campfires (Tile 215), Torches (Tile 4), and Heart Lanterns (Tile 42) across arena platform rows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "spacing": { "type": "integer" }
                },
                "required": ["wld_path", "x", "y", "width", "rows", "spacing"]
            }
        },
        {
            "name": "build_arena",
            "description": "One-shot boss arena builder: excavates a rectangle, optionally builds a solid border, places spaced platforms, and adds campfires/torches/heart lanterns. Creates a backup first and syncs .twld.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "platform_spacing": { "type": "integer", "default": 16 },
                    "clear_walls": { "type": "boolean", "default": false },
                    "place_buffs": { "type": "boolean", "default": true },
                    "border_tile": { "type": "integer", "description": "Optional vanilla tile ID for arena border (e.g. 38 for Gray Brick, 30 for Wood)." }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "clone_world",
            "description": "Clone a .wld (+ matching .twld if present) to a new world file in the same folder and rename its internal header.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_wld": { "type": "string" },
                    "new_name": { "type": "string" }
                },
                "required": ["source_wld", "new_name"]
            }
        },
        {
            "name": "restore_backup",
            "description": "Restore a .wld (and matching .twld if present) from its .terra-mcp.bak backup for instant undo.",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "find_biomes",
            "description": "Detect major vanilla (and Calamity Abyss/Sulphurous Sea side) biomes sorted left-to-right with center and bounding box coordinates.",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "find_markers",
            "description": "Find fixed worldgen markers (Spawn, Dungeon, Lihzahrd Altar, Bee Hive Larvae, Shadow Orbs/Crimson Hearts, Plantera's Bulbs, Altars, and Calamity Draedon Labs).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "category": { "type": "string", "description": "Optional filter (e.g. 'Draedon Lab', 'Boss Spawn', 'Plantera', 'Dungeon')." }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "dig_hellevator",
            "description": "Dig a vertical hellevator shaft from y_start down to y_end (default Underworld) with optional brick side walls and periodic torches.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y_start": { "type": "integer" },
                    "y_end": { "type": "integer" },
                    "shaft_width": { "type": "integer", "default": 4 },
                    "line_walls": { "type": "boolean", "default": true }
                },
                "required": ["wld_path", "x", "y_start"]
            }
        },
        {
            "name": "build_skybridge",
            "description": "Build an Asphalt (Tile 198) or Platform (Tile 19) skybridge with clear headroom and optional campfires/lanterns/Bast Statues/Peace Candles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "use_asphalt": { "type": "boolean", "default": true },
                    "clear_headroom": { "type": "integer", "default": 12 },
                    "place_buffs": { "type": "boolean", "default": true }
                },
                "required": ["wld_path", "x", "y", "width"]
            }
        },
        {
            "name": "build_npc_houses",
            "description": "Build a row of compact valid Terraria NPC houses (Wood walls, door, work bench, chair, torch).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "count": { "type": "integer", "default": 4 }
                },
                "required": ["wld_path", "x", "y"]
            }
        },
        {
            "name": "list_modded_palette",
            "description": "List all modded tiles and modded walls registered in a world's .twld file.",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "place_modded_tiles",
            "description": "Place a rectangle of modded tiles into .twld (registering/reusing its TileEntry) and clear overlapping vanilla tiles in .wld.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "mod_name": { "type": "string" },
                    "tile_name": { "type": "string" },
                    "framed": { "type": "boolean", "default": false },
                    "frame_x": { "type": "integer", "default": 0 },
                    "frame_y": { "type": "integer", "default": 0 },
                    "paint": { "type": "integer", "default": 0 }
                },
                "required": ["wld_path", "x", "y", "width", "height", "mod_name", "tile_name"]
            }
        },
        {
            "name": "place_modded_walls",
            "description": "Place a rectangle of modded walls into .twld (registering/reusing its WallEntry) and clear overlapping vanilla walls in .wld.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "mod_name": { "type": "string" },
                    "wall_name": { "type": "string" },
                    "paint": { "type": "integer", "default": 0 }
                },
                "required": ["wld_path", "x", "y", "width", "height", "mod_name", "wall_name"]
            }
        },
        {
            "name": "list_chests",
            "description": "List chests with coordinates, names, and non-empty vanilla item slots. Supports optional name/coord substring query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 50 }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "edit_chest",
            "description": "Rename a chest and/or edit vanilla (.wld) or modded (.twld) item slots. For modded items supply mod_name + item_name + stack; set stack=0 to clear a slot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "chest_index": { "type": "integer" },
                    "rename": { "type": "string" },
                    "set_slots": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "slot": { "type": "integer" },
                                "item_id": { "type": "integer", "default": 0 },
                                "mod_name": { "type": "string" },
                                "item_name": { "type": "string" },
                                "stack": { "type": "integer" },
                                "prefix": { "type": "integer", "default": 0 }
                            },
                            "required": ["slot", "stack"]
                        },
                        "default": []
                    }
                },
                "required": ["wld_path", "chest_index"]
            }
        },
        {
            "name": "get_boss_flags",
            "description": "Read vanilla boss progression flags (from .wld header) and Calamity DownedBossSystem flags (from .twld).",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "set_boss_flag",
            "description": "Set or clear a vanilla boss flag (eye_of_cthulhu, evil_boss, skeletron, queen_bee, destroyer, twins, skeletron_prime, plantera, golem, king_slime, hardmode) or a Calamity DownedBossSystem flag string.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "boss": { "type": "string" },
                    "downed": { "type": "boolean" }
                },
                "required": ["wld_path", "boss", "downed"]
            }
        },
        {
            "name": "place_wire_line",
            "description": "Place a line of wires (red, blue, green, yellow) between two coordinates with optional actuators.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x1": { "type": "integer" },
                    "y1": { "type": "integer" },
                    "x2": { "type": "integer" },
                    "y2": { "type": "integer" },
                    "color": { "type": "string", "default": "red" },
                    "add_actuators": { "type": "boolean", "default": false },
                    "set_inactive": { "type": "boolean", "default": false }
                },
                "required": ["wld_path", "x1", "y1", "x2", "y2"]
            }
        },
        {
            "name": "place_teleporter_pair",
            "description": "Place two linked Teleporters (Tile 235) with Switches (Tile 136) connected by an orthogonal wire line.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x1": { "type": "integer" },
                    "y1": { "type": "integer" },
                    "x2": { "type": "integer" },
                    "y2": { "type": "integer" },
                    "wire_color": { "type": "string", "default": "red" }
                },
                "required": ["wld_path", "x1", "y1", "x2", "y2"]
            }
        },
        {
            "name": "set_tile_shape",
            "description": "Set slope/half-block shape on active tiles in a rectangle (0=normal, 1=half, 2=down-right, 3=down-left, 4=up-right, 5=up-left).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "shape": { "type": "integer" }
                },
                "required": ["wld_path", "x", "y", "width", "height", "shape"]
            }
        },
        {
            "name": "paint_region",
            "description": "Apply tile paint, wall paint, echo coating, or illuminant coating across a rectangle (Terraria 1.4.4+).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "tile_paint": { "type": "integer" },
                    "wall_paint": { "type": "integer" },
                    "echo_block": { "type": "boolean" },
                    "echo_wall": { "type": "boolean" },
                    "illuminant_block": { "type": "boolean" },
                    "illuminant_wall": { "type": "boolean" }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "place_honey_pocket",
            "description": "Place a Bubble Block (Tile 379) enclosure filled with Honey liquid for boss arena regen.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "inner_width": { "type": "integer", "default": 2 },
                    "inner_height": { "type": "integer", "default": 2 }
                },
                "required": ["wld_path", "x", "y"]
            }
        },
        {
            "name": "place_sunflower",
            "description": "Place a Sunflower (Tile 27, 2x4) on two Grass blocks (Tile 2) for the Happy! speed buff.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" }
                },
                "required": ["wld_path", "x", "y"]
            }
        },
        {
            "name": "place_minecart_track",
            "description": "Place a horizontal Minecart Track (Tile 314) line with optional cleared headroom.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "clear_headroom": { "type": "integer", "default": 4 }
                },
                "required": ["wld_path", "x", "y", "width"]
            }
        },
        {
            "name": "export_blueprint",
            "description": "Export a rectangular tile region (preserving walls, liquids, wires, actuators, slopes, paints, coatings) as JSON.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "name": { "type": "string", "default": "blueprint" },
                    "out_file": { "type": "string" }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "import_blueprint",
            "description": "Import a blueprint JSON file or inline JSON string at (dst_x, dst_y), with optional horizontal flip and skip_air.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "blueprint": { "type": "string", "description": "File path to a blueprint JSON or inline JSON string." },
                    "dst_x": { "type": "integer" },
                    "dst_y": { "type": "integer" },
                    "flip_x": { "type": "boolean", "default": false },
                    "skip_air": { "type": "boolean", "default": true }
                },
                "required": ["wld_path", "blueprint", "dst_x", "dst_y"]
            }
        },
        {
            "name": "list_history",
            "description": "List saved multi-step undo snapshots for a world (max 15).",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "undo",
            "description": "Undo the most recent world edit (or jump back to a specific snapshot_id from list_history).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "snapshot_id": { "type": "integer" }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "list_item_catalog",
            "description": "Dynamically list vanilla Terraria item IDs or installed tModLoader mod items (e.g. source='vanilla', 'CalamityMod', or 'mods' to list installed mods). Reads local .tmod localization files at runtime.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "source": { "type": "string", "default": "vanilla", "description": "'vanilla', 'mods', or an installed mod internal name like 'CalamityMod'." },
                    "category": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 100 },
                    "offset": { "type": "integer", "default": 0 }
                },
                "required": []
            }
        },
        {
            "name": "clear_world",
            "description": "Clear the entire world (all tiles, optionally walls/liquids/chests) and sync .twld fast. Optionally keeps a clean spawn platform with torches. Creates an undo snapshot first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "clear_walls": { "type": "boolean", "default": true },
                    "clear_liquids": { "type": "boolean", "default": true },
                    "clear_chests": { "type": "boolean", "default": true },
                    "keep_spawn_platform": { "type": "boolean", "default": true }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "place_chest",
            "description": "Place a brand-new 2x2 Chest (Tile 21) at (x, y) with optional name, style, and initial vanilla (.wld) or modded (.twld) items. Adds solid support tiles underneath if air.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "name": { "type": "string", "default": "" },
                    "style": { "type": "integer", "default": 0 },
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "slot": { "type": "integer" },
                                "item_id": { "type": "integer", "default": 0 },
                                "mod_name": { "type": "string" },
                                "item_name": { "type": "string" },
                                "stack": { "type": "integer" },
                                "prefix": { "type": "integer", "default": 0 }
                            },
                            "required": ["slot", "stack"]
                        },
                        "default": []
                    }
                },
                "required": ["wld_path", "x", "y"]
            }
        },
        {
            "name": "build_all_items_storage",
            "description": "Build an organized multi-floor storage hall filled with labeled chests containing full stacks of vanilla Terraria and/or installed mod items (e.g. CalamityMod) dynamically extracted from local .tmod files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "include_vanilla": { "type": "boolean", "default": true },
                    "mods": {
                        "type": "array",
                        "items": { "type": "string" },
                        "default": ["CalamityMod"]
                    },
                    "stack_size": { "type": "integer", "default": 9999 },
                    "chests_per_row": { "type": "integer", "default": 20 },
                    "floor_tile": { "type": "integer", "default": 38 },
                    "wall_id": { "type": "integer", "default": 4 },
                    "chest_style": { "type": "integer", "default": 0 },
                    "include_debug": { "type": "boolean", "default": false }
                },
                "required": ["wld_path"]
            }
        }
    ])
}

fn dispatch_tool(name: &str, args: &Value) -> Result<String, String> {
    let get_str = |k: &str| args.get(k).and_then(Value::as_str).ok_or_else(|| format!("Missing string arg '{k}'"));
    let get_usize = |k: &str| args.get(k).and_then(Value::as_u64).map(|v| v as usize).ok_or_else(|| format!("Missing integer arg '{k}'"));

    let val: Value = match name {
        "list_worlds" => serde_json::to_value(arena::list_worlds()).map_err(|e| e.to_string())?,
        "get_world_info" => serde_json::to_value(arena::get_world_info(Path::new(get_str("wld_path")?))?).map_err(|e| e.to_string())?,
        "inspect_region" => serde_json::to_value(arena::inspect_region(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
        )?).map_err(|e| e.to_string())?,
        "clear_rect" => serde_json::to_value(arena::clear_rect(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            args.get("clear_walls").and_then(Value::as_bool).unwrap_or(false),
            args.get("clear_liquids").and_then(Value::as_bool).unwrap_or(true),
        )?).map_err(|e| e.to_string())?,
        "place_platforms" => serde_json::to_value(arena::place_platforms(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("rows")?,
            get_usize("spacing")?,
            args.get("style").and_then(Value::as_i64).unwrap_or(0) as i16,
        )?).map_err(|e| e.to_string())?,
        "place_arena_buffs" => serde_json::to_value(arena::place_arena_buffs(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("rows")?,
            get_usize("spacing")?,
        )?).map_err(|e| e.to_string())?,
        "build_arena" => serde_json::to_value(arena::build_arena(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            args.get("platform_spacing").and_then(Value::as_u64).unwrap_or(16) as usize,
            args.get("clear_walls").and_then(Value::as_bool).unwrap_or(false),
            args.get("place_buffs").and_then(Value::as_bool).unwrap_or(true),
            args.get("border_tile").and_then(Value::as_u64).map(|v| v as u16),
        )?).map_err(|e| e.to_string())?,
        "clone_world" => serde_json::to_value(arena::clone_world(
            Path::new(get_str("source_wld")?),
            get_str("new_name")?,
        )?).map_err(|e| e.to_string())?,
        "restore_backup" => serde_json::to_value(arena::restore_backup(
            Path::new(get_str("wld_path")?),
        )?).map_err(|e| e.to_string())?,
        "find_biomes" => serde_json::to_value(world_query::find_biomes(
            Path::new(get_str("wld_path")?),
        )?).map_err(|e| e.to_string())?,
        "find_markers" => serde_json::to_value(world_query::find_markers(
            Path::new(get_str("wld_path")?),
            args.get("category").and_then(Value::as_str),
        )?).map_err(|e| e.to_string())?,
        "dig_hellevator" => serde_json::to_value(arena::dig_hellevator(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y_start")?,
            args.get("y_end").and_then(Value::as_u64).map(|v| v as usize),
            args.get("shaft_width").and_then(Value::as_u64).unwrap_or(4) as usize,
            args.get("line_walls").and_then(Value::as_bool).unwrap_or(true),
        )?).map_err(|e| e.to_string())?,
        "build_skybridge" => serde_json::to_value(arena::build_skybridge(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            args.get("use_asphalt").and_then(Value::as_bool).unwrap_or(true),
            args.get("clear_headroom").and_then(Value::as_u64).unwrap_or(12) as usize,
            args.get("place_buffs").and_then(Value::as_bool).unwrap_or(true),
        )?).map_err(|e| e.to_string())?,
        "build_npc_houses" => serde_json::to_value(arena::build_npc_houses(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            args.get("count").and_then(Value::as_u64).unwrap_or(4) as usize,
        )?).map_err(|e| e.to_string())?,
        "list_modded_palette" => serde_json::to_value(arena::list_modded_palette(
            Path::new(get_str("wld_path")?),
        )?).map_err(|e| e.to_string())?,
        "place_modded_tiles" => serde_json::to_value(arena::place_modded_tiles(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            get_str("mod_name")?,
            get_str("tile_name")?,
            args.get("framed").and_then(Value::as_bool).unwrap_or(false),
            args.get("frame_x").and_then(Value::as_i64).unwrap_or(0) as i16,
            args.get("frame_y").and_then(Value::as_i64).unwrap_or(0) as i16,
            args.get("paint").and_then(Value::as_u64).unwrap_or(0) as u8,
        )?).map_err(|e| e.to_string())?,
        "place_modded_walls" => serde_json::to_value(arena::place_modded_walls(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            get_str("mod_name")?,
            get_str("wall_name")?,
            args.get("paint").and_then(Value::as_u64).unwrap_or(0) as u8,
        )?).map_err(|e| e.to_string())?,
        "list_chests" => serde_json::to_value(arena::list_chests(
            Path::new(get_str("wld_path")?),
            args.get("query").and_then(Value::as_str),
            args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize,
        )?).map_err(|e| e.to_string())?,
        "edit_chest" => {
            let slots: Vec<arena::ChestSlotEdit> = match args.get("set_slots") {
                Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("Invalid set_slots: {e}"))?,
                None => Vec::new(),
            };
            serde_json::to_value(arena::edit_chest(
                Path::new(get_str("wld_path")?),
                get_usize("chest_index")?,
                args.get("rename").and_then(Value::as_str),
                &slots,
            )?).map_err(|e| e.to_string())?
        }
        "get_boss_flags" => serde_json::to_value(arena::get_boss_flags(
            Path::new(get_str("wld_path")?),
        )?).map_err(|e| e.to_string())?,
        "set_boss_flag" => serde_json::to_value(arena::set_boss_flag(
            Path::new(get_str("wld_path")?),
            get_str("boss")?,
            args.get("downed").and_then(Value::as_bool).ok_or_else(|| "Missing boolean arg 'downed'".to_string())?,
        )?).map_err(|e| e.to_string())?,
        "place_wire_line" => serde_json::to_value(arena::place_wire_line(
            Path::new(get_str("wld_path")?),
            get_usize("x1")?,
            get_usize("y1")?,
            get_usize("x2")?,
            get_usize("y2")?,
            args.get("color").and_then(Value::as_str).unwrap_or("red"),
            args.get("add_actuators").and_then(Value::as_bool).unwrap_or(false),
            args.get("set_inactive").and_then(Value::as_bool).unwrap_or(false),
        )?).map_err(|e| e.to_string())?,
        "place_teleporter_pair" => serde_json::to_value(arena::place_teleporter_pair(
            Path::new(get_str("wld_path")?),
            get_usize("x1")?,
            get_usize("y1")?,
            get_usize("x2")?,
            get_usize("y2")?,
            args.get("wire_color").and_then(Value::as_str).unwrap_or("red"),
        )?).map_err(|e| e.to_string())?,
        "set_tile_shape" => serde_json::to_value(arena::set_tile_shape(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            get_usize("shape")? as u8,
        )?).map_err(|e| e.to_string())?,
        "paint_region" => serde_json::to_value(arena::paint_region(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            args.get("tile_paint").and_then(Value::as_u64).map(|v| v as u8),
            args.get("wall_paint").and_then(Value::as_u64).map(|v| v as u8),
            args.get("echo_block").and_then(Value::as_bool),
            args.get("echo_wall").and_then(Value::as_bool),
            args.get("illuminant_block").and_then(Value::as_bool),
            args.get("illuminant_wall").and_then(Value::as_bool),
        )?).map_err(|e| e.to_string())?,
        "place_honey_pocket" => serde_json::to_value(arena::place_honey_pocket(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            args.get("inner_width").and_then(Value::as_u64).unwrap_or(2) as usize,
            args.get("inner_height").and_then(Value::as_u64).unwrap_or(2) as usize,
        )?).map_err(|e| e.to_string())?,
        "place_sunflower" => serde_json::to_value(arena::place_sunflower(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
        )?).map_err(|e| e.to_string())?,
        "place_minecart_track" => serde_json::to_value(arena::place_minecart_track(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            args.get("clear_headroom").and_then(Value::as_u64).unwrap_or(4) as usize,
        )?).map_err(|e| e.to_string())?,
        "export_blueprint" => serde_json::to_value(blueprint::export_blueprint(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            args.get("name").and_then(Value::as_str).unwrap_or("blueprint"),
            args.get("out_file").and_then(Value::as_str).map(Path::new),
        )?).map_err(|e| e.to_string())?,
        "import_blueprint" => serde_json::to_value(blueprint::import_blueprint(
            Path::new(get_str("wld_path")?),
            get_str("blueprint")?,
            get_usize("dst_x")?,
            get_usize("dst_y")?,
            args.get("flip_x").and_then(Value::as_bool).unwrap_or(false),
            args.get("skip_air").and_then(Value::as_bool).unwrap_or(true),
        )?).map_err(|e| e.to_string())?,
        "list_history" => serde_json::to_value(history::list_history(
            Path::new(get_str("wld_path")?),
        )).map_err(|e| e.to_string())?,
        "undo" => serde_json::to_value(history::undo(
            Path::new(get_str("wld_path")?),
            args.get("snapshot_id").and_then(Value::as_u64).map(|v| v as u32),
        )?).map_err(|e| e.to_string())?,
        "list_item_catalog" => serde_json::to_value(catalog::list_item_catalog(
            args.get("wld_path").and_then(Value::as_str).map(Path::new),
            args.get("source").and_then(Value::as_str).unwrap_or("vanilla"),
            args.get("category").and_then(Value::as_str),
            args.get("query").and_then(Value::as_str),
            args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize,
            args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
        )?).map_err(|e| e.to_string())?,
        "clear_world" => serde_json::to_value(arena::clear_world(
            Path::new(get_str("wld_path")?),
            args.get("clear_walls").and_then(Value::as_bool).unwrap_or(true),
            args.get("clear_liquids").and_then(Value::as_bool).unwrap_or(true),
            args.get("clear_chests").and_then(Value::as_bool).unwrap_or(true),
            args.get("keep_spawn_platform").and_then(Value::as_bool).unwrap_or(true),
        )?).map_err(|e| e.to_string())?,
        "place_chest" => {
            let items: Vec<arena::ChestSlotEdit> = match args.get("items") {
                Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("Invalid items: {e}"))?,
                None => Vec::new(),
            };
            serde_json::to_value(arena::place_chest(
                Path::new(get_str("wld_path")?),
                get_usize("x")?,
                get_usize("y")?,
                args.get("name").and_then(Value::as_str).unwrap_or(""),
                args.get("style").and_then(Value::as_i64).unwrap_or(0) as i16,
                &items,
            )?).map_err(|e| e.to_string())?
        }
        "build_all_items_storage" => {
            let mods: Vec<String> = match args.get("mods") {
                Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).map(ToString::to_string).collect(),
                None => vec!["CalamityMod".to_string()],
                _ => return Err("Invalid 'mods' argument (expected array of strings)".to_string()),
            };
            serde_json::to_value(arena::build_all_items_storage(
                Path::new(get_str("wld_path")?),
                args.get("x").and_then(Value::as_u64).map(|v| v as usize),
                args.get("y").and_then(Value::as_u64).map(|v| v as usize),
                args.get("include_vanilla").and_then(Value::as_bool).unwrap_or(true),
                &mods,
                args.get("stack_size").and_then(Value::as_i64).unwrap_or(9999) as i32,
                args.get("chests_per_row").and_then(Value::as_u64).unwrap_or(20) as usize,
                args.get("floor_tile").and_then(Value::as_u64).unwrap_or(38) as u16,
                args.get("wall_id").and_then(Value::as_u64).unwrap_or(4) as u16,
                args.get("chest_style").and_then(Value::as_i64).unwrap_or(0) as i16,
                args.get("include_debug").and_then(Value::as_bool).unwrap_or(false),
            )?).map_err(|e| e.to_string())?
        }
        other => return Err(format!("Unknown tool: {other}")),
    };
    serde_json::to_string_pretty(&val).map_err(|e| e.to_string())
}

pub fn run_stdio_server() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");

        // Notifications have no id
        if id.is_none() || method.starts_with("notifications/") {
            continue;
        }

        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "terra-mcp", "version": "0.3.0" }
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match dispatch_tool(name, &args) {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }
                    }),
                    Err(err) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": err }],
                            "isError": true
                        }
                    }),
                }
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        writeln!(out, "{}", resp)?;
        out.flush()?;
    }

    Ok(())
}
