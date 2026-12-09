use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use eframe::egui;
use egui::{Color32, FontId, Pos2, RichText, Sense, Stroke, TextFormat, Vec2};
use egui_extras::{Column, TableBuilder};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::audio::analysis::format_duration;
use crate::audio::analysis::dequantize_peak;
use crate::audio::player::AudioPlayer;
use crate::cache::{
    load_config, load_waveform_cache, save_config, save_waveform_cache,
    save_waveform_cache_deltas_async, seed_waveform_cache_saver, AppConfig, CachedSample,
};
use crate::drag_drop::start_file_drag;
use crate::library::{
    count_audio_files, entry_has_vocal, filter_samples, format_modified_ts, FilteredSample,
    FolderNode, LibraryMessage, LibraryScanner, SampleEntry, VocalFilter,
};
use crate::updater::{
    check_for_updates, download_update, launch_installer, UpdateInfo, UpdateMessage,
    CURRENT_VERSION,
};

const SEARCH_INPUT_ID: &str = "fuzzy_search_input";

#[derive(Clone, Debug)]
struct MoveRecord {
    from: PathBuf,
    to: PathBuf,
    file_name: String,
    dest_folder_label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivePane {
    Samples,
    Folders,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    Favorite,
    Path,
    Bpm,
    Note,
    Length,
    Vocal,
    Modified,
}

impl SortColumn {
    fn as_str(&self) -> &'static str {
        match self {
            SortColumn::Favorite => "Favorite",
            SortColumn::Path => "Path",
            SortColumn::Bpm => "Bpm",
            SortColumn::Note => "Note",
            SortColumn::Length => "Length",
            SortColumn::Vocal => "Vocal",
            SortColumn::Modified => "Modified",
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "Favorite" => Some(SortColumn::Favorite),
            "Path" => Some(SortColumn::Path),
            "Bpm" => Some(SortColumn::Bpm),
            "Note" => Some(SortColumn::Note),
            "Length" => Some(SortColumn::Length),
            "Vocal" => Some(SortColumn::Vocal),
            "Modified" => Some(SortColumn::Modified),
            _ => None,
        }
    }
}

enum DisplayRow {
    FolderGroup {
        folder_rel: String,
        folder_display: String,
        count: usize,
        matched_indices: Vec<u32>,
    },
    Sample {
        filtered_idx: usize,
        indented: bool,
    },
}

enum UpdateStatus {
    Checking,
    UpToDate,
    Available(UpdateInfo),
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Error(String),
}

pub struct SoundBrowserApp {
    egui_ctx: egui::Context,
    player: AudioPlayer,
    scanner: LibraryScanner,
    active_generation: u64,

    library_root: Option<PathBuf>,
    libraries: Vec<PathBuf>,
    library_counts: HashMap<PathBuf, usize>,
    entries: Vec<SampleEntry>,
    folder_tree: Option<FolderNode>,
    analyzed_count: usize,
    vocal_analyzed_count: usize,

    folder_filter: Option<String>,
    favorites_only: bool,
    vocal_filter: VocalFilter,
    search_query: String,
    filtered_samples: Vec<FilteredSample>,
    display_rows: Vec<DisplayRow>,
    display_rows_dirty: bool,
    selected_entry_id: Option<usize>,

    sort_col: SortColumn,
    sort_asc: bool,
    user_sorted: bool,
    active_pane: ActivePane,
    scroll_to_selected: bool,
    scroll_to_folder: bool,
    auto_play: bool,
    auto_play_next: bool,
    auto_switch_resolve: bool,
    path_col_width: f32,
    ui_zoom: f32,
    move_mode: bool,
    show_shortcuts: bool,
    show_no_library_popup: bool,
    status_error: Option<String>,

    favorites: HashSet<String>,
    expanded_folders: HashSet<String>,
    search_expanded_folders: HashSet<String>,
    vocal_overrides: HashMap<String, bool>,
    waveform_cache: HashMap<String, CachedSample>,
    pending_cache_deltas: Vec<(String, CachedSample)>,
    cache_dirty: bool,
    cached_waveform_decimated: Option<(u64, usize, usize, Vec<(f32, f32)>)>,

    _watcher: Option<RecommendedWatcher>,
    watcher_rx: Option<Receiver<()>>,
    pending_rescan_at: Option<Instant>,

    internal_drag: Option<(usize, PathBuf, String)>,
    undo_stack: Vec<MoveRecord>,
    move_toast: Option<(String, Instant)>,

    update_tx: crossbeam_channel::Sender<UpdateMessage>,
    update_rx: Receiver<UpdateMessage>,
    update_status: UpdateStatus,
    lib_count_tx: crossbeam_channel::Sender<(PathBuf, usize)>,
    lib_count_rx: Receiver<(PathBuf, usize)>,
}

