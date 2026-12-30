<div align="center">

<h1>🛠️ terra-mcp</h1>

<p><strong>Let any AI assistant inspect and edit your Terraria &amp; tModLoader worlds safely.</strong></p>

<p>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/steveharianto/terra-mcp?style=for-the-badge&color=4caf50" alt="License" /></a>
  <img src="https://img.shields.io/badge/VERSION-0.4.0-0096ff?style=for-the-badge" alt="Version 0.4.0" />
  <img src="https://img.shields.io/badge/MCP-2024--11--05%20STDIO-0096ff?style=for-the-badge" alt="MCP Stdio" />
  <img src="https://img.shields.io/badge/RUST-ZERO%20RUNTIME%20DEPS-dea584?style=for-the-badge&logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/Terraria-1.4.4%20%26%201.4.5-3ecf6e?style=for-the-badge" alt="Terraria 1.4.4 & 1.4.5" />
</p>

<p>
  A lightweight, backup-first local <strong>Model Context Protocol (MCP)</strong> server for lossless <code>.wld</code> + <code>.twld</code> world-file inspection, arena building, modded tile/wall editing, chest creation, modded chest items, dynamic <code>.tmod</code> item catalog discovery, all-items storage hall building, boss flags, wiring, slopes/paints/coatings, blueprints, and multi-step undo. Works with Antigravity, Claude Desktop, Claude Code, Cursor, VS Code MCP, and any MCP stdio client.
</p>

</div>

---

## Tools (80)

### Inspection, Catalog & History
| Tool | Description |
| --- | --- |
| `list_worlds` | Auto-scan `tModLoader\Worlds` and vanilla `Worlds` for `.wld` (+ matching `.twld`). |
| `get_world_info` | Read world metadata (name, seed, version, game mode, size, spawn, dungeon, surface/rock layers, evil, chests). |
| `inspect_region` | Count solids, platforms, walls, liquids, and chests in a rectangle + compact ASCII preview. |
| `find_biomes` | Detect major vanilla biomes (and Calamity Abyss/Sulphurous Sea side) sorted left-to-right. |
| `find_markers` | Locate Spawn, Dungeon, Lihzahrd Altar, Queen Bee Larvae, Orbs/Hearts, Plantera's Bulbs, Altars, and Calamity Draedon Labs. |
| `list_item_catalog` | Dynamically list vanilla item IDs or installed `.tmod` mod items (e.g. `source='vanilla'`, `'CalamityMod'`, or `'mods'`). |
| `clone_world` | Copy a `.wld` (+ `.twld`) to a new world file and rename its internal header. |
| `restore_backup` | Restore `.wld` (+ `.twld`) from the one-time `.terra-mcp.bak` safety backup. |
| `list_history` | List saved multi-step undo snapshots (max 15 per world). |
| `undo` | Undo the latest edit or jump back to a specific `snapshot_id`. |

### Arena, World Clearing & Storage Builders
| Tool | Description |
| --- | --- |
| `clear_world` | Clear the entire world (tiles, optional walls/liquids/chests, optional spawn platform) and sync `.twld` fast. |
| `clear_rect` | Excavate a rectangle (skips chest `2×2` footprints, syncs `.twld`). |
| `place_platforms` | Place horizontal rows of flat platforms (`Tile 19`) with exact vertical spacing. |
| `place_arena_buffs` | Place **Campfires**, **Torches**, **Heart Lanterns**, **Stars in a Bottle**, **Bast Statues**, and **Peace Candles**. |
| `build_arena` | One-shot boss arena builder (clear box → optional border → spaced platforms → buffs). |
| `dig_hellevator` | Dig a vertical shaft to the Underworld with optional brick side walls and periodic torches. |
| `build_skybridge` | Build an Asphalt (`Tile 198`) or Platform (`Tile 19`) skybridge with clear headroom & optional buffs. |
| `build_npc_houses` | Build a row of compact valid Terraria NPC houses (Wood walls, door, work bench, chair, torch). |
| `place_honey_pocket` | Place a Bubble Block (`Tile 379`) enclosure filled with Honey liquid for boss arena regen. |
| `place_sunflower` | Place a Sunflower (`Tile 27`, `2×4`) on two Grass blocks (`Tile 2`) for the Happy! speed buff. |
| `place_minecart_track` | Place a horizontal Minecart Track (`Tile 314`) line with optional cleared headroom. |
| `build_all_items_storage` | Build an organized multi-floor storage hall filled with labeled chests containing vanilla + installed mod items (e.g. `CalamityMod`). |

