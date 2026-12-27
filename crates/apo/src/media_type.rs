use windows::Win32::Foundation::{E_POINTER, S_FALSE};
use windows::Win32::Media::Audio::Apo::{
    AUDIOMEDIATYPE_EQUAL_FORMAT_DATA, AUDIOMEDIATYPE_EQUAL_FORMAT_TYPES,
    AUDIOMEDIATYPE_EQUAL_FORMAT_USER_DATA, IAudioMediaType, IAudioMediaType_Impl,
    UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::core::{BOOL, Interface, Ref, Result, implement};

use crate::format::{self, StreamFormat};

const BYTES_PER_SAMPLE: u16 = 4;

#[implement(IAudioMediaType)]
struct FloatMediaType {
    wave: WAVEFORMATEXTENSIBLE,
    stream: StreamFormat,
}

/// A format to suggest to the audio engine instead of one that doesn't fit.
pub fn float_media_type(stream: StreamFormat) -> IAudioMediaType {
    let channels = stream.channels as u16;
    let frames_per_second = stream.frames_per_second as u32;
    let bytes_per_frame = channels * BYTES_PER_SAMPLE;
    let bits_per_sample = BYTES_PER_SAMPLE * 8;
    let wave = WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels,
            nSamplesPerSec: frames_per_second,
            nAvgBytesPerSec: frames_per_second * u32::from(bytes_per_frame),
            nBlockAlign: bytes_per_frame,
            wBitsPerSample: bits_per_sample,
            cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: bits_per_sample,
        },
        dwChannelMask: stream.channel_mask,
        SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    };
    FloatMediaType { wave, stream }.into()
}

#[allow(non_snake_case)]
impl IAudioMediaType_Impl for FloatMediaType_Impl {
    fn IsCompressedFormat(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn IsEqual(&self, other: Ref<IAudioMediaType>) -> Result<u32> {
        // SAFETY: `other` is live for the call.
        let other = unsafe { format::read(other.ok()?.as_raw()) };
        if other == Ok(self.stream) {
            Ok(AUDIOMEDIATYPE_EQUAL_FORMAT_TYPES
                | AUDIOMEDIATYPE_EQUAL_FORMAT_DATA
                | AUDIOMEDIATYPE_EQUAL_FORMAT_USER_DATA)
        } else {
            Err(S_FALSE.into())
        }
    }

    fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
        (&raw const self.wave.Format).cast_mut()
    }

    fn GetUncompressedAudioFormat(&self, format: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
        if format.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked above, and the caller owns the structure.
        unsafe {
            format.write(UNCOMPRESSEDAUDIOFORMAT {
                guidFormatType: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
                dwSamplesPerFrame: self.stream.channels,
                dwBytesPerSampleContainer: u32::from(BYTES_PER_SAMPLE),
                dwValidBitsPerSample: u32::from(BYTES_PER_SAMPLE) * 8,
                fFramesPerSecond: self.stream.frames_per_second,
                dwChannelMask: self.stream.channel_mask,
            });
        }
        Ok(())
    }
}