impl SoundBrowserApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(windows)]
        crate::apply_crisp_titlebar_icon(cc);

        configure_unicode_fonts(&cc.egui_ctx);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);

        let mut visuals = egui::Visuals::dark();
        // DaVinci Resolve dark matte charcoal-slate palette
        visuals.extreme_bg_color = Color32::from_rgb(24, 24, 27);
        visuals.panel_fill = Color32::from_rgb(33, 33, 37);
        visuals.window_fill = Color32::from_rgb(37, 37, 41);
        visuals.faint_bg_color = Color32::from_rgb(40, 40, 45);
        visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(20, 20, 23));
        visuals.window_rounding = egui::Rounding::same(4.0);
        visuals.override_text_color = Some(Color32::from_rgb(214, 216, 222));
        visuals.hyperlink_color = Color32::from_rgb(230, 104, 88);

        // Selection & Resolve coral-red accent
        visuals.selection.bg_fill = Color32::from_rgb(56, 78, 102);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(220, 82, 68));

        let r3 = egui::Rounding::same(3.0);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(40, 40, 45);
        visuals.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(36, 36, 40);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 60));
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(190, 192, 198));
        visuals.widgets.noninteractive.rounding = r3;

        visuals.widgets.inactive.bg_fill = Color32::from_rgb(48, 48, 54);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(44, 44, 50);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(62, 62, 70));
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(214, 216, 222));
        visuals.widgets.inactive.rounding = r3;

        visuals.widgets.hovered.bg_fill = Color32::from_rgb(60, 60, 68);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(56, 56, 64);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(92, 94, 104));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(242, 243, 246));
        visuals.widgets.hovered.rounding = r3;

        visuals.widgets.active.bg_fill = Color32::from_rgb(72, 72, 82);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(68, 68, 78);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(220, 82, 68));
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.active.rounding = r3;

        visuals.widgets.open.bg_fill = Color32::from_rgb(52, 52, 58);
        visuals.widgets.open.weak_bg_fill = Color32::from_rgb(48, 48, 54);
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(80, 82, 92));
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.open.rounding = r3;

        cc.egui_ctx.set_visuals(visuals);
        cc.egui_ctx.style_mut(|s| s.interaction.selectable_labels = false);

        let mut player = AudioPlayer::new();
        let status_error = player.init_error().map(ToString::to_string);
        let config = load_config();
        let ui_zoom = config.ui_zoom.unwrap_or(1.0).clamp(0.6, 2.2);
        if (ui_zoom - 1.0).abs() > 0.001 {
            cc.egui_ctx.set_zoom_factor(ui_zoom);
        }
        if let Some(vol) = config.volume {
            player.set_volume(vol);
        }
        player.set_looping(config.looping);
        let waveform_cache = load_waveform_cache();
        seed_waveform_cache_saver(waveform_cache.clone());

        let (update_tx, update_rx) = crossbeam_channel::unbounded();
        check_for_updates(update_tx.clone(), cc.egui_ctx.clone());
        let (lib_count_tx, lib_count_rx) = crossbeam_channel::unbounded();

        let mut libraries = Vec::new();
        for lib in config.libraries {
            if !libraries.contains(&lib) {
                libraries.push(lib);
            }
        }

        let mut app = Self {
            egui_ctx: cc.egui_ctx.clone(),
            player,
            scanner: LibraryScanner::new(cc.egui_ctx.clone()),
            active_generation: 0,
            library_root: None,
            libraries,
            library_counts: config.library_counts,
            entries: Vec::new(),
            folder_tree: None,
            analyzed_count: 0,
            vocal_analyzed_count: 0,
            folder_filter: config.last_folder_filter,
            favorites_only: false,
            vocal_filter: VocalFilter::All,
            search_query: String::new(),
            filtered_samples: Vec::new(),
            display_rows: Vec::new(),
            display_rows_dirty: false,
            selected_entry_id: None,
            sort_col: config
                .sort_col
                .as_deref()
                .and_then(SortColumn::from_str)
                .unwrap_or(SortColumn::Path),
            sort_asc: config.sort_asc.unwrap_or(true),
            user_sorted: false,
            active_pane: ActivePane::Samples,
            scroll_to_selected: false,
            scroll_to_folder: false,
            auto_play: config.auto_play,
            auto_play_next: config.auto_play_next && !config.looping,
            auto_switch_resolve: config.auto_switch_resolve,
            path_col_width: config.path_col_width.unwrap_or(360.0).max(220.0),
            ui_zoom,
            move_mode: false,
            show_shortcuts: false,
            show_no_library_popup: false,
            status_error,
            favorites: config.favorites,
            expanded_folders: config.expanded_folders,
            search_expanded_folders: HashSet::new(),
            vocal_overrides: config.vocal_overrides,
            waveform_cache,
            pending_cache_deltas: Vec::new(),
            cache_dirty: false,
            cached_waveform_decimated: None,
            _watcher: None,
            watcher_rx: None,
            pending_rescan_at: None,
            internal_drag: None,
            undo_stack: Vec::new(),
            move_toast: None,
            update_tx,
            update_rx,
            update_status: UpdateStatus::Checking,
            lib_count_tx,
            lib_count_rx,
        };

        if let Some(last_lib) = config.last_library.filter(|p| p.is_dir()) {
            app.load_library(last_lib, false);
        }
        app.show_no_library_popup = app.libraries.is_empty();
        app.refresh_inactive_library_counts();

        app
    }

    fn add_library_dialog(&mut self) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Add Sound Library Folder")
            .pick_folder()
        {
            if !self.libraries.contains(&folder) {
                self.libraries.push(folder.clone());
            }
            if self.library_root.as_ref() != Some(&folder) {
                self.load_library(folder, true);
            } else {
                self.save_app_config();
            }
        }
    }

    fn unload_library(&mut self) {
        self.player.stop();
        self.active_generation = self.scanner.cancel();
        self._watcher = None;
        self.watcher_rx = None;
        self.pending_rescan_at = None;
        self.library_root = None;
        self.entries.clear();
        self.filtered_samples.clear();
        self.display_rows.clear();
        self.display_rows_dirty = false;
        self.folder_tree = None;
        self.folder_filter = None;
        self.expanded_folders.clear();
        self.search_expanded_folders.clear();
        self.selected_entry_id = None;
        self.analyzed_count = 0;
        self.vocal_analyzed_count = 0;
        self.show_no_library_popup = self.libraries.is_empty();
        self.save_app_config();
    }

    fn refresh_inactive_library_counts(&self) {
        for lib in &self.libraries {
            if self.library_root.as_ref() == Some(lib) || !lib.is_dir() {
                continue;
            }
            let lib = lib.clone();
            let tx = self.lib_count_tx.clone();
            let ctx = self.egui_ctx.clone();
            std::thread::spawn(move || {
                let count = count_audio_files(&lib);
                let _ = tx.send((lib, count));
                ctx.request_repaint();
            });
        }
    }

    fn remove_library(&mut self, path: &PathBuf) {
        self.libraries.retain(|p| p != path);
        self.library_counts.remove(path);
        if self.library_root.as_ref() == Some(path) {
            if let Some(next) = self.libraries.iter().find(|p| p.is_dir()).cloned() {
                self.load_library(next, true);
            } else {
                self.unload_library();
            }
        } else {
            self.save_app_config();
        }
    }

    fn save_app_config(&self) {
        save_config(&AppConfig {
            libraries: self.libraries.clone(),
            library_counts: self.library_counts.clone(),
            last_library: self.library_root.clone(),
            last_folder_filter: self.folder_filter.clone(),
            expanded_folders: self.expanded_folders.clone(),
            favorites: self.favorites.clone(),
            vocal_overrides: self.vocal_overrides.clone(),
            volume: Some(self.player.volume()),
            looping: self.player.is_looping(),
            auto_play_next: self.auto_play_next,
            auto_play: self.auto_play,
            auto_switch_resolve: self.auto_switch_resolve,
            path_col_width: Some(self.path_col_width),
            sort_col: Some(self.sort_col.as_str().to_string()),
            sort_asc: Some(self.sort_asc),
            ui_zoom: Some(self.ui_zoom),
        });
    }

    fn toggle_vocal_override(&mut self, path_key: String, current_vocal: bool) {
        self.vocal_overrides.insert(path_key, !current_vocal);
        self.save_app_config();
        if self.vocal_filter != VocalFilter::All || self.sort_col == SortColumn::Vocal {
            self.recompute_filter();
        }
    }

    fn toggle_favorite(&mut self, path_key: String) {
        if !self.favorites.remove(&path_key) {
            self.favorites.insert(path_key);
        }
        self.save_app_config();
        if self.favorites_only || self.sort_col == SortColumn::Favorite {
            self.recompute_filter();
        }
    }

    fn load_library(&mut self, root: PathBuf, reset_folder_state: bool) {
        self.player.stop();
        self.entries.clear();
        self.filtered_samples.clear();
        self.display_rows.clear();
        self.display_rows_dirty = false;
        self.folder_tree = None;
        if reset_folder_state {
            self.folder_filter = None;
            self.expanded_folders.clear();
            self.search_expanded_folders.clear();
        }
        self.selected_entry_id = None;
        self.analyzed_count = 0;
        self.vocal_analyzed_count = 0;
        self.status_error = None;
        self.pending_rescan_at = None;
        if !self.libraries.contains(&root) {
            self.libraries.push(root.clone());
        }
        self.show_no_library_popup = false;
        self.library_root = Some(root.clone());
        self.save_app_config();
        self.start_watcher(&root);
        self.active_generation = self
            .scanner
            .scan_directory(root, Some(self.waveform_cache.clone()));
    }

    fn rescan_current_library(&mut self) {
        if let Some(root) = self.library_root.clone() {
            self.pending_rescan_at = None;
            self.active_generation = self
                .scanner
                .scan_directory(root, Some(self.waveform_cache.clone()));
        }
    }

    fn start_watcher(&mut self, root: &PathBuf) {
        self._watcher = None;
        self.watcher_rx = None;

        let (tx, rx) = crossbeam_channel::bounded(16);
        let ctx = self.egui_ctx.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                if !matches!(event.kind, EventKind::Access(_)) {
                    let _ = tx.try_send(());
                    ctx.request_repaint();
                }
            }
        });

        if let Ok(mut w) = watcher {
            if w.watch(root, RecursiveMode::Recursive).is_ok() {
                self._watcher = Some(w);
                self.watcher_rx = Some(rx);
            }
        }
    }

    fn poll_watcher(&mut self) {
        if let Some(rx) = &self.watcher_rx {
            let mut got_event = false;
            while rx.try_recv().is_ok() {
                got_event = true;
            }
            if got_event {
                self.pending_rescan_at = Some(Instant::now() + Duration::from_millis(600));
            }
        }
        if let Some(when) = self.pending_rescan_at {
            if Instant::now() >= when {
                self.rescan_current_library();
            }
        }
    }

    fn poll_updater(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.update_rx.try_recv() {
            match msg {
                UpdateMessage::CheckResult(Ok(Some(info))) => {
                    self.update_status = UpdateStatus::Available(info);
                }
                UpdateMessage::CheckResult(Ok(None)) => {
                    self.update_status = UpdateStatus::UpToDate;
                }
                UpdateMessage::CheckResult(Err(err)) => {
                    self.update_status = UpdateStatus::Error(err);
                }
                UpdateMessage::DownloadProgress { downloaded, total } => {
                    if let UpdateStatus::Downloading {
                        downloaded: d,
                        total: t,
                        ..
                    } = &mut self.update_status
                    {
                        *d = downloaded;
                        *t = total;
                    }
                }
                UpdateMessage::ReadyToInstall(Ok(installer_path)) => {
                    match launch_installer(&installer_path) {
                        Ok(()) => {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(err) => {
                            self.update_status = UpdateStatus::Error(err.clone());
                            self.status_error = Some(err);
                        }
                    }
                }
                UpdateMessage::ReadyToInstall(Err(err)) => {
                    self.update_status = UpdateStatus::Error(err.clone());
                    self.status_error = Some(err);
                }
            }
        }
    }

    fn poll_scanner(&mut self) -> bool {
        let mut changed = false;
        let mut counts_updated = false;
        while let Ok((lib_path, count)) = self.lib_count_rx.try_recv() {
            if self.libraries.contains(&lib_path) {
                self.library_counts.insert(lib_path, count);
                counts_updated = true;
                changed = true;
            }
        }
        while let Ok(msg) = self.scanner.rx.try_recv() {
            match msg {
                LibraryMessage::ScanCompleted {
                    generation,
                    root,
                    entries,
                    folder_tree,
                } if generation == self.active_generation => {
                    self.library_counts.insert(root.clone(), entries.len());
                    counts_updated = true;
                    self.library_root = Some(root);
                    self.analyzed_count = entries.iter().filter(|e| e.analysis.is_some()).count();
                    self.vocal_analyzed_count = entries
                        .iter()
                        .filter(|e| {
                            e.analysis_failed
                                || e.analysis.as_ref().is_some_and(|a| a.has_vocal.is_some())
                        })
                        .count();
                    self.entries = entries;
                    self.folder_tree = Some(folder_tree);
                    self.recompute_filter();
                    changed = true;
                }
                LibraryMessage::SampleFastAnalyzed {
                    generation,
                    id,
                    result,
                } if generation == self.active_generation => {
                    if let Some(entry) = self.entries.get_mut(id) {
                        let was_pending = entry.analysis.is_none() && !entry.analysis_failed;
                        match result {
                            Ok(analysis) => {
                                let cached = CachedSample::from_analysis(entry.modified_ts, &analysis);
                                self.waveform_cache.insert(entry.path_key.clone(), cached.clone());
                                self.pending_cache_deltas
                                    .push((entry.path_key.clone(), cached));
                                self.cache_dirty = true;
                                if analysis.has_vocal.is_some() && was_pending {
                                    self.vocal_analyzed_count += 1;
                                }
                                entry.analysis = Some(analysis);
                            }
                            Err(_) => {
                                entry.analysis_failed = true;
                                if was_pending {
                                    self.vocal_analyzed_count += 1;
                                }
                            }
                        }
                        if was_pending {
                            self.analyzed_count += 1;
                        }
                        changed = true;
                    }
                    if self.pending_cache_deltas.len() >= 250 {
                        let deltas = std::mem::take(&mut self.pending_cache_deltas);
                        save_waveform_cache_deltas_async(deltas);
                    }
                }
                LibraryMessage::SampleVocalAnalyzed {
                    generation,
                    id,
                    has_vocal,
                } if generation == self.active_generation => {
                    if let Some(entry) = self.entries.get_mut(id) {
                        if let Some(analysis) = &mut entry.analysis {
                            let was_vocal_pending = analysis.has_vocal.is_none();
                            analysis.has_vocal = Some(has_vocal);
                            if was_vocal_pending {
                                self.vocal_analyzed_count += 1;
                            }
                            let cached = CachedSample::from_analysis(entry.modified_ts, analysis);
                            self.waveform_cache.insert(entry.path_key.clone(), cached.clone());
                            self.pending_cache_deltas
                                .push((entry.path_key.clone(), cached));
                            self.cache_dirty = true;
                            changed = true;
                        }
                    }
                    if self.pending_cache_deltas.len() >= 250 {
                        let deltas = std::mem::take(&mut self.pending_cache_deltas);
                        save_waveform_cache_deltas_async(deltas);
                    }
                }
                _ => {}
            }
        }
        if counts_updated {
            self.save_app_config();
        }
        changed
    }

    fn recompute_filter(&mut self) {
        self.filtered_samples = filter_samples(
            &self.entries,
            self.folder_filter.as_deref(),
            &self.search_query,
            self.favorites_only,
            &self.favorites,
            self.vocal_filter,
            &self.vocal_overrides,
        );
        // Preserve fuzzy relevance while typing unless the user explicitly clicked a sort column.
        if self.search_query.trim().is_empty() || self.user_sorted {
            self.sort_filtered();
        }
        self.display_rows_dirty = true;
    }

    fn ensure_display_rows(&mut self) {
        if !self.display_rows_dirty {
            return;
        }
        self.display_rows_dirty = false;
        self.display_rows.clear();

        let is_searching = !self.search_query.trim().is_empty();
        if !is_searching {
            self.display_rows.reserve(self.filtered_samples.len());
            for filtered_idx in 0..self.filtered_samples.len() {
                self.display_rows.push(DisplayRow::Sample {
                    filtered_idx,
                    indented: false,
                });
            }
            return;
        }

        let lib_name = self
            .library_root
            .as_ref()
            .and_then(|r| r.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Library");

        let mut by_folder: HashMap<String, Vec<usize>> = HashMap::new();
        for (filtered_idx, fs) in self.filtered_samples.iter().enumerate() {
            let folder = &self.entries[fs.index].folder;
            by_folder.entry(folder.clone()).or_default().push(filtered_idx);
        }

        let q_lower = self.search_query.trim().to_ascii_lowercase();
        let mut grouped_folders: HashSet<String> = HashSet::new();
        for (folder_rel, indices) in &by_folder {
            if indices.len() > 1 && !folder_rel.is_empty() {
                let folder_display = format!("{}/{}", lib_name, folder_rel);
                let folder_char_len = folder_display.chars().count() as u32;
                let first_entry = &self.entries[self.filtered_samples[indices[0]].index];
                let first_matched = &self.filtered_samples[indices[0]].matched_indices;
                let matched_in_folder = first_matched.iter().any(|&i| i < folder_char_len);
                let matched_in_filename = first_entry.file_name_lower.contains(&q_lower);
                if matched_in_folder && !matched_in_filename {
                    grouped_folders.insert(folder_rel.clone());
                }
            }
        }

        let mut emitted_groups: HashSet<String> = HashSet::new();
        for (filtered_idx, fs) in self.filtered_samples.iter().enumerate() {
            let folder_rel = &self.entries[fs.index].folder;
            if grouped_folders.contains(folder_rel) {
                if emitted_groups.insert(folder_rel.clone()) {
                    let indices = &by_folder[folder_rel];
                    let folder_display = format!("{}/{}", lib_name, folder_rel);
                    let folder_char_len = folder_display.chars().count() as u32;
                    let first_matched = &self.filtered_samples[indices[0]].matched_indices;
                    let folder_indices: Vec<u32> = first_matched
                        .iter()
                        .copied()
                        .filter(|&i| i < folder_char_len)
                        .collect();
                    let expanded = self.search_expanded_folders.contains(folder_rel);
                    self.display_rows.push(DisplayRow::FolderGroup {
                        folder_rel: folder_rel.clone(),
                        folder_display,
                        count: indices.len(),
                        matched_indices: folder_indices,
                    });
                    if expanded {
                        for &idx in indices {
                            self.display_rows.push(DisplayRow::Sample {
                                filtered_idx: idx,
                                indented: true,
                            });
                        }
                    }
                }
            } else {
                self.display_rows.push(DisplayRow::Sample {
                    filtered_idx,
                    indented: false,
                });
            }
        }
    }

    fn sort_filtered(&mut self) {
        self.display_rows_dirty = true;
        let entries = &self.entries;
        let favorites = &self.favorites;
        let vocal_overrides = &self.vocal_overrides;
        let col = self.sort_col;
        let asc = self.sort_asc;

        self.filtered_samples.sort_by(|a, b| {
            let ea = &entries[a.index];
            let eb = &entries[b.index];
            let ord = match col {
                SortColumn::Favorite => {
                    let fa = favorites.contains(&ea.path_key);
                    let fb = favorites.contains(&eb.path_key);
                    fb.cmp(&fa)
                        .then_with(|| ea.file_name_lower.cmp(&eb.file_name_lower))
                }
                SortColumn::Path => ea.file_name_lower.cmp(&eb.file_name_lower),
                SortColumn::Bpm => {
                    let ba = ea.analysis.as_ref().and_then(|x| x.bpm).unwrap_or(-1.0);
                    let bb = eb.analysis.as_ref().and_then(|x| x.bpm).unwrap_or(-1.0);
                    ba.partial_cmp(&bb).unwrap_or(Ordering::Equal)
                }
                SortColumn::Note => {
                    let na = ea
                        .analysis
                        .as_ref()
                        .and_then(|x| x.note.as_ref())
                        .map(|n| n.name.as_str())
                        .unwrap_or("~");
                    let nb = eb
                        .analysis
                        .as_ref()
                        .and_then(|x| x.note.as_ref())
                        .map(|n| n.name.as_str())
                        .unwrap_or("~");
                    na.cmp(nb)
                }
                SortColumn::Length => {
                    let la = ea
                        .analysis
                        .as_ref()
                        .map(|x| x.duration)
                        .unwrap_or(Duration::ZERO);
                    let lb = eb
                        .analysis
                        .as_ref()
                        .map(|x| x.duration)
                        .unwrap_or(Duration::ZERO);
                    la.cmp(&lb)
                }
                SortColumn::Vocal => {
                    let va = entry_has_vocal(ea, vocal_overrides).unwrap_or(false);
                    let vb = entry_has_vocal(eb, vocal_overrides).unwrap_or(false);
                    vb.cmp(&va)
                        .then_with(|| ea.file_name_lower.cmp(&eb.file_name_lower))
                }
                SortColumn::Modified => ea.modified_ts.cmp(&eb.modified_ts),
            };
            if asc {
                ord
            } else {
                ord.reverse()
            }
        });
    }

    fn move_sample_to_folder(&mut self, src_path: &PathBuf, file_name: &str, dest_rel_folder: &str) {
        let Some(root) = &self.library_root else {
            return;
        };
        let dest_dir = if dest_rel_folder.is_empty() {
            root.clone()
        } else {
            root.join(dest_rel_folder.replace('/', "\\"))
        };
        if src_path.parent() == Some(dest_dir.as_path()) {
            return;
        }
        let dest_path = dest_dir.join(file_name);
        if dest_path.exists() {
            self.status_error = Some(format!("Cannot move: '{}' already exists in destination", file_name));
            return;
        }
        if self.player.current_path().is_some_and(|p| p == src_path.as_path()) {
            self.player.stop();
        }
        match std::fs::rename(src_path, &dest_path) {
            Ok(()) => {
                let old_key = src_path.to_string_lossy().into_owned();
                let new_key = dest_path.to_string_lossy().into_owned();
                if let Some(cached) = self.waveform_cache.remove(&old_key) {
                    self.waveform_cache.insert(new_key.clone(), cached);
                    self.cache_dirty = true;
                }
                if self.favorites.remove(&old_key) {
                    self.favorites.insert(new_key);
                    self.save_app_config();
                }
                let dest_label = if dest_rel_folder.is_empty() {
                    root.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Library")
                        .to_string()
                } else {
                    dest_rel_folder
                        .rsplit('/')
                        .next()
                        .unwrap_or(dest_rel_folder)
                        .to_string()
                };
                self.move_toast = Some((
                    format!("Moved '{}' -> '{}'", file_name, dest_label),
                    Instant::now(),
                ));
                self.undo_stack.push(MoveRecord {
                    from: src_path.clone(),
                    to: dest_path,
                    file_name: file_name.to_string(),
                    dest_folder_label: dest_label,
                });
                self.status_error = None;
                self.rescan_current_library();
            }
            Err(e) => {
                self.status_error = Some(format!("Failed to move file: {e}"));
            }
        }
    }

    fn undo_last_move(&mut self) {
        let Some(rec) = self.undo_stack.pop() else {
            return;
        };
        if rec.from.exists() {
            self.status_error = Some(format!("Cannot undo: '{}' already exists at original path", rec.file_name));
            return;
        }
        if self.player.current_path().is_some_and(|p| p == rec.to.as_path()) {
            self.player.stop();
        }
        match std::fs::rename(&rec.to, &rec.from) {
            Ok(()) => {
                let old_key = rec.to.to_string_lossy().into_owned();
                let new_key = rec.from.to_string_lossy().into_owned();
                if let Some(cached) = self.waveform_cache.remove(&old_key) {
                    self.waveform_cache.insert(new_key.clone(), cached);
                    self.cache_dirty = true;
                }
                if self.favorites.remove(&old_key) {
                    self.favorites.insert(new_key);
                    self.save_app_config();
                }
                self.move_toast = Some((
                    format!("Undid move of '{}' from '{}'", rec.file_name, rec.dest_folder_label),
                    Instant::now(),
                ));
                self.status_error = None;
                self.rescan_current_library();
            }
            Err(e) => {
                self.status_error = Some(format!("Failed to undo move: {e}"));
            }
        }
    }

    fn select_sample(&mut self, id: usize, force_play: bool) {
        self.selected_entry_id = Some(id);
        if let Some(entry) = self.entries.get(id) {
            if entry.analysis.is_none() && !entry.analysis_failed {
                self.scanner
                    .prioritize_sample(self.active_generation, id, entry.path.clone());
            }
            if force_play || self.auto_play {
                match self.player.play_file(&entry.path) {
                    Ok(()) => self.status_error = None,
                    Err(e) => self.status_error = Some(e),
                }
            }
        }
    }

    fn selected_entry(&self) -> Option<&SampleEntry> {
        self.selected_entry_id.and_then(|id| self.entries.get(id))
    }

    fn handle_zoom(&mut self, ctx: &egui::Context) {
        let mut zoom_delta: i32 = 0;
        let mut reset_zoom = false;
        ctx.input_mut(|i| {
            if i.modifiers.ctrl {
                if i.consume_key(egui::Modifiers::CTRL, egui::Key::Equals)
                    || i.consume_key(egui::Modifiers::CTRL, egui::Key::Plus)
                    || i.consume_key(
                        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                        egui::Key::Equals,
                    )
                {
                    zoom_delta += 1;
                }
                if i.consume_key(egui::Modifiers::CTRL, egui::Key::Minus) {
                    zoom_delta -= 1;
                }
                if i.consume_key(egui::Modifiers::CTRL, egui::Key::Num0) {
                    reset_zoom = true;
                }
                let scroll_y = i.raw_scroll_delta.y;
                if scroll_y.abs() > 0.0 {
                    if scroll_y > 0.0 {
                        zoom_delta += 1;
                    } else {
                        zoom_delta -= 1;
                    }
                    i.raw_scroll_delta = Vec2::ZERO;
                    i.smooth_scroll_delta = Vec2::ZERO;
                }
            }
        });
        if reset_zoom {
            if (self.ui_zoom - 1.0).abs() > 0.001 {
                self.ui_zoom = 1.0;
                ctx.set_zoom_factor(self.ui_zoom);
                self.save_app_config();
            }
        } else if zoom_delta != 0 {
            let next = ((self.ui_zoom + zoom_delta as f32 * 0.1) * 100.0).round() / 100.0;
            let clamped = next.clamp(0.6, 2.2);
            if (clamped - self.ui_zoom).abs() > 0.001 {
                self.ui_zoom = clamped;
                ctx.set_zoom_factor(self.ui_zoom);
                self.save_app_config();
            }
        }
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) -> bool {
        self.handle_zoom(ctx);
        let search_id = egui::Id::new(SEARCH_INPUT_ID);
        let search_focused = ctx.memory(|m| m.has_focus(search_id));
        let tab = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab)
        });
        if tab {
            if search_focused {
                // Pressing Tab while typing in search jumps straight into the sample results list
                self.active_pane = ActivePane::Samples;
            } else {
                self.active_pane = match self.active_pane {
                    ActivePane::Samples => ActivePane::Folders,
                    ActivePane::Folders => ActivePane::Samples,
                };
            }
            if self.active_pane == ActivePane::Samples {
                let selected_in_view = self
                    .selected_entry_id
                    .is_some_and(|id| self.filtered_samples.iter().any(|s| s.index == id));
                if !selected_in_view && !self.filtered_samples.is_empty() {
                    let first_id = self.filtered_samples[0].index;
                    self.select_sample(first_id, false);
                }
                self.scroll_to_selected = true;
            } else {
                if self.folder_filter.is_none() {
                    if let Some(tree) = &self.folder_tree {
                        let mut visible = Vec::new();
                        collect_visible_folders(tree, &self.expanded_folders, &mut visible);
                        if let Some((first_folder, _)) = visible.first() {
                            self.folder_filter = Some(first_folder.clone());
                            self.save_app_config();
                            self.recompute_filter();
                        }
                    }
                }
                self.scroll_to_folder = true;
            }
            return true;
        }

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Z)) {
            self.undo_last_move();
            return false;
        }

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::F)) {
            if self.folder_filter.is_some()
                || self.favorites_only
                || self.vocal_filter != VocalFilter::All
            {
                self.folder_filter = None;
                self.favorites_only = false;
                self.vocal_filter = VocalFilter::All;
                self.search_expanded_folders.clear();
                self.recompute_filter();
                self.save_app_config();
            }
            ctx.memory_mut(|m| m.request_focus(search_id));
            if !self.search_query.is_empty() {
                let mut state = egui::TextEdit::load_state(ctx, search_id).unwrap_or_default();
                let len = self.search_query.chars().count();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(len),
                )));
                state.store(ctx, search_id);
            }
            return false;
        }

        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.rescan_current_library();
            return false;
        }

        if search_focused {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                ctx.memory_mut(|m| m.surrender_focus(search_id));
            }
            return false;
        }

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::M)) {
            self.move_mode = !self.move_mode;
            return false;
        }
        if self.show_shortcuts
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.show_shortcuts = false;
        }
        if self.move_mode
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.move_mode = false;
            return false;
        }
        let (down, up, left, right, enter, space) = ctx.input_mut(|i| {
            let mut down = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::J)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::S);
            let mut up = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::K)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::W);
            let mut left = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::H)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::A);
            let mut right = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::L)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::D);
            let enter = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            let space = i.consume_key(egui::Modifiers::NONE, egui::Key::Space);

            // Fallback for IMEs that emit Event::Text without matching Key::J/K/H/L or W/A/S/D
            i.events.retain(|ev| {
                if let egui::Event::Text(t) = ev {
                    match t.as_str() {
                        "j" | "J" | "s" | "S" => {
                            down = true;
                            return false;
                        }
                        "k" | "K" | "w" | "W" => {
                            up = true;
                            return false;
                        }
                        "h" | "H" | "a" | "A" => {
                            left = true;
                            return false;
                        }
                        "l" | "L" | "d" | "D" => {
                            right = true;
                            return false;
                        }
                        _ => {}
                    }
                }
                true
            });

            (down, up, left, right, enter, space)
        });

        if space {
            if self.player.is_playing() || self.player.is_paused() {
                self.player.toggle_pause();
            } else if let Some(id) = self.selected_entry_id {
                self.select_sample(id, true);
            }
        }

        if self.active_pane == ActivePane::Folders {
            if let Some(tree) = &self.folder_tree {
                let mut visible = Vec::new();
                collect_visible_folders(tree, &self.expanded_folders, &mut visible);
                if !visible.is_empty() {
                    if down || up {
                        let cur_idx = self
                            .folder_filter
                            .as_deref()
                            .and_then(|f| visible.iter().position(|(p, _)| p == f));
                        let next_idx = match (cur_idx, down) {
                            (None, _) => 0,
                            (Some(p), true) => (p + 1).min(visible.len() - 1),
                            (Some(p), false) => p.saturating_sub(1),
                        };
                        self.folder_filter = Some(visible[next_idx].0.clone());
                        self.scroll_to_folder = true;
                        self.save_app_config();
                        self.recompute_filter();
                    } else if right || enter {
                        if let Some(cur) = self.folder_filter.clone() {
                            if visible.iter().any(|(p, has_kids)| p == &cur && *has_kids) {
                                self.expanded_folders.insert(cur.clone());
                                let id = egui::Id::new(("folder_node", &cur));
                                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, id, true);
                                st.set_open(true);
                                st.store(ctx);
                                self.save_app_config();
                            }
                        }
                    } else if left {
                        if let Some(cur) = self.folder_filter.clone() {
                            if self.expanded_folders.remove(&cur) {
                                let id = egui::Id::new(("folder_node", &cur));
                                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, id, false);
                                st.set_open(false);
                                st.store(ctx);
                                self.save_app_config();
                            } else if let Some((parent, _)) = cur.rsplit_once('/') {
                                self.folder_filter = Some(parent.to_string());
                                self.scroll_to_folder = true;
                                self.save_app_config();
                                self.recompute_filter();
                            }
                        }
                    }
                }
            }
            return false;
        }

        if left || right {
            if let Some(entry) = self.selected_entry().cloned() {
                let duration = entry
                    .analysis
                    .as_ref()
                    .map(|a| a.duration)
                    .unwrap_or(Duration::ZERO);
                let is_current = self
                    .player
                    .current_path()
                    .is_some_and(|p| p == entry.path);
                if !is_current {
                    let _ = self.player.play_file(&entry.path);
                }
                let cur = self.player.position();
                let step = Duration::from_secs(5);
                let target = if right {
                    let next = cur.saturating_add(step);
                    if !duration.is_zero() {
                        next.min(duration)
                    } else {
                        next
                    }
                } else {
                    cur.saturating_sub(step)
                };
                self.player.seek(target);
            }
        }

        if (down || up) && !self.filtered_samples.is_empty() {
            let current_pos = self
                .selected_entry_id
                .and_then(|id| self.filtered_samples.iter().position(|s| s.index == id));
            let next_pos = match (current_pos, down) {
                (None, _) => 0,
                (Some(p), true) => (p + 1).min(self.filtered_samples.len() - 1),
                (Some(p), false) => p.saturating_sub(1),
            };
            let next_id = self.filtered_samples[next_pos].index;
            self.scroll_to_selected = true;
            self.select_sample(next_id, false);
        }
        false
    }

    fn render_top_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_transport_and_waveform")
            .exact_height(152.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                // Transport bar
                ui.horizontal(|ui| {
                    let play_label = if self.player.is_playing() {
                        "⏸ Pause"
                    } else {
                        "▶ Play"
                    };
                    let (play_rect, play_resp) = ui.allocate_exact_size(
                        Vec2::new(68.0, 20.0),
                        egui::Sense::click(),
                    );
                    if ui.is_rect_visible(play_rect) {
                        let visuals = ui.style().interact(&play_resp);
                        ui.painter().rect(
                            play_rect,
                            visuals.rounding,
                            visuals.weak_bg_fill,
                            visuals.bg_stroke,
                        );
                        let galley = ui.painter().layout_no_wrap(
                            play_label.to_owned(),
                            egui::TextStyle::Button.resolve(ui.style()),
                            visuals.text_color(),
                        );
                        let text_pos = play_rect.center() - galley.size() * 0.5;
                        ui.painter().galley(text_pos, galley, visuals.text_color());
                    }
                    if play_resp.clicked() {
                        if self.player.is_playing() || self.player.is_paused() {
                            self.player.toggle_pause();
                        } else if let Some(id) = self.selected_entry_id {
                            self.select_sample(id, true);
                        }
                    }

                    ui.separator();
                    let cur_amp = self.player.volume();
                    let mut db = if cur_amp <= 0.001 {
                        -60.0_f32
                    } else {
                        (20.0 * cur_amp.log10()).clamp(-60.0, 0.0)
                    };
                    let (changed, stopped) = daw_horizontal_fader(ui, &mut db);
                    if changed {
                        let amp = if db <= -59.5 {
                            0.0
                        } else {
                            10.0_f32.powf(db / 20.0)
                        };
                        self.player.set_volume(amp);
                        self.save_app_config();
                    } else if stopped {
                        self.save_app_config();
                    }

                    ui.separator();
                    let mut looping = self.player.is_looping();
                    if ui.checkbox(&mut looping, "Loop").changed() {
                        self.player.set_looping(looping);
                        if looping {
                            self.auto_play_next = false;
                        }
                        self.save_app_config();
                    }
                    if ui
                        .checkbox(&mut self.auto_play_next, "Auto-Play Next")
                        .on_hover_text("Automatically play the next track when the current one finishes")
                        .changed()
                    {
                        if self.auto_play_next {
                            self.player.set_looping(false);
                        }
                        self.save_app_config();
                    }
                    if ui.checkbox(&mut self.auto_play, "Auto-Play").changed() {
                        self.save_app_config();
                    }
                    if ui
                        .checkbox(&mut self.auto_switch_resolve, "Focus Resolve on Drag")
                        .on_hover_text("Automatically bring DaVinci Resolve to the front when dragging a file (hold Ctrl + drag to move between folders)")
                        .changed()
                    {
                        self.save_app_config();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut trigger_check = false;
                        let mut trigger_download: Option<(String, String)> = None;
                        let mut open_url: Option<String> = None;

                        if ui
                            .button(RichText::new("GitHub").small().color(Color32::from_gray(175)))
                            .on_hover_text("Open sfxlib on GitHub (README, shortcuts & releases)")
                            .clicked()
                        {
                            open_url = Some("https://github.com/cutbypham/sfxlib".to_string());
                        }

                        match &self.update_status {
                            UpdateStatus::Available(info) => {
                                let btn = egui::Button::new(
                                    RichText::new(format!("Update v{}", info.version))
                                        .color(Color32::WHITE)
                                        .strong()
                                        .small(),
                                )
                                .fill(Color32::from_rgb(46, 138, 86));
                                let resp = ui.add(btn).on_hover_text(format!(
                                    "Download and install v{} from GitHub Releases",
                                    info.version
                                ));
                                if resp.clicked() {
                                    if let Some(url) = &info.setup_url {
                                        trigger_download =
                                            Some((url.clone(), info.version.clone()));
                                    } else {
                                        open_url = Some(info.html_url.clone());
                                    }
                                }
                            }
                            UpdateStatus::Downloading {
                                version,
                                downloaded,
                                total,
                            } => {
                                let label = match total {
                                    Some(t) if *t > 0 => format!(
                                        "Updating v{} ({:.0}/{:.0} MB)...",
                                        version,
                                        *downloaded as f64 / 1_048_576.0,
                                        *t as f64 / 1_048_576.0
                                    ),
                                    _ => format!(
                                        "Updating v{} ({:.0} MB)...",
                                        version,
                                        *downloaded as f64 / 1_048_576.0
                                    ),
                                };
                                ui.label(
                                    RichText::new(label)
                                        .small()
                                        .color(Color32::from_rgb(150, 230, 175)),
                                );
                            }
                            UpdateStatus::Checking => {
                                ui.label(
                                    RichText::new("Checking updates...")
                                        .small()
                                        .color(Color32::from_gray(145)),
                                );
                            }
                            UpdateStatus::UpToDate => {
                                if ui
                                    .button(
                                        RichText::new(format!("v{}", CURRENT_VERSION))
                                            .small()
                                            .color(Color32::from_gray(165)),
                                    )
                                    .on_hover_text("Up to date — click to check for updates")
                                    .clicked()
                                {
                                    trigger_check = true;
                                }
                            }
                            UpdateStatus::Error(err) => {
                                if ui
                                    .button(
                                        RichText::new("Check Updates")
                                            .small()
                                            .color(Color32::from_gray(165)),
                                    )
                                    .on_hover_text(err)
                                    .clicked()
                                {
                                    trigger_check = true;
                                }
                            }
                        }

                        if ui
                            .button(RichText::new("Shortcuts").small().color(Color32::from_gray(175)))
                            .on_hover_text("Show keyboard shortcuts & controls")
                            .clicked()
                        {
                            self.show_shortcuts = !self.show_shortcuts;
                        }

                        if trigger_check {
                            self.update_status = UpdateStatus::Checking;
                            check_for_updates(self.update_tx.clone(), ctx.clone());
                        } else if let Some((url, ver)) = trigger_download {
                            self.update_status = UpdateStatus::Downloading {
                                version: ver.clone(),
                                downloaded: 0,
                                total: None,
                            };
                            download_update(url, ver, self.update_tx.clone(), ctx.clone());
                        } else if let Some(url) = open_url {
                            ctx.open_url(egui::OpenUrl::new_tab(&url));
                        }
                    });
                });

                ui.add_space(4.0);
                self.render_waveform(ui);
            });
    }

    fn render_waveform(&mut self, ui: &mut egui::Ui) {
        let desired_size = Vec2::new(ui.available_width(), 108.0);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        // DaVinci Resolve green waveform canvas
        let bg_green = Color32::from_rgb(64, 126, 86);
        painter.rect_filled(rect, 3.0, bg_green);
        painter.rect_stroke(rect, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(38, 68, 48)));

        let mid_y = rect.center().y;
        let top_center_y = rect.top() + rect.height() * 0.25;
        let bot_center_y = rect.top() + rect.height() * 0.75;

        // Subtle zero-crossing lines for L and R channels
        let zero_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(25, 55, 36, 130));
        painter.line_segment(
            [Pos2::new(rect.left(), top_center_y), Pos2::new(rect.right(), top_center_y)],
            zero_stroke,
        );
        painter.line_segment(
            [Pos2::new(rect.left(), bot_center_y), Pos2::new(rect.right(), bot_center_y)],
            zero_stroke,
        );
        // Center channel divider
        painter.line_segment(
            [Pos2::new(rect.left(), mid_y), Pos2::new(rect.right(), mid_y)],
            Stroke::new(1.2_f32, Color32::from_rgb(36, 56, 42)),
        );

        let mut click_seek: Option<(PathBuf, Duration)> = None;
        let mut drag_action: Option<(usize, PathBuf, String, bool)> = None;

        if let Some(entry_id) = self.selected_entry_id {
            if let Some(entry) = self.entries.get(entry_id) {
                let duration = entry
                    .analysis
                    .as_ref()
                    .map(|a| a.duration)
                    .unwrap_or(Duration::ZERO);
                let is_current_playing = self
                    .player
                    .current_path()
                    .is_some_and(|p| p == entry.path);

                let progress = if is_current_playing && !duration.is_zero() {
                    let pos = self.player.position().as_secs_f32();
                    (pos / duration.as_secs_f32()).clamp(0.0, 1.0)
                } else {
                    0.0
                };

                if let Some(analysis) = &entry.analysis {
                    let peaks = &analysis.waveform;
                    if peaks.len() >= 2 {
                        let ch_half_h = (rect.height() * 0.22).max(1.0);
                        let w = rect.width();
                        let target_cols = (w.ceil() as usize).clamp(2, peaks.len());
                        let fill_color = Color32::from_rgb(218, 240, 224);
                        let played_fill = Color32::from_rgb(238, 250, 240);
                        let outline_stroke = Stroke::new(1.0_f32, Color32::from_rgb(42, 78, 56));

                        let cache_hit = self.cached_waveform_decimated.as_ref().is_some_and(
                            |(gen, id, cols, _)| {
                                *gen == self.active_generation
                                    && *id == entry_id
                                    && *cols == target_cols
                            },
                        );
                        if !cache_hit {
                            let step = peaks.len() as f32 / target_cols as f32;
                            let mut downsampled: Vec<(f32, f32)> = Vec::with_capacity(target_cols);
                            if target_cols == peaks.len() {
                                downsampled.extend(
                                    peaks
                                        .iter()
                                        .map(|&(mn, mx)| (dequantize_peak(mn), dequantize_peak(mx))),
                                );
                            } else {
                                for i in 0..target_cols {
                                    let start = ((i as f32) * step) as usize;
                                    let end = (((i + 1) as f32) * step).ceil() as usize;
                                    let end = end.min(peaks.len()).max(start + 1);
                                    let mut min_v = i8::MAX;
                                    let mut max_v = i8::MIN;
                                    for &(mn, mx) in &peaks[start..end] {
                                        if mn < min_v {
                                            min_v = mn;
                                        }
                                        if mx > max_v {
                                            max_v = mx;
                                        }
                                    }
                                    downsampled
                                        .push((dequantize_peak(min_v), dequantize_peak(max_v)));
                                }
                            }
                            self.cached_waveform_decimated = Some((
                                self.active_generation,
                                entry_id,
                                target_cols,
                                downsampled,
                            ));
                        }

                        if let Some((_, _, _, downsampled)) = &self.cached_waveform_decimated {
                            let count = downsampled.len();
                            for ch_center_y in [top_center_y, bot_center_y] {
                                let mut mesh = egui::Mesh::default();
                                let mut top_pts = Vec::with_capacity(count);
                                let mut bot_pts = Vec::with_capacity(count);

                                for (i, &(min_v, max_v)) in downsampled.iter().enumerate() {
                                    let t = i as f32 / (count - 1) as f32;
                                    let x = rect.left() + t * w;
                                    let y_top = ch_center_y - max_v * ch_half_h;
                                    let y_bot = (ch_center_y - min_v * ch_half_h).max(y_top + 0.8);
                                    let pt_top = Pos2::new(x, y_top);
                                    let pt_bot = Pos2::new(x, y_bot);
                                    top_pts.push(pt_top);
                                    bot_pts.push(pt_bot);

                                    let c = if is_current_playing && t <= progress {
                                        played_fill
                                    } else {
                                        fill_color
                                    };
                                    mesh.colored_vertex(pt_top, c);
                                    mesh.colored_vertex(pt_bot, c);
                                }

                                for i in 0..(count as u32 - 1) {
                                    let v = i * 2;
                                    mesh.add_triangle(v, v + 1, v + 2);
                                    mesh.add_triangle(v + 1, v + 3, v + 2);
                                }

                                painter.add(egui::Shape::mesh(mesh));
                                painter.add(egui::Shape::line(top_pts, outline_stroke));
                                painter.add(egui::Shape::line(bot_pts, outline_stroke));
                            }
                        }
                    }
                } else if entry.analysis_failed {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Could not decode waveform",
                        egui::FontId::proportional(13.0),
                        Color32::from_rgb(245, 190, 190),
                    );
                } else {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Analyzing waveform...",
                        egui::FontId::proportional(13.0),
                        Color32::from_rgb(220, 240, 226),
                    );
                }

                // DaVinci Resolve red playhead line
                if is_current_playing && (self.player.is_playing() || self.player.is_paused()) {
                    let px = rect.left() + progress * rect.width();
                    painter.line_segment(
                        [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
                        Stroke::new(3.0_f32, Color32::from_rgb(35, 35, 35)),
                    );
                    painter.line_segment(
                        [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
                        Stroke::new(1.6_f32, Color32::from_rgb(220, 52, 48)),
                    );
                }

                // Secondary hover playhead + timestamp when moving cursor over waveform
                if response.hovered() {
                    if let Some(hover_pos) = response.hover_pos() {
                        let hx = hover_pos.x.clamp(rect.left(), rect.right());
                        painter.line_segment(
                            [Pos2::new(hx, rect.top()), Pos2::new(hx, rect.bottom())],
                            Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 175)),
                        );
                        if !duration.is_zero() {
                            let frac = ((hx - rect.left()) / rect.width()).clamp(0.0, 1.0);
                            let hover_time = Duration::from_secs_f32(duration.as_secs_f32() * frac);
                            let time_str = format_duration(hover_time);
                            let galley = painter.layout_no_wrap(
                                time_str,
                                egui::FontId::monospace(10.5),
                                Color32::WHITE,
                            );
                            let pill_w = galley.size().x + 8.0;
                            let pill_h = galley.size().y + 4.0;
                            let tx = (hx + 6.0).min(rect.right() - pill_w - 4.0);
                            let pill_rect = egui::Rect::from_min_size(
                                Pos2::new(tx, rect.top() + 4.0),
                                Vec2::new(pill_w, pill_h),
                            );
                            painter.rect_filled(
                                pill_rect,
                                2.5,
                                Color32::from_rgba_unmultiplied(16, 24, 18, 210),
                            );
                            painter.galley(
                                Pos2::new(tx + 4.0, rect.top() + 6.0),
                                galley,
                                Color32::WHITE,
                            );
                        }
                    }
                }

                // Click to seek (and restart playback if stopped/finished)
                if response.clicked() && !duration.is_zero() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                        let target = Duration::from_secs_f32(duration.as_secs_f32() * frac);
                        let active_on_this = is_current_playing
                            && (self.player.is_playing() || self.player.is_paused());
                        if !active_on_this {
                            click_seek = Some((entry.path.clone(), target));
                        } else {
                            self.player.seek(target);
                        }
                    }
                }

                // Drag waveform to drag-and-drop the selected track
                if response.drag_started() {
                    let ctrl_held = ui.input(|i| i.modifiers.ctrl);
                    drag_action = Some((
                        entry.id,
                        entry.path.clone(),
                        entry.file_name.clone(),
                        self.move_mode || ctrl_held,
                    ));
                }
            }
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Open a sound library folder and select a sample to preview its waveform",
                egui::FontId::proportional(13.0),
                Color32::from_rgb(215, 235, 220),
            );
        }

        if let Some((path, target)) = click_seek {
            let _ = self.player.play_file(&path);
            self.player.seek(target);
        }
        if let Some((id, path, file_name, is_internal)) = drag_action {
            self.player.stop();
            if is_internal {
                self.internal_drag = Some((id, path, file_name));
            } else if let Err(e) = start_file_drag(&path, self.auto_switch_resolve) {
                self.status_error = Some(e);
            }
        }
    }

    fn render_sidebar(&mut self, ctx: &egui::Context) {
        let panel_resp = egui::SidePanel::left("folders_sidebar")
            .default_width(250.0)
            .min_width(180.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("LIBRARIES").strong().size(12.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("+ Add")
                            .on_hover_text("Add a sound library folder")
                            .clicked()
                        {
                            self.add_library_dialog();
                        }
                    });
                });
                ui.separator();

                let mut clear_folder_filter = false;
                let mut switch_library: Option<PathBuf> = None;
                let mut remove_library_path: Option<PathBuf> = None;
                let mut rescan_active = false;

                if self.libraries.is_empty() {
                    ui.label(
                        RichText::new("No libraries added")
                            .small()
                            .color(Color32::from_gray(140)),
                    );
                } else {
                    for lib_path in &self.libraries {
                        let is_active = self.library_root.as_ref() == Some(lib_path);
                        let exists = lib_path.is_dir();
                        let lib_name = lib_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Library");
                        let label_text = if exists {
                            format!("🎵 {}", lib_name)
                        } else {
                            format!("🎵 {} (missing)", lib_name)
                        };

                        ui.horizontal(|ui| {
                            let selected = is_active;
                            let remove_btn_w = 20.0_f32;
                            let spacing_x = ui.spacing().item_spacing.x;
                            let row_w = (ui.available_width() - remove_btn_w - spacing_x).max(60.0);
                            let (row_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(row_w, 22.0),
                                egui::Sense::click(),
                            );

                            if ui.is_rect_visible(row_rect) {
                                let bg = if selected {
                                    Some(ui.visuals().selection.bg_fill)
                                } else if resp.hovered() {
                                    Some(ui.visuals().widgets.hovered.bg_fill)
                                } else {
                                    None
                                };
                                if let Some(fill) = bg {
                                    ui.painter().rect_filled(row_rect, 3.0, fill);
                                }

                                let sample_count = if is_active {
                                    Some(self.entries.len())
                                } else {
                                    self.library_counts.get(lib_path).copied()
                                };
                                let count_text = sample_count.map(|c| format!("{c} samples"));
                                let count_galley = count_text.as_deref().map(|t| {
                                    ui.painter().layout_no_wrap(
                                        t.to_string(),
                                        egui::FontId::proportional(11.0),
                                        if selected {
                                            Color32::from_gray(225)
                                        } else {
                                            Color32::from_gray(150)
                                        },
                                    )
                                });
                                let count_w = count_galley
                                    .as_ref()
                                    .map(|g| g.size().x + 8.0)
                                    .unwrap_or(0.0);

                                let text_color = if !exists {
                                    Color32::from_gray(130)
                                } else if selected {
                                    Color32::WHITE
                                } else {
                                    ui.visuals().text_color()
                                };
                                let label_max_w = (row_rect.width() - 12.0 - count_w).max(20.0);
                                let label_galley = ui.painter().layout(
                                    label_text.clone(),
                                    egui::FontId::proportional(13.0),
                                    text_color,
                                    label_max_w,
                                );
                                let text_clip = row_rect.shrink2(Vec2::new(6.0, 0.0));
                                let painter = ui.painter().with_clip_rect(text_clip);
                                let label_pos = egui::pos2(
                                    row_rect.left() + 6.0,
                                    row_rect.center().y - label_galley.size().y * 0.5,
                                );
                                painter.galley(label_pos, label_galley, text_color);

                                if let Some(cg) = count_galley {
                                    let c_pos = egui::pos2(
                                        row_rect.right() - 6.0 - cg.size().x,
                                        row_rect.center().y - cg.size().y * 0.5,
                                    );
                                    painter.galley(c_pos, cg, Color32::from_gray(150));
                                }
                            }

                            let resp = resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if exists {
                                    lib_path.display().to_string()
                                } else {
                                    format!("Missing folder: {}", lib_path.display())
                                });
                            if resp.clicked() {
                                if is_active {
                                    clear_folder_filter = true;
                                } else if exists {
                                    switch_library = Some(lib_path.clone());
                                }
                            }
                            resp.context_menu(|ui| {
                                if is_active && ui.button("Rescan Library").clicked() {
                                    rescan_active = true;
                                    ui.close_menu();
                                }
                                if ui.button("Remove Library").clicked() {
                                    remove_library_path = Some(lib_path.clone());
                                    ui.close_menu();
                                }
                            });

                            let (rect, remove_resp) = ui.allocate_exact_size(
                                Vec2::splat(remove_btn_w),
                                egui::Sense::click(),
                            );
                            let anim_id = ui.make_persistent_id(("remove_lib_anim", lib_path));
                            let hover_t = ui.ctx().animate_bool_with_time(
                                anim_id,
                                remove_resp.hovered(),
                                0.14,
                            );
                            if ui.is_rect_visible(rect) {
                                let bg_alpha = (hover_t * 235.0).round() as u8;
                                let bg_color = if remove_resp.is_pointer_button_down_on() {
                                    Color32::from_rgb(160, 38, 38)
                                } else {
                                    Color32::from_rgba_unmultiplied(200, 52, 52, bg_alpha)
                                };
                                ui.painter().rect_filled(rect, 4.0, bg_color);

                                let icon_gray = (165.0 + hover_t * 90.0).round() as u8;
                                let icon_color = Color32::from_rgb(
                                    icon_gray,
                                    (165.0 + hover_t * 75.0).round() as u8,
                                    (165.0 + hover_t * 75.0).round() as u8,
                                );
                                let c = rect.center();
                                let r = 4.2 + hover_t * 0.7;
                                let stroke = Stroke::new(1.6_f32, icon_color);
                                ui.painter().line_segment(
                                    [c + Vec2::new(-r, -r), c + Vec2::new(r, r)],
                                    stroke,
                                );
                                ui.painter().line_segment(
                                    [c + Vec2::new(-r, r), c + Vec2::new(r, -r)],
                                    stroke,
                                );
                            }
                            if remove_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Remove library from list (does not delete files)")
                                .clicked()
                            {
                                remove_library_path = Some(lib_path.clone());
                            }
                        });
                    }
                }

                if let Some(path) = remove_library_path {
                    self.remove_library(&path);
                } else if let Some(path) = switch_library {
                    self.load_library(path, true);
                } else if rescan_active {
                    self.rescan_current_library();
                } else if clear_folder_filter {
                    self.folder_filter = None;
                    self.save_app_config();
                    self.recompute_filter();
                }

                ui.add_space(8.0);
                ui.label(RichText::new("FOLDERS").strong().size(12.0));
                ui.separator();

                let mut clicked_folder: Option<String> = None;
                let mut drop_target_folder: Option<String> = None;
                let mut expanded_changed = false;
                let current_filter = self.folder_filter.clone();
                let is_dragging_sample = self.internal_drag.is_some();

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(tree) = &self.folder_tree {
                            for child in tree.sorted_children() {
                                render_folder_node(
                                    ui,
                                    child,
                                    current_filter.as_deref(),
                                    &mut self.expanded_folders,
                                    &mut expanded_changed,
                                    &mut clicked_folder,
                                    &mut self.scroll_to_folder,
                                    is_dragging_sample,
                                    &mut drop_target_folder,
                                );
                            }
                        }
                    });

                if let Some(target_folder) = drop_target_folder {
                    if let Some((_, src_path, file_name)) = self.internal_drag.take() {
                        self.move_sample_to_folder(&src_path, &file_name, &target_folder);
                    }
                } else if let Some(folder) = clicked_folder {
                    self.active_pane = ActivePane::Folders;
                    self.folder_filter = Some(folder);
                    self.save_app_config();
                    self.recompute_filter();
                } else if expanded_changed {
                    self.save_app_config();
                }
            });
        if self.active_pane == ActivePane::Folders {
            draw_active_pane_border(ctx, panel_resp.response.layer_id, panel_resp.response.rect);
        }
    }

    fn render_bottom_panel(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(24.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some(err) = &self.status_error {
                        ui.label(RichText::new(err).color(Color32::from_rgb(240, 100, 100)).small());
                    } else if !self.entries.is_empty() && self.analyzed_count < self.entries.len() {
                        ui.label(
                            RichText::new(format!(
                                "Analyzing library: {} / {}",
                                self.analyzed_count,
                                self.entries.len()
                            ))
                            .small()
                            .color(Color32::from_gray(180)),
                        );
                    } else if !self.entries.is_empty()
                        && self.vocal_analyzed_count < self.entries.len()
                    {
                        ui.label(
                            RichText::new(format!(
                                "Analyzing Vocal/Inst: {} / {}",
                                self.vocal_analyzed_count,
                                self.entries.len()
                            ))
                            .small()
                            .color(Color32::from_rgb(185, 165, 235)),
                        );
                    } else {
                        ui.label(RichText::new("Ready").small().color(Color32::from_gray(160)));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "Showing {} of {} available samples",
                                self.filtered_samples.len(),
                                self.entries.len()
                            ))
                            .small()
                            .color(Color32::from_gray(170)),
                        );
                    });
                });
            });
    }

    fn render_main_panel(&mut self, ctx: &egui::Context) {
        let panel_resp = egui::CentralPanel::default().show(ctx, |ui| {
            // Fuzzy search bar
            ui.horizontal(|ui| {
                ui.label("🔍");
                let search_resp = ui.add_sized(
                    [ui.available_width() - 28.0, 24.0],
                    egui::TextEdit::singleline(&mut self.search_query)
                        .id(egui::Id::new(SEARCH_INPUT_ID))
                        .hint_text("Fuzzy search by name, folder, BPM, or note..."),
                );
                if search_resp.changed() {
                    self.user_sorted = false;
                    self.search_expanded_folders.clear();
                    self.recompute_filter();
                }
                if ui.button("x").clicked() && !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.user_sorted = false;
                    self.search_expanded_folders.clear();
                    self.recompute_filter();
                }
            });

            ui.add_space(4.0);

            // Sononym-style green filter summary bar
            let bar_rect = ui.available_rect_before_wrap();
            let bar_height = 24.0;
            let (rect, _) = ui.allocate_exact_size(
                Vec2::new(bar_rect.width(), bar_height),
                Sense::hover(),
            );
            ui.painter()
                .rect_filled(rect, 2.0, Color32::from_rgb(56, 98, 56));

            let mut clear_folder = false;
            let mut toggle_fav_filter = false;
            let mut next_vocal_filter: Option<VocalFilter> = None;
            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(8.0, 2.0))),
                |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Showing {} samples",
                            self.filtered_samples.len()
                        ))
                        .color(Color32::WHITE)
                        .small(),
                    );
                    if let Some(folder) = &self.folder_filter {
                        ui.label(
                            RichText::new(format!("in folder '.../{}'", folder))
                                .color(Color32::from_rgb(220, 245, 220))
                                .small(),
                        );
                        if ui.small_button("Remove All Filters").clicked() {
                            clear_folder = true;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let fav_label = if self.favorites_only {
                            "Favorites Only"
                        } else {
                            "Favorites"
                        };
                        if ui.selectable_label(self.favorites_only, fav_label).clicked() {
                            toggle_fav_filter = true;
                        }
                        let (vocal_lbl, vocal_active) = match self.vocal_filter {
                            VocalFilter::All => ("Vocal / Inst", false),
                            VocalFilter::VocalOnly => ("Vocal Only", true),
                            VocalFilter::InstrumentalOnly => ("Inst Only", true),
                        };
                        if ui.selectable_label(vocal_active, vocal_lbl).clicked() {
                            next_vocal_filter = Some(match self.vocal_filter {
                                VocalFilter::All => VocalFilter::VocalOnly,
                                VocalFilter::VocalOnly => VocalFilter::InstrumentalOnly,
                                VocalFilter::InstrumentalOnly => VocalFilter::All,
                            });
                        }
                    });
                });
            });

            if clear_folder {
                self.folder_filter = None;
                self.save_app_config();
                self.recompute_filter();
            } else if toggle_fav_filter {
                self.favorites_only = !self.favorites_only;
                self.recompute_filter();
            } else if let Some(vf) = next_vocal_filter {
                self.vocal_filter = vf;
                self.recompute_filter();
            }

            ui.add_space(4.0);

            // Sample table
            let mut sort_clicked: Option<SortColumn> = None;
            let mut new_path_col_width: Option<f32> = None;
            let mut row_clicked: Option<usize> = None;
            let mut wave_seek_clicked: Option<(usize, f32)> = None;
            let mut drag_started_sample: Option<(usize, PathBuf, String)> = None;
            let mut fav_toggled_path: Option<String> = None;
            let mut vocal_toggled: Option<(String, bool)> = None;
            let mut search_folder_toggled: Option<String> = None;
            let is_searching = !self.search_query.trim().is_empty();
            self.ensure_display_rows();

            let table_scroll = egui::ScrollArea::horizontal().auto_shrink([false, false]);
            table_scroll.show(ui, |ui| {
                let path_col = Column::initial(self.path_col_width).at_least(220.0);
                let mut table = TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .sense(Sense::click_and_drag())
                    .column(path_col)
                    .column(Column::exact(32.0))
                    .column(Column::initial(70.0).at_least(60.0))
                    .column(Column::initial(78.0).at_least(60.0))
                    .column(Column::initial(72.0).at_least(55.0))
                    .column(Column::initial(92.0).at_least(75.0))
                    .column(Column::initial(140.0).at_least(100.0));

                if self.scroll_to_selected {
                    if let Some(sel_id) = self.selected_entry_id {
                        if let Some(row_pos) = self.display_rows.iter().position(|r| {
                            matches!(
                                r,
                                DisplayRow::Sample { filtered_idx, .. }
                                    if self.filtered_samples[*filtered_idx].index == sel_id
                            )
                        }) {
                            table = table.scroll_to_row(row_pos, Some(egui::Align::Center));
                        }
                    }
                    self.scroll_to_selected = false;
                }

                table
                    .header(24.0, |mut header| {
                        header.col(|ui| {
                            if header_cell(
                                ui,
                                "Path",
                                !is_searching && self.sort_col == SortColumn::Path,
                                self.sort_asc,
                            ) && !is_searching
                            {
                                sort_clicked = Some(SortColumn::Path);
                            }
                            let w = ui.max_rect().width();
                            if (w - self.path_col_width).abs() > 1.0
                                && w >= 220.0
                                && !ctx.input(|i| i.pointer.primary_down())
                            {
                                new_path_col_width = Some(w);
                            }
                        });
                        header.col(|ui| {
                            if star_header_cell(ui, self.sort_col == SortColumn::Favorite, self.sort_asc) {
                                sort_clicked = Some(SortColumn::Favorite);
                            }
                        });
                        header.col(|ui| {
                            if header_cell(ui, "Type", self.sort_col == SortColumn::Vocal, self.sort_asc) {
                                sort_clicked = Some(SortColumn::Vocal);
                            }
                        });
                        header.col(|ui| {
                            if header_cell(ui, "Note", self.sort_col == SortColumn::Note, self.sort_asc) {
                                sort_clicked = Some(SortColumn::Note);
                            }
                        });
                        header.col(|ui| {
                            if header_cell(ui, "BPM", self.sort_col == SortColumn::Bpm, self.sort_asc) {
                                sort_clicked = Some(SortColumn::Bpm);
                            }
                        });
                        header.col(|ui| {
                            if header_cell(ui, "Length", self.sort_col == SortColumn::Length, self.sort_asc) {
                                sort_clicked = Some(SortColumn::Length);
                            }
                        });
                        header.col(|ui| {
                            if header_cell(
                                ui,
                                "Date Modified",
                                self.sort_col == SortColumn::Modified,
                                self.sort_asc,
                            ) {
                                sort_clicked = Some(SortColumn::Modified);
                            }
                        });
                    })
                    .body(|body| {
                        body.rows(22.0, self.display_rows.len(), |mut row| {
                            match &self.display_rows[row.index()] {
                                DisplayRow::FolderGroup {
                                    folder_rel,
                                    folder_display,
                                    count,
                                    matched_indices,
                                } => {
                                    let expanded = self.search_expanded_folders.contains(folder_rel);
                                    let prefix = if expanded { "v 📁 " } else { "> 📁 " };
                                    let prefix_chars = prefix.chars().count() as u32;
                                    let shifted: Vec<u32> =
                                        matched_indices.iter().map(|&i| i + prefix_chars).collect();
                                    let full_text = format!("{}{}  ({})", prefix, folder_display, count);
                                    let job = build_highlighted_path_job(&full_text, &shifted);

                                    row.col(|ui| {
                                        let resp = ui.add(
                                            egui::Label::new(job)
                                                .selectable(false)
                                                .wrap_mode(egui::TextWrapMode::Extend)
                                                .sense(Sense::click()),
                                        );
                                        if resp.clicked() {
                                            search_folder_toggled = Some(folder_rel.clone());
                                        }
                                    });
                                    row.col(|_ui| {});
                                    row.col(|_ui| {});
                                    row.col(|_ui| {});
                                    row.col(|_ui| {});
                                    row.col(|_ui| {});
                                    row.col(|_ui| {});

                                    if row.response().clicked() {
                                        search_folder_toggled = Some(folder_rel.clone());
                                    }
                                }
                                DisplayRow::Sample {
                                    filtered_idx,
                                    indented,
                                } => {
                                    let filtered = &self.filtered_samples[*filtered_idx];
                                    let entry = &self.entries[filtered.index];
                                    let is_selected = self.selected_entry_id == Some(entry.id);
                                    let is_fav = self.favorites.contains(&entry.path_key);
                                    let vocal_state = entry_has_vocal(entry, &self.vocal_overrides);

                                    row.set_selected(is_selected);

                                    row.col(|ui| {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if let Some(a) = &entry.analysis {
                                                    if !a.mini_waveform.is_empty() {
                                                        let is_playing_this = self
                                                            .player
                                                            .current_path()
                                                            .is_some_and(|p| p == entry.path)
                                                            && (self.player.is_playing()
                                                                || self.player.is_paused());
                                                        let progress = if is_playing_this
                                                            && !a.duration.is_zero()
                                                        {
                                                            Some(
                                                                (self.player.position().as_secs_f32()
                                                                    / a.duration.as_secs_f32())
                                                                .clamp(0.0, 1.0),
                                                            )
                                                        } else {
                                                            None
                                                        };
                                                        if let Some(frac) = draw_mini_waveform_cell(
                                                            ui,
                                                            186.0,
                                                            &a.mini_waveform,
                                                            progress,
                                                        ) {
                                                            wave_seek_clicked =
                                                                Some((entry.id, frac));
                                                        }
                                                    }
                                                }

                                                ui.with_layout(
                                                    egui::Layout::left_to_right(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let widget = if is_searching && !*indented {
                                                            let job = build_highlighted_path_job(
                                                                &entry.display_path,
                                                                &filtered.matched_indices,
                                                            );
                                                            egui::Label::new(job)
                                                                .selectable(false)
                                                                .truncate()
                                                                .sense(Sense::click_and_drag())
                                                        } else if *indented {
                                                            egui::Label::new(format!(
                                                                "    {}",
                                                                entry.file_name
                                                            ))
                                                            .selectable(false)
                                                            .truncate()
                                                            .sense(Sense::click_and_drag())
                                                        } else {
                                                            egui::Label::new(&entry.file_name)
                                                                .selectable(false)
                                                                .truncate()
                                                                .sense(Sense::click_and_drag())
                                                        };
                                                        let label_resp = ui.add(widget);
                                                        if label_resp.hovered() {
                                                            label_resp.clone().on_hover_text(format!(
                                                                "{}\n(Drag: import to Resolve | Ctrl+Drag: move to folder)",
                                                                entry.display_path
                                                            ));
                                                        }
                                                        if label_resp.clicked() {
                                                            row_clicked = Some(entry.id);
                                                        }
                                                        if label_resp.drag_started() {
                                                            drag_started_sample = Some((
                                                                entry.id,
                                                                entry.path.clone(),
                                                                entry.file_name.clone(),
                                                            ));
                                                        }
                                                    },
                                                );
                                            },
                                        );
                                    });
                                    row.col(|ui| {
                                        if star_cell_button(ui, is_fav) {
                                            fav_toggled_path = Some(entry.path_key.clone());
                                        }
                                    });
                                    row.col(|ui| {
                                        if let Some(is_vocal) = vocal_state {
                                            if vocal_badge_cell(ui, is_vocal) {
                                                vocal_toggled =
                                                    Some((entry.path_key.clone(), is_vocal));
                                            }
                                        } else {
                                            ui.label("...");
                                        }
                                    });
                                    row.col(|ui| {
                                        match &entry.analysis {
                                            Some(a) => {
                                                if let Some(note) = &a.note {
                                                    ui.label(note.format_display());
                                                } else {
                                                    ui.label("-");
                                                }
                                            }
                                            None if entry.analysis_failed => {
                                                ui.label("-");
                                            }
                                            None => {
                                                ui.label("...");
                                            }
                                        }
                                    });
                                    row.col(|ui| {
                                        match &entry.analysis {
                                            Some(a) => {
                                                if let Some(b) = a.bpm {
                                                    ui.label(format!("{:.2}", b));
                                                } else {
                                                    ui.label("-");
                                                }
                                            }
                                            None if entry.analysis_failed => {
                                                ui.label("-");
                                            }
                                            None => {
                                                ui.label("...");
                                            }
                                        }
                                    });
                                    row.col(|ui| {
                                        match &entry.analysis {
                                            Some(a) => {
                                                ui.label(format_duration(a.duration));
                                            }
                                            None if entry.analysis_failed => {
                                                ui.label("-");
                                            }
                                            None => {
                                                ui.label("...");
                                            }
                                        }
                                    });
                                    row.col(|ui| {
                                        ui.label(format_modified_ts(entry.modified_ts));
                                    });

                                    let resp = row.response();
                                    if resp.clicked() {
                                        row_clicked = Some(entry.id);
                                    }
                                    if resp.drag_started() && drag_started_sample.is_none() {
                                        drag_started_sample = Some((
                                            entry.id,
                                            entry.path.clone(),
                                            entry.file_name.clone(),
                                        ));
                                    }
                                }
                            }
                        });
                    });
            });

            if let Some(w) = new_path_col_width {
                self.path_col_width = w;
                self.save_app_config();
            }

            if let Some(folder_rel) = search_folder_toggled {
                if !self.search_expanded_folders.remove(&folder_rel) {
                    self.search_expanded_folders.insert(folder_rel);
                }
                self.display_rows_dirty = true;
            } else if let Some(col) = sort_clicked {
                if self.sort_col == col {
                    self.sort_asc = !self.sort_asc;
                } else {
                    self.sort_col = col;
                    self.sort_asc = true;
                }
                self.user_sorted = true;
                self.sort_filtered();
                self.save_app_config();
            }

            if let Some(key) = fav_toggled_path {
                self.toggle_favorite(key);
            } else if let Some((key, cur)) = vocal_toggled {
                self.toggle_vocal_override(key, cur);
            } else if let Some(sample) = drag_started_sample {
                self.player.stop();
                let ctrl_held = ctx.input(|i| i.modifiers.ctrl);
                if self.move_mode || ctrl_held {
                    self.internal_drag = Some(sample);
                } else if let Err(e) = start_file_drag(&sample.1, self.auto_switch_resolve) {
                    self.status_error = Some(e);
                }
            } else if let Some((id, frac)) = wave_seek_clicked {
                self.active_pane = ActivePane::Samples;
                if let Some(entry) = self.entries.get(id) {
                    let path = entry.path.clone();
                    let duration = entry
                        .analysis
                        .as_ref()
                        .map(|a| a.duration)
                        .unwrap_or(Duration::ZERO);
                    let already_active = self.player.current_path().is_some_and(|p| p == path)
                        && (self.player.is_playing() || self.player.is_paused());
                    self.selected_entry_id = Some(id);
                    if !already_active {
                        let _ = self.player.play_file(&path);
                    }
                    if !duration.is_zero() {
                        let target = Duration::from_secs_f32(duration.as_secs_f32() * frac);
                        self.player.seek(target);
                    }
                }
            } else if let Some(id) = row_clicked {
                self.active_pane = ActivePane::Samples;
                self.select_sample(id, false);
            }

            // Show Vim-like Move Mode / Ctrl-held indicator badge
            let ctrl_held = ctx.input(|i| i.modifiers.ctrl);
            if self.move_mode || ctrl_held {
                let badge_text = if self.move_mode {
                    "-- MOVE MODE --  Drag track to a folder (press M or Esc to exit)"
                } else {
                    "Move Track Mode Enabled (Ctrl)  -  Drag track to a folder"
                };
                let banner_y = if self.move_toast.is_some() { -78.0 } else { -34.0 };
                egui::Area::new(egui::Id::new("move_mode_banner"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, banner_y))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style())
                            .fill(Color32::from_rgb(38, 78, 52))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(100, 225, 135)))
                            .inner_margin(egui::Margin::symmetric(12.0, 6.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(badge_text)
                                        .color(Color32::from_rgb(230, 250, 235))
                                        .strong()
                                        .small(),
                                );
                            });
                    });
            }

            // Show floating undo toast/message box after moving a file (auto-hide after 5s)
            if let Some((msg, shown_at)) = self.move_toast.clone() {
                if shown_at.elapsed() >= Duration::from_secs(5) {
                    self.move_toast = None;
                } else {
                    let mut do_undo = false;
                    let mut dismiss = false;
                    egui::Area::new(egui::Id::new("move_undo_toast"))
                        .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -34.0))
                        .show(ctx, |ui| {
                            egui::Frame::popup(ui.style())
                                .fill(Color32::from_rgb(37, 37, 41))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(220, 82, 68)))
                                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&msg).color(Color32::WHITE).small());
                                        if !self.undo_stack.is_empty()
                                            && ui.button("Undo (Ctrl+Z)").clicked()
                                        {
                                            do_undo = true;
                                        }
                                        if ui.small_button("x").clicked() {
                                            dismiss = true;
                                        }
                                    });
                                });
                        });
                    if do_undo {
                        self.undo_last_move();
                    } else if dismiss {
                        self.move_toast = None;
                    }
                }
            }
        });
        if self.active_pane == ActivePane::Samples {
            draw_active_pane_border(ctx, panel_resp.response.layer_id, panel_resp.response.rect);
        }
    }
}

