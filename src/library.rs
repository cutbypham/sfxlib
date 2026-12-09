use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Local};
use crossbeam_channel::{Receiver, Sender};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use walkdir::WalkDir;

use crate::audio::analysis::{analyze_fast, decode_vocal_slices, AudioAnalysis};
use crate::audio::vocal::{
    detect_vocal_slices, is_session_loaded, unload_session, vocal_hint_from_path,
};
use crate::cache::{load_waveform_cache, CachedSample, ANALYSIS_VERSION};

const AUDIO_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "ogg", "aiff", "aif", "m4a", "aac"];

#[derive(Clone, Debug)]
pub struct SampleEntry {
    pub id: usize,
    pub path: PathBuf,
    pub path_key: String,
    /// Display path prefixed with the library folder name, e.g. `Sound/afro/track.wav`.
    pub display_path: String,
    pub file_name: String,
    pub file_name_lower: String,
    /// Relative folder path using `/` separators (empty string `""` for root).
    pub folder: String,
    pub modified_ts: i64,
    pub analysis: Option<AudioAnalysis>,
    pub analysis_failed: bool,
}

#[derive(Clone, Debug)]
pub struct FilteredSample {
    pub index: usize,
    /// Matched UTF-32 character indices within `SampleEntry::display_path`.
    pub matched_indices: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct FolderNode {
    pub name: String,
    pub full_rel_path: String,
    pub total_count: usize,
    pub children: BTreeMap<String, FolderNode>,
}

impl FolderNode {
    pub fn insert(&mut self, folder_rel: &str) {
        self.total_count += 1;
        if folder_rel.is_empty() {
            return;
        }
        let mut current = self;
        let mut acc = String::new();
        for part in folder_rel.split('/').filter(|p| !p.is_empty()) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            let full = acc.clone();
            current = current
                .children
                .entry(part.to_string())
                .or_insert_with(|| FolderNode {
                    name: part.to_string(),
                    full_rel_path: full,
                    total_count: 0,
                    children: BTreeMap::new(),
                });
            current.total_count += 1;
        }
    }

    pub fn sorted_children(&self) -> Vec<&FolderNode> {
        let mut list: Vec<&FolderNode> = self.children.values().collect();
        list.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        list
    }
}

pub enum LibraryMessage {
    ScanCompleted {
        generation: u64,
        root: PathBuf,
        entries: Vec<SampleEntry>,
        folder_tree: FolderNode,
    },
    SampleFastAnalyzed {
        generation: u64,
        id: usize,
        result: Result<AudioAnalysis, String>,
    },
    SampleVocalAnalyzed {
        generation: u64,
        id: usize,
        has_vocal: bool,
    },
}

#[derive(Default)]
struct ScanQueue {
    high_fast: VecDeque<(u64, usize, PathBuf)>,
    normal_fast: VecDeque<(u64, usize, PathBuf)>,
    high_vocal: VecDeque<(u64, usize, PathBuf)>,
    normal_vocal: VecDeque<(u64, usize, PathBuf)>,
}

enum ScanJob {
    Fast {
        gen: u64,
        id: usize,
        path: PathBuf,
        is_high: bool,
    },
    Vocal {
        gen: u64,
        id: usize,
        path: PathBuf,
    },
}

pub struct LibraryScanner {
    generation: Arc<AtomicU64>,
    queue: Arc<(Mutex<ScanQueue>, Condvar)>,
    tx: Sender<LibraryMessage>,
    pub rx: Receiver<LibraryMessage>,
    repaint_ctx: eframe::egui::Context,
}

impl LibraryScanner {
    pub fn new(repaint_ctx: eframe::egui::Context) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let generation = Arc::new(AtomicU64::new(0));
        let queue = Arc::new((Mutex::new(ScanQueue::default()), Condvar::new()));
        let active_workers = Arc::new(AtomicUsize::new(0));

