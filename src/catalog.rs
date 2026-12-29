use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use byteorder::{LittleEndian, ReadBytesExt};
use flate2::read::DeflateDecoder;
use serde::Serialize;

use crate::wld::EditableWorld;

#[derive(Clone, Debug, Serialize)]
pub struct CatalogItem {
    pub mod_name: String,
    pub item_id: Option<i32>,
    pub item_name: String,
    pub display_name: String,
    pub category: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstalledMod {
    pub mod_name: String,
    pub version: String,
    pub tml_version: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CatalogResponse {
    pub source: String,
    pub total_matching: usize,
    pub offset: usize,
    pub limit: usize,
    pub categories: Vec<String>,
    pub installed_mods: Vec<InstalledMod>,
    pub items: Vec<CatalogItem>,
}

struct TmodInfo {
    mod_name: String,
    mod_version: String,
    tml_version: String,
    path: PathBuf,
}

struct TmodEntry {
    name: String,
    ulen: usize,
    clen: usize,
}

fn read_7bit_string<R: Read>(r: &mut R) -> Result<String, std::io::Error> {
    let mut len: usize = 0;
    let mut shift: u32 = 0;
    loop {
        let b = r.read_u8()?;
        len |= ((b & 0x7F) as usize) << shift;
        if (b & 0x80) == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "7-bit string too long",
            ));
        }
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    String::from_utf8(buf)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn read_tmod_header(path: &Path) -> Option<TmodInfo> {
    let mut f = File::open(path).ok()?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).ok()?;
    if &magic != b"TMOD" {
        return None;
    }
    let tml_version = read_7bit_string(&mut f).ok()?;
    // Skip SHA1 (20) + signature (256) + dataLength (4)
    f.seek(SeekFrom::Current(20 + 256 + 4)).ok()?;
    let mod_name = read_7bit_string(&mut f).ok()?;
    let mod_version = read_7bit_string(&mut f).ok()?;
    Some(TmodInfo {
        mod_name,
        mod_version,
        tml_version,
        path: path.to_path_buf(),
    })
}

fn parse_version_tuple(v: &str) -> Vec<u64> {
    v.split('.')
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

fn cmp_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let va = parse_version_tuple(a);
    let vb = parse_version_tuple(b);
    let max_len = va.len().max(vb.len());
    for i in 0..max_len {
        let pa = va.get(i).copied().unwrap_or(0);
        let pb = vb.get(i).copied().unwrap_or(0);
        match pa.cmp(&pb) {
            std::cmp::Ordering::Equal => continue,
            ord => return ord,
        }
    }
    a.cmp(b)
}

fn steam_library_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut add_if_exists = |p: PathBuf| {
        if p.is_dir() && !roots.contains(&p) {
            roots.push(p);
        }
    };

    let common_steam = [
        PathBuf::from(r"C:\Program Files (x86)\Steam"),
        PathBuf::from(r"C:\Program Files\Steam"),
        PathBuf::from(r"D:\Steam"),
        PathBuf::from(r"D:\SteamLibrary"),
        PathBuf::from(r"E:\SteamLibrary"),
        PathBuf::from(r"F:\SteamLibrary"),
    ];

    for base in &common_steam {
        let steamapps = base.join("steamapps");
        if steamapps.is_dir() {
            add_if_exists(steamapps.clone());
            let vdf = steamapps.join("libraryfolders.vdf");
            if let Ok(text) = fs::read_to_string(&vdf) {
                for line in text.lines() {
                    let trimmed = line.trim();
                    if trimmed.starts_with("\"path\"") {
                        let parts: Vec<&str> = trimmed.split('"').collect();
                        if parts.len() >= 4 {
                            let lib = PathBuf::from(parts[3].replace("\\\\", "\\"));
                            add_if_exists(lib.join("steamapps"));
                        }
                    }
                }
            }
        }
    }
    roots
}

fn collect_tmods_recursive(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 || !dir.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_tmods_recursive(&p, depth + 1, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("tmod"))
            == Some(true)
        {
            out.push(p);
        }
    }
}

