use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use crossbeam_channel::Sender;
use eframe::egui;
use serde::Deserialize;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str = "https://api.github.com/repos/cutbypham/sfxlib/releases/latest";

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub version: String,
    pub setup_url: Option<String>,
    pub html_url: String,
}

pub enum UpdateMessage {
    CheckResult(Result<Option<UpdateInfo>, String>),
    ReadyToInstall(Result<PathBuf, String>),
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn check_for_updates(tx: Sender<UpdateMessage>, ctx: egui::Context) {
    thread::spawn(move || {
        let res = fetch_latest_release();
        let _ = tx.send(UpdateMessage::CheckResult(res));
        ctx.request_repaint();
    });
}

pub fn download_update(url: String, version: String, tx: Sender<UpdateMessage>, ctx: egui::Context) {
    thread::spawn(move || {
        let res = download_installer(&url, &version);
        let _ = tx.send(UpdateMessage::ReadyToInstall(res));
        ctx.request_repaint();
    });
}

pub fn launch_installer(installer_path: &Path) -> Result<(), String> {
    Command::new(installer_path)
        .args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"])
        .spawn()
        .map_err(|e| format!("Failed to launch installer: {e}"))?;
    Ok(())
}

fn fetch_latest_release() -> Result<Option<UpdateInfo>, String> {
    let ua = format!("sfxlib/{}", CURRENT_VERSION);
    let resp = ureq::get(RELEASES_API_URL)
        .set("User-Agent", &ua)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Update check failed: {e}"))?;

    let release: GithubRelease = serde_json::from_reader(resp.into_reader())
        .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;

    let latest_version = release.tag_name.trim_start_matches('v').trim().to_string();
    if !is_newer_version(&latest_version, CURRENT_VERSION) {
        return Ok(None);
    }

    let setup_url = release
        .assets
        .into_iter()
        .find(|a| a.name.ends_with("-windows-x64-setup.exe"))
        .map(|a| a.browser_download_url);

    Ok(Some(UpdateInfo {
        version: latest_version,
        setup_url,
        html_url: release.html_url,
    }))
}

fn download_installer(url: &str, version: &str) -> Result<PathBuf, String> {
    let ua = format!("sfxlib/{}", CURRENT_VERSION);
    let resp = ureq::get(url)
        .set("User-Agent", &ua)
        .timeout(Duration::from_secs(180))
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;

    let dest = std::env::temp_dir().join(format!("sfxlib-v{}-windows-x64-setup.exe", version));
    let mut reader = resp.into_reader();
    let mut file =
        File::create(&dest).map_err(|e| format!("Failed to create installer file: {e}"))?;
    io::copy(&mut reader, &mut file)
        .map_err(|e| format!("Failed to write installer file: {e}"))?;

    Ok(dest)
}

fn parse_semver(v: &str) -> (u64, u64, u64) {
    let clean = v.split('-').next().unwrap_or(v).trim_start_matches('v');
    let mut parts = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    parse_semver(latest) > parse_semver(current)
}
