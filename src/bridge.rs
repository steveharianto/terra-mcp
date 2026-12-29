use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeConfig {
    url: String,
    token: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    world_name: Option<String>,
    #[serde(default)]
    mod_version: Option<String>,
}

fn bridge_config_path() -> Result<PathBuf, String> {
    let local = dirs::data_local_dir()
        .ok_or_else(|| "Could not locate %LOCALAPPDATA% directory.".to_string())?;
    Ok(local.join("terra-mcp").join("bridge.json"))
}

fn load_config() -> Result<BridgeConfig, String> {
    let path = bridge_config_path()?;
    if !path.exists() {
        return Err(format!(
            "tModLoader bridge not running (missing {}). Start tModLoader with Terra MCP Bridge enabled and load a world.",
            path.display()
        ));
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    serde_json::from_str::<BridgeConfig>(&text)
        .map_err(|e| format!("Invalid bridge config at {}: {e}", path.display()))
}

fn parse_loopback_addr(url: &str) -> Result<(String, SocketAddr), String> {
    let stripped = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("Bridge URL must start with http:// (got '{url}')"))?;
    let host_port = stripped.split('/').next().unwrap_or("");
    let port_str = host_port
        .strip_prefix("127.0.0.1:")
        .ok_or_else(|| format!("Bridge URL must bind to 127.0.0.1:<port> (got '{url}')"))?;
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("Invalid port in bridge URL '{url}'"))?;
    let addr: SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .map_err(|e| format!("Invalid loopback address: {e}"))?;
    Ok((host_port.to_string(), addr))
}

fn decode_chunked(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let rest = &data[pos..];
        let Some(crlf_rel) = rest.windows(2).position(|w| w == b"\r\n") else {
            return Err("Malformed chunked HTTP response (missing size CRLF)".to_string());
        };
        let size_line = std::str::from_utf8(&rest[..crlf_rel])
            .map_err(|_| "Malformed chunk size line".to_string())?;
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| format!("Invalid chunk size '{size_hex}'"))?;
        pos += crlf_rel + 2;
        if size == 0 {
            break;
        }
        if pos + size > data.len() {
            return Err("Truncated chunked HTTP response".to_string());
        }
        out.extend_from_slice(&data[pos..pos + size]);
        pos += size;
        if data.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    Ok(out)
}

fn request_with_config(
    cfg: &BridgeConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    let (host_header, addr) = parse_loopback_addr(&cfg.url)?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| {
        format!(
            "Could not connect to TerraMcpBridge at {} ({e}). Ensure tModLoader is running with a world loaded.",
            cfg.url
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(16)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(6)));

    let body_bytes = match body {
        Some(v) => serde_json::to_vec(v).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nX-Terra-Token: {}\r\nConnection: close\r\n",
        cfg.token
    );
    if !body_bytes.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body_bytes.len()
        ));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .and_then(|_| stream.write_all(&body_bytes))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Failed sending request to TerraMcpBridge: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed reading response from TerraMcpBridge: {e}"))?;

    let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("Invalid HTTP response from TerraMcpBridge (missing header separator).".to_string());
    };
    let headers_str = String::from_utf8_lossy(&raw[..split]);
    let mut lines = headers_str.lines();
    let status_line = lines.next().unwrap_or("");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let is_chunked = lines.any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });

    let body_raw = &raw[split + 4..];
    let decoded = if is_chunked {
        decode_chunked(body_raw)?
    } else {
        body_raw.to_vec()
    };

    let parsed: Value = if decoded.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&decoded)
            .map_err(|e| format!("Invalid JSON from TerraMcpBridge (HTTP {status_code}): {e}"))?
    };

    if !(200..300).contains(&status_code) {
        let msg = parsed
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("request failed");
        return Err(format!("TerraMcpBridge HTTP {status_code}: {msg}"));
    }

    Ok(parsed)
}

fn request_json(method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let cfg = load_config()?;
    request_with_config(&cfg, method, path, body)
}

pub fn live_status() -> Value {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(reason) => {
            return json!({
                "connected": false,
                "reason": reason,
                "hint": "Enable 'Terra MCP Bridge' in tModLoader and load a world (e.g. MCP Test) to activate the live bridge."
            });
        }
    };

    match request_with_config(&cfg, "GET", "/ping", None) {
        Ok(mut ping) => {
            if let Some(obj) = ping.as_object_mut() {
                obj.insert("connected".to_string(), json!(true));
                obj.insert("url".to_string(), json!(cfg.url));
                if let Some(pid) = cfg.pid {
                    obj.insert("pid".to_string(), json!(pid));
                }
            }
            ping
        }
        Err(reason) => json!({
            "connected": false,
            "url": cfg.url,
            "configWorldName": cfg.world_name,
            "configModVersion": cfg.mod_version,
            "reason": reason,
            "hint": "A stale bridge.json was found or tModLoader stopped responding. Restart/reload your world in tModLoader."
        }),
    }
}

pub fn live_player_stats() -> Result<Value, String> {
    request_json("GET", "/player/state", None)
}

pub fn live_inventory(include_banks: bool) -> Result<Value, String> {
    let path = if include_banks {
        "/player/inventory?includeBanks=true"
    } else {
        "/player/inventory?includeBanks=false"
    };
    request_json("GET", path, None)
}

