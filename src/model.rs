//! Screen descriptors shared by the recorder, the capture engine and the UI.
//!
//! Nothing here touches the Windows API: a display is plain data, so the
//! recording pipeline can be unit-tested on any platform.

/// A display rectangle in virtual-desktop pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Monitor {
    /// A primary display for a given resolution, used by tests and as a
    /// fallback when Windows does not report any display.
    pub fn primary(width: i32, height: i32) -> Self {
        Self {
            left: 0,
            top: 0,
            width,
            height,
        }
    }

    pub fn is_usable(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

/// Small and copyable: the UI choices travel through a lot of call sites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskFormat {
    Mp4,
    Mkv,
}

impl DiskFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskRecordingSettings {
    pub monitor: Monitor,
    pub output_dir: std::path::PathBuf,
    pub halo_enabled: bool,
    pub format: DiskFormat,
    pub fps: u32,
    /// Quality target, 40–95. It scales the video bitrate (and the live
    /// preview's JPEG quality), so higher is bigger and sharper.
    pub quality: u8,
    pub audio_bitrate: u32,
    pub audio: crate::audio::AudioPlan,
    pub system_gain: f32,
    pub mic_gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionState {
    #[default]
    Idle,
    Recording,
    Stopping,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recording => "recording",
            Self::Stopping => "stopping",
        }
    }
}
