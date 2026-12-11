use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::audio::analysis::{
    compute_mini_waveform, quantize_peak, AudioAnalysis, DetectedNote, MINI_WAVEFORM_BARS,
};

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
    #[serde(default)]
    pub auto_play_next: bool,
    #[serde(default = "default_true")]
    pub auto_play: bool,
    #[serde(default = "default_true")]
    pub auto_switch_resolve: bool,
    pub path_col_width: Option<f32>,
    pub sort_col: Option<String>,
    pub sort_asc: Option<bool>,
    pub ui_zoom: Option<f32>,
    #[serde(default)]
    pub light_theme: bool,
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
            auto_play_next: false,
            auto_play: true,
            auto_switch_resolve: true,
            path_col_width: None,
            sort_col: None,
            sort_asc: None,
            ui_zoom: None,
            light_theme: false,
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
            mini_waveform: compute_mini_waveform(&self.waveform, MINI_WAVEFORM_BARS),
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
    let bin_path = dir.join("waveform_cache.bin");
    if let Ok(file) = File::open(&bin_path) {
        if let Ok(cache) = bincode::deserialize_from(BufReader::with_capacity(256 * 1024, file)) {
            let _ = fs::remove_file(dir.join("waveform_cache.json"));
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
            let mut writer = BufWriter::with_capacity(256 * 1024, file);
            if bincode::serialize_into(&mut writer, cache).is_ok() {
                drop(writer);
                let _ = fs::rename(&tmp_path, &bin_path);
            } else {
                let _ = fs::remove_file(&tmp_path);
            }
        }
    }
}

enum CacheSaverMsg {
    Seed(HashMap<String, CachedSample>),
    UpsertBatch(Vec<(String, CachedSample)>),
}

fn cache_saver_tx() -> &'static mpsc::Sender<CacheSaverMsg> {
    static SAVER_TX: OnceLock<mpsc::Sender<CacheSaverMsg>> = OnceLock::new();
    SAVER_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<CacheSaverMsg>();
        std::thread::spawn(move || {
            let mut state: Option<HashMap<String, CachedSample>> = None;
            let mut pending_writes: usize = 0;

            let apply = |msg: CacheSaverMsg,
                         state: &mut Option<HashMap<String, CachedSample>>,
                         pending_writes: &mut usize| match msg {
                CacheSaverMsg::Seed(map) => {
                    *state = Some(map);
                }
                CacheSaverMsg::UpsertBatch(batch) => {
                    let count = batch.len();
                    let map = state.get_or_insert_with(load_waveform_cache);
                    for (k, v) in batch {
                        map.insert(k, v);
                    }
                    *pending_writes += count;
                }
            };

            loop {
                let msg = if pending_writes > 0 {
                    match rx.recv_timeout(Duration::from_secs(3)) {
                        Ok(m) => Some(m),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some(ref map) = state {
                                save_waveform_cache(map);
                            }
                            pending_writes = 0;
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    match rx.recv() {
                        Ok(m) => Some(m),
                        Err(_) => break,
                    }
                };

                if let Some(first) = msg {
                    apply(first, &mut state, &mut pending_writes);
                    while let Ok(more) = rx.try_recv() {
                        apply(more, &mut state, &mut pending_writes);
                    }
                    if pending_writes >= 500 {
                        if let Some(ref map) = state {
                            save_waveform_cache(map);
                        }
                        pending_writes = 0;
                    }
                }
            }

            if pending_writes > 0 {
                if let Some(ref map) = state {
                    save_waveform_cache(map);
                }
            }
        });
        tx
    })
}

/// Seed the background cache saver with the initial cache loaded at startup.
pub fn seed_waveform_cache_saver(cache: HashMap<String, CachedSample>) {
    let _ = cache_saver_tx().send(CacheSaverMsg::Seed(cache));
}

/// Apply incremental cache updates on a dedicated background thread, coalescing queued
/// batches so the UI thread never clones the entire cache or blocks on disk I/O.
pub fn save_waveform_cache_deltas_async(deltas: Vec<(String, CachedSample)>) {
    if deltas.is_empty() {
        return;
    }
    let _ = cache_saver_tx().send(CacheSaverMsg::UpsertBatch(deltas));
}
