//! Pure helpers around a recording: file naming, the partial-file dance that
//! keeps a crashed recording from looking finished, and the settings the UI
//! sends down. No Windows calls, so everything here is unit-tested.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};

use crate::model::DiskFormat;

/// Timestamped file name, e.g. `Kadrin-2026-12-09_14-03-22.mp4`.
pub fn output_path(directory: &Path, format: DiskFormat) -> PathBuf {
    output_path_at(directory, format, &Local::now())
}

// `output_path` is the only caller in the app; the `_at` form exists so tests
// can pin the timestamp.

pub fn output_path_at(directory: &Path, format: DiskFormat, at: &DateTime<Local>) -> PathBuf {
    let stamp = at.format("%Y-%m-%d_%H-%M-%S").to_string();
    directory.join(format!("Kadrin-{stamp}.{}", format.extension()))
}

/// Recording writes to `<name>.partial` and renames on success, so an
/// interrupted run never leaves a playable-looking truncated file behind.
pub fn partial_path(final_path: &Path, format: DiskFormat) -> PathBuf {
    final_path.with_extension(format!("{}.partial", format.extension()))
}

/// Where recordings land by default: Videos/Kadrin, then the home folder.
pub fn default_output_dir(candidates: impl IntoIterator<Item = PathBuf>) -> PathBuf {
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(std::env::temp_dir)
}

/// Rounds a frame count to whole seconds, as the UI shows them.
pub fn seconds_for_frames(frames: usize, fps: u32) -> u64 {
    if fps == 0 {
        return 0;
    }
    (frames as u64) / u64::from(fps)
}

/// `00:42` / `1:02:03` — the compact clock the popup uses.
pub fn clock(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

/// Rough size estimate so the UI can warn before a long capture fills the disk.
/// JPEG at quality 82 lands near 0.1 bytes per pixel per frame.
pub fn estimated_bytes(width: u32, height: u32, seconds: u64, fps: u32) -> u64 {
    let per_frame = u64::from(width) * u64::from(height) / 10;
    per_frame
        .saturating_mul(u64::from(fps))
        .saturating_mul(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn fixed() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 9, 14, 3, 22)
            .single()
            .expect("a valid local timestamp")
    }

    #[test]
    fn file_names_are_timestamped_and_extension_matched() {
        let path = output_path_at(Path::new("/videos"), DiskFormat::Mp4, &fixed());
        assert_eq!(
            path,
            PathBuf::from("/videos/Kadrin-2026-12-09_14-03-22.mp4")
        );
        let path = output_path_at(Path::new("/videos"), DiskFormat::Mkv, &fixed());
        assert_eq!(
            path,
            PathBuf::from("/videos/Kadrin-2026-12-09_14-03-22.mkv")
        );
    }

    #[test]
    fn partial_files_keep_the_real_extension_visible() {
        let final_path = PathBuf::from("/v/Kadrin-x.mp4");
        assert_eq!(
            partial_path(&final_path, DiskFormat::Mp4),
            PathBuf::from("/v/Kadrin-x.mp4.partial")
        );
    }

    #[test]
    fn the_first_candidate_directory_wins() {
        let chosen = default_output_dir(vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(chosen, PathBuf::from("/a"));
    }

    #[test]
    fn the_clock_is_compact_until_an_hour_passes() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(42), "00:42");
        assert_eq!(clock(605), "10:05");
        assert_eq!(clock(3723), "1:02:03");
    }

    #[test]
    fn seconds_follow_the_frame_rate() {
        assert_eq!(seconds_for_frames(90, 30), 3);
        assert_eq!(seconds_for_frames(90, 0), 0);
    }

    #[test]
    fn size_estimates_grow_with_resolution_and_time() {
        let small = estimated_bytes(1280, 720, 60, 30);
        let large = estimated_bytes(3840, 2160, 60, 30);
        assert!(large > small);
        assert!(estimated_bytes(1920, 1080, 0, 30) == 0);
    }
}
