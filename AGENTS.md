# sfxlib — Agent Guide

Native Windows Rust sound/sample library browser (inspired by Sononym and DaVinci Resolve) built with `eframe`/`egui`, `rodio`, `symphonia`, `ort`, `nucleo-matcher`, and Windows Shell drag-and-drop.

## Build & Run
- **Toolchain**: Ensure Cargo is on `PATH` in non-interactive shells:
  ```powershell
  $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
  cargo check
  cargo build --release
  ```
- **Binary**: `target\release\sfxlib.exe` (uses `windows_subsystem = "windows"` in release builds). Note: `cargo build --release` will fail with `Access is denied` if `sfxlib.exe` is currently running.

## Project Structure
- `src/main.rs` — Window setup (`"sfxlib"`), release subsystem attribute, and `build_waveform_icon()` (64x64 emerald-gradient waveform app icon).
- `src/app.rs` — Main `SoundBrowserApp` UI, keyboard shortcuts, DaVinci Resolve-style green stereo waveform (`2400` buckets) + red playhead + white hover playhead/timestamp pill, horizontal quadratic dB fader (`-60 dB` to `0 dB`), collapsible search folder groups, `Ctrl+Drag` / Move Mode (`m`) folder moves, and 5s undo toast.
- `src/library.rs` — `FolderNode` tree, 4-tier priority `ScanQueue` (`high_fast` -> `normal_fast` -> `high_vocal` -> `normal_vocal`), live `notify` watcher, and `nucleo-matcher` path-aware fuzzy filtering.
- `src/cache.rs` — Persistent `AppConfig` and `CachedSample` (`ANALYSIS_VERSION = 5`) stored in `%LOCALAPPDATA%\SoundBrowser\` (`config.json` and `waveform_cache.json`).
- `src/drag_drop.rs` — Windows Shell `IDataObject` (`SHParseDisplayName` + `SHBindToParent` + `GetUIObjectOf`), `ReleaseCapture()`, `focus_davinci_resolve()`, and `DoDragDrop`.
- `src/audio/mod.rs` — Audio module exports.
- `src/audio/player.rs` — `SeekablePcmSource` with atomic frame cursor over `rodio` + `symphonia` (WAV, MP3, FLAC, OGG, AIFF, M4A/AAC), play/pause/stop/loop/auto-play.
- `src/audio/analysis.rs` — `WAVEFORM_BUCKETS = 2400`, `analyze_fast`, `decode_vocal_slice`, BPM & YIN note estimation.
- `src/audio/vocal.rs` — CPU-only `ort` inference with `models/UVR_MDXNET_Main.onnx` (6144-FFT STFT) to classify `Vocal` vs `Inst`.

## Key Controls & Shortcuts
- `Tab` — Strictly toggles focus between `FOLDERS` sidebar and `Path` list (`SEARCH_INPUT_ID` is managed explicitly; non-search `egui` focus is stripped at the end of `update()`).
- `hjkl` / Arrow keys — Navigate folders/tracks and seek `±5s`.
- `Space` — Play / Pause.
- `Ctrl+F` — Focus and select all in search bar.
- `Ctrl+Drag` (or `m` Move Mode, `Esc` to exit) — Move files between folders; `Ctrl+Z` / Undo toast reverts.
- `F5` — Refresh library.
- **Drag to DaVinci Resolve**: Dragging from a row or the waveform uses `Auto-Switch Resolve` (checkbox in top bar). `Ctrl+Drag` always handles internal folder moves regardless of the checkbox.

## Important Implementation Notes & Gotchas
- **Memory**: Never store decoded `Vec<f32>` PCM slices in the `normal_vocal` background queue; decode on demand via `decode_vocal_slice` to avoid multi-GB RAM spikes.
- **`egui 0.29.1` quirks**:
  - `ctx.wants_keyboard_input()` returns `true` for any focused widget, so non-search focus is cleared explicitly to keep `Tab` and `hjkl` working.
  - `resp.hovered()` is `false` on drop targets during drag; use `ui.rect_contains_pointer(resp.rect)` instead.
  - The default `egui` font lacks several Unicode symbols (`▲`/`▼`/`✕`/`★`/`☆`), so vector shapes or ASCII are used.
- **Persistence**: `config.json` saves `last_library`, `last_folder_filter`, `expanded_folders`, `favorites`, `vocal_overrides`, `volume`, `looping`, `auto_play`, and `auto_switch_resolve`.

## Chat Aliases
- **`ship`**: When the user says `ship`:
  1. Bump the patch version in `Cargo.toml` (unless a specific version is requested).
  2. Run `cargo build --release` (updates `Cargo.lock` and builds the release binary).
  3. Commit the changes (including `Cargo.toml` and `Cargo.lock`) and `git push` to `origin main` (pushing a `Cargo.toml` version bump triggers `.github/workflows/release.yml` to create the GitHub Release).
  4. Update the local install at `%LOCALAPPDATA%\Programs\sfxlib\sfxlib.exe` by copying `target\release\sfxlib.exe` (closing `sfxlib.exe` first if it's running, or asking the user to close it if locked).
