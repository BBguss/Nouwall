//! Reading pictures with the Windows Imaging Component.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::E_OUTOFMEMORY;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory, WICBitmapInterpolationModeFant,
    WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_SET};

/// Pixels as blue, green, red, alpha; rows from top to bottom without gaps.
pub struct Picture {
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

/// The largest size with the shape of `size` that covers `needed` without being
/// larger than the picture itself.
fn reduced(size: (u32, u32), needed: (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(needed.0) / f64::from(size.0)).max(f64::from(needed.1) / f64::from(size.1));
    if scale >= 1.0 {
        return size;
    }
    let side = |s: u32| ((f64::from(s) * scale).ceil() as u32).max(1);
    (side(size.0), side(size.1))
}

/// Decode a picture. With `needed` it is made smaller while decoding when it has
/// more pixels than it takes to cover that size.
pub fn decode(stream: &IStream, needed: Option<(u32, u32)>) -> Result<Picture> {
    // SAFETY: plain COM calls; the buffer has the size that is passed.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromStream(stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let mut source: IWICBitmapSource = decoder.GetFrame(0)?.cast()?;
        let mut size = (0, 0);
        source.GetSize(&mut size.0, &mut size.1)?;
        if size.0 == 0 || size.1 == 0 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let small = needed.map_or(size, |n| reduced(size, n));
        if small != size {
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&source, small.0, small.1, WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &source)?;
        let row = small.0.checked_mul(4).ok_or(E_OUTOFMEMORY)?;
        // The interface counts the bytes with 32 bits.
        let bytes = row.checked_mul(small.1).ok_or(E_OUTOFMEMORY)?;
        let mut pixels = vec![0; bytes as usize];
        source.CopyPixels(std::ptr::null(), row, &mut pixels)?;
        Ok(Picture { size: small, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_pictures_shrink_until_they_just_cover() {
        assert_eq!(reduced((3840, 2160), (1920, 1080)), (1920, 1080));
        assert_eq!(reduced((4000, 3000), (1920, 1080)), (1920, 1440));
        assert_eq!(reduced((1000, 5000), (1920, 1080)), (1000, 5000));
        assert_eq!(reduced((800, 600), (1920, 1080)), (800, 600));
    }
}
