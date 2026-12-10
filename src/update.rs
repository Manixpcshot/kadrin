use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/Manixpcshot/kadrin/releases/latest";
const USER_AGENT: &str = concat!("Kadrin/", env!("CARGO_PKG_VERSION"));
const CONFIG_FILE: &str = "update.json";

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub name: Option<String>,
    pub body: Option<String>,
    pub html_url: String,
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    pub digest: Option<String>,
}

impl ReleaseInfo {
    pub fn version(&self) -> Option<Version> {
        Version::parse(self.tag_name.trim_start_matches('v')).ok()
    }

    pub fn windows_asset(&self) -> Option<&ReleaseAsset> {
        // releases publish `Kadrin.exe`; versioned names such as
        // `Kadrin-0.4.0.exe` are accepted too so a release can keep history
        self.assets.iter().find(|asset| {
            let name = asset.name.to_ascii_lowercase();
            name == "kadrin.exe" || (name.starts_with("kadrin-") && name.ends_with(".exe"))
        })
    }

    pub fn display_name(&self) -> String {
        self.name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.tag_name.clone())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateConfig {
    pub ignored_version: Option<String>,
}

impl UpdateConfig {
    pub fn load() -> Self {
        fs::read_to_string(config_path())
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let contents = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        fs::write(path, contents).map_err(|error| error.to_string())
    }

    pub fn ignore_version(&mut self, tag_name: &str) {
        self.ignored_version = Some(tag_name.to_string());
    }
}

#[derive(Debug)]
pub enum UpdateEvent {
    CheckFinished(Result<Option<ReleaseInfo>, String>),
    DownloadProgress {
        downloaded: u64,
        total: u64,
    },
    DownloadFinished {
        release: ReleaseInfo,
        result: Result<PathBuf, String>,
    },
}

pub fn spawn_update_check(ignored_version: Option<String>, events: Sender<UpdateEvent>) {
    thread::spawn(move || {
        let result = check_latest(ignored_version);
        let _ = events.send(UpdateEvent::CheckFinished(result));
    });
}

pub fn spawn_update_download(release: ReleaseInfo, events: Sender<UpdateEvent>) {
    thread::spawn(move || {
        let result = download_release(&release, events.clone());
        let _ = events.send(UpdateEvent::DownloadFinished { release, result });
    });
}

/// A one-shot check the WebView can await, returning a ready-to-render summary.
pub fn check_now() -> Result<Option<UpdateSummary>, String> {
    let config = UpdateConfig::load();
    check_latest(config.ignored_version).map(|found| found.map(UpdateSummary::from))
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct UpdateSummary {
    pub tag: String,
    pub name: String,
    pub notes: String,
    pub url: String,
    pub asset_size: u64,
}

impl From<ReleaseInfo> for UpdateSummary {
    fn from(release: ReleaseInfo) -> Self {
        Self {
            tag: release.tag_name.clone(),
            name: release.display_name(),
            notes: release.body.clone().unwrap_or_default(),
            url: release.html_url.clone(),
            asset_size: release.windows_asset().map(|asset| asset.size).unwrap_or(0),
        }
    }
}

/// Downloads and installs the latest release, returning its tag so the UI can
/// tell the user what is about to be installed.
pub fn download_and_install(
    progress: impl Fn(u64, u64) + Send + 'static,
) -> Result<String, String> {
    let config = UpdateConfig::load();
    let release = check_latest(config.ignored_version)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "You are already on the newest version.".to_string())?;
    let tag = release.tag_name.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    spawn_update_download(release, sender);
    let path = loop {
        match receiver.recv() {
            Ok(UpdateEvent::DownloadProgress { downloaded, total }) => progress(downloaded, total),
            Ok(UpdateEvent::DownloadFinished { result, .. }) => break result?,
            Ok(UpdateEvent::CheckFinished(_)) => {}
            Err(_) => return Err("The update download stopped unexpectedly.".to_string()),
        }
    };
    install_update(&path)?;
    Ok(tag)
}

fn check_latest(ignored_version: Option<String>) -> Result<Option<ReleaseInfo>, String> {
    let release: ReleaseInfo = ureq::get(LATEST_RELEASE_URL)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|error| error.to_string())?
        .into_json()
        .map_err(|error| error.to_string())?;

    let latest = release
        .version()
        .ok_or_else(|| format!("Invalid release version: {}", release.tag_name))?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))
        .map_err(|error| format!("Invalid application version: {error}"))?;
    if latest <= current {
        return Ok(None);
    }
    if ignored_version.as_deref() == Some(release.tag_name.as_str()) {
        return Ok(None);
    }
    if release.windows_asset().is_none() {
        return Err("The latest release does not contain Kadrin.exe.".to_string());
    }
    Ok(Some(release))
}

