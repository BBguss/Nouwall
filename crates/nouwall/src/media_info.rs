//! Read resolution, frame rate and codec of a video file through Media Foundation.

use std::path::Path;
use std::sync::Once;

use nouwall_core::{Codec, VideoMeta};
use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;

use crate::util::hstring;

/// Start Media Foundation when the first video needs it.
pub fn startup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } {
            log::error!("Media Foundation: {e}");
        }
    });
}

fn has_decoder(codec: Codec) -> bool {
    let subtype = match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
        Codec::Vp9 => MFVideoFormat_VP90,
        Codec::Av1 => MFVideoFormat_AV1,
    };
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype };
    let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_HARDWARE;
    let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
    // SAFETY: the call fills in an array of `count` interfaces that belongs to
    // us; each is released once, then the array itself.
    unsafe {
        let found = MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, flags, Some(&input), None, &mut list, &mut count);
        if !list.is_null() {
            for i in 0..count as usize {
                drop(list.add(i).read());
            }
            CoTaskMemFree(Some(list.cast()));
        }
        // Not knowing is no reason to warn.
        found.is_err() || count > 0
    }
}

/// Codecs that need an extension from the Store, or a different video.
pub fn missing_decoders() -> Vec<Codec> {
    Codec::ALL.into_iter().filter(|c| !has_decoder(*c)).collect()
}

fn codec_from_subtype(g: GUID) -> Option<Codec> {
    if g == MFVideoFormat_H264 || g == MFVideoFormat_H264_ES {
        Some(Codec::H264)
    } else if g == MFVideoFormat_HEVC || g == MFVideoFormat_HEVC_ES {
        Some(Codec::Hevc)
    } else if g == MFVideoFormat_VP90 {
        Some(Codec::Vp9)
    } else if g == MFVideoFormat_AV1 {
        Some(Codec::Av1)
    } else {
        None
    }
}

fn aperture(ty: &IMFMediaType) -> Option<(u32, u32)> {
    for key in [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE] {
        let mut area = MFVideoArea::default();
        let buf = unsafe {
            std::slice::from_raw_parts_mut(&mut area as *mut MFVideoArea as *mut u8, std::mem::size_of::<MFVideoArea>())
        };
        if unsafe { ty.GetBlob(key, buf, None) }.is_ok() && area.Area.cx > 0 && area.Area.cy > 0 {
            return Some((area.Area.cx as u32, area.Area.cy as u32));
        }
    }
    None
}

pub fn read(path: &Path) -> windows::core::Result<VideoMeta> {
    startup();
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&hstring(&path.to_string_lossy()), None)?;
        let ty = reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0)?;
        let size = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (mut width, mut height) = ((size >> 32) as u32, size as u32);
        // FRAME_SIZE is the coded size (e.g. 2176 lines for 4K HEVC, padded to
        // the macroblock grid); the display aperture holds the visible size.
        if let Some((w, h)) = aperture(&ty) {
            (width, height) = (w, h);
        }
        let fps = ty
            .GetUINT64(&MF_MT_FRAME_RATE)
            .map(|r| {
                let (num, den) = ((r >> 32) as u32, (r as u32).max(1));
                (num as f64 / den as f64).round() as u32
            })
            .unwrap_or(0);
        let codec = ty.GetGUID(&MF_MT_SUBTYPE).ok().and_then(codec_from_subtype);
        Ok(VideoMeta { width, height, fps, codec })
    }
}