        struct WorkerGuard(Arc<AtomicUsize>);
        impl Drop for WorkerGuard {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::AcqRel);
            }
        }

        // Spawn worker threads (scaled to CPU cores, clamped to 2..=8):
        // 1. Drain `high_fast` (selected track waveform/BPM/Note/Length)
        // 2. Drain `normal_fast` (all library waveforms/BPM/Note/Length)
        // 3. Drain `high_vocal` (selected track ONNX vocal check)
        // 4. Drain `normal_vocal` (background ONNX vocal check only after all waveforms finish)
        let workers = thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8))
            .unwrap_or(4);
        for _ in 0..workers {
            let queue = Arc::clone(&queue);
            let active_gen = Arc::clone(&generation);
            let active_workers = Arc::clone(&active_workers);
            let tx = tx.clone();
            let repaint_ctx = repaint_ctx.clone();
            thread::spawn(move || loop {
                let job = {
                    let (lock, cvar) = &*queue;
                    let mut q = lock.lock().unwrap();
                    loop {
                        if let Some((gen, id, path)) = q.high_fast.pop_front() {
                            active_workers.fetch_add(1, Ordering::AcqRel);
                            break ScanJob::Fast {
                                gen,
                                id,
                                path,
                                is_high: true,
                            };
                        }
                        if let Some((gen, id, path)) = q.normal_fast.pop_front() {
                            active_workers.fetch_add(1, Ordering::AcqRel);
                            break ScanJob::Fast {
                                gen,
                                id,
                                path,
                                is_high: false,
                            };
                        }
                        if let Some((gen, id, path)) = q.high_vocal.pop_front() {
                            active_workers.fetch_add(1, Ordering::AcqRel);
                            break ScanJob::Vocal { gen, id, path };
                        }
                        if let Some((gen, id, path)) = q.normal_vocal.pop_front() {
                            active_workers.fetch_add(1, Ordering::AcqRel);
                            break ScanJob::Vocal { gen, id, path };
                        }
                        if is_session_loaded() && active_workers.load(Ordering::Acquire) == 0 {
                            let (next_q, wait_res) =
                                cvar.wait_timeout(q, Duration::from_secs(2)).unwrap();
                            q = next_q;
                            if wait_res.timed_out()
                                && q.high_fast.is_empty()
                                && q.normal_fast.is_empty()
                                && q.high_vocal.is_empty()
                                && q.normal_vocal.is_empty()
                                && active_workers.load(Ordering::Acquire) == 0
                            {
                                drop(q);
                                unload_session();
                                q = lock.lock().unwrap();
                            }
                        } else {
                            q = cvar.wait(q).unwrap();
                        }
                    }
                };
                let _worker_guard = WorkerGuard(Arc::clone(&active_workers));

                match job {
                    ScanJob::Fast {
                        gen,
                        id,
                        path,
                        is_high,
                    } => {
                        if active_gen.load(Ordering::Relaxed) != gen {
                            continue;
                        }
                        match analyze_fast(&path) {
                            Ok(analysis) => {
                                let already_decided = analysis.has_vocal;
                                if active_gen.load(Ordering::Relaxed) != gen {
                                    continue;
                                }
                                let _ = tx.send(LibraryMessage::SampleFastAnalyzed {
                                    generation: gen,
                                    id,
                                    result: Ok(analysis),
                                });
                                repaint_ctx.request_repaint();
                                if already_decided.is_none() {
                                    let (lock, cvar) = &*queue;
                                    if let Ok(mut q) = lock.lock() {
                                        if is_high {
                                            q.high_vocal.push_front((gen, id, path));
                                        } else {
                                            q.normal_vocal.push_back((gen, id, path));
                                        }
                                        cvar.notify_all();
                                    }
                                }
                            }
                            Err(e) => {
                                if active_gen.load(Ordering::Relaxed) == gen {
                                    let _ = tx.send(LibraryMessage::SampleFastAnalyzed {
                                        generation: gen,
                                        id,
                                        result: Err(e),
                                    });
                                    repaint_ctx.request_repaint();
                                }
                            }
                        }
                    }
                    ScanJob::Vocal { gen, id, path } => {
                        if active_gen.load(Ordering::Relaxed) != gen {
                            continue;
                        }
                        let has_vocal = if let Some(hint) = vocal_hint_from_path(&path) {
                            hint
                        } else {
                            let res = match decode_vocal_slices(&path) {
                                Ok((slices, sample_rate)) => {
                                    if active_gen.load(Ordering::Relaxed) != gen {
                                        continue;
                                    }
                                    detect_vocal_slices(&path, &slices, sample_rate)
                                }
                                Err(_) => false,
                            };
                            res
                        };
                        if active_gen.load(Ordering::Relaxed) == gen {
                            let _ = tx.send(LibraryMessage::SampleVocalAnalyzed {
                                generation: gen,
                                id,
                                has_vocal,
                            });
                            repaint_ctx.request_repaint();
                        }
                    }
                }
            });
        }

        Self {
            generation,
            queue,
            tx,
            rx,
            repaint_ctx,
        }
    }

    /// Immediately queue a selected sample at the front of the fast priority queue.
    pub fn prioritize_sample(&self, generation: u64, id: usize, path: PathBuf) {
        let (lock, cvar) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.high_fast.push_front((generation, id, path));
            cvar.notify_all();
        }
    }

    /// Cancel any in-flight scan and clear queued analysis jobs, returning the new generation.
    pub fn cancel(&self) -> u64 {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut q) = self.queue.0.lock() {
            q.high_fast.clear();
            q.normal_fast.clear();
            q.high_vocal.clear();
            q.normal_vocal.clear();
        }
        gen
    }

    pub fn scan_directory(
        &self,
        root: PathBuf,
        cache_override: Option<std::collections::HashMap<String, CachedSample>>,
    ) -> u64 {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let active_gen = Arc::clone(&self.generation);
        let queue = Arc::clone(&self.queue);
        let tx = self.tx.clone();
        let repaint_ctx = self.repaint_ctx.clone();

        // Clear any leftover jobs from previous scan generations.
        if let Ok(mut q) = queue.0.lock() {
            q.high_fast.clear();
            q.normal_fast.clear();
            q.high_vocal.clear();
            q.normal_vocal.clear();
        }

        thread::spawn(move || {
            let disk_cache = cache_override.unwrap_or_else(load_waveform_cache);
            let mut entries = Vec::new();
            let mut jobs = Vec::new();
            let mut vocal_jobs = Vec::new();
            let lib_name = root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Library")
                .to_string();
            let mut folder_tree = FolderNode {
                name: lib_name.clone(),
                full_rel_path: String::new(),
                total_count: 0,
                children: BTreeMap::new(),
            };

            for entry in WalkDir::new(&root).follow_links(true).into_iter().flatten() {
                if active_gen.load(Ordering::Relaxed) != gen {
                    return;
                }
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.path();
                if !is_audio_file(path) {
                    continue;
                }

                let rel_path = path
                    .strip_prefix(&root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/");

                let display_path = format!("{}/{}", lib_name, rel_path);

                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown")
                    .to_string();

                let folder = path
                    .parent()
                    .and_then(|p| p.strip_prefix(&root).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();

                let modified_ts = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|st| st.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);

                let path_key = path.to_string_lossy().into_owned();
                let file_name_lower = file_name.to_lowercase();
                let cached_analysis = disk_cache
                    .get(&path_key)
                    .filter(|c| c.modified_ts == modified_ts && c.analysis_version == ANALYSIS_VERSION)
                    .map(|c| c.to_analysis());

                let id = entries.len();
                if let Some(ref analysis) = cached_analysis {
                    if analysis.has_vocal.is_none() {
                        vocal_jobs.push((id, path.to_path_buf()));
                    }
                } else {
                    jobs.push((id, path.to_path_buf()));
                }
                folder_tree.insert(&folder);
                entries.push(SampleEntry {
                    id,
                    path: path.to_path_buf(),
                    path_key,
                    display_path,
                    file_name,
                    file_name_lower,
                    folder,
                    modified_ts,
                    analysis: cached_analysis,
                    analysis_failed: false,
                });
            }

            if tx
                .send(LibraryMessage::ScanCompleted {
                    generation: gen,
                    root,
                    entries,
                    folder_tree,
                })
                .is_err()
            {
                return;
            }
            repaint_ctx.request_repaint();

            if let Ok(mut q) = queue.0.lock() {
                for (id, path) in jobs {
                    q.normal_fast.push_back((gen, id, path));
                }
                for (id, path) in vocal_jobs {
                    q.normal_vocal.push_back((gen, id, path));
                }
                queue.1.notify_all();
            }
        });

        gen
    }
}