fn draw_active_pane_border(ctx: &egui::Context, layer_id: egui::LayerId, rect: egui::Rect) {
    let painter = ctx.layer_painter(layer_id);
    let border_rect = rect.shrink(1.0);
    // Subtle outer glow + crisp 0.5x red edge/corner border
    painter.rect_stroke(
        border_rect,
        4.0,
        Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(235, 62, 54, 48)),
    );
    painter.rect_stroke(
        border_rect,
        4.0,
        Stroke::new(0.75_f32, Color32::from_rgb(235, 62, 54)),
    );
}

impl eframe::App for SoundBrowserApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.player.poll_device_change();
        if self.auto_play_next && !self.player.is_looping() && self.player.is_finished() {
            let current_pos = self.player.current_path().and_then(|cur_path| {
                self.filtered_samples
                    .iter()
                    .position(|s| self.entries[s.index].path == cur_path)
            });
            if let Some(pos) = current_pos {
                if pos + 1 < self.filtered_samples.len() {
                    let next_id = self.filtered_samples[pos + 1].index;
                    self.scroll_to_selected = true;
                    self.select_sample(next_id, true);
                } else {
                    self.player.stop();
                }
            } else {
                self.player.stop();
            }
        }
        self.poll_watcher();
        self.poll_updater(ctx);
        let updated = self.poll_scanner();
        let tab_pressed = self.handle_keyboard(ctx);

        self.render_top_panel(ctx);
        self.render_sidebar(ctx);
        self.render_bottom_panel(ctx);
        self.render_main_panel(ctx);

        // Handle active Ctrl+Drag internal folder move
        if let Some((_, _, name)) = self.internal_drag.clone() {
            let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
            let still_down = ctx.input(|i| i.pointer.primary_down());
            match pointer_pos {
                Some(pos) if still_down => {
                    ctx.request_repaint();
                    egui::Area::new(egui::Id::new("drag_ghost"))
                        .fixed_pos(pos + Vec2::new(14.0, 14.0))
                        .interactable(false)
                        .show(ctx, |ui| {
                            egui::Frame::popup(ui.style())
                                .fill(Color32::from_rgb(56, 78, 102))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(220, 82, 68)))
                                .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("Move '{}'", name))
                                            .color(Color32::WHITE)
                                            .small(),
                                    );
                                });
                        });
                }
                _ => {
                    self.internal_drag = None;
                }
            }
        }

        if self.show_no_library_popup && self.libraries.is_empty() {
            let mut open = true;
            let mut add_clicked = false;
            let mut dismiss_clicked = false;
            egui::Window::new("No Sound Library")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label("You don't have any sound libraries added yet.");
                    ui.label(
                        RichText::new("Add a folder containing audio files to start browsing.")
                            .small()
                            .color(Color32::from_gray(170)),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("📂 Add Sound Library...").clicked() {
                            add_clicked = true;
                        }
                        if ui.button("Later").clicked() {
                            dismiss_clicked = true;
                        }
                    });
                    ui.add_space(2.0);
                });
            if add_clicked {
                self.add_library_dialog();
            } else if !open || dismiss_clicked {
                self.show_no_library_popup = false;
            }
        }

        if self.show_shortcuts {
            let mut open = self.show_shortcuts;
            egui::Window::new("Keyboard Shortcuts")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                        .show(ui, |ui| {
                            egui::Grid::new("shortcuts_grid")
                                .num_columns(2)
                                .spacing([18.0, 6.0])
                                .striped(true)
                                .show(ui, |ui| {
                                    let rows = [
                                        ("Tab / Shift+Tab", "Switch focus between FOLDERS and Path list"),
                                        ("Up / Down, K / J, W / S", "Navigate tracks or folders"),
                                        ("Left / Right, H / L, A / D", "Seek ±5s (Path) or collapse/expand (FOLDERS)"),
                                        ("Space", "Play / Pause"),
                                        ("Enter", "Play selected track or toggle folder"),
                                        ("Ctrl+F", "Focus global fuzzy search (clears filters)"),
                                        ("M / Esc", "Toggle / exit Move Mode"),
                                        ("Ctrl + Drag", "Drag track to a folder to move it"),
                                        ("Ctrl+Z", "Undo last folder move"),
                                        ("Ctrl + Scroll / = / - / 0", "Zoom UI in / out / reset"),
                                        ("F5", "Refresh library"),
                                    ];
                                    for (key, desc) in rows {
                                        ui.label(
                                            RichText::new(key)
                                                .strong()
                                                .monospace()
                                                .color(Color32::from_rgb(130, 225, 165)),
                                        );
                                        ui.label(desc);
                                        ui.end_row();
                                    }
                                });
                        });
                });
            self.show_shortcuts = open;
        }

        // Prevent egui's internal Tab/Arrow FocusDirection from focusing buttons or rows;
        // only the search input may hold egui focus (and never on a frame where Tab was pressed).
        let search_id = egui::Id::new(SEARCH_INPUT_ID);
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                if tab_pressed || focused != search_id {
                    m.surrender_focus(focused);
                }
            }
        });

        // Keep repainting smoothly while audio is playing or a debounced folder rescan /
        // toast is active. Background analysis workers call `request_repaint()` directly
        // when new results arrive.
        let _ = updated;
        if self.player.is_playing()
            || self.pending_rescan_at.is_some()
            || self.move_toast.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_app_config();
        if self.cache_dirty || !self.pending_cache_deltas.is_empty() {
            save_waveform_cache(&self.waveform_cache);
            self.pending_cache_deltas.clear();
            self.cache_dirty = false;
        }
    }
}

