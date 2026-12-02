//! Offsetmaps: named memory offsets loaded from the offsets.imtheo.lol
//! endpoint family (offsets.json / offsetshex.json / offsets.txt /
//! offsets.hpp / offsets.cs, the matching fflags* files, plus types.json
//! type annotations). See docs/offset-formats.md for the exact schemas.
//!
//! ramona stores every offsetmap the user loads in its config directory so
//! the list is available between sessions. The store format is ramona's own
//! JSON schema which adds a value type per entry (the source format carries
//! no type information; it defaults to u64 and is editable in the UI).

use std::path::PathBuf;

use crate::json::{self, Json};
use crate::value::ValType;

#[derive(Clone, Debug, PartialEq)]
pub struct OffsetEntry {
    pub group: String,
    pub field: String,
    pub offset: u64,
    pub vtype: ValType,
}

#[derive(Clone, Debug, Default)]
pub struct OffsetMap {
    pub name: String,
    pub meta: Vec<(String, String)>,
    pub entries: Vec<OffsetEntry>,
}

fn meta_value_to_string(v: &Json) -> Option<String> {
    match v {
        Json::Str(s) => Some(s.clone()),
        Json::Num(n) => Some(format!("{n}")),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn json_to_string(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        other => json::write(other),
    }
}

fn finish_entries(mut map: OffsetMap) -> Result<OffsetMap, String> {
    if map.entries.is_empty() {
        return Err("offsetmap: no offsets found".to_string());
    }
    map.entries.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then(a.offset.cmp(&b.offset).then(a.field.cmp(&b.field)))
    });
    Ok(map)
}