fn download_release(release: &ReleaseInfo, events: Sender<UpdateEvent>) -> Result<PathBuf, String> {
    let asset = release
        .windows_asset()
        .ok_or_else(|| "The latest release does not contain Kadrin.exe.".to_string())?;
    let version = release
        .version()
        .map(|version| version.to_string())
        .unwrap_or_else(|| "latest".to_string());
    let output_path = std::env::temp_dir().join(format!("Kadrin-update-{version}.exe"));
    if output_path.exists() {
        fs::remove_file(&output_path).map_err(|error| error.to_string())?;
    }

    let response = ureq::get(&asset.browser_download_url)
        .set("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(60))
        .call()
        .map_err(|error| error.to_string())?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(asset.size);
    let mut reader = response.into_reader();
    let mut file = File::create(&output_path).map_err(|error| error.to_string())?;
    let mut buffer = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut hasher = Sha256::new();
    let mut last_reported = 0u64;

    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| error.to_string())?;
        hasher.update(&buffer[..read]);
        downloaded += read as u64;
        if downloaded - last_reported >= 256 * 1024 || downloaded == total {
            let _ = events.send(UpdateEvent::DownloadProgress { downloaded, total });
            last_reported = downloaded;
        }
    }
    file.flush().map_err(|error| error.to_string())?;

    if let Some(expected) = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
    {
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&output_path);
            return Err("The downloaded update failed its SHA-256 check.".to_string());
        }
    }

    Ok(output_path)
}

pub fn install_update(downloaded_path: &Path) -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let script = install_script(downloaded_path, &current_exe, std::process::id());
    let script_path = std::env::temp_dir().join("Kadrin-update.ps1");
    fs::write(&script_path, script).map_err(|error| error.to_string())?;

    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .spawn()
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// The swap script, split out so its quoting is unit-tested without running it.
pub fn install_script(downloaded_path: &Path, target: &Path, pid: u32) -> String {
    format!(
        r#"$ErrorActionPreference = 'Stop'
try {{
    Wait-Process -Id {pid} -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
    Unblock-File -LiteralPath '{downloaded}'
    Copy-Item -LiteralPath '{downloaded}' -Destination '{target}' -Force
    Remove-Item -LiteralPath '{downloaded}' -Force -ErrorAction SilentlyContinue
    Start-Process -FilePath '{target}'
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}} catch {{
    $_ | Out-File -LiteralPath (Join-Path $env:TEMP 'Kadrin-update-error.log') -Encoding utf8
    exit 1
}}
"#,
        pid = pid,
        downloaded = powershell_quote(downloaded_path),
        target = powershell_quote(target),
    )
}

fn powershell_quote(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Kadrin")
        .join(CONFIG_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_version_accepts_optional_v_prefix() {
        let release: ReleaseInfo = serde_json::from_str(
            r#"{
                "tag_name": "v0.3.0",
                "name": "Kadrin v0.3.0",
                "body": "Notes",
                "html_url": "https://example.invalid/release",
                "assets": [{
                    "name": "Kadrin.exe",
                    "browser_download_url": "https://example.invalid/Kadrin.exe",
                    "size": 123,
                    "digest": "sha256:abc"
                }]
            }"#,
        )
        .unwrap();
        assert_eq!(release.version(), Some(Version::new(0, 3, 0)));
        assert!(release.windows_asset().is_some());
    }

    #[test]
    fn versioned_executable_names_are_accepted() {
        let release: ReleaseInfo = serde_json::from_str(
            r#"{
                "tag_name": "v0.4.0",
                "name": "Kadrin v0.4.0",
                "body": null,
                "html_url": "https://example.invalid/release",
                "assets": [
                    {"name": "checksums.txt", "browser_download_url": "https://example.invalid/checksums.txt", "size": 1, "digest": null},
                    {"name": "Kadrin-0.4.0.exe", "browser_download_url": "https://example.invalid/Kadrin-0.4.0.exe", "size": 2, "digest": null}
                ]
            }"#,
        )
        .unwrap();
        let asset = release.windows_asset().expect("versioned asset");
        assert_eq!(asset.name, "Kadrin-0.4.0.exe");
        assert_eq!(release.version(), Some(Version::new(0, 4, 0)));
    }

    #[test]
    fn ignored_version_round_trips_through_json() {
        let mut config = UpdateConfig::default();
        config.ignore_version("v0.3.0");
        let json = serde_json::to_string(&config).unwrap();
        let loaded: UpdateConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.ignored_version.as_deref(), Some("v0.3.0"));
    }

    #[test]
    fn powershell_quotes_single_quotes() {
        assert_eq!(
            powershell_quote(Path::new("C:\\Kadrin's\\app.exe")),
            "C:\\Kadrin''s\\app.exe"
        );
    }
}