### Modded Tiles & Walls (`.twld`)
| Tool | Description |
| --- | --- |
| `list_modded_palette` | List all modded tiles and modded walls registered in a world's `.twld` file. |
| `place_modded_tiles` | Place modded tiles into `.twld` (`tileMap` + `tileData`) and clear overlapping vanilla tiles in `.wld`. |
| `place_modded_walls` | Place modded walls into `.twld` (`wallMap` + `wallData`) and clear overlapping vanilla walls in `.wld`. |

### Chests & Boss Progression
| Tool | Description |
| --- | --- |
| `list_chests` | List chests with coordinates, names, and non-empty vanilla slots (with optional name/coord filter). |
| `place_chest` | Place a new `2×2` Chest (`Tile 21`) with optional name, style, and initial vanilla (`.wld`) or modded (`.twld`) items. |
| `edit_chest` | Rename a chest and/or edit vanilla (`.wld`) or modded (`.twld`) item slots (set `stack=0` to clear). |
| `get_boss_flags` | Read vanilla boss flags (`.wld` header) and Calamity `DownedBossSystem` flags (`.twld`). |
| `set_boss_flag` | Toggle a vanilla boss flag (`eye_of_cthulhu`, `evil_boss`, `skeletron`, `queen_bee`, `destroyer`, `twins`, `skeletron_prime`, `plantera`, `golem`, `king_slime`, `hardmode`) or any Calamity `downedFlags` string. |

### Wiring, Shapes, Paints & Coatings
| Tool | Description |
| --- | --- |
| `place_wire_line` | Draw a wire line (`red`, `blue`, `green`, `yellow`) with optional actuators and inactive state. |
| `place_teleporter_pair` | Place two linked Teleporters (`Tile 235`) + Switches (`Tile 136`) wired together orthogonally. |
| `set_tile_shape` | Set slope/half-block shape (`0`=normal, `1`=half, `2`=down-right, `3`=down-left, `4`=up-right, `5`=up-left). |
| `paint_region` | Apply tile paint, wall paint, echo coating, or illuminant coating (Terraria 1.4.4+). |

### Blueprints
| Tool | Description |
| --- | --- |
| `export_blueprint` | Export any tile rectangle (preserving walls, liquids, wires, actuators, slopes, paints, coatings) as JSON. |
| `import_blueprint` | Import a blueprint JSON file or inline JSON string at `(dst_x, dst_y)` with optional `flip_x` and `skip_air`. |

### Dynamic World Editing
| Tool | Description |
| --- | --- |
| `find_tiles` | Search a region by vanilla tile ID, wall ID, liquid type, wire color, or paint. |
| `replace_region` | Bulk search-and-replace matching tiles, walls, liquids, or paints in a rectangle (`set_tile=-1` clears). |
| `set_tile_rect` | Composable tile/wall/liquid/wire/actuator/shape/paint/coating setter for any rectangle. |
| `fill_liquid` | Fill or drain `water`, `lava`, `honey`, `shimmer`, or `none` in any rectangle. |
| `draw_shape` | Procedural geometry: `circle`, `ellipse`, `arch`, `rect`, or `line` with any tile/wall ID. |
| `convert_biome` | Convert biome blocks (`pure`, `crimson`, `corruption`, `hallow`) across a region or the whole world. |
| `search_all_storage` | Search every vanilla chest, modded `.twld` chest, and **Magic Storage** network for an item. |
| `edit_world_header` | Edit name, difficulty, evil type, spawn point, time, `day_time`, `moon_phase`, `blood_moon`, or `eclipse`. |
| `list_npcs` / `move_npc` | Inspect town NPCs, reassign home tiles, and optionally move their positions. |