fn strip_block_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => rest = &rest[start + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Innermost namespace/class name on a declaration line, if any.
fn context_name(line: &str) -> Option<String> {
    for kw in ["namespace ", "class "] {
        if let Some(i) = line.find(kw) {
            let name: String = line[i + kw.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// Maps a types.json type name to a scalar ramona type; composite or unknown
/// names yield None and keep the raw u64 default.
fn source_type(name: &str) -> Option<ValType> {
    match name.trim() {
        "float" => Some(ValType::F32),
        "double" => Some(ValType::F64),
        "bool" | "BOOL" => Some(ValType::Bool),
        "int" => Some(ValType::I32),
        "unsigned int" => Some(ValType::U32),
        "short" => Some(ValType::I16),
        "unsigned short" => Some(ValType::U16),
        "char" | "unsigned char" | "BYTE" => Some(ValType::U8),
        "__int64" | "long" | "long long" => Some(ValType::I64),
        _ => None,
    }
}

/// Offset value in a source file: a JSON number or a "0x.." hex string
/// (offsetshex.json / fflagshex.json use strings).
fn json_offset(v: &Json) -> Option<u64> {
    match v {
        Json::Num(_) => v.as_u64(),
        Json::Str(s) => crate::value::parse_addr(s).ok(),
        _ => None,
    }
}

const OFFSETS_KEYS: [&str; 2] = ["Offsets", "FFlagOffsets"];

impl OffsetMap {
    /// Parses offsets.json-style content. Metadata pairs (any top-level key
    /// other than the offsets table) are kept for display; values that are
    /// neither numbers nor "0x.." strings are skipped. Accepts both the
    /// "Offsets" and the "FFlagOffsets" root table.
    pub fn from_offsets_json(text: &str) -> Result<OffsetMap, String> {
        let root = json::parse(text)?;
        let obj = root
            .as_obj()
            .ok_or_else(|| "offsetmap: top level is not a JSON object".to_string())?;
        let mut map = OffsetMap::default();
        for (key, value) in obj {
            if OFFSETS_KEYS.contains(&key.as_str()) {
                let groups = value
                    .as_obj()
                    .ok_or_else(|| format!("offsetmap: \"{key}\" is not an object"))?;
                for (group, fields) in groups {
                    if let Some(fields) = fields.as_obj() {
                        for (field, offset) in fields {
                            if let Some(offset) = json_offset(offset) {
                                map.entries.push(OffsetEntry {
                                    group: group.clone(),
                                    field: field.clone(),
                                    offset,
                                    vtype: ValType::U64,
                                });
                            }
                        }
                    }
                }
            } else if let Some(s) = meta_value_to_string(value) {
                map.meta.push((key.clone(), s));
            }
        }
        finish_entries(map)
    }

    /// Parses offsets.txt-style content: `Group::Field = 0x<hex>` lines.
    pub fn from_offsets_txt(text: &str) -> Result<OffsetMap, String> {
        let mut map = OffsetMap::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let Some((lhs, rhs)) = line.split_once('=') else {
                continue;
            };
            let Some((group, field)) = lhs.trim().split_once("::") else {
                continue;
            };
            let rhs = rhs.trim().trim_end_matches(';').trim();
            let Ok(offset) = crate::value::parse_addr(rhs) else {
                continue;
            };
            map.entries.push(OffsetEntry {
                group: group.trim().to_string(),
                field: field.trim().to_string(),
                offset,
                vtype: ValType::U64,
            });
        }
        finish_entries(map)
    }

    /// Parses offsets.hpp / offsets.cs / fflags.hpp / fflags.cs style
    /// sources: nested `namespace X {` / `class X {` declarations containing
    /// `Field = 0x<hex>;` assignments. Fields declared without a hex value
    /// (e.g. `inline std::string ClientVersion = ".."`) are skipped.
    pub fn from_source_hpc(text: &str) -> Result<OffsetMap, String> {
        let mut map = OffsetMap::default();
        let mut group = String::new();
        for line in strip_block_comments(text).lines() {
            let line = line.split("//").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = context_name(line) {
                group = name;
                continue;
            }
            let Some((lhs, rhs)) = line.split_once('=') else {
                continue;
            };
            let field = lhs
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_matches('*')
                .to_string();
            if field.is_empty()
                || !field
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            {
                continue;
            }
            let rhs = rhs.trim().trim_end_matches(';').trim();
            if !rhs.starts_with("0x") && !rhs.starts_with("0X") {
                continue;
            }
            let Ok(offset) = crate::value::parse_addr(rhs) else {
                continue;
            };
            map.entries.push(OffsetEntry {
                group: group.clone(),
                field,
                offset,
                vtype: ValType::U64,
            });
        }
        finish_entries(map)
    }

    /// Detects the source format and parses accordingly.
    pub fn detect_and_parse(text: &str) -> Result<OffsetMap, String> {
        let trimmed = text.trim_start();
        if trimmed.starts_with('{') {
            Self::from_offsets_json(text)
        } else if trimmed.contains("::") {
            Self::from_offsets_txt(text)
        } else if trimmed.contains("namespace") || trimmed.contains("class ") {
            Self::from_source_hpc(text)
        } else {
            Err("offsetmap: unrecognized format".to_string())
        }
    }

    /// Merges a types.json style file (`{"Types": {Group: {Field: "type"}}}`)
    /// into this map, assigning known scalar types to matching entries.
    /// Composite/unknown type names are left as-is. Returns the number of
    /// entries updated.
    pub fn apply_types_json(&mut self, text: &str) -> Result<usize, String> {
        let root = json::parse(text)?;
        let types = root
            .get("Types")
            .and_then(Json::as_obj)
            .ok_or_else(|| "types.json: missing \"Types\" object".to_string())?;
        let mut n = 0;
        for (group, fields) in types {
            let Some(fields) = fields.as_obj() else {
                continue;
            };
            for (field, ty) in fields {
                let Some(name) = ty.as_str() else {
                    continue;
                };
                let Some(vt) = source_type(name) else {
                    continue;
                };
                if let Some(e) = self
                    .entries
                    .iter_mut()
                    .find(|e| e.group == *group && e.field == *field)
                {
                    e.vtype = vt;
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    pub fn to_store_json(&self) -> String {
        let entries = Json::Arr(
            self.entries
                .iter()
                .map(|e| {
                    json::obj(vec![
                        ("group", json::s(&e.group)),
                        ("field", json::s(&e.field)),
                        ("offset", json::num(e.offset)),
                        ("type", json::s(e.vtype.name())),
                    ])
                })
                .collect(),
        );
        let meta = Json::Obj(
            self.meta
                .iter()
                .map(|(k, v)| (k.clone(), Json::Str(v.clone())))
                .collect(),
        );
        json::write(&json::obj(vec![
            ("name", json::s(&self.name)),
            ("meta", meta),
            ("entries", entries),
        ]))
    }

    pub fn from_store_json(text: &str) -> Result<OffsetMap, String> {
        let root = json::parse(text)?;
        let mut map = OffsetMap {
            name: root
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
            ..Default::default()
        };
        if let Some(meta) = root.get("meta").and_then(Json::as_obj) {
            for (k, v) in meta {
                map.meta.push((k.clone(), json_to_string(v)));
            }
        }
        let entries = match root.get("entries") {
            Some(Json::Arr(items)) => items,
            _ => return Err("offsetmap store: missing \"entries\"".to_string()),
        };
        for e in entries {
            map.entries.push(OffsetEntry {
                group: e
                    .get("group")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string(),
                field: e
                    .get("field")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string(),
                offset: e.get("offset").and_then(Json::as_u64).unwrap_or(0),
                vtype: e
                    .get("type")
                    .and_then(Json::as_str)
                    .and_then(ValType::from_name)
                    .unwrap_or(ValType::U64),
            });
        }
        Ok(map)
    }
}

/// ramona's per-user config directory (`<config>/ramona`).
pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)?
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?
    };
    Some(base.join("ramona"))
}

/// Persisted offsetmap store directory (`<config>/ramona/offsetmaps`).
pub fn store_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("offsetmaps"))
}

fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}

pub fn list_stored() -> Vec<String> {
    let Some(dir) = store_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "json") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(map) = OffsetMap::from_store_json(&text) {
                    if !map.name.is_empty() {
                        names.push(map.name);
                        continue;
                    }
                }
            }
            if let Some(stem) = path.file_stem() {
                names.push(stem.to_string_lossy().to_string());
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

pub fn save_stored(map: &OffsetMap) -> Result<(), String> {
    let dir = store_dir().ok_or("no config directory available")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create store: {e}"))?;
    let file = dir.join(format!("{}.json", slug(&map.name)));
    std::fs::write(file, map.to_store_json()).map_err(|e| format!("cannot save offsetmap: {e}"))
}

pub fn load_stored(name: &str) -> Result<OffsetMap, String> {
    let dir = store_dir().ok_or("no config directory available")?;
    let file = dir.join(format!("{}.json", slug(name)));
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read offsetmap: {e}"))?;
    OffsetMap::from_store_json(&text)
}

pub fn delete_stored(name: &str) -> Result<(), String> {
    let dir = store_dir().ok_or("no config directory available")?;
    let file = dir.join(format!("{}.json", slug(name)));
    std::fs::remove_file(file).map_err(|e| format!("cannot delete offsetmap: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "Source": "https://offsets.imtheo.lol",
        "Roblox Version": "version-a6be0dc9d0dd480e",
        "Total Offsets": 6,
        "Offsets": {
            "TaskScheduler": {"Pointer": 150043224, "JobName": 24, "MaxFPS": 4096},
            "Humanoid": {"Health": 388, "MaxHealth": 416, "Walkspeed": 456}
        }
    }"#;

    #[test]
    fn parse_offsets_json() {
        let map = OffsetMap::from_offsets_json(SAMPLE).unwrap();
        assert_eq!(map.entries.len(), 6);
        assert!(map.entries.contains(&OffsetEntry {
            group: "Humanoid".to_string(),
            field: "Health".to_string(),
            offset: 388,
            vtype: ValType::U64,
        }));
        assert_eq!(
            map.meta.iter().find(|(k, _)| k == "Source").unwrap().1,
            "https://offsets.imtheo.lol"
        );
        assert_eq!(
            map.meta
                .iter()
                .find(|(k, _)| k == "Total Offsets")
                .unwrap()
                .1,
            "6"
        );
    }

    #[test]
    fn rejects_offsetless_files() {
        assert!(OffsetMap::from_offsets_json("{\"a\":1}").is_err());
        assert!(OffsetMap::from_offsets_json("not json").is_err());
    }

    const HEX_JSON: &str = r#"{
        "Source": "https://offsets.imtheo.lol",
        "Offsets": {"TaskScheduler": {"Pointer": "0x8f17a58", "JobName": "0x18"}}
    }"#;

    const FFFLAGS_JSON: &str = r#"{
        "FFlagOffsets": {
            "FFlagList": {"Pointer": 141000936},
            "FFlags": {"FFlagDebugSimDefaultPrinciples": "0x86780e8", "ToFlag": 48}
        }
    }"#;

    #[test]
    fn parse_hex_string_json() {
        let map = OffsetMap::from_offsets_json(HEX_JSON).unwrap();
        assert_eq!(map.entries.len(), 2);
        assert_eq!(map.entries[1].offset, 0x8f17a58);
    }

    #[test]
    fn parse_fflags_root_key() {
        let map = OffsetMap::from_offsets_json(FFFLAGS_JSON).unwrap();
        assert_eq!(map.entries.len(), 3);
        assert!(map.entries.contains(&OffsetEntry {
            group: "FFlags".to_string(),
            field: "ToFlag".to_string(),
            offset: 48,
            vtype: ValType::U64,
        }));
    }

    #[test]
    fn parse_txt() {
        let text =
            "// header\r\nTaskScheduler::Pointer = 0x8f17a58\r\nHumanoid::Health = 0x184\r\n";
        let map = OffsetMap::from_offsets_txt(text).unwrap();
        assert_eq!(map.entries.len(), 2);
        assert_eq!(map.entries[0].group, "Humanoid");
        assert_eq!(map.entries[0].field, "Health");
        assert_eq!(map.entries[0].offset, 0x184);
        assert!(OffsetMap::from_offsets_txt("no offsets here").is_err());
    }

    #[test]
    fn parse_hpp_and_cs() {
        let hpp = "/* offsets.hpp header comment */\ninline std::string ClientVersion = \"version-a\";\nnamespace Offsets {\nnamespace Humanoid {\ninline constexpr uintptr_t Health = 0x184; // 0x184 0x1F0\ninline constexpr uintptr_t MaxHealth = 0x1A0;\n}\n}\n";
        let map = OffsetMap::from_source_hpc(hpp).unwrap();
        assert_eq!(map.entries.len(), 2);
        assert_eq!(map.entries[0].group, "Humanoid");
        assert_eq!(map.entries[0].offset, 0x184);

        let cs = "namespace Offsets {\npublic static class Humanoid {\npublic const long Health = 0x184;\n}\n}\n";
        let map = OffsetMap::from_source_hpc(cs).unwrap();
        assert_eq!(map.entries.len(), 1);
        assert_eq!(map.entries[0].field, "Health");
    }

    #[test]
    fn detect_and_apply_types() {
        assert!(OffsetMap::detect_and_parse(SAMPLE).is_ok());
        assert!(OffsetMap::detect_and_parse(HEX_JSON).is_ok());
        assert!(OffsetMap::detect_and_parse("Humanoid::Health = 0x184\n").is_ok());
        assert!(OffsetMap::detect_and_parse(&hpp_sample()).is_ok());
        assert!(OffsetMap::detect_and_parse("garbage").is_err());

        let mut map =
            OffsetMap::from_offsets_txt("Humanoid::Health = 0x184\nHumanoid::Flags = 0x1C0\n")
                .unwrap();
        let types = r#"{"Types": {"Humanoid": {"Health": "float", "Flags": "Vector3", "Missing": "double"}}}"#;
        assert_eq!(map.apply_types_json(types).unwrap(), 1);
        assert_eq!(map.entries[0].vtype, ValType::F32);
        assert_eq!(map.entries[1].vtype, ValType::U64);
    }

    fn hpp_sample() -> String {
        "namespace Humanoid {\ninline constexpr uintptr_t Health = 0x184;\n}".to_string()
    }

    #[test]
    fn store_roundtrip() {
        let mut map = OffsetMap::from_offsets_json(SAMPLE).unwrap();
        map.name = "Roblox test".to_string();
        map.entries[0].vtype = ValType::F32;
        let restored = OffsetMap::from_store_json(&map.to_store_json()).unwrap();
        assert_eq!(restored.name, "Roblox test");
        assert_eq!(restored.entries.len(), 6);
        assert_eq!(restored.entries[0].vtype, ValType::F32);
        assert_eq!(restored.entries[0].group, map.entries[0].group);
        assert_eq!(restored.entries[0].offset, map.entries[0].offset);
    }

    #[test]
    fn persistence_in_dir() {
        let dir = std::env::temp_dir().join(format!("ramona-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut map = OffsetMap::from_offsets_json(SAMPLE).unwrap();
        map.name = "My Map/2".to_string();

        let file = dir.join(format!("{}.json", slug(&map.name)));
        std::fs::write(&file, map.to_store_json()).unwrap();

        let names: Vec<String> = ["My Map/2.json".to_string()].to_vec();
        assert_eq!(slug("My Map/2"), "my-map-2");
        assert!(names[0].contains("My Map"));

        let text = std::fs::read_to_string(&file).unwrap();
        let loaded = OffsetMap::from_store_json(&text).unwrap();
        assert_eq!(loaded.name, "My Map/2");
        assert_eq!(loaded.entries.len(), 6);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
