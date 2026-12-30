use std::io::{self, BufRead, Write};
use std::path::Path;

use serde_json::{json, Value};

use crate::arena;
use crate::blueprint;
use crate::bridge;
use crate::catalog;
use crate::history;
use crate::player;
use crate::world_dyn;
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
        },
        {
            "name": "label_chests",
            "description": "Place a readable Sign above every named chest showing the chest's name (e.g. its storage category). Optional name substring filter.",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" }, "query": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "live_status",
            "description": "Check whether the in-game TerraMcpBridge tModLoader mod is running and connected (reads %LOCALAPPDATA%\\terra-mcp\\bridge.json and pings GET /ping).",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "live_player_stats",
            "description": "Read the active local player's live stats, coordinates, depth layer, damage/crit multipliers, mobility, buffs, active biomes, world time, and active bosses from a running tModLoader session.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "live_inventory",
            "description": "Read the active local player's live hotbar, inventory, coins, ammo, armor, accessories, social slots, misc equips, and optionally all 4 personal banks (Piggy Bank, Safe, Defender's Forge, Void Vault).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "include_banks": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_inspect_region",
            "description": "Inspect live tiles in the running tModLoader world (centered on the player by default, or at explicit x/y coordinates). Returns counts, top unique tile names (vanilla + modded), and a compact ASCII preview.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Tile X coordinate, or X offset from player when relative_to_player is true." },
                    "y": { "type": "integer", "description": "Tile Y coordinate, or Y offset from player when relative_to_player is true." },
                    "width": { "type": "integer", "default": 40 },
                    "height": { "type": "integer", "default": 25 },
                    "relative_to_player": { "type": "boolean", "description": "Defaults to true when x or y is omitted." }
                },
                "required": []
            }
        },
        {
            "name": "live_undo",
            "description": "Pop and restore the most recent in-memory tile snapshot in the running tModLoader session via TerraMcpBridge.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "live_clear_rect",
            "description": "Live in-game excavation via TerraMcpBridge (singleplayer/host). Defaults to centered above the player's feet, protects chests and tile entities, and saves an undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Tile X, or X offset from player feet when relative_to_player is true." },
                    "y": { "type": "integer", "description": "Tile Y, or Y offset from player feet when relative_to_player is true." },
                    "width": { "type": "integer", "default": 40 },
                    "height": { "type": "integer", "default": 25 },
                    "relative_to_player": { "type": "boolean" },
                    "clear_walls": { "type": "boolean", "default": false },
                    "clear_liquids": { "type": "boolean", "default": true },
                    "protect_chests": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_place_tile",
            "description": "Live in-game tile/wall/liquid placement via TerraMcpBridge. Supports vanilla names/IDs (e.g. 'GrayBrick', '19') and modded names ('ModName:TileName', e.g. 'CalamityMod:SmoothNavystone'). Saves an undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Tile X, or X offset from player feet when relative_to_player is true." },
                    "y": { "type": "integer", "description": "Tile Y, or Y offset from player feet when relative_to_player is true." },
                    "width": { "type": "integer", "default": 1 },
                    "height": { "type": "integer", "default": 1 },
                    "relative_to_player": { "type": "boolean" },
                    "tile": { "type": "string", "description": "Vanilla tile name/ID or 'ModName:TileName'." },
                    "wall": { "type": "string", "description": "Vanilla wall name/ID or 'ModName:WallName'." },
                    "liquid": { "type": "string", "description": "water, lava, honey, shimmer, or none." },
                    "clear_tile": { "type": "boolean", "default": false },
                    "clear_wall": { "type": "boolean", "default": false },
                    "protect_chests": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_build_arena",
            "description": "Live in-game boss arena builder via TerraMcpBridge. Clears space (default centered above player's feet), adds optional vanilla/modded border, spaced platforms, Campfires, Bast Statues, Heart Lanterns, Stars in a Bottle, torches, and Sunflowers. Saves an undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Center X (or offset from player feet)." },
                    "y": { "type": "integer", "description": "Bottom Y (or offset from player feet)." },
                    "width": { "type": "integer", "default": 140 },
                    "height": { "type": "integer", "default": 70 },
                    "relative_to_player": { "type": "boolean" },
                    "platform_spacing": { "type": "integer", "default": 14 },
                    "platform_style": { "type": "integer", "default": 0 },
                    "border_tile": { "type": "string", "description": "Optional vanilla or modded tile name/ID for a 1-tile arena border." },
                    "clear_walls": { "type": "boolean", "default": false },
                    "clear_liquids": { "type": "boolean", "default": true },
                    "add_buffs": { "type": "boolean", "default": true },
                    "protect_chests": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_skybridge",
            "description": "Live in-game skybridge builder via TerraMcpBridge. Builds an Asphalt, Platform, or custom/modded tile bridge under the player's feet with cleared headroom and optional torches/campfires. Saves an undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Anchor X (or offset from player feet)." },
                    "y": { "type": "integer", "description": "Bridge Y (or offset from player feet)." },
                    "length": { "type": "integer", "default": 400 },
                    "direction": { "type": "string", "default": "center", "description": "center, right, or left." },
                    "relative_to_player": { "type": "boolean" },
                    "material": { "type": "string", "default": "Asphalt", "description": "Asphalt, platform, or any vanilla/modded tile name/ID." },
                    "clear_headroom": { "type": "integer", "default": 10 },
                    "add_buffs": { "type": "boolean", "default": true },
                    "protect_chests": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_hellevator",
            "description": "Live in-game hellevator digger via TerraMcpBridge. Defaults to 4 tiles beside the player down to the Underworld with brick lining, torches, and optional rope. Saves an undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Left edge X (or offset from player feet, defaults to +4)." },
                    "start_y": { "type": "integer" },
                    "end_y": { "type": "integer" },
                    "shaft_width": { "type": "integer", "default": 4 },
                    "relative_to_player": { "type": "boolean" },
                    "lining_tile": { "type": "string", "default": "GrayBrick", "description": "Tile name/ID for side walls (empty string for none)." },
                    "add_torches": { "type": "boolean", "default": true },
                    "add_rope": { "type": "boolean", "default": false },
                    "protect_chests": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_npc_houses",
            "description": "Live in-game NPC housing builder via TerraMcpBridge. Builds adjacent valid Terraria NPC houses (9x8 exterior each) with doors, work benches, chairs, and torches. Saves an undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Left X (or offset from player feet, defaults to +6)." },
                    "y": { "type": "integer", "description": "Floor Y (or offset from player feet, defaults to 0)." },
                    "count": { "type": "integer", "default": 4 },
                    "relative_to_player": { "type": "boolean" },
                    "wall_tile": { "type": "string", "default": "WoodBlock" },
                    "bg_wall": { "type": "string", "default": "Wood" },
                    "protect_chests": { "type": "boolean", "default": true }
                },
                "required": []
            }
        },
        {
            "name": "live_give_item",
            "description": "Give vanilla or modded items directly to the active player in-game via TerraMcpBridge. Supports internal names, display names (e.g. 'Terra Blade'), numeric IDs, and 'ModName:ItemName', plus optional prefix (e.g. 'Legendary', 'Warding').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "Item display name, internal name, ID, or 'ModName:ItemName'." },
                    "stack": { "type": "integer", "default": 1 },
                    "prefix": { "type": "string", "description": "Optional prefix name or ID (e.g. 'Legendary', 'Menacing', 'Warding')." }
                },
                "required": ["item"]
            }
        },
        {
            "name": "live_remove_item",
            "description": "Remove items from the active player's live inventory (and optionally personal banks) by item name/ID or slot index via TerraMcpBridge.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "Item display name, internal name, ID, or 'ModName:ItemName'." },
                    "slot": { "type": "integer", "description": "Specific inventory slot index (0..57)." },
                    "count": { "type": "integer", "default": 0, "description": "Number to remove (0 = remove all matching)." },
                    "include_banks": { "type": "boolean", "default": false }
                },
                "required": []
            }
        },
        {
            "name": "live_teleport",
            "description": "Teleport the active player in-game via TerraMcpBridge to a named destination ('spawn', 'dungeon', 'underworld', 'left_ocean', 'right_ocean') or exact/relative tile coordinates (resets velocity & fall damage).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "destination": { "type": "string", "description": "spawn, dungeon, underworld, left_ocean, or right_ocean." },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "relative_to_player": { "type": "boolean", "default": false }
                },
                "required": []
            }
        },
        {
            "name": "live_world_control",
            "description": "Live world and player control via TerraMcpBridge: change time of day, toggle rain/blood moon/eclipse, heal player (clears debuffs only), clear nearby enemies, or spawn an NPC/boss (vanilla or 'ModName:NpcName').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "time_of_day": { "type": "string", "description": "dawn, noon, dusk, or midnight." },
                    "day_time": { "type": "boolean" },
                    "time": { "type": "number" },
                    "rain": { "type": "boolean" },
                    "blood_moon": { "type": "boolean" },
                    "eclipse": { "type": "boolean" },
                    "heal_player": { "type": "boolean" },
                    "clear_enemies": { "type": "boolean" },
                    "include_bosses": { "type": "boolean", "default": false },
                    "spawn_npc": { "type": "string", "description": "Vanilla NPC name/ID or 'ModName:NpcName'." }
                },
                "required": []
            }
        },
        {
            "name": "live_observe",
            "description": "PRIMARY real-time AI perception snapshot via TerraMcpBridge v0.4.0. Returns game state (hasFocus/paused/time), player physics/HP/mana/wingTime/cooldowns/loadout, held item, hotbar, equipped gear (incl. modded accessory slots), buffs/debuffs, active bosses & nearest enemies, hostile projectiles, dropped loot, town NPCs, nearby chests/crafting stations, autopilot status, and a compact ASCII tactical vision grid.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "vision_width": { "type": "integer", "default": 45 },
                    "vision_height": { "type": "integer", "default": 27 },
                    "radius": { "type": "integer", "default": 50 }
                },
                "required": []
            }
        },
        {
            "name": "live_world_map",
            "description": "Downsampled ASCII world map (or zoomed sub-region) via TerraMcpBridge v0.4.0 with biome/terrain features, fog-of-war toggle, and markers for player (P), spawn (S), dungeon (X), bosses (B), and town NPCs (T).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "cols": { "type": "integer", "default": 100 },
                    "rows": { "type": "integer", "default": 32 },
                    "explored_only": { "type": "boolean", "default": false }
                },
                "required": []
            }
        },
        {
            "name": "live_list_skills",
            "description": "List all built-in skills (quick_heal, quick_mana, quick_buff, quick_mount, quick_grapple, dash_left, dash_right, set_bonus, quick_stack) plus every registered modded and vanilla keybind in the active tModLoader session.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "live_ai_action",
            "description": "Real-time stateful 60-FPS player controller via TerraMcpBridge v0.4.0. Keeps moving, jumping, flying, aiming (with velocity prediction), attacking, mining, interacting, dashing, auto-dodging, and auto-healing BETWEEN AI calls. Pass wait_ms (e.g. 500-1500) to get an updated live_observe snapshot back in the same tool call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "stop": { "type": "boolean" },
                    "select_slot": { "type": "integer" },
                    "select_item": { "type": "string" },
                    "move": { "type": "string", "description": "left, right, stop, toward_target, away_from_target, or orbit_target." },
                    "preferred_range": { "type": "number", "default": 18 },
                    "jump": { "type": "boolean" },
                    "fly": { "type": "boolean" },
                    "drop_down": { "type": "boolean" },
                    "dash": { "type": "string", "description": "left or right." },
                    "attack": { "type": "boolean" },
                    "alt_attack": { "type": "boolean" },
                    "aim": {
                        "type": "object",
                        "properties": {
                            "mode": { "type": "string", "description": "none, npc, nearest_enemy, nearest_boss, or tile." },
                            "npc_index": { "type": "integer" },
                            "x": { "type": "integer" },
                            "y": { "type": "integer" },
                            "lead_velocity": { "type": "boolean", "default": true }
                        }
                    },
                    "interact": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "integer" },
                            "y": { "type": "integer" }
                        }
                    },
                    "mine": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "integer" },
                            "y": { "type": "integer" },
                            "auto_select_pickaxe": { "type": "boolean", "default": true }
                        }
                    },
                    "skill": { "type": "string", "description": "Built-in skill or modded keybind name (from live_list_skills)." },
                    "skills": { "type": "array", "items": { "type": "string" } },
                    "auto_dodge": { "type": "boolean" },
                    "auto_heal": { "type": "boolean" },
                    "heal_threshold": { "type": "number", "default": 0.55 },
                    "duration_ms": { "type": "integer", "default": 2500 },
                    "wait_ms": { "type": "integer", "description": "Optional non-blocking wait (0..10000 ms) before returning fresh observation." },
                    "observe_after": { "type": "boolean", "description": "If true (or when wait_ms > 0), returns { action, observation }." }
                },
                "required": []
            }
        },
        {
            "name": "live_ai_sequence",
            "description": "Timed 60-FPS action choreography/macro timeline via TerraMcpBridge v0.4.0. Send a list of steps with `at_ms` timestamps (and optional `if_hp_below`, `loop`, `loop_count`, `total_duration_ms`) to execute multi-second combos, boss dodges, jumps, dashes, attacks, and modded skills with exact tick timing in a SINGLE tool call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "stop": { "type": "boolean" },
                    "loop": { "type": "boolean", "default": false },
                    "loop_count": { "type": "integer" },
                    "total_duration_ms": { "type": "integer" },
                    "auto_dodge": { "type": "boolean" },
                    "auto_heal": { "type": "boolean" },
                    "heal_threshold": { "type": "number", "default": 0.55 },
                    "wait_ms": { "type": "integer", "description": "Optional non-blocking wait (0..10000 ms) before returning fresh observation." },
                    "observe_after": { "type": "boolean" },
                    "steps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "at_ms": { "type": "integer", "description": "When this step triggers relative to sequence start (ms)." },
                                "if_hp_below": { "type": "number", "description": "Optional 0..1 HP ratio guard." },
                                "stop": { "type": "boolean" },
                                "select_slot": { "type": "integer" },
                                "select_item": { "type": "string" },
                                "move": { "type": "string" },
                                "preferred_range": { "type": "number" },
                                "jump": { "type": "boolean" },
                                "fly": { "type": "boolean" },
                                "drop_down": { "type": "boolean" },
                                "dash": { "type": "string" },
                                "attack": { "type": "boolean" },
                                "alt_attack": { "type": "boolean" },
                                "skill": { "type": "string" },
                                "skills": { "type": "array", "items": { "type": "string" } },
                                "aim": { "type": "object" },
                                "interact": { "type": "object" },
                                "mine": { "type": "object" }
                            }
                        }
                    }
                },
                "required": []
            }
        },
        {
            "name": "live_ai_navigate",
            "description": "Autonomous 60-FPS goal autopilot via TerraMcpBridge v0.4.0: 'to_tile', 'to_npc', 'to_item', 'kite_boss' (preferred-range orbit + auto-dodge + auto-attack + auto-heal), 'explore' (left/right with obstacle jump & lava avoidance), or 'stop'. Supports wait_ms + observe_after.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": { "type": "string", "description": "to_tile, to_npc, to_item, kite_boss, explore, or stop." },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "npc_index": { "type": "integer" },
                    "item_index": { "type": "integer" },
                    "direction": { "type": "string", "description": "left or right (for explore)." },
                    "arrival_radius": { "type": "number" },
                    "preferred_range": { "type": "number", "default": 18 },
                    "auto_dodge": { "type": "boolean", "default": true },
                    "auto_attack": { "type": "boolean", "default": true },
                    "auto_heal": { "type": "boolean", "default": true },
                    "heal_threshold": { "type": "number", "default": 0.55 },
                    "duration_ms": { "type": "integer", "default": 8000 },
                    "wait_ms": { "type": "integer" },
                    "observe_after": { "type": "boolean" }
                },
                "required": ["mode"]
            }
        },
        {
            "name": "live_manage_inventory",
            "description": "Full live inventory, equipment & chest manager via TerraMcpBridge v0.4.0. Actions: select_slot, move (swap/merge/split across inventory, armor, accessories, socialArmor, socialAccessories, misc, piggyBank, safe, defendersForge, voidVault, modAccessory, chest), equip (smart-detects armor/accessory/modAccessory/mount/cart/hook/pet), unequip, switch_loadout (0..2), use_item, quick_stack, trash, loot_all, deposit_all, open_chest, close_chest, read_chest.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string" },
                    "slot": { "type": "integer" },
                    "item": { "type": "string" },
                    "from_container": { "type": "string", "default": "inventory" },
                    "from_slot": { "type": "integer" },
                    "to_container": { "type": "string", "default": "inventory" },
                    "to_slot": { "type": "integer" },
                    "target_slot": { "type": "integer" },
                    "chest_index": { "type": "integer", "description": "Optional chest index for open_chest, read_chest, loot_all, or deposit_all." },
                    "count": { "type": "integer" },
                    "loadout": { "type": "integer" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "live_list_recipes",
            "description": "List vanilla and modded crafting recipes via TerraMcpBridge v0.4.0 using live nearby crafting stations, liquids, and player inventory. Set craftable_only=true to see only what can be crafted right now.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional item name substring filter (e.g. 'Torch', 'Desert Medallion', 'Work Bench')." },
                    "craftable_only": { "type": "boolean", "default": false },
                    "limit": { "type": "integer", "default": 60 }
                },
                "required": []
            }
        },
        {
            "name": "live_craft",
            "description": "Craft any vanilla or modded recipe live in-game via TerraMcpBridge v0.4.0 (consumes real ingredients with full Alchemy Table/station/condition support). Pass recipe_index or item name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "recipe_index": { "type": "integer" },
                    "item": { "type": "string", "description": "Item name (e.g. 'Work Bench', 'Torch', 'Suspicious Looking Eye', 'Desert Medallion')." },
                    "count": { "type": "integer", "default": 1 }
                },
                "required": []
            }
        },
        {
            "name": "find_tiles",
            "description": "Search a world region by vanilla tile ID, wall ID, liquid type, wire color, or paint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer", "default": 0 },
                    "y": { "type": "integer", "default": 0 },
                    "width": { "type": "integer", "default": 8400 },
                    "height": { "type": "integer", "default": 2400 },
                    "tile_id": { "type": "integer" },
                    "wall_id": { "type": "integer" },
                    "liquid_type": { "type": "string" },
                    "wire_color": { "type": "string" },
                    "paint": { "type": "integer" },
                    "limit": { "type": "integer", "default": 100 }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "replace_region",
            "description": "Bulk search-and-replace matching tiles, walls, liquids, or paints across any rectangle (set_tile=-1 clears active tile).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "match_tile": { "type": "integer" },
                    "match_wall": { "type": "integer" },
                    "match_liquid": { "type": "string" },
                    "set_tile": { "type": "integer" },
                    "set_frame_x": { "type": "integer", "default": 0 },
                    "set_frame_y": { "type": "integer", "default": 0 },
                    "set_wall": { "type": "integer" },
                    "set_liquid_type": { "type": "string" },
                    "set_liquid_amount": { "type": "integer", "default": 255 },
                    "set_tile_paint": { "type": "integer" },
                    "set_wall_paint": { "type": "integer" }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "set_tile_rect",
            "description": "Generic composable tile/wall/liquid/wire/actuator/shape/paint/coating setter for any rectangle (tile_id=-1 clears active tile).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "tile_id": { "type": "integer" },
                    "frame_x": { "type": "integer", "default": 0 },
                    "frame_y": { "type": "integer", "default": 0 },
                    "wall_id": { "type": "integer" },
                    "liquid_type": { "type": "string" },
                    "liquid_amount": { "type": "integer", "default": 255 },
                    "tile_paint": { "type": "integer" },
                    "wall_paint": { "type": "integer" },
                    "shape": { "type": "integer" },
                    "wire_color": { "type": "string" },
                    "has_actuator": { "type": "boolean" },
                    "inactive": { "type": "boolean", "default": false },
                    "echo_block": { "type": "boolean" },
                    "echo_wall": { "type": "boolean" },
                    "illuminant_block": { "type": "boolean" },
                    "illuminant_wall": { "type": "boolean" }
                },
                "required": ["wld_path", "x", "y", "width", "height"]
            }
        },
        {
            "name": "fill_liquid",
            "description": "Fill or drain water, lava, honey, shimmer, or none in any rectangle.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "liquid_type": { "type": "string" },
                    "amount": { "type": "integer", "default": 255 }
                },
                "required": ["wld_path", "x", "y", "width", "height", "liquid_type"]
            }
        },
        {
            "name": "draw_shape",
            "description": "Procedural geometry builder: draw circle, ellipse, arch, rect, or line with any vanilla tile/wall ID (tile_id=-1 carves air).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "shape_kind": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "rx": { "type": "integer" },
                    "ry": { "type": "integer", "default": 0 },
                    "x2": { "type": "integer" },
                    "y2": { "type": "integer" },
                    "tile_id": { "type": "integer" },
                    "wall_id": { "type": "integer" },
                    "filled": { "type": "boolean", "default": false },
                    "thickness": { "type": "integer", "default": 1 },
                    "clear_interior": { "type": "boolean", "default": false }
                },
                "required": ["wld_path", "shape_kind", "x", "y", "rx"]
            }
        },
        {
            "name": "convert_biome",
            "description": "Convert biome blocks across a region or the whole world (pure, crimson, corruption, hallow).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "target_biome": { "type": "string" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" }
                },
                "required": ["wld_path", "target_biome"]
            }
        },
        {
            "name": "search_all_storage",
            "description": "Search every vanilla chest, modded .twld chest, and Magic Storage network in a world for an item.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "query": { "type": "string" },
                    "item_id": { "type": "integer" },
                    "mod_name": { "type": "string" },
                    "item_name": { "type": "string" },
                    "limit": { "type": "integer", "default": 100 }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "edit_world_header",
            "description": "Edit world name, difficulty (0=Classic,1=Expert,2=Master,3=Journey), evil type, spawn point, time, day_time, moon_phase, blood_moon, or eclipse.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "name": { "type": "string" },
                    "game_mode": { "type": "integer" },
                    "is_crimson": { "type": "boolean" },
                    "spawn_x": { "type": "integer" },
                    "spawn_y": { "type": "integer" },
                    "time": { "type": "number" },
                    "day_time": { "type": "boolean" },
                    "moon_phase": { "type": "integer" },
                    "blood_moon": { "type": "boolean" },
                    "eclipse": { "type": "boolean" }
                },
                "required": ["wld_path"]
            }
        },
        {
            "name": "list_npcs",
            "description": "List all town NPCs with sprite ID, display name, current position, homeless flag, and home coordinates.",
            "inputSchema": {
                "type": "object",
                "properties": { "wld_path": { "type": "string" } },
                "required": ["wld_path"]
            }
        },
        {
            "name": "move_npc",
            "description": "Reassign a town NPC's home tile (and optionally move its position).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "npc_index": { "type": "integer" },
                    "home_x": { "type": "integer" },
                    "home_y": { "type": "integer" },
                    "move_position": { "type": "boolean", "default": true },
                    "homeless": { "type": "boolean" }
                },
                "required": ["wld_path", "npc_index", "home_x", "home_y"]
            }
        },
        {
            "name": "list_players",
            "description": "Auto-scan Terraria and tModLoader player directories for .plr (+ matching .tplr) files.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "get_player_info",
            "description": "Read a player's profile, difficulty, HP/Mana, permanent buffs, hair, usedMods, and modData systems.",
            "inputSchema": {
                "type": "object",
                "properties": { "plr_path": { "type": "string" } },
                "required": ["plr_path"]
            }
        },
        {
            "name": "get_player_inventory",
            "description": "Read non-empty items (vanilla + modded) from a player container (or all containers: inventory, armor, dye, misc_equips, misc_dyes, piggy_bank, safe, defenders_forge, void_vault).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plr_path": { "type": "string" },
                    "container": { "type": "string" }
                },
                "required": ["plr_path"]
            }
        },
        {
            "name": "edit_player_stats",
            "description": "Edit player name, difficulty (0-3), HP/max HP, Mana/max Mana, hair style, extra_accessory (Demon Heart), or unlocked_biome_torches.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plr_path": { "type": "string" },
                    "name": { "type": "string" },
                    "difficulty": { "type": "integer" },
                    "stat_life": { "type": "integer" },
                    "stat_life_max": { "type": "integer" },
                    "stat_mana": { "type": "integer" },
                    "stat_mana_max": { "type": "integer" },
                    "hair": { "type": "integer" },
                    "extra_accessory": { "type": "boolean" },
                    "unlocked_biome_torches": { "type": "boolean" }
                },
                "required": ["plr_path"]
            }
        },
        {
            "name": "edit_player_items",
            "description": "Add, replace, remove, or reforge vanilla (.plr) or modded (.tplr) items in any player container.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plr_path": { "type": "string" },
                    "container": { "type": "string", "default": "inventory" },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "slot": { "type": "integer" },
                                "item_id": { "type": "integer", "default": 0 },
                                "mod_name": { "type": "string" },
                                "item_name": { "type": "string" },
                                "stack": { "type": "integer", "default": 1 },
                                "prefix": { "type": "integer", "default": 0 },
                                "favorited": { "type": "boolean", "default": false }
                            },
                            "required": ["slot"]
                        }
                    }
                },
                "required": ["plr_path", "edits"]
            }
        },
        {
            "name": "clone_player",
            "description": "Clone a .plr (+ matching .tplr if present) to a new player file in the same folder and rename it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_plr": { "type": "string" },
                    "new_name": { "type": "string" }
                },
                "required": ["source_plr", "new_name"]
            }
        },
        {
            "name": "export_player_preset",
            "description": "Export a player's full inventory, armor, and vaults to JSON (file or inline).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plr_path": { "type": "string" },
                    "out_file": { "type": "string" }
                },
                "required": ["plr_path"]
            }
        },
        {
            "name": "import_player_preset",
            "description": "Import a player preset JSON file or inline JSON string onto a character.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plr_path": { "type": "string" },
                    "preset": { "type": "string" }
                },
                "required": ["plr_path", "preset"]
            }
        },
        {
            "name": "transfer_items",
            "description": "Copy or move vanilla/modded items directly between a world chest and a player container ('chest_to_player' or 'player_to_chest').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wld_path": { "type": "string" },
                    "plr_path": { "type": "string" },
                    "direction": { "type": "string" },
                    "chest_index": { "type": "integer" },
                    "container": { "type": "string", "default": "inventory" },
                    "slots": { "type": "array", "items": { "type": "integer" } },
                    "remove_from_source": { "type": "boolean", "default": false }
                },
                "required": ["wld_path", "plr_path", "direction", "chest_index", "slots"]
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
        "label_chests" => serde_json::to_value(arena::label_chests(
            Path::new(get_str("wld_path")?),
            args.get("query").and_then(Value::as_str),
        )?).map_err(|e| e.to_string())?,
        "live_status" => bridge::live_status(),
        "live_player_stats" => bridge::live_player_stats()?,
        "live_inventory" => bridge::live_inventory(
            args.get("include_banks").and_then(Value::as_bool).unwrap_or(true),
        )?,
        "live_inspect_region" => bridge::live_inspect_region(
            args.get("x").and_then(Value::as_i64).map(|v| v as i32),
            args.get("y").and_then(Value::as_i64).map(|v| v as i32),
            args.get("width").and_then(Value::as_u64).unwrap_or(40) as u32,
            args.get("height").and_then(Value::as_u64).unwrap_or(25) as u32,
            args.get("relative_to_player").and_then(Value::as_bool),
        )?,
        "live_undo" => bridge::live_undo()?,
        "live_clear_rect" => bridge::live_clear_rect(args)?,
        "live_place_tile" => bridge::live_place_tile(args)?,
        "live_build_arena" => bridge::live_build_arena(args)?,
        "live_skybridge" => bridge::live_skybridge(args)?,
        "live_hellevator" => bridge::live_hellevator(args)?,
        "live_npc_houses" => bridge::live_npc_houses(args)?,
        "live_give_item" => bridge::live_give_item(args)?,
        "live_remove_item" => bridge::live_remove_item(args)?,
        "live_teleport" => bridge::live_teleport(args)?,
        "live_world_control" => bridge::live_world_control(args)?,
        "live_observe" => bridge::live_observe(args)?,
        "live_world_map" => bridge::live_world_map(args)?,
        "live_list_skills" => bridge::live_list_skills()?,
        "live_ai_action" => bridge::live_ai_action(args)?,
        "live_ai_sequence" => bridge::live_ai_sequence(args)?,
        "live_ai_navigate" => bridge::live_ai_navigate(args)?,
        "live_manage_inventory" => bridge::live_manage_inventory(args)?,
        "live_list_recipes" => bridge::live_list_recipes(args)?,
        "live_craft" => bridge::live_craft(args)?,
        "find_tiles" => serde_json::to_value(world_dyn::find_tiles(
            Path::new(get_str("wld_path")?),
            args.get("x").and_then(Value::as_u64).unwrap_or(0) as usize,
            args.get("y").and_then(Value::as_u64).unwrap_or(0) as usize,
            args.get("width").and_then(Value::as_u64).unwrap_or(8400) as usize,
            args.get("height").and_then(Value::as_u64).unwrap_or(2400) as usize,
            args.get("tile_id").and_then(Value::as_u64).map(|v| v as u16),
            args.get("wall_id").and_then(Value::as_u64).map(|v| v as u16),
            args.get("liquid_type").and_then(Value::as_str),
            args.get("wire_color").and_then(Value::as_str),
            args.get("paint").and_then(Value::as_u64).map(|v| v as u8),
            args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize,
        )?).map_err(|e| e.to_string())?,
        "replace_region" => serde_json::to_value(world_dyn::replace_region(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            args.get("match_tile").and_then(Value::as_u64).map(|v| v as u16),
            args.get("match_wall").and_then(Value::as_u64).map(|v| v as u16),
            args.get("match_liquid").and_then(Value::as_str),
            args.get("set_tile").and_then(Value::as_i64).map(|v| v as i32),
            args.get("set_frame_x").and_then(Value::as_i64).unwrap_or(0) as i16,
            args.get("set_frame_y").and_then(Value::as_i64).unwrap_or(0) as i16,
            args.get("set_wall").and_then(Value::as_u64).map(|v| v as u16),
            args.get("set_liquid_type").and_then(Value::as_str),
            args.get("set_liquid_amount").and_then(Value::as_u64).unwrap_or(255) as u8,
            args.get("set_tile_paint").and_then(Value::as_u64).map(|v| v as u8),
            args.get("set_wall_paint").and_then(Value::as_u64).map(|v| v as u8),
        )?).map_err(|e| e.to_string())?,
        "set_tile_rect" => serde_json::to_value(world_dyn::set_tile_rect(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            args.get("tile_id").and_then(Value::as_i64).map(|v| v as i32),
            args.get("frame_x").and_then(Value::as_i64).unwrap_or(0) as i16,
            args.get("frame_y").and_then(Value::as_i64).unwrap_or(0) as i16,
            args.get("wall_id").and_then(Value::as_u64).map(|v| v as u16),
            args.get("liquid_type").and_then(Value::as_str),
            args.get("liquid_amount").and_then(Value::as_u64).unwrap_or(255) as u8,
            args.get("tile_paint").and_then(Value::as_u64).map(|v| v as u8),
            args.get("wall_paint").and_then(Value::as_u64).map(|v| v as u8),
            args.get("shape").and_then(Value::as_u64).map(|v| v as u8),
            args.get("wire_color").and_then(Value::as_str),
            args.get("has_actuator").and_then(Value::as_bool),
            args.get("inactive").and_then(Value::as_bool).unwrap_or(false),
            args.get("echo_block").and_then(Value::as_bool),
            args.get("echo_wall").and_then(Value::as_bool),
            args.get("illuminant_block").and_then(Value::as_bool),
            args.get("illuminant_wall").and_then(Value::as_bool),
        )?).map_err(|e| e.to_string())?,
        "fill_liquid" => serde_json::to_value(world_dyn::fill_liquid(
            Path::new(get_str("wld_path")?),
            get_usize("x")?,
            get_usize("y")?,
            get_usize("width")?,
            get_usize("height")?,
            get_str("liquid_type")?,
            args.get("amount").and_then(Value::as_u64).unwrap_or(255) as u8,
        )?).map_err(|e| e.to_string())?,
        "draw_shape" => serde_json::to_value(world_dyn::draw_shape(
            Path::new(get_str("wld_path")?),
            get_str("shape_kind")?,
            args.get("x").and_then(Value::as_i64).ok_or_else(|| "Missing 'x'".to_string())? as i32,
            args.get("y").and_then(Value::as_i64).ok_or_else(|| "Missing 'y'".to_string())? as i32,
            args.get("rx").and_then(Value::as_i64).ok_or_else(|| "Missing 'rx'".to_string())? as i32,
            args.get("ry").and_then(Value::as_i64).unwrap_or(0) as i32,
            args.get("x2").and_then(Value::as_i64).map(|v| v as i32),
            args.get("y2").and_then(Value::as_i64).map(|v| v as i32),
            args.get("tile_id").and_then(Value::as_i64).map(|v| v as i32),
            args.get("wall_id").and_then(Value::as_u64).map(|v| v as u16),
            args.get("filled").and_then(Value::as_bool).unwrap_or(false),
            args.get("thickness").and_then(Value::as_i64).unwrap_or(1) as i32,
            args.get("clear_interior").and_then(Value::as_bool).unwrap_or(false),
        )?).map_err(|e| e.to_string())?,
        "convert_biome" => serde_json::to_value(world_dyn::convert_biome(
            Path::new(get_str("wld_path")?),
            get_str("target_biome")?,
            args.get("x").and_then(Value::as_u64).map(|v| v as usize),
            args.get("y").and_then(Value::as_u64).map(|v| v as usize),
            args.get("width").and_then(Value::as_u64).map(|v| v as usize),
            args.get("height").and_then(Value::as_u64).map(|v| v as usize),
        )?).map_err(|e| e.to_string())?,
        "search_all_storage" => serde_json::to_value(world_dyn::search_all_storage(
            Path::new(get_str("wld_path")?),
            args.get("query").and_then(Value::as_str),
            args.get("item_id").and_then(Value::as_i64).map(|v| v as i32),
            args.get("mod_name").and_then(Value::as_str),
            args.get("item_name").and_then(Value::as_str),
            args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize,
        )?).map_err(|e| e.to_string())?,
        "edit_world_header" => serde_json::to_value(world_dyn::edit_world_header(
            Path::new(get_str("wld_path")?),
            args.get("name").and_then(Value::as_str),
            args.get("game_mode").and_then(Value::as_i64).map(|v| v as i32),
            args.get("is_crimson").and_then(Value::as_bool),
            args.get("spawn_x").and_then(Value::as_i64).map(|v| v as i32),
            args.get("spawn_y").and_then(Value::as_i64).map(|v| v as i32),
            args.get("time").and_then(Value::as_f64),
            args.get("day_time").and_then(Value::as_bool),
            args.get("moon_phase").and_then(Value::as_i64).map(|v| v as i32),
            args.get("blood_moon").and_then(Value::as_bool),
            args.get("eclipse").and_then(Value::as_bool),
        )?).map_err(|e| e.to_string())?,
        "list_npcs" => serde_json::to_value(world_dyn::list_npcs(
            Path::new(get_str("wld_path")?),
        )?).map_err(|e| e.to_string())?,
        "move_npc" => serde_json::to_value(world_dyn::move_npc(
            Path::new(get_str("wld_path")?),
            get_usize("npc_index")?,
            args.get("home_x").and_then(Value::as_i64).ok_or_else(|| "Missing 'home_x'".to_string())? as i32,
            args.get("home_y").and_then(Value::as_i64).ok_or_else(|| "Missing 'home_y'".to_string())? as i32,
            args.get("move_position").and_then(Value::as_bool).unwrap_or(true),
            args.get("homeless").and_then(Value::as_bool),
        )?).map_err(|e| e.to_string())?,
        "list_players" => serde_json::to_value(player::list_players()).map_err(|e| e.to_string())?,
        "get_player_info" => serde_json::to_value(player::get_player_info(
            Path::new(get_str("plr_path")?),
        )?).map_err(|e| e.to_string())?,
        "get_player_inventory" => serde_json::to_value(player::get_player_inventory(
            Path::new(get_str("plr_path")?),
            args.get("container").and_then(Value::as_str),
        )?).map_err(|e| e.to_string())?,
        "edit_player_stats" => serde_json::to_value(player::edit_player_stats(
            Path::new(get_str("plr_path")?),
            args.get("name").and_then(Value::as_str),
            args.get("difficulty").and_then(Value::as_u64).map(|v| v as u8),
            args.get("stat_life").and_then(Value::as_i64).map(|v| v as i32),
            args.get("stat_life_max").and_then(Value::as_i64).map(|v| v as i32),
            args.get("stat_mana").and_then(Value::as_i64).map(|v| v as i32),
            args.get("stat_mana_max").and_then(Value::as_i64).map(|v| v as i32),
            args.get("hair").and_then(Value::as_i64).map(|v| v as i32),
            args.get("extra_accessory").and_then(Value::as_bool),
            args.get("unlocked_biome_torches").and_then(Value::as_bool),
        )?).map_err(|e| e.to_string())?,
        "edit_player_items" => {
            let edits: Vec<player::PlayerItemEdit> = serde_json::from_value(
                args.get("edits").cloned().ok_or_else(|| "Missing 'edits' array".to_string())?,
            ).map_err(|e| format!("Invalid edits: {e}"))?;
            serde_json::to_value(player::edit_player_items(
                Path::new(get_str("plr_path")?),
                args.get("container").and_then(Value::as_str).unwrap_or("inventory"),
                &edits,
            )?).map_err(|e| e.to_string())?
        }
        "clone_player" => serde_json::to_value(player::clone_player(
            Path::new(get_str("source_plr")?),
            get_str("new_name")?,
        )?).map_err(|e| e.to_string())?,
        "export_player_preset" => player::export_player_preset(
            Path::new(get_str("plr_path")?),
            args.get("out_file").and_then(Value::as_str).map(Path::new),
        )?,
        "import_player_preset" => serde_json::to_value(player::import_player_preset(
            Path::new(get_str("plr_path")?),
            get_str("preset")?,
        )?).map_err(|e| e.to_string())?,
        "transfer_items" => {
            let slots: Vec<usize> = serde_json::from_value(
                args.get("slots").cloned().ok_or_else(|| "Missing 'slots' array".to_string())?,
            ).map_err(|e| format!("Invalid slots: {e}"))?;
            json!({
                "summary": player::transfer_items(
                    Path::new(get_str("wld_path")?),
                    Path::new(get_str("plr_path")?),
                    get_str("direction")?,
                    get_usize("chest_index")?,
                    args.get("container").and_then(Value::as_str).unwrap_or("inventory"),
                    &slots,
                    args.get("remove_from_source").and_then(Value::as_bool).unwrap_or(false),
                )?
            })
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
                    "serverInfo": { "name": "terra-mcp", "version": "0.4.0" }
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
