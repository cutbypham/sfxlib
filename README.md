# <img src="assets/sfxlib.png" width="36" align="center" alt="sfxlib logo"> sfxlib

> *Find the sound. Drop the sound. Move on.*
>
> **Windows only, because I use Windows.**
>
> *Heads up: on the first scan of a big library, it will use some CPU in the background while analyzing waveforms, BPM/key & running local ONNX vocal detection (keeping your GPU free for DaVinci Resolve). Everything gets cached to disk afterwards, so it only hurts once.*

An ultra-lightweight, blazing-fast, offline Windows sound & sample library browser built with Rust (`eframe`/`egui`, `rodio`, `symphonia`, `nucleo-matcher`, and `ort`).

![sfxlib demo](assets/demo.jpg)

## Features
- **Multi-Library Management**: Add, switch between, and remove sound libraries from the `LIBRARIES` sidebar with live sample counts and full Unicode/Vietnamese title support.
- **Waveforms & Playback**: Stereo waveform + clickable inline row previews, WAV/MP3/FLAC/OGG/AIFF/M4A playback, Loop, Auto-Play, and `-60 dB` to `0 dB` fader.
- **Global Fuzzy Search**: `Ctrl+F` searches paths, BPM, key/note, and Vocal/Inst tags with collapsible folder groups.
- **Auto Analysis & Vocal Tagging**: Background BPM, musical key/note, and local CPU ONNX `Vocal`/`Inst` classification (auto-unloads when idle), cached to disk.
- **Drag-and-Drop**: Drag tracks or waveforms straight into DaVinci Resolve (`Focus Resolve on Drag`), or `Ctrl+Drag` / `m` (Move Mode) to organize folders with `Ctrl+Z` undo.
- **Keyboard-First & UI Zoom**: `Tab` switches panes, `WASD`/`hjkl`/arrows navigate & seek `±5s`, `Space` plays/pauses, `F5` refreshes, and `Ctrl+Scroll` / `Ctrl+=`/`-`/`0` zooms the UI.
- **Live Sync & Auto-Update**: Watches folders for changes, saves layout/cache in `%LOCALAPPDATA%\SoundBrowser\`, and updates in one click from GitHub Releases.

## Install (Windows)

Download from [**GitHub Releases**](https://github.com/cutbypham/sfxlib/releases):
- **Installer (recommended):** `sfxlib-v*-windows-x64-setup.exe` — installs to `%LOCALAPPDATA%\Programs\sfxlib` (no admin required) with Start Menu & optional Desktop shortcuts.
- **Portable:** `sfxlib-v*-windows-x64-portable.zip` — unzip anywhere and run `sfxlib.exe`.

## Building on Windows

1. Install **Visual Studio Build Tools** (C++ workload) and **Rust**:
   ```powershell
   winget install Rustlang.Rustup
   ```
2. Build and run:
   ```powershell
   cargo run --release
   ```
