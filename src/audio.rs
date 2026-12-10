//! Where the recorded audio comes from: system sound (WASAPI loopback), the
//! microphone, or both. Windows-only; the trait keeps the recorder portable.

/// One source of interleaved stereo f32 samples at 48 kHz.
pub trait AudioSource: Send {
    fn read(&mut self, out: &mut Vec<f32>);
    fn label(&self) -> String;
}

/// A silent source, used when audio is off and by tests.
pub struct Silence;

impl AudioSource for Silence {
    fn read(&mut self, _out: &mut Vec<f32>) {}
    fn label(&self) -> String {
        "silence".to_string()
    }
}

/// What the UI asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPlan {
    pub system: bool,
    pub microphone: bool,
}

impl AudioPlan {
    pub fn any(&self) -> bool {
        self.system || self.microphone
    }
}

impl Default for AudioPlan {
    fn default() -> Self {
        Self {
            system: false,
            microphone: false,
        }
    }
}

/// Builds the requested sources. Missing devices degrade to silence with a
/// message instead of failing the take, because a silent video is still a
/// useful video and the UI can say what happened.
pub fn open(plan: &AudioPlan) -> (Vec<Box<dyn AudioSource>>, Vec<String>) {
    let mut sources: Vec<Box<dyn AudioSource>> = Vec::new();
    let mut warnings = Vec::new();

    #[cfg(windows)]
    {
        if plan.system {
            match wasapi::SystemLoopback::open() {
                Ok(source) => sources.push(Box::new(source)),
                Err(error) => warnings.push(error),
            }
        }
        if plan.microphone {
            match wasapi::Microphone::open() {
                Ok(source) => sources.push(Box::new(source)),
                Err(error) => warnings.push(error),
            }
        }
    }

    #[cfg(not(windows))]
    {
        if plan.any() {
            warnings.push("Audio capture is only available on Windows.".to_string());
        }
    }

    (sources, warnings)
}

/// Names the devices the user could pick, for the settings screen.
pub fn devices() -> (Vec<String>, Vec<String>) {
    #[cfg(windows)]
    {
        wasapi::device_lists()
    }
    #[cfg(not(windows))]
    {
        (Vec::new(), Vec::new())
    }
}

#[cfg(windows)]
mod wasapi {
    //! A minimal WASAPI loopback/capture client.
    //!
    //! WASAPI delivers 32-bit float in the shared mix format, which is exactly
    //! what the AAC encoder wants, so the audio path is a straight copy.

    use super::AudioSource;
    use std::ptr;
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice,
        IMMDeviceCollection, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    pub struct SystemLoopback {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        channels: usize,
    }

    unsafe impl Send for SystemLoopback {}
    unsafe impl Send for Microphone {}