fn draw_mini_waveform_cell(
    ui: &mut egui::Ui,
    width: f32,
    mini_peaks: &[u8],
    progress: Option<f32>,
) -> Option<f32> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::click());
    let painter = ui.painter_at(rect);

    let pad_x = 3.0;
    let inner_w = (rect.width() - pad_x * 2.0).max(12.0);
    let num_bars = mini_peaks.len().max(1);
    let bar_w = 1.8_f32;
    let center_y = rect.center().y;
    let half_h = (rect.height() * 0.42).max(2.0);

    let hovered = resp.hovered();
    let base_color = if hovered {
        Color32::from_rgb(162, 184, 170)
    } else {
        Color32::from_rgb(118, 134, 124)
    };
    let played_color = Color32::from_rgb(90, 212, 136);

    let mut mesh = egui::Mesh::default();
    let step_x = inner_w / num_bars as f32;
    let denom = (num_bars - 1).max(1) as f32;
    for (i, &amp_q) in mini_peaks.iter().enumerate() {
        let amp = amp_q as f32 / 127.0;
        let h = (amp.clamp(0.05, 1.0) * half_h).max(1.2);
        let t = i as f32 / denom;
        let x = rect.left() + pad_x + (i as f32) * step_x;
        let color = if progress.is_some_and(|p| t <= p) {
            played_color
        } else {
            base_color
        };
        mesh.add_colored_rect(
            egui::Rect::from_min_max(
                Pos2::new(x, center_y - h),
                Pos2::new(x + bar_w, center_y + h),
            ),
            color,
        );
    }
    painter.add(egui::Shape::mesh(mesh));

    if let Some(p) = progress {
        let px = rect.left() + pad_x + p * inner_w;
        painter.line_segment(
            [Pos2::new(px, rect.top() + 1.0), Pos2::new(px, rect.bottom() - 1.0)],
            Stroke::new(1.5_f32, Color32::from_rgb(235, 70, 62)),
        );
    }

    if hovered {
        if let Some(pos) = resp.hover_pos() {
            let hx = pos.x.clamp(rect.left() + pad_x, rect.right() - pad_x);
            painter.line_segment(
                [Pos2::new(hx, rect.top() + 1.0), Pos2::new(hx, rect.bottom() - 1.0)],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 160)),
            );
        }
    }

    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let frac = ((pos.x - (rect.left() + pad_x)) / inner_w).clamp(0.0, 1.0);
            return Some(frac);
        }
    }

    None
}

