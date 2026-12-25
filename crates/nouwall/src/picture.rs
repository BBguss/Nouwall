//! Reading pictures with the Windows Imaging Component.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory, WICConvertBitmapSource,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_SET};

/// Pixels as blue, green, red, alpha; rows from top to bottom without gaps.
pub struct Picture {
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

pub fn decode(stream: &IStream) -> Result<Picture> {
    // SAFETY: plain COM calls; the buffer has the size that is passed.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromStream(stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let source: IWICBitmapSource = decoder.GetFrame(0)?.cast()?;
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &source)?;
        let mut size = (0, 0);
        source.GetSize(&mut size.0, &mut size.1)?;
        if size.0 == 0 || size.1 == 0 {
            return Err(E_INVALIDARG.into());
        }
        // The interface counts the bytes with 32 bits.
        let row = size.0.checked_mul(4).ok_or(E_OUTOFMEMORY)?;
        let bytes = row.checked_mul(size.1).ok_or(E_OUTOFMEMORY)?;
        let mut pixels = vec![0; bytes as usize];
        source.CopyPixels(std::ptr::null(), row, &mut pixels)?;
        Ok(Picture { size, pixels })
    }
}
