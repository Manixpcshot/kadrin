//! What Kadrin remembers between launches: where recordings go, whether the
//! halo is on, which container and which display the user prefers.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::DiskFormat;
use crate::session::default_output_dir;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub output_dir: String,
    pub halo: bool,
    pub format: String,
    pub fps: u32,
    pub monitor_index: usize,
    pub language: String,
    pub countdown: u32,
    pub remember_last_display: bool,
    /// "night", "dawn" or "auto" (follow Windows).
    pub theme: String,
    /// Simple mode hides the fine-grained controls.
    pub simple_mode: bool,
    pub quality: u8,
    pub audio_system: bool,
    pub audio_microphone: bool,
    pub audio_bitrate: u32,
    pub system_gain: f32,
    pub mic_gain: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output_dir: String::new(),
            halo: true,
            format: "mp4".to_string(),
            fps: 30,
            monitor_index: 0,
            language: "fa".to_string(),
            countdown: 3,
            remember_last_display: true,
            theme: "night".to_string(),
            simple_mode: true,
            quality: 82,
            audio_system: false,
            audio_microphone: false,
            audio_bitrate: 128_000,
            system_gain: 1.0,
            mic_gain: 1.0,
        }
    }
}

impl Settings {
    /// Never persisted empty: a fresh install lands in Videos/Kadrin.
    pub fn resolved_output_dir(&self) -> PathBuf {
        if self.output_dir.trim().is_empty() {
            default_output_dir(default_candidates())
        } else {
            PathBuf::from(self.output_dir.trim())
        }
    }

    pub fn disk_format(&self) -> DiskFormat {
        match self.format.to_ascii_lowercase().as_str() {
            "mkv" => DiskFormat::Mkv,
            _ => DiskFormat::Mp4,
        }
    }

    /// Repairs anything a hand-edited or older config file could contain.
    pub fn audio_plan(&self) -> crate::audio::AudioPlan {
        crate::audio::AudioPlan {
            system: self.audio_system,
            microphone: self.audio_microphone,
        }
    }

    pub fn sanitized(mut self) -> Self {
        if !matches!(self.fps, 15 | 24 | 30 | 60) {
            self.fps = 30;
        }
        if !matches!(self.theme.as_str(), "night" | "dawn" | "auto") {
            self.theme = "night".to_string();
        }
        self.quality = self.quality.clamp(40, 95);
        if !matches!(self.audio_bitrate, 64_000 | 96_000 | 128_000 | 192_000) {
            self.audio_bitrate = 128_000;
        }
        self.system_gain = self.system_gain.clamp(0.0, 2.0);
        self.mic_gain = self.mic_gain.clamp(0.0, 2.0);
        // Audio only travels in the MP4 container for now; do not offer an
        // option that would silently produce a silent file.
        if self.audio_system || self.audio_microphone {
            self.format = "mp4".to_string();
        }
        if !matches!(self.countdown, 0 | 3 | 5 | 10) {
            self.countdown = 3;
        }
        if !self.format.eq_ignore_ascii_case("mkv") {
            self.format = "mp4".to_string();
        }
        if self.language != "en" {
            self.language = "fa".to_string();
        }
        self
    }
}

pub fn default_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(videos) = dirs::video_dir() {
        candidates.push(videos.join("Kadrin"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join("Videos").join("Kadrin"));
        candidates.push(home);
    }
    candidates
}

pub fn settings_path(config_dir: Option<PathBuf>) -> PathBuf {
    config_dir
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_else(std::env::temp_dir))
        .join("Kadrin")
        .join("settings.json")
}

pub fn load_from(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|contents| serde_json::from_str::<Settings>(&contents).ok())
        .unwrap_or_default()
        .sanitized()
}

pub fn save_to(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let contents = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())?;
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_persian_mp4_with_the_halo_on() {
        let settings = Settings::default();
        assert_eq!(settings.language, "fa");
        assert_eq!(settings.format, "mp4");
        assert!(settings.halo);
        assert_eq!(settings.fps, 30);
    }

    #[test]
    fn an_empty_output_dir_falls_back_to_a_real_folder() {
        let settings = Settings::default();
        assert!(!settings.resolved_output_dir().as_os_str().is_empty());
    }

    #[test]
    fn a_custom_output_dir_is_respected() {
        let settings = Settings {
            output_dir: "/tmp/recordings".to_string(),
            ..Settings::default()
        };
        assert_eq!(
            settings.resolved_output_dir(),
            PathBuf::from("/tmp/recordings")
        );
    }

    #[test]
    fn odd_values_are_repaired_rather_than_rejected() {
        let repaired = Settings {
            fps: 17,
            format: "avi".to_string(),
            language: "xx".to_string(),
            countdown: 7,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(repaired.fps, 30);
        assert_eq!(repaired.format, "mp4");
        assert_eq!(repaired.language, "fa");
        assert_eq!(repaired.countdown, 3);
    }

    #[test]
    fn mkv_is_a_valid_choice() {
        let settings = Settings {
            format: "MKV".to_string(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(settings.disk_format(), DiskFormat::Mkv);
    }

    #[test]
    fn audio_forces_the_mp4_container() {
        let repaired = Settings {
            format: "mkv".to_string(),
            audio_microphone: true,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(
            repaired.format, "mp4",
            "MKV cannot carry the audio track yet"
        );
        let plan = repaired.audio_plan();
        assert!(plan.system || plan.microphone, "a source survives");
    }

    #[test]
    fn themes_are_limited_to_the_three_we_ship() {
        assert_eq!(
            Settings {
                theme: "dawn".to_string(),
                ..Settings::default()
            }
            .sanitized()
            .theme,
            "dawn"
        );
        assert_eq!(
            Settings {
                theme: "sunset".to_string(),
                ..Settings::default()
            }
            .sanitized()
            .theme,
            "night"
        );
    }

    #[test]
    fn gains_and_quality_are_clamped_not_rejected() {
        let repaired = Settings {
            quality: 200,
            system_gain: 9.0,
            mic_gain: -2.0,
            audio_bitrate: 12_345,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(repaired.quality, 95);
        assert!((repaired.system_gain - 2.0).abs() < f32::EPSILON);
        assert!(repaired.mic_gain.abs() < f32::EPSILON);
        assert_eq!(repaired.audio_bitrate, 128_000);
    }

    #[test]
    fn settings_round_trip_through_disk() {
        let dir = std::env::temp_dir().join(format!("kadrin-settings-{}", std::process::id()));
        let path = settings_path(Some(dir.clone()));
        let settings = Settings {
            halo: false,
            fps: 60,
            ..Settings::default()
        };
        save_to(&path, &settings).expect("settings are written");
        assert_eq!(load_from(&path), settings);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_file_degrades_to_defaults() {
        let dir = std::env::temp_dir().join(format!("kadrin-broken-{}", std::process::id()));
        let path = settings_path(Some(dir.clone()));
        // `settings_path` nests a `Kadrin` folder; make the real parent.
        std::fs::create_dir_all(path.parent().expect("settings path has a parent"))
            .expect("temp dir");
        std::fs::write(&path, "{ not json").expect("write");
        assert_eq!(
            load_from(&path),
            Settings::default(),
            "a broken file is ignored"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
