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

    /// Records a version the user does not want to be asked about again.
    pub fn ignore(tag_name: &str) -> Result<(), String> {
        let mut config = Self::load();
        config.ignore_version(tag_name);
        config.save()
    }

    fn save(&self) -> Result<(), String> {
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

/// Progress while a release downloads. The check itself is synchronous (the
/// UI simply awaits `check_now`), so only the download reports back here.
#[derive(Debug)]
pub enum UpdateEvent {
    DownloadProgress { downloaded: u64, total: u64 },
    DownloadFinished(Result<PathBuf, String>),
}

pub fn spawn_update_download(release: ReleaseInfo, events: Sender<UpdateEvent>) {
    thread::spawn(move || {
        let result = download_release(&release, events.clone());
        let _ = events.send(UpdateEvent::DownloadFinished(result));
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
) -> Result<UpdateStage, String> {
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
            Ok(UpdateEvent::DownloadFinished(result)) => break result?,
            Err(_) => return Err("The update download stopped unexpectedly.".to_string()),
        }
    };
    let ready = install_update(&path)?;
    Ok(UpdateStage { tag, ready })
}

/// What a finished download hands back: the version, and the handshake the app
/// waits on before it exits.
pub struct UpdateStage {
    pub tag: String,
    pub ready: PathBuf,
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

/// Starts the swap and returns a handshake the caller must wait on.
///
/// The old flow spawned the script and returned, so the app kept running while
/// the script sat on `Wait-Process` — nothing ever happened, which is exactly
/// what "the updater does nothing" looked like. The script now writes a ready
/// file first; the caller shows "restarting" and calls
/// [`wait_for_handshake`] before exiting, so the window closes only once the
/// script is genuinely waiting.
pub fn install_update(downloaded_path: &Path) -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe().map_err(|error| error.to_string())?;
    if let Err(error) = std::fs::metadata(&current_exe) {
        return Err(format!(
            "The running copy of Kadrin could not be found: {error}"
        ));
    }

    let ready = ready_path(std::process::id());
    let _ = fs::remove_file(&ready);
    let log = log_path();
    let _ = fs::remove_file(&log);
    let script = install_script(downloaded_path, &current_exe, std::process::id(), &ready);
    let script_path =
        std::env::temp_dir().join(format!("Kadrin-update-{}.ps1", std::process::id()));
    fs::write(&script_path, script).map_err(|error| error.to_string())?;

    // "Install" only works when there is an installed copy to replace. Running
    // from a build directory or a downloaded zip would otherwise overwrite that
    // file and look like *this* window came back — the most confusing possible
    // outcome. Hand the file over to Explorer, which is what a download manager
    // does, and say where it went.
    if !is_installed(&current_exe) {
        let _ = fs::remove_file(&script_path);
        let name = downloaded_path
            .file_name()
            .map(|name| name.to_owned())
            .unwrap_or_else(|| std::ffi::OsString::from("Kadrin.exe"));
        let target = std::env::temp_dir().join(name);
        if fs::rename(downloaded_path, &target).is_err() {
            fs::copy(downloaded_path, &target).map_err(|error| error.to_string())?;
            let _ = fs::remove_file(downloaded_path);
        }
        // Selected in Explorer, so the user sees which file to open instead of
        // hunting for it.
        let _ = Command::new("explorer.exe")
            .arg(format!("/select,{}", target.display()))
            .spawn();
        return Err(format!(
            "Kadrin is running from a folder where an update cannot be installed, so the new \
version was saved as {}. Close this window and open that file.",
            target.display()
        ));
    }

    let mut child = Command::new("powershell.exe")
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
        .map_err(|error| format!("Could not start the update helper: {error}"))?;

    // If the helper is dead on arrival there is no point closing this window
    // and waiting for a handshake that will never come.
    std::thread::sleep(Duration::from_millis(300));
    if let Ok(Some(status)) = child.try_wait() {
        let detail = fs::read_to_string(&log).unwrap_or_default();
        return Err(if detail.trim().is_empty() {
            format!("The update helper stopped immediately ({status}). Try again.")
        } else {
            format!(
                "The update helper could not install the update: {}",
                detail.trim()
            )
        });
    }

    Ok(ready)
}

/// A signed-in-user install: the executable lives under a program directory and
/// the folder can be written to. Anything else (a build output, a zip folder, a
/// repo checkout) is not something an update should silently replace.
fn is_installed(exe: &Path) -> bool {
    let Some(folder) = exe.parent() else {
        return false;
    };
    let folder = folder.to_string_lossy().to_ascii_lowercase();
    let installed_shape = ["\\appdata\\local\\", "\\program files", "\\programs\\"]
        .iter()
        .any(|marker| folder.contains(marker));
    installed_shape && folder_allows_writes(exe)
}

fn folder_allows_writes(exe: &Path) -> bool {
    let Some(folder) = exe.parent() else {
        return false;
    };
    let probe = folder.join(format!(".kadrin-write-test-{}", std::process::id()));
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Where the helper records why it failed, if it did. Read only when the helper
/// exits early, so a successful update leaves nothing behind.
fn log_path() -> PathBuf {
    std::env::temp_dir().join("Kadrin-update-error.log")
}

/// Where the helper drops its "I am waiting for you to quit" file.
pub fn ready_path(pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("Kadrin-update-ready-{pid}.txt"))
}

/// Blocks until the helper is waiting (or the deadline passes). Returns `true`
/// when the swap is safe to hand over by exiting the process.
pub fn wait_for_handshake(ready: &Path) -> bool {
    // Ten seconds is far longer than spawning PowerShell ever takes, and short
    // enough that a broken helper does not leave the app hanging.
    for _ in 0..100 {
        if ready.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

/// The swap script, split out so its quoting is unit-tested without running it.
///
/// Order matters: announce readiness, wait for the old process to go, then
/// replace the file. The retry loop covers the short window where Windows has
/// released the window but not yet the executable image.
pub fn install_script(downloaded_path: &Path, target: &Path, pid: u32, ready: &Path) -> String {
    format!(
        r#"$ErrorActionPreference = 'Stop'
try {{
    Set-Content -LiteralPath '{ready}' -Value 'ready' -Encoding ascii
    Wait-Process -Id {pid} -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400

    $replaced = $false
    for ($attempt = 0; $attempt -lt 40 -and -not $replaced; $attempt++) {{
        try {{
            Copy-Item -LiteralPath '{downloaded}' -Destination '{target}' -Force
            $replaced = $true
        }} catch {{
            Start-Sleep -Milliseconds 250
        }}
    }}
    if (-not $replaced) {{
        throw "Kadrin.exe was still locked after ten seconds."
    }}

    Unblock-File -LiteralPath '{target}' -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath '{downloaded}' -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath '{ready}' -Force -ErrorAction SilentlyContinue
    Start-Process -FilePath '{target}'
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}} catch {{
    $_ | Out-File -LiteralPath (Join-Path $env:TEMP 'Kadrin-update-error.log') -Encoding utf8
    Remove-Item -LiteralPath '{ready}' -Force -ErrorAction SilentlyContinue
    exit 1
}}
"#,
        pid = pid,
        downloaded = powershell_quote(downloaded_path),
        target = powershell_quote(target),
        ready = powershell_quote(ready),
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
    fn the_script_announces_readiness_before_it_waits() {
        let script = install_script(
            Path::new("C:\\Temp\\Kadrin-update-1.2.3.exe"),
            Path::new("C:\\Apps\\Kadrin.exe"),
            4242,
            Path::new("C:\\Temp\\Kadrin-update-ready-4242.txt"),
        );

        let ready = script
            .find("Kadrin-update-ready-4242.txt")
            .expect("the handshake file is written");
        let wait = script
            .find("Wait-Process")
            .expect("the old process is awaited");
        let copy = script.find("Copy-Item").expect("the binary is replaced");

        // The order is the whole fix: announce, wait, replace.
        assert!(ready < wait, "readiness must come before the wait");
        assert!(wait < copy, "the swap must come after the wait");
        assert!(
            script.contains("Wait-Process -Id 4242"),
            "the right pid is waited on"
        );
        assert!(
            script.contains("Start-Process -FilePath 'C:\\Apps\\Kadrin.exe'"),
            "the new build is started again"
        );
    }

    #[test]
    fn a_missing_handshake_is_a_timeout_not_a_hang() {
        // A file that will never exist: the wait has to give up on its own.
        let path = std::env::temp_dir().join(format!(
            "kadrin-never-ready-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        assert!(!wait_for_handshake(&path), "no handshake means do not exit");
    }

    #[test]
    fn an_existing_handshake_proceeds_immediately() {
        let path = std::env::temp_dir().join(format!("kadrin-ready-{}.txt", std::process::id()));
        std::fs::write(&path, b"ready").expect("a scratch handshake");
        assert!(wait_for_handshake(&path), "the helper is waiting");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_download_names_the_asset_by_its_version() {
        // The digest check only runs when GitHub gives one; a release without
        // one must still install rather than be refused.
        let release: ReleaseInfo = serde_json::from_str(
            r#"{
                "tag_name": "v1.2.3",
                "name": "Kadrin v1.2.3",
                "body": "",
                "html_url": "",
                "assets": [{
                    "name": "Kadrin.exe",
                    "browser_download_url": "https://example.invalid/Kadrin.exe",
                    "size": 100
                }]
            }"#,
        )
        .expect("a release without a digest parses");
        assert!(release.windows_asset().is_some());
    }

    #[test]
    fn powershell_quotes_single_quotes() {
        assert_eq!(
            powershell_quote(Path::new("C:\\Kadrin's\\app.exe")),
            "C:\\Kadrin''s\\app.exe"
        );
    }
}
