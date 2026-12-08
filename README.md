# <img src="assets/sfxlib.png" width="36" align="center" alt="sfxlib logo"> sfxlib

> *Find the sound. Drop the sound. Move on.*
>
> **Windows only, because I use Windows.**
>
> *Heads up: on the first scan of a big library, it will happily eat your CPU/GPU for a bit while analyzing waveforms, BPM/key & running local ONNX vocal detection. Everything gets cached to disk afterwards, so it only hurts once.*

An ultra-lightweight, blazing-fast, offline Windows sound & sample library browser built with Rust (`eframe`/`egui`, `rodio`, `symphonia`, `nucleo-matcher`, and `ort`).

![sfxlib demo](assets/demo.jpg)

## Features
- **High-Detail Waveform Preview & Inline Row Waveforms**: DaVinci Resolve-style green stereo waveform with red playhead and click-to-seek, plus clickable inline mini-waveforms right inside every track row to jump-play any section instantly.
- **Audio Playback**: Plays WAV, MP3, FLAC, OGG, AIFF, and M4A/AAC with Play/Pause, Stop, Loop, horizontal DAW dB fader (`-60 dB` to `0 dB`), and `AUTO-PLAY`.
- **Global Fuzzy Search**: `Ctrl+F` clears active filters for instant `nucleo-matcher` global search across library-relative paths, BPM, musical key/note, and Vocal/Inst tags—with character highlighting and collapsible folder dropdowns.
- **Fast Background Analysis + Local ONNX Vocal Detection**:
  - Waveforms, spectral-flux BPM (with half/double-time disambiguation), Chroma musical Key (`C maj`, `A min`) or YIN Note+cents (for one-shots), and Length (`MM:SS.mmm`) scan first for instant browsing.
  - Local `UVR_MDXNET_Main.onnx` model classifies **`Vocal`** vs **`Inst`** in the background using **DirectML GPU acceleration** when available (with automatic CPU fallback).
  - *First scan is resource-heavy on huge libraries; cached to disk afterwards.*
- **DaVinci Resolve Drag-and-Drop**:
  - Drag any track (or the waveform itself) to import straight into DaVinci Resolve (with optional **`Auto-Switch Resolve`**).
  - Hold **`Ctrl`** + drag (or press **`m`** for Vim-like Move Mode) to move tracks between folders with **`Undo (Ctrl+Z)`**.
- **Keyboard Navigation**: `Tab` switches between `FOLDERS` and the sample list, `WASD` / `hjkl` / arrow keys navigate & seek `±5s`, `Ctrl+F` opens global search, `Space` toggles Play/Pause, `F5` refreshes.
- **Live Folder Watcher & Persistent Workspace**: Watches your library folder for new files, caches analysis in `%LOCALAPPDATA%\SoundBrowser\`, and remembers your `Path` column width, last sort column, and expanded folders.
- **One-Click Auto-Update**: Checks GitHub Releases on startup and lets you download, silently install, and relaunch new versions right from the top bar.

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