fn build_highlighted_path_job(path: &str, matched_indices: &[u32]) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let normal = TextFormat {
        font_id: FontId::proportional(13.0),
        color: Color32::from_gray(215),
        ..Default::default()
    };
    let highlight = TextFormat {
        font_id: FontId::proportional(13.0),
        color: Color32::from_rgb(255, 200, 60),
        background: Color32::from_rgba_unmultiplied(255, 200, 60, 35),
        ..Default::default()
    };

    let mut run = String::new();
    let mut run_highlighted = false;
    for (idx, ch) in path.chars().enumerate() {
        let is_match = matched_indices.contains(&(idx as u32));
        if idx > 0 && is_match != run_highlighted {
            job.append(&run, 0.0, if run_highlighted { highlight.clone() } else { normal.clone() });
            run.clear();
        }
        run_highlighted = is_match;
        run.push(ch);
    }
    if !run.is_empty() {
        job.append(&run, 0.0, if run_highlighted { highlight } else { normal });
    }
    job
}

fn db_to_fader_frac(db: f32) -> f32 {
    1.0 - (-db / 60.0).clamp(0.0, 1.0).sqrt()
}

fn fader_frac_to_db(frac: f32) -> f32 {
    let inv = (1.0 - frac.clamp(0.0, 1.0)).powi(2);
    (-60.0 * inv).round()
}

