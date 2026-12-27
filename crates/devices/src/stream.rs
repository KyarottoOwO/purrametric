//! Recording from and playing to a device while other apps use it too.

use link::Event;
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_NOPERSIST, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
    IAudioClient, IAudioRenderClient, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::{
    SPEAKER_FRONT_CENTER, SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT, WAVE_FORMAT_EXTENSIBLE,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{Error, Result};

use crate::list::find;

/// Streams are always this; Windows converts from and to whatever the device uses.
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

const HNS_PER_MS: i64 = 10_000;

pub struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    ready: Event,
    silence: Vec<f32>,
}

impl Capture {
    pub fn open(device_id: &str) -> Result<Capture> {
        let (client, ready) = open(device_id, 20)?;
        // SAFETY: the client is initialized.
        let (capture, frames) = unsafe { (client.GetService()?, client.GetBufferSize()?) };
        Ok(Capture {
            client,
            capture,
            ready,
            silence: vec![0.0; frames as usize * CHANNELS],
        })
    }

    pub fn start(&self) -> Result<()> {
        // SAFETY: the client is initialized and has its event.
        unsafe { self.client.Start() }
    }

    /// Set whenever there is something to [`Capture::read`].
    pub fn ready(&self) -> &Event {
        &self.ready
    }

    /// Hands over everything recorded since the last call, as interleaved stereo. The second
    /// argument tells when some sound before it got lost.
    pub fn read(&mut self, mut each: impl FnMut(&[f32], bool)) -> Result<()> {
        // SAFETY: each buffer holds `frames` frames of the format asked for in `open`, and is
        // used only until it is released.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                (self.capture).GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let samples = frames as usize * CHANNELS;
                let is_lost = flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    let known = samples.min(self.silence.len());
                    each(&self.silence[..known], is_lost);
                } else {
                    each(std::slice::from_raw_parts(data.cast(), samples), is_lost);
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: stopping is allowed in every state.
        let _ = unsafe { self.client.Stop() };
    }
}

pub struct Playback {
    client: IAudioClient,
    render: IAudioRenderClient,
    ready: Event,
    buffer_frames: u32,
}

impl Playback {
    pub fn open(device_id: &str) -> Result<Playback> {
        let (client, ready) = open(device_id, 30)?;
        // SAFETY: the client is initialized.
        let (render, buffer_frames) = unsafe { (client.GetService()?, client.GetBufferSize()?) };
        Ok(Playback {
            client,
            render,
            ready,
            buffer_frames,
        })
    }

    pub fn start(&self) -> Result<()> {
        // SAFETY: the client is initialized and has its event.
        unsafe { self.client.Start() }
    }

    /// Set whenever there is room for more sound.
    pub fn ready(&self) -> &Event {
        &self.ready
    }

    /// Lets `fill` write the free part of the buffer, as interleaved stereo.
    pub fn write(&mut self, fill: impl FnOnce(&mut [f32])) -> Result<()> {
        // SAFETY: the buffer holds `free` frames of the format asked for in `open`, and is used
        // only until it is released.
        unsafe {
            let free = self.buffer_frames - self.client.GetCurrentPadding()?;
            if free == 0 {
                return Ok(());
            }
            let data = self.render.GetBuffer(free)?;
            if data.is_null() {
                return Err(Error::from(E_POINTER));
            }
            let samples = std::slice::from_raw_parts_mut(data.cast(), free as usize * CHANNELS);
            samples.fill(0.0);
            fill(samples);
            self.render.ReleaseBuffer(free, 0)
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        // SAFETY: stopping is allowed in every state.
        let _ = unsafe { self.client.Stop() };
    }
}

fn open(device_id: &str, buffer_ms: i64) -> Result<(IAudioClient, Event)> {
    let ready = Event::new().map_err(Error::from)?;
    let format = stereo_float();
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_NOPERSIST
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    // SAFETY: the format lives through the call, starts with a WAVEFORMATEX and says how long it
    // is; the event outlives the client, since both are kept together.
    unsafe {
        let client: IAudioClient = find(device_id)?.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            buffer_ms * HNS_PER_MS,
            0,
            (&raw const format).cast::<WAVEFORMATEX>(),
            None,
        )?;
        client.SetEventHandle(ready.raw())?;
        Ok((client, ready))
    }
}

fn stereo_float() -> WAVEFORMATEXTENSIBLE {
    let bytes_per_frame = (CHANNELS * size_of::<f32>()) as u16;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * u32::from(bytes_per_frame),
            nBlockAlign: bytes_per_frame,
            wBitsPerSample: 32,
            cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: 32,
        },
        dwChannelMask: if CHANNELS == 1 {
            SPEAKER_FRONT_CENTER
        } else {
            SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
        },
        SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    }
}