### Players (`.plr` + `.tplr`) & Cross-Transfer
| Tool | Description |
| --- | --- |
| `list_players` | Auto-scan `tModLoader\Players` and vanilla `Players` for `.plr` (+ `.tplr`). |
| `get_player_info` | Read profile, difficulty, HP/Mana, permanent buffs, hair, `usedMods`, and `modData` systems. |
| `get_player_inventory` | Read vanilla + modded items from `inventory`, `armor`, `dye`, `misc_equips`, `misc_dyes`, `piggy_bank`, `safe`, `defenders_forge`, and `void_vault`. |
| `edit_player_stats` | Edit name, difficulty, HP/max HP, Mana/max Mana, hair, Demon Heart, and Torch God's Favor. |
| `edit_player_items` | Add, replace, remove, or reforge vanilla (`.plr`) or modded (`.tplr`) items in any container. |
| `clone_player` | Clone a `.plr` (+ `.tplr`) to a new character file and rename it. |
| `export_player_preset` / `import_player_preset` | Save/load player inventory, armor, and vaults as JSON. |
| `transfer_items` | Copy or move vanilla/modded items between a world chest and a player container. |

### Live In-Game Bridge (`TerraMcpBridge`)
| Tool | Description |
| --- | --- |
| `live_status` | Check if the in-game `TerraMcpBridge` tModLoader mod is running. |
| `live_player_stats` / `live_inventory` | Read active player stats, buffs, biomes, inventory, and banks live from tModLoader. |
| `live_inspect_region` / `live_undo` | Inspect live world tiles and undo the latest in-memory bridge tile snapshot. |
| `live_clear_rect` / `live_place_tile` | Excavate or place vanilla/modded (`ModName:TileName`) tiles, walls, and liquids live with chest/TE protection & undo. |
| `live_build_arena` / `live_skybridge` | Build a full boss arena or Asphalt/Platform/modded skybridge relative to the player live in-game. |
| `live_hellevator` / `live_npc_houses` | Dig a lined hellevator beside the player or build valid NPC houses live in-game. |
| `live_give_item` / `live_remove_item` | Give or remove vanilla/modded items (with optional prefix) in the live session. |
| `live_teleport` / `live_world_control` | Teleport to landmarks/coords, set time/weather/events, heal player, clear enemies, or spawn NPCs/bosses live. |
| `live_observe` / `live_world_map` | Single-call real-time AI perception snapshot (incl. tactical ASCII grid, enemies, projectiles, gear, mod slots) & full-world ASCII map. |
| `live_list_skills` / `live_manage_inventory` | Discover built-in skills + modded keybinds; equip/unequip/move/swap/split items, switch loadouts, and manage mod accessory slots. |
| `live_ai_action` / `live_ai_sequence` / `live_ai_navigate` | Persistent 60-FPS control, timed action choreography timelines (`at_ms`, `if_hp_below`, `loop`), and boss-kiting autopilot with `wait_ms` + `observe_after`. |
| `live_list_recipes` / `live_craft` | List live vanilla/modded crafting recipes (by station & inventory) and craft items in-game with real ingredient consumption. |

---

## Safety Guarantees

- **Multi-step undo + backup first:** Every mutating tool snapshots the world into `.terra-mcp-history/<world>/` (up to 15 steps) and ensures `<world>.wld.terra-mcp.bak` (and `.twld.terra-mcp.bak`) exists before writing.
- **Chest protection:** Tile-editing tools automatically skip `2×2` chest footprints.
- **No bundled game/mod assets:** Modded item catalogs are discovered dynamically from your local `.tmod` archives at runtime.
- **Lossless `.wld` & `.twld` preservation:** Supports both Terraria `1.4.4` (`v279` tModLoader) and `1.4.5` (`v329` vanilla) chest/header formats, preserving NPCs, `tileEntities` (e.g. Magic Storage), and `modData` (e.g. Calamity) verbatim.
- **Close the world first:** Always exit the world in Terraria / tModLoader before running edit tools.

> **Disclaimer:** Unofficial fan-made tool. Not affiliated with Re-Logic, tModLoader, Calamity Mod, or Magic Storage. No game assets or saves are bundled.

---

## Build & Configure

```powershell
cargo build --release
```

Add to any MCP client's config (e.g. `mcp_config.json`, `claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "terra-mcp": {
      "command": "C:\\path\\to\\terra-mcp\\target\\release\\terra-mcp.exe",
      "args": []
    }
  }
}
```

### CLI Helper
You can also clone worlds directly from the command line:
```powershell
.\target\release\terra-mcp.exe clone "C:\path\to\World.wld" "My Test World"
```

---

## License

Released under the [MIT License](LICENSE).