fn discover_tmods() -> Vec<TmodInfo> {
    let mut search_dirs = Vec::new();
    if let Some(docs) = dirs::document_dir() {
        search_dirs.push(docs.join("My Games").join("Terraria").join("tModLoader").join("Mods"));
    }
    for lib in steam_library_roots() {
        search_dirs.push(lib.join("workshop").join("content").join("1281930"));
    }

    let mut files = Vec::new();
    for d in &search_dirs {
        collect_tmods_recursive(d, 0, &mut files);
    }

    let mut best: HashMap<String, TmodInfo> = HashMap::new();
    for f in files {
        let Some(info) = read_tmod_header(&f) else {
            continue;
        };
        let key = info.mod_name.to_ascii_lowercase();
        let replace = match best.get(&key) {
            None => true,
            Some(cur) => match cmp_versions(&info.mod_version, &cur.mod_version) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Equal => {
                    cmp_versions(&info.tml_version, &cur.tml_version) == std::cmp::Ordering::Greater
                }
                std::cmp::Ordering::Less => false,
            },
        };
        if replace {
            best.insert(key, info);
        }
    }

    let mut out: Vec<TmodInfo> = best.into_values().collect();
    out.sort_by(|a, b| {
        a.mod_name
            .to_ascii_lowercase()
            .cmp(&b.mod_name.to_ascii_lowercase())
    });
    out
}

#[allow(dead_code)]
pub fn list_installed_mods() -> Vec<(String, String, PathBuf)> {
    discover_tmods()
        .into_iter()
        .map(|m| (m.mod_name, m.mod_version, m.path))
        .collect()
}

fn parse_hjson_value(raw: &str) -> String {
    let s = raw.trim();
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn format_pascal_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 6);
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).map(|n| n.is_ascii_lowercase()).unwrap_or(false);
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() || (prev.is_ascii_uppercase() && next_lower) {
                out.push(' ');
            }
        }
        out.push(c);
    }
    out
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn parse_split_item_hjson(
    text: &str,
    mod_name: &str,
    category: &str,
    seen: &mut HashSet<String>,
    out: &mut Vec<CatalogItem>,
) {
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut current_item: Option<String> = None;

    for line in cleaned.lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.is_empty() {
            continue;
        }
        let is_top_level = !line.starts_with(' ') && !line.starts_with('\t');
        if is_top_level {
            if let Some(colon_idx) = trimmed_end.find(':') {
                let key = trimmed_end[..colon_idx].trim();
                let rest = trimmed_end[colon_idx + 1..].trim();
                if rest.starts_with('{') && is_ident(key) {
                    current_item = Some(key.to_string());
                    continue;
                }
            }
            if trimmed_end.starts_with('}') {
                current_item = None;
            }
            continue;
        }

        if let Some(ref item_name) = current_item {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("DisplayName") {
                let rest = rest.trim_start();
                if let Some(val) = rest.strip_prefix(':') {
                    let display = parse_hjson_value(val);
                    if seen.insert(item_name.clone()) {
                        out.push(CatalogItem {
                            mod_name: mod_name.to_string(),
                            item_id: None,
                            item_name: item_name.clone(),
                            display_name: if display.is_empty() {
                                format_pascal_case(item_name)
                            } else {
                                display
                            },
                            category: category.to_string(),
                        });
                    }
                    current_item = None;
                }
            }
        }
    }
}

fn parse_combined_item_hjson(
    text: &str,
    mod_name: &str,
    seen: &mut HashSet<String>,
    out: &mut Vec<CatalogItem>,
) {
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut depth: i32 = 0;
    let mut items_depth: Option<i32> = None;
    let mut current_item: Option<(String, i32)> = None;

    for line in cleaned.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with("//") {
            continue;
        }

        let open_count = t.chars().filter(|&c| c == '{').count() as i32;
        let close_count = t.chars().filter(|&c| c == '}').count() as i32;

        if items_depth.is_none() {
            if let Some(colon) = t.find(':') {
                let key = t[..colon].trim();
                let rest = t[colon + 1..].trim();
                if key.eq_ignore_ascii_case("Items") && rest.starts_with('{') {
                    items_depth = Some(depth + 1);
                }
            }
        } else if let Some(id_depth) = items_depth {
            if depth == id_depth && current_item.is_none() {
                if let Some(colon) = t.find(':') {
                    let key = t[..colon].trim();
                    let rest = t[colon + 1..].trim();
                    if rest.starts_with('{') && is_ident(key) {
                        current_item = Some((key.to_string(), depth + 1));
                    }
                }
            } else if let Some((ref item_name, item_d)) = current_item {
                if depth == item_d {
                    if let Some(rest) = t.strip_prefix("DisplayName") {
                        let rest = rest.trim_start();
                        if let Some(val) = rest.strip_prefix(':') {
                            let display = parse_hjson_value(val);
                            if seen.insert(item_name.clone()) {
                                out.push(CatalogItem {
                                    mod_name: mod_name.to_string(),
                                    item_id: None,
                                    item_name: item_name.clone(),
                                    display_name: if display.is_empty() {
                                        format_pascal_case(item_name)
                                    } else {
                                        display
                                    },
                                    category: "Items".to_string(),
                                });
                            }
                            current_item = None;
                        }
                    }
                }
            }
        }

        depth += open_count - close_count;
        if let Some((_, item_d)) = current_item {
            if depth < item_d {
                current_item = None;
            }
        }
        if let Some(id_depth) = items_depth {
            if depth < id_depth {
                items_depth = None;
            }
        }
    }
}