pub fn live_inspect_region(
    x: Option<i32>,
    y: Option<i32>,
    width: u32,
    height: u32,
    relative_to_player: Option<bool>,
) -> Result<Value, String> {
    let mut payload = serde_json::Map::new();
    if let Some(v) = x {
        payload.insert("x".to_string(), json!(v));
    }
    if let Some(v) = y {
        payload.insert("y".to_string(), json!(v));
    }
    payload.insert("width".to_string(), json!(width));
    payload.insert("height".to_string(), json!(height));
    if let Some(rel) = relative_to_player {
        payload.insert("relativeToPlayer".to_string(), json!(rel));
    }
    request_json("POST", "/world/inspect", Some(&Value::Object(payload)))
}

pub fn live_undo() -> Result<Value, String> {
    request_json("POST", "/world/undo", Some(&json!({})))
}

fn copy_key(args: &Value, payload: &mut serde_json::Map<String, Value>, src: &str, dst: &str) {
    if let Some(v) = args.get(src) {
        if !v.is_null() {
            payload.insert(dst.to_string(), v.clone());
        }
    }
}

pub fn live_clear_rect(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "y", "y");
    copy_key(args, &mut p, "width", "width");
    copy_key(args, &mut p, "height", "height");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "clear_walls", "clearWalls");
    copy_key(args, &mut p, "clear_liquids", "clearLiquids");
    copy_key(args, &mut p, "protect_chests", "protectChests");
    request_json("POST", "/world/clear", Some(&Value::Object(p)))
}

pub fn live_place_tile(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "y", "y");
    copy_key(args, &mut p, "width", "width");
    copy_key(args, &mut p, "height", "height");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "tile", "tile");
    copy_key(args, &mut p, "wall", "wall");
    copy_key(args, &mut p, "liquid", "liquid");
    copy_key(args, &mut p, "clear_tile", "clearTile");
    copy_key(args, &mut p, "clear_wall", "clearWall");
    copy_key(args, &mut p, "protect_chests", "protectChests");
    request_json("POST", "/world/place-tile", Some(&Value::Object(p)))
}

pub fn live_build_arena(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "y", "y");
    copy_key(args, &mut p, "width", "width");
    copy_key(args, &mut p, "height", "height");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "platform_spacing", "platformSpacing");
    copy_key(args, &mut p, "platform_style", "platformStyle");
    copy_key(args, &mut p, "border_tile", "borderTile");
    copy_key(args, &mut p, "clear_walls", "clearWalls");
    copy_key(args, &mut p, "clear_liquids", "clearLiquids");
    copy_key(args, &mut p, "add_buffs", "addBuffs");
    copy_key(args, &mut p, "protect_chests", "protectChests");
    request_json("POST", "/world/build-arena", Some(&Value::Object(p)))
}

pub fn live_skybridge(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "y", "y");
    copy_key(args, &mut p, "length", "length");
    copy_key(args, &mut p, "direction", "direction");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "material", "material");
    copy_key(args, &mut p, "clear_headroom", "clearHeadroom");
    copy_key(args, &mut p, "add_buffs", "addBuffs");
    copy_key(args, &mut p, "protect_chests", "protectChests");
    request_json("POST", "/world/build-skybridge", Some(&Value::Object(p)))
}

pub fn live_hellevator(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "start_y", "startY");
    copy_key(args, &mut p, "end_y", "endY");
    copy_key(args, &mut p, "shaft_width", "shaftWidth");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "lining_tile", "liningTile");
    copy_key(args, &mut p, "add_torches", "addTorches");
    copy_key(args, &mut p, "add_rope", "addRope");
    copy_key(args, &mut p, "protect_chests", "protectChests");
    request_json("POST", "/world/dig-hellevator", Some(&Value::Object(p)))
}

pub fn live_npc_houses(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "y", "y");
    copy_key(args, &mut p, "count", "count");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "wall_tile", "wallTile");
    copy_key(args, &mut p, "bg_wall", "bgWall");
    copy_key(args, &mut p, "protect_chests", "protectChests");
    request_json("POST", "/world/build-npc-houses", Some(&Value::Object(p)))
}

pub fn live_give_item(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "item", "item");
    copy_key(args, &mut p, "stack", "stack");
    copy_key(args, &mut p, "prefix", "prefix");
    request_json("POST", "/player/give", Some(&Value::Object(p)))
}

pub fn live_remove_item(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "item", "item");
    copy_key(args, &mut p, "slot", "slot");
    copy_key(args, &mut p, "count", "count");
    copy_key(args, &mut p, "include_banks", "includeBanks");
    request_json("POST", "/player/remove", Some(&Value::Object(p)))
}

pub fn live_teleport(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "x", "x");
    copy_key(args, &mut p, "y", "y");
    copy_key(args, &mut p, "relative_to_player", "relativeToPlayer");
    copy_key(args, &mut p, "destination", "destination");
    request_json("POST", "/player/teleport", Some(&Value::Object(p)))
}

pub fn live_world_control(args: &Value) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    copy_key(args, &mut p, "time_of_day", "timeOfDay");
    copy_key(args, &mut p, "day_time", "dayTime");
    copy_key(args, &mut p, "time", "time");
    copy_key(args, &mut p, "rain", "rain");
    copy_key(args, &mut p, "blood_moon", "bloodMoon");
    copy_key(args, &mut p, "eclipse", "eclipse");
    copy_key(args, &mut p, "heal_player", "healPlayer");
    copy_key(args, &mut p, "clear_enemies", "clearEnemies");
    copy_key(args, &mut p, "include_bosses", "includeBosses");
    copy_key(args, &mut p, "spawn_npc", "spawnNpc");
    request_json("POST", "/world/control", Some(&Value::Object(p)))
}
