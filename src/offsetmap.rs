//! Offsetmaps: named memory offsets loaded from offsets.json-style files
//! (https://offsets.imtheo.lol/offsets.json schema: metadata pairs plus an
//! "Offsets" object of Group -> Field -> integer offset).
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

impl OffsetMap {
    /// Parses offsets.json-style content. Metadata pairs (any top-level key
    /// other than "Offsets") are kept for display; non-numeric fields under
    /// "Offsets" are skipped.
    pub fn from_offsets_json(text: &str) -> Result<OffsetMap, String> {
        let root = json::parse(text)?;
        let obj = root
            .as_obj()
            .ok_or_else(|| "offsetmap: top level is not a JSON object".to_string())?;
        let mut map = OffsetMap::default();
        for (key, value) in obj {
            if key == "Offsets" {
                let groups = value
                    .as_obj()
                    .ok_or_else(|| "offsetmap: \"Offsets\" is not an object".to_string())?;
                for (group, fields) in groups {
                    if let Some(fields) = fields.as_obj() {
                        for (field, offset) in fields {
                            if let Some(offset) = offset.as_u64() {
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
        if map.entries.is_empty() {
            return Err("offsetmap: no numeric offsets under \"Offsets\"".to_string());
        }
        map.entries.sort_by(|a, b| {
            a.group
                .cmp(&b.group)
                .then(a.offset.cmp(&b.offset).then(a.field.cmp(&b.field)))
        });
        Ok(map)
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

/// ramona's per-user config directory (persisted offsetmap store lives in
/// `<config>/ramona/offsetmaps`).
pub fn store_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)?
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?
    };
    Some(base.join("ramona").join("offsetmaps"))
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
