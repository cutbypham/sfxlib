use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::audio::analysis::{AudioAnalysis, DetectedNote};

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub last_library: Option<PathBuf>,
    pub last_folder_filter: Option<String>,
    pub expanded_folders: HashSet<String>,
    pub favorites: HashSet<String>,
    pub vocal_overrides: HashMap<String, bool>,
    pub volume: Option<f32>,
    #[serde(default)]
    pub looping: bool,
    #[serde(default = "default_true")]
    pub auto_play: bool,
    #[serde(default = "default_true")]
    pub auto_switch_resolve: bool,
    pub path_col_width: Option<f32>,
    pub sort_col: Option<String>,
    pub sort_asc: Option<bool>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            last_library: None,
            last_folder_filter: None,
            expanded_folders: HashSet::new(),
            favorites: HashSet::new(),
            vocal_overrides: HashMap::new(),
            volume: None,
            looping: false,
            auto_play: true,
            auto_switch_resolve: true,
            path_col_width: None,
            sort_col: None,
            sort_asc: None,
        }
    }
}

pub const ANALYSIS_VERSION: u32 = 6;

#[derive(Serialize, Deserialize, Clone)]
pub struct CachedSample {
    #[serde(default)]
    pub analysis_version: u32,
    pub modified_ts: i64,
    pub duration_nanos: u128,
    pub bpm: Option<f32>,
    pub note_name: Option<String>,
    pub note_cents: Option<i32>,
    pub waveform: Vec<(f32, f32)>,
    #[serde(default)]
    pub has_vocal: Option<bool>,
}

impl CachedSample {
    pub fn from_analysis(modified_ts: i64, analysis: &AudioAnalysis) -> Self {
        Self {
            analysis_version: ANALYSIS_VERSION,
            modified_ts,
            duration_nanos: analysis.duration.as_nanos(),
            bpm: analysis.bpm,
            note_name: analysis.note.as_ref().map(|n| n.name.clone()),
            note_cents: analysis.note.as_ref().map(|n| n.cents),
            waveform: analysis.waveform.clone(),
            has_vocal: analysis.has_vocal,
        }
    }

    pub fn to_analysis(&self) -> AudioAnalysis {
        let note = match (&self.note_name, self.note_cents) {
            (Some(name), Some(cents)) => Some(DetectedNote {
                name: name.clone(),
                cents,
            }),
            _ => None,
        };
        AudioAnalysis {
            duration: Duration::from_nanos(self.duration_nanos.min(u64::MAX as u128) as u64),
            bpm: self.bpm,
            note,
            waveform: self.waveform.clone(),
            has_vocal: self.has_vocal,
        }
    }
}

pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".cache")))
        .map(|base| base.join("SoundBrowser"))
}

pub fn load_config() -> AppConfig {
    let Some(dir) = cache_dir() else {
        return AppConfig::default();
    };
    let path = dir.join("config.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(config: &AppConfig) {
    let Some(dir) = cache_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_ok() {
        if let Ok(json) = serde_json::to_string_pretty(config) {
            let _ = fs::write(dir.join("config.json"), json);
        }
    }
}

pub fn load_waveform_cache() -> HashMap<String, CachedSample> {
    let Some(dir) = cache_dir() else {
        return HashMap::new();
    };
    let path = dir.join("waveform_cache.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_waveform_cache(cache: &HashMap<String, CachedSample>) {
    let Some(dir) = cache_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_ok() {
        if let Ok(json) = serde_json::to_string(cache) {
            let _ = fs::write(dir.join("waveform_cache.json"), json);
        }
    }
}

/// Serialize and write `waveform_cache.json` on a dedicated background thread,
/// coalescing queued snapshots so the UI thread never blocks on disk I/O.
pub fn save_waveform_cache_async(cache: HashMap<String, CachedSample>) {
    static SAVER_TX: OnceLock<mpsc::Sender<HashMap<String, CachedSample>>> = OnceLock::new();
    let tx = SAVER_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<HashMap<String, CachedSample>>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    latest = newer;
                }
                save_waveform_cache(&latest);
            }
        });
        tx
    });
    let _ = tx.send(cache);
}
