use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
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
    #[serde(default)]
    pub libraries: Vec<PathBuf>,
    #[serde(default)]
    pub library_counts: HashMap<PathBuf, usize>,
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
    pub ui_zoom: Option<f32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            libraries: Vec::new(),
            library_counts: HashMap::new(),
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
            ui_zoom: None,
        }
    }
}

pub const ANALYSIS_VERSION: u32 = 8;

#[derive(Serialize, Deserialize, Clone)]
pub struct CachedSample {
    #[serde(default)]
    pub analysis_version: u32,
    pub modified_ts: i64,
    pub duration_nanos: u128,
    pub bpm: Option<f32>,
    pub note_name: Option<String>,
    pub note_cents: Option<i32>,
    pub waveform: Vec<(i8, i8)>,
    #[serde(default)]
    pub has_vocal: Option<bool>,
}

#[derive(Deserialize)]
struct LegacyCachedSample {
    #[serde(default)]
    analysis_version: u32,
    modified_ts: i64,
    duration_nanos: u128,
    bpm: Option<f32>,
    note_name: Option<String>,
    note_cents: Option<i32>,
    waveform: Vec<(f32, f32)>,
    #[serde(default)]
    has_vocal: Option<bool>,
}

#[inline]
fn quantize_peak(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

#[inline]
fn dequantize_peak(v: i8) -> f32 {
    v as f32 / 127.0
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
            waveform: analysis
                .waveform
                .iter()
                .map(|&(mn, mx)| (quantize_peak(mn), quantize_peak(mx)))
                .collect(),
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
            waveform: self
                .waveform
                .iter()
                .map(|&(mn, mx)| (dequantize_peak(mn), dequantize_peak(mx)))
                .collect(),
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
    let bin_path = dir.join("waveform_cache.bin");
    if let Ok(file) = File::open(&bin_path) {
        if let Ok(cache) = bincode::deserialize_from(BufReader::new(file)) {
            return cache;
        }
    }

    // One-time migration from legacy JSON cache if present.
    let json_path = dir.join("waveform_cache.json");
    if let Ok(file) = File::open(&json_path) {
        if let Ok(legacy) =
            serde_json::from_reader::<_, HashMap<String, LegacyCachedSample>>(BufReader::new(file))
        {
            return legacy
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        CachedSample {
                            analysis_version: v.analysis_version,
                            modified_ts: v.modified_ts,
                            duration_nanos: v.duration_nanos,
                            bpm: v.bpm,
                            note_name: v.note_name,
                            note_cents: v.note_cents,
                            waveform: v
                                .waveform
                                .into_iter()
                                .map(|(mn, mx)| (quantize_peak(mn), quantize_peak(mx)))
                                .collect(),
                            has_vocal: v.has_vocal,
                        },
                    )
                })
                .collect();
        }
    }

    HashMap::new()
}

pub fn save_waveform_cache(cache: &HashMap<String, CachedSample>) {
    let Some(dir) = cache_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_ok() {
        let tmp_path = dir.join("waveform_cache.bin.tmp");
        let bin_path = dir.join("waveform_cache.bin");
        if let Ok(file) = File::create(&tmp_path) {
            if bincode::serialize_into(BufWriter::new(file), cache).is_ok() {
                let _ = fs::rename(&tmp_path, &bin_path);
            } else {
                let _ = fs::remove_file(&tmp_path);
            }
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
