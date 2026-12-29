<div align="center">

<h1>🛠️ terra-mcp</h1>

<p><strong>Let any AI assistant inspect and build arenas in your Terraria &amp; tModLoader worlds.</strong></p>

<p>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/steveharianto/terra-mcp?style=for-the-badge&color=4caf50" alt="License" /></a>
  <img src="https://img.shields.io/badge/MCP-2024--11--05%20STDIO-0096ff?style=for-the-badge" alt="MCP Stdio" />
  <img src="https://img.shields.io/badge/RUST-ZERO%20RUNTIME%20DEPS-dea584?style=for-the-badge&logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/Terraria-1.4.4%20%26%201.4.5-3ecf6e?style=for-the-badge" alt="Terraria 1.4.4 & 1.4.5" />
</p>

<p>
  A lightweight, backup-first local <strong>Model Context Protocol (MCP)</strong> server for lossless <code>.wld</code> + <code>.twld</code> world-file inspection and arena building. Works with Antigravity, Claude Desktop, Claude Code, Cursor, VS Code MCP, and any MCP stdio client.
</p>

</div>

---

## Tools (14)

### Inspection & Management
| Tool | Description |
| --- | --- |
| `list_worlds` | Auto-scan `tModLoader\Worlds` and vanilla `Worlds` for `.wld` (+ matching `.twld`). |
| `get_world_info` | Read world metadata (name, seed, version, size, spawn, dungeon, surface/rock layers, evil, chests). |
| `inspect_region` | Count solids, platforms, walls, liquids, and chests in a rectangle + compact ASCII preview. |
| `find_biomes` | Detect major vanilla biomes (and Calamity Abyss/Sulphurous Sea side) sorted left-to-right. |
| `find_markers` | Locate Spawn, Dungeon, Lihzahrd Altar, Queen Bee Larvae, Orbs/Hearts, Plantera's Bulbs, Altars, and Calamity Draedon Labs. |
| `clone_world` | Copy a `.wld` (+ `.twld`) to a new world file and rename its internal header. |
| `restore_backup` | Restore `.wld` (+ `.twld`) from `.terra-mcp.bak` for instant undo. |

### World Editing & Builders
| Tool | Description |
| --- | --- |
| `clear_rect` | Excavate a rectangle (skips chest `2×2` footprints, creates `.terra-mcp.bak`, syncs `.twld`). |
| `place_platforms` | Place horizontal rows of flat platforms (`Tile 19`) with exact vertical spacing. |
| `place_arena_buffs` | Place **Campfires**, **Torches**, **Heart Lanterns**, **Stars in a Bottle**, **Bast Statues**, and **Peace Candles**. |
| `build_arena` | One-shot boss arena builder (clear box → optional border → spaced platforms → buffs). |
| `dig_hellevator` | Dig a vertical shaft to the Underworld with optional brick side walls and periodic torches. |
| `build_skybridge` | Build an Asphalt (`Tile 198`) or Platform (`Tile 19`) skybridge with clear headroom & optional buffs. |
| `build_npc_houses` | Build a row of compact valid Terraria NPC houses (Wood walls, door, work bench, chair, torch). |

---

## Safety Guarantees

- **Backup first:** Every edit automatically creates `<world>.wld.terra-mcp.bak` (and `.twld.terra-mcp.bak`) once before modifying files.
- **Chest protection:** Editing tools automatically skip `2×2` chest footprints.
- **Lossless `.wld` & `.twld` preservation:** Preserves wires, actuators, slopes, coatings, chests, NPCs, `tileEntities` (e.g. Magic Storage), and `modData` (e.g. Calamity) verbatim.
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
