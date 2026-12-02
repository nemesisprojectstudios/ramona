//! User settings, persisted between sessions in
//! `<config>/ramona/settings.json`.

use crate::json::{self, Json};
use crate::offsetmap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Hide root-owned processes (Linux) / OS system processes (Windows).
    pub exclude_privileged: bool,
    /// Hide processes whose parent is also in the visible list (only the
    /// topmost ancestor of each tree is shown).
    pub exclude_children: bool,
    /// Locks the two options above to ON until disabled.
    pub safe_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            exclude_privileged: true,
            exclude_children: false,
            safe_mode: false,
        }
    }
}

impl Settings {
    /// Effective value: safe mode forces both exclusions ON.
    pub fn effective_exclude_privileged(&self) -> bool {
        self.exclude_privileged || self.safe_mode
    }

    pub fn effective_exclude_children(&self) -> bool {
        self.exclude_children || self.safe_mode
    }

    pub fn to_json(&self) -> String {
        json::write(&json::obj(vec![
            ("exclude_privileged", Json::Bool(self.exclude_privileged)),
            ("exclude_children", Json::Bool(self.exclude_children)),
            ("safe_mode", Json::Bool(self.safe_mode)),
        ]))
    }

    pub fn from_json(text: &str) -> Result<Settings, String> {
        let root = json::parse(text)?;
        let flag = |key: &str, default: bool| match root.get(key) {
            Some(Json::Bool(b)) => *b,
            _ => default,
        };
        Ok(Settings {
            exclude_privileged: flag("exclude_privileged", true),
            exclude_children: flag("exclude_children", false),
            safe_mode: flag("safe_mode", false),
        })
    }

    fn path() -> Option<std::path::PathBuf> {
        offsetmap::config_dir().map(|d| d.join("settings.json"))
    }

    /// Loads the saved settings; missing or broken files fall back to the
    /// defaults.
    pub fn load() -> Settings {
        let Some(path) = Self::path() else {
            return Settings::default();
        };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| Settings::from_json(&text).ok())
            .unwrap_or_default()
    }

    /// Persists the settings; failures are non-fatal (returned as Err text).
    pub fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("no config directory available")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create config: {e}"))?;
        }
        std::fs::write(path, self.to_json()).map_err(|e| format!("cannot save settings: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let s = Settings::default();
        assert!(s.exclude_privileged);
        assert!(!s.exclude_children);
        assert!(!s.safe_mode);
    }

    #[test]
    fn safe_mode_forces_exclusions_on() {
        let s = Settings {
            exclude_privileged: false,
            exclude_children: false,
            safe_mode: true,
        };
        assert!(s.effective_exclude_privileged());
        assert!(s.effective_exclude_children());
    }

    #[test]
    fn json_roundtrip_and_defaults_for_missing() {
        let s = Settings {
            exclude_privileged: false,
            exclude_children: true,
            safe_mode: true,
        };
        let restored = Settings::from_json(&s.to_json()).unwrap();
        assert_eq!(restored, s);

        let partial = Settings::from_json("{}").unwrap();
        assert_eq!(partial, Settings::default());
        assert!(Settings::from_json("not json").is_err());
    }
}
