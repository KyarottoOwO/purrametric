use std::ffi::c_void;
use std::ops::RangeInclusive;

use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::Audio::Apo::{
    APOERR_FORMAT_NOT_SUPPORTED, IAudioMediaType, UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::core::{HRESULT, Interface};

const CHANNELS: RangeInclusive<u32> = 1..=256;
const FRAMES_PER_SECOND: RangeInclusive<f32> = 4_000.0..=768_000.0;

/// The audio engine works with interleaved 32-bit float samples only, so this is all that differs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StreamFormat {
    pub channels: u32,
    pub channel_mask: u32,
    pub frames_per_second: f32,
}

/// # Safety
/// `media_type` must be null or a live `IAudioMediaType`. It is only borrowed.
pub unsafe fn read(media_type: *mut c_void) -> Result<StreamFormat, HRESULT> {
    // SAFETY: promised by the caller.
    let media_type = unsafe { IAudioMediaType::from_raw_borrowed(&media_type) }.ok_or(E_POINTER)?;
    let mut raw = UNCOMPRESSEDAUDIOFORMAT::default();
    // SAFETY: the structure outlives the call.
    unsafe { media_type.GetUncompressedAudioFormat(&mut raw) }.map_err(|error| error.code())?;

    let is_float = raw.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        && raw.dwBytesPerSampleContainer == 4
        && raw.dwValidBitsPerSample == 32;
    let is_sane = CHANNELS.contains(&raw.dwSamplesPerFrame)
        && FRAMES_PER_SECOND.contains(&raw.fFramesPerSecond);
    if !is_float || !is_sane {
        return Err(APOERR_FORMAT_NOT_SUPPORTED);
    }
    Ok(StreamFormat {
        channels: raw.dwSamplesPerFrame,
        channel_mask: raw.dwChannelMask,
        frames_per_second: raw.fFramesPerSecond,
    })
}