fn daw_horizontal_fader(ui: &mut egui::Ui, db: &mut f32) -> (bool, bool) {
    let db_text = if *db <= -59.5 {
        "-inf dB".to_string()
    } else {
        format!("{:.0} dB", *db)
    };
    ui.label(RichText::new(db_text).monospace().small());

    let desired = Vec2::new(175.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            *db = fader_frac_to_db(frac);
            changed = true;
        }
    }

    let painter = ui.painter_at(rect);

    // Horizontal dB fader track
    let track_rect = egui::Rect::from_min_max(
        Pos2::new(rect.left(), rect.center().y - 2.0),
        Pos2::new(rect.right(), rect.center().y + 2.0),
    );
    painter.rect_filled(track_rect, 1.5, Color32::from_rgb(16, 16, 18));
    painter.rect_stroke(track_rect, 1.5, Stroke::new(1.0_f32, Color32::from_rgb(55, 55, 62)));

    // dB scale tick marks along the non-linear DAW curve (-50, -40, -30, -20, -15, -10, -5, 0)
    for tick_db in [-50.0_f32, -40.0, -30.0, -20.0, -15.0, -10.0, -5.0, 0.0] {
        let t = db_to_fader_frac(tick_db);
        let tx = rect.left() + t * rect.width();
        painter.line_segment(
            [
                Pos2::new(tx, track_rect.bottom() + 1.5),
                Pos2::new(tx, track_rect.bottom() + 4.5),
            ],
            Stroke::new(1.0_f32, Color32::from_gray(95)),
        );
    }

    // DAW fader cap
    let fader_frac = db_to_fader_frac(*db);
    let cap_x = (rect.left() + fader_frac * rect.width()).clamp(rect.left() + 5.0, rect.right() - 5.0);
    let cap_rect = egui::Rect::from_center_size(
        Pos2::new(cap_x, rect.center().y),
        Vec2::new(10.0, 13.0),
    );
    painter.rect_filled(cap_rect, 1.5, Color32::from_gray(195));
    painter.rect_stroke(cap_rect, 1.5, Stroke::new(1.0_f32, Color32::from_gray(45)));
    painter.line_segment(
        [
            Pos2::new(cap_x, cap_rect.top() + 2.0),
            Pos2::new(cap_x, cap_rect.bottom() - 2.0),
        ],
        Stroke::new(1.0_f32, Color32::from_gray(40)),
    );

    (changed, resp.drag_stopped())
}