pub fn format_modified_ts(ts: i64) -> String {
    if ts <= 0 {
        return "-".to_string();
    }
    DateTime::from_timestamp(ts, 0)
        .map(|utc| {
            let local: DateTime<Local> = utc.with_timezone(&Local);
            local.format("%m/%d/%y, %I:%M %p").to_string()
        })
        .unwrap_or_else(|| "-".to_string())
}

pub fn count_audio_files(root: &Path) -> usize {
    WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && is_audio_file(e.path()))
        .count()
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            AUDIO_EXTENSIONS.contains(&lower.as_str())
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VocalFilter {
    All,
    VocalOnly,
    InstrumentalOnly,
}

pub fn entry_has_vocal(
    entry: &SampleEntry,
    vocal_overrides: &std::collections::HashMap<String, bool>,
) -> Option<bool> {
    if let Some(&override_val) = vocal_overrides.get(&entry.path_key) {
        return Some(override_val);
    }
    entry.analysis.as_ref().and_then(|a| a.has_vocal)
}

/// Filter and rank sample indices using `nucleo-matcher` fuzzy search.
pub fn filter_samples(
    entries: &[SampleEntry],
    folder_filter: Option<&str>,
    query: &str,
    favorites_only: bool,
    favorites: &std::collections::HashSet<String>,
    vocal_filter: VocalFilter,
    vocal_overrides: &std::collections::HashMap<String, bool>,
) -> Vec<FilteredSample> {
    let trimmed = query.trim();
    let entry_matches = |entry: &SampleEntry| -> bool {
        if favorites_only && !favorites.contains(&entry.path_key) {
            return false;
        }
        match vocal_filter {
            VocalFilter::All => {}
            VocalFilter::VocalOnly => {
                if entry_has_vocal(entry, vocal_overrides) != Some(true) {
                    return false;
                }
            }
            VocalFilter::InstrumentalOnly => {
                if entry_has_vocal(entry, vocal_overrides) != Some(false) {
                    return false;
                }
            }
        }
        match folder_filter {
            None | Some("") => true,
            Some(prefix) => {
                entry.folder == prefix
                    || entry
                        .folder
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with('/'))
            }
        }
    };

    if trimmed.is_empty() {
        return entries
            .iter()
            .enumerate()
            .filter(|(_, e)| entry_matches(e))
            .map(|(index, _)| FilteredSample {
                index,
                matched_indices: Vec::new(),
            })
            .collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(trimmed, CaseMatching::Ignore, Normalization::Smart);
    let q_lower = trimmed.to_ascii_lowercase();
    let mut buf = Vec::new();
    let mut indices = Vec::new();
    let mut haystack = String::with_capacity(256);

    let mut scored: Vec<(u32, FilteredSample)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| entry_matches(e))
        .filter_map(|(index, e)| {
            // Search across display_path + detected note + BPM + vocal/inst tag.
            haystack.clear();
            haystack.push_str(&e.display_path);
            let display_char_len = if e.display_path.is_ascii() {
                e.display_path.len() as u32
            } else {
                e.display_path.chars().count() as u32
            };
            if let Some(a) = &e.analysis {
                if let Some(bpm) = a.bpm {
                    let _ = write!(haystack, " {:.0}bpm", bpm);
                }
                if let Some(note) = &a.note {
                    haystack.push(' ');
                    haystack.push_str(&note.name);
                }
            }
            match entry_has_vocal(e, vocal_overrides) {
                Some(true) => haystack.push_str(" vocal"),
                Some(false) => haystack.push_str(" instrumental"),
                None => {}
            }
            indices.clear();
            pattern
                .indices(Utf32Str::new(&haystack, &mut buf), &mut matcher, &mut indices)
                .map(|mut score| {
                    // Prioritize contiguous substring matches (and filename matches) over scattered chars.
                    if contains_ignore_ascii_case(&e.display_path, &q_lower) {
                        score = score.saturating_add(500);
                    }
                    if contains_ignore_ascii_case(&e.file_name, &q_lower) {
                        score = score.saturating_add(300);
                    }
                    let path_indices: Vec<u32> = indices
                        .iter()
                        .copied()
                        .filter(|&i| i < display_char_len)
                        .collect();
                    (
                        score,
                        FilteredSample {
                            index,
                            matched_indices: path_indices,
                        },
                    )
                })
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.index.cmp(&b.1.index)));
    scored.into_iter().map(|(_, item)| item).collect()
}

#[inline]
fn contains_ignore_ascii_case(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(n.len())
        .any(|w| w.eq_ignore_ascii_case(n))
}
