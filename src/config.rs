//! Settings.
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub work_dir: String,
    pub crash_watch: bool,
    /// Keep a record of everything said to and by Hermes.
    pub audit: bool,
    pub muted: Vec<String>,
    /// Linux: the sandbox reaches Claude and nothing else.
    pub limit_net: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { work_dir: String::new(), crash_watch: true, audit: false, muted: vec![], limit_net: true }
    }
}
pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| ".".into())
}

pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("MiniAgent")
}

impl Config {
    pub fn load() -> Config {
        fs::read_to_string(dir().join("config.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(dir());
        let tmp = dir().join("config.tmp");
        if fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default()).is_ok() {
            let _ = fs::rename(tmp, dir().join("config.json"));
        }
    }

    pub fn work_dir(&self) -> PathBuf {
        let w = PathBuf::from(&self.work_dir);
        if !self.work_dir.is_empty() && w.is_dir() {
            return w;
        }
        let w = home().join("Work");
        let _ = fs::create_dir_all(&w);
        w
    }
}