fn vocal_badge_cell(ui: &mut egui::Ui, is_vocal: bool) -> bool {
    let rect = ui.max_rect().shrink2(Vec2::new(4.0, 2.0));
    let resp = ui.allocate_rect(rect, Sense::click());
    let (bg, fg, text) = if is_vocal {
        (
            Color32::from_rgb(108, 64, 180),
            Color32::from_rgb(240, 232, 255),
            "Vocal",
        )
    } else {
        (
            Color32::from_rgb(52, 60, 68),
            Color32::from_rgb(165, 180, 195),
            "Inst",
        )
    };
    ui.painter().rect_filled(rect, 3.0, bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.0),
        fg,
    );
    resp.on_hover_text("Click to toggle Vocal / Instrumental tag").clicked()
}

fn header_cell(ui: &mut egui::Ui, label: &str, active: bool, asc: bool) -> bool {
    let rect = ui.max_rect();
    let resp = ui.allocate_rect(rect, Sense::click());
    let bg = if resp.hovered() {
        Color32::from_rgb(56, 56, 62)
    } else {
        Color32::from_rgb(44, 44, 48)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, bg);

    let text_color = if active {
        Color32::WHITE
    } else {
        Color32::from_gray(205)
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.5),
        text_color,
    );

    if active {
        let cx = rect.right() - 10.0;
        let cy = rect.center().y;
        let pts = if asc {
            vec![
                Pos2::new(cx, cy - 3.0),
                Pos2::new(cx - 3.5, cy + 2.5),
                Pos2::new(cx + 3.5, cy + 2.5),
            ]
        } else {
            vec![
                Pos2::new(cx, cy + 3.0),
                Pos2::new(cx - 3.5, cy - 2.5),
                Pos2::new(cx + 3.5, cy - 2.5),
            ]
        };
        painter.add(egui::Shape::convex_polygon(pts, Color32::WHITE, Stroke::NONE));
    }

    resp.clicked()
}