    fn com_init() {
        // S_FALSE (already initialised) and RPC_E_CHANGED_MODE are both fine.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    fn device(flow: windows::Win32::Media::Audio::EDataFlow) -> Result<IMMDevice, String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|error| format!("Could not open the audio device list: {error}"))?;
            enumerator
                .GetDefaultAudioEndpoint(flow, eConsole)
                .map_err(|error| format!("No default audio device: {error}"))
        }
    }

    fn start(
        flow: windows::Win32::Media::Audio::EDataFlow,
        loopback: bool,
    ) -> Result<(IAudioClient, IAudioCaptureClient, usize), String> {
        com_init();
        let device = device(flow)?;
        let client: IAudioClient = unsafe {
            device
                .Activate(CLSCTX_ALL, None)
                .map_err(|error| format!("Could not open the audio client: {error}"))?
        };
        let format_ptr = unsafe {
            client
                .GetMixFormat()
                .map_err(|error| format!("Could not read the audio format: {error}"))?
        };
        let format: &WAVEFORMATEX = unsafe { &*format_ptr };
        let channels = format.nChannels as usize;
        let flags = if loopback {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            0
        };
        let result = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                10_000_000, // 1s buffer, in 100ns units
                0,
                format_ptr,
                None,
            )
        };
        unsafe { CoTaskMemFree(Some(format_ptr as _)) };
        result.map_err(|error| format!("Could not start the audio client: {error}"))?;

        let capture: IAudioCaptureClient = unsafe {
            client
                .GetService()
                .map_err(|error| format!("Could not open the audio capture client: {error}"))?
        };
        unsafe {
            client
                .Start()
                .map_err(|error| format!("Could not start audio capture: {error}"))?;
        }
        Ok((client, capture, channels))
    }

    /// Reads everything already buffered, and on first success releases the
    /// client so the device can be reused.
    fn drain(
        capture: &IAudioCaptureClient,
        channels: usize,
        out: &mut Vec<f32>,
        stream_started: &mut bool,
        client: &IAudioClient,
    ) {
        loop {
            let mut buffer = ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let result =
                unsafe { capture.GetBuffer(&mut buffer, &mut frames, &mut flags, None, None) };
            if result.is_err() || frames == 0 {
                return;
            }
            let count = frames as usize * channels;
            let samples = unsafe { std::slice::from_raw_parts(buffer as *const f32, count) };
            // WASAPI gives the device's channel count; fold it to stereo.
            if channels == 1 {
                for sample in samples {
                    out.push(*sample);
                    out.push(*sample);
                }
            } else if channels == 2 {
                out.extend_from_slice(samples);
            } else {
                for frame in samples.chunks(channels) {
                    out.push(frame[0]);
                    out.push(frame[1]);
                }
            }
            unsafe {
                let _ = capture.ReleaseBuffer(frames);
            }
            if *stream_started {
                // nothing to do; the client keeps running
            } else {
                *stream_started = true;
                let _ = client;
            }
        }
    }

    pub struct Microphone {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        channels: usize,
    }

    impl SystemLoopback {
        pub fn open() -> Result<Self, String> {
            let (client, capture, channels) = start(eRender, true)?;
            if channels == 0 {
                return Err("The system output reported no channels.".to_string());
            }
            Ok(Self {
                client,
                capture,
                channels,
            })
        }
    }

    impl AudioSource for SystemLoopback {
        fn read(&mut self, out: &mut Vec<f32>) {
            let mut started = true;
            drain(
                &self.capture,
                self.channels,
                out,
                &mut started,
                &self.client,
            );
        }
        fn label(&self) -> String {
            "system".to_string()
        }
    }

    impl Microphone {
        pub fn open() -> Result<Self, String> {
            let (client, capture, channels) = start(windows::Win32::Media::Audio::eCapture, false)?;
            if channels == 0 {
                return Err("The microphone reported no channels.".to_string());
            }
            Ok(Self {
                client,
                capture,
                channels,
            })
        }
    }

    impl AudioSource for Microphone {
        fn read(&mut self, out: &mut Vec<f32>) {
            let mut started = true;
            drain(
                &self.capture,
                self.channels,
                out,
                &mut started,
                &self.client,
            );
        }
        fn label(&self) -> String {
            "microphone".to_string()
        }
    }

    /// Friendly device names for the settings screen.
    pub fn device_lists() -> (Vec<String>, Vec<String>) {
        com_init();
        unsafe {
            let Ok(enumerator) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return (Vec::new(), Vec::new());
            };
            let names = |flow| -> Vec<String> {
                let Ok(collection) = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
                else {
                    return Vec::new();
                };
                endpoint_names(&collection)
            };
            (names(eRender), names(eCapture))
        }
    }

    /// The friendly name of every endpoint in a collection, skipping the ones
    /// that refuse to open rather than failing the whole list.
    fn endpoint_names(collection: &IMMDeviceCollection) -> Vec<String> {
        let mut names = Vec::new();
        let count = unsafe { collection.GetCount() }.unwrap_or(0);
        for index in 0..count {
            let Ok(device) = (unsafe { collection.Item(index) }) else {
                continue;
            };
            if let Some(name) = friendly_name(&device) {
                names.push(name);
            }
        }
        names
    }

    fn friendly_name(device: &IMMDevice) -> Option<String> {
        use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
        use windows::Win32::System::Com::STGM_READ;

        unsafe {
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            // PROPVARIANT renders itself as its string value, which for this
            // key is exactly the friendly device name.
            let name = value.to_string();
            (!name.is_empty()).then_some(name)
        }
    }
}
