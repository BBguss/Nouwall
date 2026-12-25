//! Listens to what the computer plays (WASAPI loopback) for shaders that react to
//! sound. It exists only while such a shader is visible. Samples go straight into
//! the analysis; nothing is stored or sent anywhere.

use std::slice;
use std::time::{Duration, Instant};

use nouwall_core::sound::{Analyzer, Sound};
use windows::core::{Error, Result, PWSTR};
use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

/// While it is quiet.
const QUIET_POLL: Duration = Duration::from_millis(50);
/// How often to look for another output device, and to try again after an error.
const DEVICE_CHECK: Duration = Duration::from_secs(2);
/// Room for sound between two polls, in 100 ns units.
const BUFFER: i64 = 2_000_000;
const TAG_FLOAT: u16 = 3;
const TAG_EXTENSIBLE: u16 = 0xFFFE;

fn default_device() -> Result<IMMDevice> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

fn id_of(device: &IMMDevice) -> Result<String> {
    unsafe {
        let id: PWSTR = device.GetId()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as *const _));
        Ok(text)
    }
}

/// What one output device plays.
struct Loopback {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    device: String,
    channels: usize,
    rate: u32,
}

impl Loopback {
    fn open() -> Result<Self> {
        let device = default_device()?;
        // SAFETY: the format is read before it is freed; it is as large as its
        // tag says.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let f = format.read_unaligned();
            let (tag, bits) = (f.wFormatTag, f.wBitsPerSample);
            let float = tag == TAG_FLOAT
                || (tag == TAG_EXTENSIBLE && format.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned().SubFormat.data1 == u32::from(TAG_FLOAT));
            let started = if float && bits == 32 {
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, BUFFER, 0, format, None)
            } else {
                // Windows mixes in 32 bit floating point; anything else is unheard of.
                Err(Error::from_hresult(E_NOTIMPL))
            };
            CoTaskMemFree(Some(format as *const _));
            started?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture, device: id_of(&device)?, channels: f.nChannels.into(), rate: f.nSamplesPerSec })
        }
    }

    fn read(&self, to: &mut Analyzer) -> Result<()> {
        // SAFETY: Windows gives `frames` samples of each channel until the release.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    to.push_silence(frames as usize);
                } else {
                    to.push(slice::from_raw_parts(data.cast::<f32>(), frames as usize * self.channels), self.channels);
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }

    /// Whether the user switched to another output device.
    fn is_outdated(&self) -> bool {
        default_device().and_then(|d| id_of(&d)).is_ok_and(|id| id != self.device)
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

pub struct Listener {
    stream: Option<Loopback>,
    analyzer: Analyzer,
    next: Instant,
    check: Instant,
    warned: bool,
}

impl Listener {
    pub fn new(now: Instant) -> Self {
        Self { stream: None, analyzer: Analyzer::new(48_000, now), next: now, check: now, warned: false }
    }

    /// When to call `poll` again.
    pub fn next(&self) -> Instant {
        self.next
    }

    /// Hear what was played since the last call, once per `frame`. Returns the
    /// result when it changed.
    pub fn poll(&mut self, now: Instant, frame: Duration) -> Option<&Sound> {
        // Together with the frame that is due now, not in a wake-up of its own.
        if now + frame / 2 < self.next {
            return None;
        }
        if now >= self.check {
            self.check = now + DEVICE_CHECK;
            if self.stream.as_ref().is_none_or(Loopback::is_outdated) {
                self.open(now);
            }
        }
        if let Some(Err(e)) = self.stream.as_ref().map(|s| s.read(&mut self.analyzer)) {
            log::info!("sound device gone: {e}");
            self.stream = None;
        }
        let changed = self.analyzer.update(now);
        self.next = now + if self.analyzer.is_silent() { QUIET_POLL } else { frame };
        changed.then(|| self.analyzer.sound())
    }

    fn open(&mut self, now: Instant) {
        self.stream = None;
        match Loopback::open() {
            Ok(s) => {
                log::info!("listening to the sound output: {} Hz, {} channels", s.rate, s.channels);
                self.analyzer = Analyzer::new(s.rate, now);
                self.stream = Some(s);
                self.warned = false;
            }
            // Normal on a computer without speakers: say it once.
            Err(e) if !self.warned => {
                log::warn!("cannot listen to the sound output: {e}");
                self.warned = true;
            }
            Err(_) => {}
        }
    }
}