fn star_header_cell(ui: &mut egui::Ui, active: bool, asc: bool) -> bool {
    let rect = ui.max_rect();
    let resp = ui.allocate_rect(rect, Sense::click());
    let bg = if resp.hovered() {
        Color32::from_rgb(56, 56, 62)
    } else {
        Color32::from_rgb(44, 44, 48)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, bg);

    let color = if active {
        Color32::from_rgb(255, 200, 60)
    } else {
        Color32::from_gray(205)
    };
    draw_star(painter, rect.center(), 5.5, true, color);

    if active {
        let cx = rect.right() - 5.5;
        let cy = rect.center().y;
        let pts = if asc {
            vec![
                Pos2::new(cx, cy - 2.5),
                Pos2::new(cx - 2.5, cy + 2.0),
                Pos2::new(cx + 2.5, cy + 2.0),
            ]
        } else {
            vec![
                Pos2::new(cx, cy + 2.5),
                Pos2::new(cx - 2.5, cy - 2.0),
                Pos2::new(cx + 2.5, cy - 2.0),
            ]
        };
        painter.add(egui::Shape::convex_polygon(pts, Color32::WHITE, Stroke::NONE));
    }

    resp.clicked()
}

fn star_cell_button(ui: &mut egui::Ui, is_fav: bool) -> bool {
    let rect = ui.max_rect();
    let resp = ui.allocate_rect(rect, Sense::click());
    let color = if is_fav {
        Color32::from_rgb(255, 200, 60)
    } else if resp.hovered() {
        Color32::from_gray(200)
    } else {
        Color32::from_gray(110)
    };
    draw_star(ui.painter(), rect.center(), 5.5, is_fav, color);
    resp.clicked()
}

fn draw_star(painter: &egui::Painter, center: Pos2, outer_r: f32, filled: bool, color: Color32) {
    let inner_r = outer_r * 0.42;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        pts.push(Pos2::new(center.x + r * angle.cos(), center.y + r * angle.sin()));
    }
    if filled {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, color);
        for &p in &pts {
            mesh.colored_vertex(p, color);
        }
        for i in 0..10u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 10);
        }
        painter.add(egui::Shape::mesh(mesh));
    } else {
        painter.add(egui::Shape::closed_line(pts, Stroke::new(1.1_f32, color)));
    }
}

fn full_width_folder_row(
    ui: &mut egui::Ui,
    icon_and_name: &str,
    count_text: &str,
    is_selected: bool,
) -> egui::Response {
    let width = ui.available_width().max(40.0);
    let height = 20.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

    let bg = if is_selected {
        Color32::from_rgb(31, 90, 143)
    } else if resp.hovered() {
        Color32::from_rgb(48, 48, 54)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 3.0, bg);
    }

    let text_color = if is_selected {
        Color32::WHITE
    } else {
        Color32::from_gray(210)
    };
    let count_color = if is_selected {
        Color32::from_rgb(220, 235, 250)
    } else {
        Color32::from_gray(140)
    };

    let painter = ui.painter_at(rect);
    painter.text(
        Pos2::new(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon_and_name,
        FontId::proportional(13.0),
        text_color,
    );
    painter.text(
        Pos2::new(rect.right() - 6.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        count_text,
        FontId::proportional(11.5),
        count_color,
    );

    resp
}

fn collect_visible_folders(
    node: &FolderNode,
    expanded: &HashSet<String>,
    out: &mut Vec<(String, bool)>,
) {
    for child in node.sorted_children() {
        let has_children = !child.children.is_empty();
        out.push((child.full_rel_path.clone(), has_children));
        if has_children && expanded.contains(&child.full_rel_path) {
            collect_visible_folders(child, expanded, out);
        }
    }
}

fn render_folder_node(
    ui: &mut egui::Ui,
    node: &FolderNode,
    active_filter: Option<&str>,
    expanded_folders: &mut HashSet<String>,
    expanded_changed: &mut bool,
    clicked_folder: &mut Option<String>,
    scroll_to_selected: &mut bool,
    is_dragging_sample: bool,
    drop_target_folder: &mut Option<String>,
) {
    let is_selected = active_filter == Some(node.full_rel_path.as_str());
    let label = format!("📁 {}", node.name);
    let count = node.total_count.to_string();

    let handle_drop = |resp: &egui::Response, ui: &egui::Ui, drop_target: &mut Option<String>| {
        if is_dragging_sample && ui.rect_contains_pointer(resp.rect) {
            let r = resp.rect.shrink(0.5);
            ui.painter()
                .rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(80, 200, 120, 45));
            let corners = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            let stroke = Stroke::new(1.5_f32, Color32::from_rgb(100, 225, 135));
            for seg in corners.windows(2) {
                ui.painter()
                    .add(egui::Shape::dashed_line(&[seg[0], seg[1]], stroke, 5.0, 3.5));
            }
            if ui.input(|i| i.pointer.primary_released()) {
                *drop_target = Some(node.full_rel_path.clone());
            }
        }
    };

    if node.children.is_empty() {
        let resp = full_width_folder_row(ui, &label, &count, is_selected);
        handle_drop(&resp, ui, drop_target_folder);
        if is_selected && *scroll_to_selected {
            resp.scroll_to_me(Some(egui::Align::Center));
            *scroll_to_selected = false;
        }
        if resp.clicked() {
            *clicked_folder = Some(node.full_rel_path.clone());
        }
    } else {
        let id = egui::Id::new(("folder_node", &node.full_rel_path));
        let default_open = expanded_folders.contains(&node.full_rel_path);
        let mut toggle_open = false;
        let state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open);
        let (_, _, body_res) = state
            .show_header(ui, |ui| {
                let resp = full_width_folder_row(ui, &label, &count, is_selected);
                handle_drop(&resp, ui, drop_target_folder);
                if is_selected && *scroll_to_selected {
                    resp.scroll_to_me(Some(egui::Align::Center));
                    *scroll_to_selected = false;
                }
                if resp.clicked() {
                    *clicked_folder = Some(node.full_rel_path.clone());
                }
                if resp.double_clicked() {
                    toggle_open = true;
                }
            })
            .body(|ui| {
                for child in node.sorted_children() {
                    render_folder_node(
                        ui,
                        child,
                        active_filter,
                        expanded_folders,
                        expanded_changed,
                        clicked_folder,
                        scroll_to_selected,
                        is_dragging_sample,
                        drop_target_folder,
                    );
                }
            });

        let mut is_open = body_res.is_some();
        if toggle_open {
            let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                default_open,
            );
            st.toggle(ui);
            is_open = st.is_open();
            st.store(ui.ctx());
        }

        if is_open != default_open {
            if is_open {
                expanded_folders.insert(node.full_rel_path.clone());
            } else {
                expanded_folders.remove(&node.full_rel_path);
            }
            *expanded_changed = true;
        }
    }
}

fn configure_unicode_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = windir.join("Fonts");

    let mut load_font = |key: &str, filename: &str| -> bool {
        let path = fonts_dir.join(filename);
        if let Ok(bytes) = std::fs::read(&path) {
            fonts
                .font_data
                .insert(key.to_owned(), egui::FontData::from_owned(bytes));
            true
        } else {
            false
        }
    };

    for (key, file) in [
        ("win_seguisb", "seguisb.ttf"),
        ("win_tahoma", "tahoma.ttf"),
        ("win_segoeui", "segoeui.ttf"),
        ("win_seguisym", "seguisym.ttf"),
        ("win_consola", "consola.ttf"),
    ] {
        load_font(key, file);
    }

    if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        // Put Segoe UI Semibold + Tahoma first for crisp small-font legibility
        // and consistent Latin + Vietnamese rendering.
        let mut ordered: Vec<String> = Vec::new();
        for key in [
            "win_seguisb",
            "win_tahoma",
            "win_segoeui",
            "win_seguisym",
        ] {
            if fonts.font_data.contains_key(key) {
                ordered.push(key.to_owned());
            }
        }
        ordered.extend(prop.drain(..));
        *prop = ordered;
    }

    let mut mono_ordered: Vec<String> = Vec::new();
    for key in [
        "win_consola",
        "win_seguisb",
        "win_tahoma",
        "win_segoeui",
        "win_seguisym",
    ] {
        if fonts.font_data.contains_key(key) {
            mono_ordered.push(key.to_owned());
        }
    }

    if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        mono_ordered.extend(mono.drain(..));
        *mono = mono_ordered;
    }

    ctx.set_fonts(fonts);
}