fn read_tmod_entry_bytes(f: &mut File, data_start: u64, offset: u64, entry: &TmodEntry) -> Result<Vec<u8>, std::io::Error> {
    f.seek(SeekFrom::Start(data_start + offset))?;
    let mut raw = vec![0u8; entry.clen];
    f.read_exact(&mut raw)?;
    if entry.clen != entry.ulen {
        let mut out = Vec::with_capacity(entry.ulen);
        DeflateDecoder::new(raw.as_slice()).read_to_end(&mut out)?;
        Ok(out)
    } else {
        Ok(raw)
    }
}

pub fn load_mod_items(mod_name: &str) -> Result<Vec<CatalogItem>, String> {
    let target = discover_tmods()
        .into_iter()
        .find(|m| m.mod_name.eq_ignore_ascii_case(mod_name))
        .ok_or_else(|| format!("Installed mod '{mod_name}' not found in tModLoader/Mods or Steam Workshop."))?;

    let mut f = File::open(&target.path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if &magic != b"TMOD" {
        return Err("Invalid .tmod header".to_string());
    }
    let _tml_ver = read_7bit_string(&mut f).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Current(20 + 256 + 4)).map_err(|e| e.to_string())?;
    let actual_mod_name = read_7bit_string(&mut f).map_err(|e| e.to_string())?;
    let _mod_ver = read_7bit_string(&mut f).map_err(|e| e.to_string())?;

    let file_count = f.read_i32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
    let mut entries = Vec::with_capacity(file_count);
    for _ in 0..file_count {
        let name = read_7bit_string(&mut f).map_err(|e| e.to_string())?;
        let ulen = f.read_i32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
        let clen = f.read_i32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
        entries.push(TmodEntry { name, ulen, clen });
    }
    let data_start = f.stream_position().map_err(|e| e.to_string())?;

    // Compute offsets
    let mut offsets = Vec::with_capacity(entries.len());
    let mut cur_off = 0u64;
    for e in &entries {
        offsets.push(cur_off);
        cur_off += e.clen as u64;
    }

    let split_prefix = format!("localization/en-us/mods.{}.items.", actual_mod_name.to_ascii_lowercase());
    let mut seen = HashSet::new();
    let mut items = Vec::new();

    // Pass 1: split en-US item hjson files (modern tML 1.4.4+)
    for (idx, e) in entries.iter().enumerate() {
        let lower = e.name.to_ascii_lowercase();
        if lower.starts_with(&split_prefix) && lower.ends_with(".hjson") {
            let cat = e.name[split_prefix.len()..e.name.len() - ".hjson".len()].to_string();
            let cat = if cat.is_empty() { "Items".to_string() } else { cat };
            if let Ok(bytes) = read_tmod_entry_bytes(&mut f, data_start, offsets[idx], e) {
                if let Ok(text) = String::from_utf8(bytes) {
                    parse_split_item_hjson(&text, &actual_mod_name, &cat, &mut seen, &mut items);
                }
            }
        }
    }

    // Pass 2: combined Localization/en-US*.hjson fallback
    if items.is_empty() {
        for (idx, e) in entries.iter().enumerate() {
            let lower = e.name.to_ascii_lowercase();
            if lower.starts_with("localization/en-us") && lower.ends_with(".hjson") {
                if let Ok(bytes) = read_tmod_entry_bytes(&mut f, data_start, offsets[idx], e) {
                    if let Ok(text) = String::from_utf8(bytes) {
                        parse_combined_item_hjson(&text, &actual_mod_name, &mut seen, &mut items);
                    }
                }
            }
        }
    }

    // Pass 3: rawimg filename fallback
    if items.is_empty() {
        for e in &entries {
            let norm = e.name.replace('\\', "/");
            let lower = norm.to_ascii_lowercase();
            if (lower.starts_with("items/") || lower.contains("/items/")) && lower.ends_with(".rawimg") {
                let stem = Path::new(&norm)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let stem_lower = stem.to_ascii_lowercase();
                if stem.is_empty()
                    || stem_lower.ends_with("_glow")
                    || stem_lower.ends_with("_mask")
                    || stem_lower.ends_with("_alt")
                {
                    continue;
                }
                if seen.insert(stem.to_string()) {
                    let cat = Path::new(&norm)
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("Items")
                        .to_string();
                    items.push(CatalogItem {
                        mod_name: actual_mod_name.clone(),
                        item_id: None,
                        item_name: stem.to_string(),
                        display_name: format_pascal_case(stem),
                        category: cat,
                    });
                }
            }
        }
    }

    items.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.item_name.cmp(&b.item_name))
    });
    Ok(items)
}

fn detect_vanilla_max_item_id(wld_path: Option<&Path>) -> i32 {
    if let Some(p) = wld_path {
        if let Ok(w) = EditableWorld::load(p) {
            if w.meta.version < 280 {
                // Terraria 1.4.4.9 / tModLoader ItemID.Count = 5456 -> valid IDs 1..=5455
                return 5455;
            }
        }
    }
    // Terraria 1.4.5+: scan Steam Terraria Content/Images/Item_*.xnb
    for lib in steam_library_roots() {
        let img_dir = lib.join("common").join("Terraria").join("Content").join("Images");
        let Ok(rd) = fs::read_dir(&img_dir) else {
            continue;
        };
        let mut max_id = 0i32;
        for entry in rd.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if let Some(rest) = s.strip_prefix("Item_").and_then(|r| r.strip_suffix(".xnb")) {
                if let Ok(id) = rest.parse::<i32>() {
                    if id > max_id {
                        max_id = id;
                    }
                }
            }
        }
        if max_id > 0 {
            return max_id;
        }
    }
    5455
}

pub fn load_vanilla_items(wld_path: Option<&Path>) -> Vec<CatalogItem> {
    let max_id = detect_vanilla_max_item_id(wld_path);
    let mut out = Vec::with_capacity(max_id as usize);
    for id in 1..=max_id {
        out.push(CatalogItem {
            mod_name: "Terraria".to_string(),
            item_id: Some(id),
            item_name: format!("Item_{id}"),
            display_name: format!("Vanilla Item #{id}"),
            category: format!("Vanilla {:04}-{:04}", ((id - 1) / 40) * 40 + 1, ((id - 1) / 40 + 1) * 40),
        });
    }
    out
}

pub fn list_item_catalog(
    wld_path: Option<&Path>,
    source: &str,
    category: Option<&str>,
    query: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<CatalogResponse, String> {
    let installed_mods: Vec<InstalledMod> = discover_tmods()
        .into_iter()
        .map(|m| InstalledMod {
            mod_name: m.mod_name,
            version: m.mod_version,
            tml_version: m.tml_version,
        })
        .collect();

    let all_items = if source.eq_ignore_ascii_case("vanilla") || source.eq_ignore_ascii_case("terraria") {
        load_vanilla_items(wld_path)
    } else if source.eq_ignore_ascii_case("all") {
        let mut combined = load_vanilla_items(wld_path);
        for m in &installed_mods {
            if let Ok(mut items) = load_mod_items(&m.mod_name) {
                combined.append(&mut items);
            }
        }
        combined
    } else if source.eq_ignore_ascii_case("mods") || source.eq_ignore_ascii_case("list_mods") {
        return Ok(CatalogResponse {
            source: source.to_string(),
            total_matching: 0,
            offset: 0,
            limit: 0,
            categories: Vec::new(),
            installed_mods,
            items: Vec::new(),
        });
    } else {
        load_mod_items(source)?
    };

    let mut cat_set = HashSet::new();
    for it in &all_items {
        cat_set.insert(it.category.clone());
    }
    let mut categories: Vec<String> = cat_set.into_iter().collect();
    categories.sort();

    let cat_filter = category.map(|s| s.to_ascii_lowercase());
    let q_filter = query.map(|s| s.to_ascii_lowercase());

    let filtered: Vec<CatalogItem> = all_items
        .into_iter()
        .filter(|it| {
            if let Some(ref cf) = cat_filter {
                if !it.category.to_ascii_lowercase().contains(cf) {
                    return false;
                }
            }
            if let Some(ref qf) = q_filter {
                let hit = it.item_name.to_ascii_lowercase().contains(qf)
                    || it.display_name.to_ascii_lowercase().contains(qf)
                    || it.item_id.map(|id| id.to_string() == *qf).unwrap_or(false);
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();

    let total_matching = filtered.len();
    let cap = limit.clamp(1, 5000);
    let page: Vec<CatalogItem> = filtered.into_iter().skip(offset).take(cap).collect();

    Ok(CatalogResponse {
        source: source.to_string(),
        total_matching,
        offset,
        limit: cap,
        categories,
        installed_mods,
        items: page,
    })
}
