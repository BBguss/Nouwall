//! Decoding pictures for wallpapers: turned the right way up, no larger in
//! memory than the monitor needs, and with limits on what a file may ask for.

use std::io::{self, BufWriter};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Limits, RgbaImage};

use crate::display::Display;
use crate::file_util::with_suffix;
use crate::motion::Motion;

/// Longest side accepted, in pixels.
const MAX_SIDE: u32 = 20_000;
/// Memory one decode may use.
const MAX_ALLOC: u64 = 512 << 20;
/// Largest texture every Direct3D 11 device can hold.
const MAX_TEXTURE: u32 = 8192;
/// Longest side of the picture that stands for a slideshow in the library.
pub const COVER_SIDE: u32 = 1280;

/// Rows of red, green, blue, alpha from top to bottom, 8 bits each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    /// A part of the picture; what lies outside is left out.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Picture {
        let (left, right) = (x.min(self.width), x.saturating_add(width).min(self.width));
        let (top, bottom) = (y.min(self.height), y.saturating_add(height).min(self.height));
        let at = |x: u32, y: u32| (y as usize * self.width as usize + x as usize) * 4;
        let rows = (top..bottom).flat_map(|y| &self.rgba[at(left, y)..at(right, y)]);
        Picture { width: right - left, height: bottom - top, rgba: rows.copied().collect() }
    }

    /// Put the first row at the bottom, as OpenGL and Shadertoy count them.
    pub fn flip_rows(&mut self) {
        let row = self.width as usize * 4;
        let (top, bottom) = self.rgba.split_at_mut(self.height as usize / 2 * row);
        for (a, b) in top.chunks_exact_mut(row).zip(bottom.chunks_exact_mut(row).rev()) {
            a.swap_with_slice(b);
        }
    }
}

/// `source` made smaller so that no side is longer than `longest`.
pub fn within(source: (u32, u32), longest: u32) -> (u32, u32) {
    let scale = f64::from(longest) / f64::from(source.0.max(source.1).max(1));
    if scale >= 1.0 {
        return source;
    }
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (side(source.0), side(source.1))
}

fn open(path: &Path) -> Result<impl ImageDecoder, String> {
    let mut reader = ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    reader.into_decoder().map_err(|e| e.to_string())
}

/// Width and height as shown, without decoding the picture.
pub fn size(path: &Path) -> Result<(u32, u32), String> {
    use image::metadata::Orientation::*;
    let mut d = open(path)?;
    let (w, h) = d.dimensions();
    let turned = matches!(d.orientation().unwrap_or(NoTransforms), Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH);
    Ok(if turned { (h, w) } else { (w, h) })
}

/// Size to keep of a `source` picture on a `target` monitor: one picture pixel
/// per monitor pixel at the largest size the placement and motion reach, never
/// more than the picture has.
pub fn needed(display: &Display, motion: &Motion, source: (u32, u32), target: (u32, u32)) -> (u32, u32) {
    let d = display.sanitized();
    let target = d.render_size(target);
    let (sw, sh) = (source.0.max(1) as f32, source.1.max(1) as f32);
    let (tw, th) = (target.0 as f32, target.1 as f32);
    use crate::display::Fit;
    let scale = match d.fit {
        Fit::Cover | Fit::Stretch => (tw / sw).max(th / sh),
        Fit::Contain => (tw / sw).min(th / sh),
        Fit::Center => 1.0,
    };
    let texture = MAX_TEXTURE as f32 / sw.max(sh);
    let scale = (scale * d.zoom * motion.max_zoom()).min(1.0).min(texture);
    (((sw * scale).round() as u32).max(1), ((sh * scale).round() as u32).max(1))
}

/// Decode a picture, scaled down to the size `fit` returns for its real size.
pub fn load(path: &Path, fit: impl FnOnce((u32, u32)) -> (u32, u32)) -> Result<Picture, String> {
    let mut decoder = open(path)?;
    let turn = decoder.orientation().map_err(|e| e.to_string())?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(turn);
    let source = (img.width(), img.height());
    let (w, h) = fit(source);
    let (w, h) = (w.clamp(1, source.0), h.clamp(1, source.1));
    if (w, h) != source {
        // Averages every source pixel: smooth, and fast enough for photos.
        img = img.thumbnail_exact(w, h);
    }
    let rgba = img.into_rgba8();
    Ok(Picture { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

fn save(path: &Path, encode: impl FnOnce(&mut BufWriter<std::fs::File>) -> image::ImageResult<()>) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = with_suffix(path, ".tmp");
    let written = std::fs::File::create(&tmp).and_then(|f| {
        let mut out = BufWriter::new(f);
        encode(&mut out).map_err(io::Error::other)?;
        out.into_inner().map(drop).map_err(|e| e.into_error())
    });
    written.and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

impl Picture {
    /// From the pixels of a Windows bitmap: BGRA, last row first, alpha unused.
    pub fn from_bitmap(width: u32, height: u32, bgra: &[u8]) -> Self {
        let rows = bgra.chunks_exact((width.max(1) * 4) as usize).rev();
        let rgba = rows.flat_map(|r| r.as_chunks::<4>().0).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        Self { width, height, rgba }
    }

    /// The other way round, see [`Self::from_bitmap`].
    pub fn to_bitmap(&self) -> Vec<u8> {
        let rows = self.rgba.chunks_exact((self.width.max(1) * 4) as usize).rev();
        rows.flat_map(|r| r.as_chunks::<4>().0).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }

    /// Whether every pixel is the same, as in a window that has not drawn.
    pub fn is_plain(&self) -> bool {
        let pixels = self.rgba.as_chunks::<4>().0;
        pixels.iter().all(|p| *p == pixels[0])
    }

    fn rgb(&self) -> Vec<u8> {
        self.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    }

    pub fn save_png(&self, path: &Path) -> io::Result<()> {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        save(path, |out| {
            PngEncoder::new_with_quality(out, CompressionType::Fast, FilterType::Adaptive).write_image(
                &self.rgb(),
                self.width,
                self.height,
                ColorType::Rgb8.into(),
            )
        })
    }

    pub fn save_jpeg(&self, path: &Path, quality: u8) -> io::Result<()> {
        save(path, |out| JpegEncoder::new_with_quality(out, quality).encode(&self.rgb(), self.width, self.height, ColorType::Rgb8.into()))
    }
}

/// Write a small JPEG of `from`, for the library preview of a slideshow whose
/// pictures stay in the user's own folder.
pub fn save_cover(from: &Path, to: &Path) -> Result<(), String> {
    let small = |(w, h): (u32, u32)| {
        let s = (COVER_SIDE as f32 / w.max(h) as f32).min(1.0);
        ((w as f32 * s) as u32, (h as f32 * s) as u32)
    };
    load(from, small)?.save_jpeg(to, 82).map_err(|e| e.to_string())
}

impl From<RgbaImage> for Picture {
    fn from(img: RgbaImage) -> Self {
        Self { width: img.width(), height: img.height(), rgba: img.into_raw() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Fit;
    use crate::motion::Style;
    use crate::testing::tmp;

    /// Left half red, right half blue.
    fn two_tone(w: u32, h: u32) -> Picture {
        RgbaImage::from_fn(w, h, |x, _| image::Rgba(if x < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })).into()
    }

    #[test]
    fn rows_are_turned_around() {
        for height in [1, 2, 3] {
            let rows: Vec<Vec<u8>> = (0..height).map(|y| vec![y; 8]).collect();
            let mut p = Picture { width: 2, height: height.into(), rgba: rows.concat() };
            p.flip_rows();
            assert_eq!(p.rgba, rows.into_iter().rev().collect::<Vec<_>>().concat());
        }
    }

    #[test]
    fn crop_stays_inside() {
        let p = Picture { width: 3, height: 2, rgba: (0..6).flat_map(|i| [i; 4]).collect() };
        let red = |p: Picture| (p.width, p.height, p.rgba.chunks(4).map(|c| c[0]).collect::<Vec<_>>());
        assert_eq!(red(p.crop(1, 0, 2, 2)), (2, 2, vec![1, 2, 4, 5]));
        assert_eq!(red(p.crop(2, 1, 9, 9)), (1, 1, vec![5]));
        assert_eq!(red(p.crop(7, 7, 1, 1)), (0, 0, vec![]));
    }

    #[test]
    fn within_keeps_the_shape() {
        assert_eq!(within((800, 600), 1920), (800, 600));
        assert_eq!(within((4000, 3000), 1000), (1000, 750));
        assert_eq!(within((9000, 1), 1000), (1000, 1));
    }

    #[test]
    fn saves_and_loads_every_format() {
        let dir = tmp("picture");
        let p = two_tone(64, 32);
        p.save_png(&dir.join("a.png")).unwrap();
        p.save_jpeg(&dir.join("a.jpg"), 90).unwrap();
        assert_eq!(load(&dir.join("a.png"), |s| s).unwrap(), p);
        let j = load(&dir.join("a.jpg"), |s| s).unwrap();
        assert!(j.rgba[0] > 200 && j.rgba[2] < 60 && j.rgba[3] == 255);
        // The content decides, not the name.
        std::fs::rename(dir.join("a.png"), dir.join("b.jpg")).unwrap();
        assert_eq!(size(&dir.join("b.jpg")).unwrap(), (64, 32));
        image::DynamicImage::ImageRgba8(RgbaImage::from_raw(64, 32, p.rgba.clone()).unwrap()).save(dir.join("c.webp")).unwrap();
        assert_eq!(load(&dir.join("c.webp"), |s| s).unwrap(), p);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_windows_bitmaps() {
        // Two rows, the lower one first: blue, green / red, white.
        let bgra = [255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0, 255, 255, 255, 0];
        let p = Picture::from_bitmap(2, 2, &bgra);
        assert_eq!(p.rgba, [255, 0, 0, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255]);
        assert!(!p.is_plain());
        assert_eq!(Picture::from_bitmap(2, 2, &p.to_bitmap()), p);
        assert!(Picture::from_bitmap(2, 1, &[7; 8]).is_plain());
    }

    #[test]
    fn large_pictures_shrink_to_the_monitor() {
        let dir = tmp("picture-large");
        two_tone(800, 400).save_png(&dir.join("a.png")).unwrap();
        let fit = |s| needed(&Display::default(), &Motion::default(), s, (200, 200));
        let p = load(&dir.join("a.png"), fit).unwrap();
        assert_eq!((p.width, p.height, p.rgba.len()), (400, 200, 400 * 200 * 4));
        assert_eq!(p.rgba[..3], [255, 0, 0]);
        save_cover(&dir.join("a.png"), &dir.join("cover.jpg")).unwrap();
        assert_eq!(size(&dir.join("cover.jpg")).unwrap(), (800, 400));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn needed_size_follows_placement_and_motion() {
        let (still, screen) = (Motion::default(), (1920, 1080));
        let d = Display::default();
        let photo = (6000, 4000);
        assert_eq!(needed(&d, &still, photo, screen), (1920, 1280));
        assert_eq!(needed(&Display { fit: Fit::Contain, ..d }, &still, photo, screen), (1620, 1080));
        assert_eq!(needed(&Display { zoom: 2.0, ..d }, &still, photo, screen), (3840, 2560));
        let zoom = Motion { style: Style::Zoom, amount: 0.1, seconds: 60.0 };
        assert_eq!(needed(&d, &zoom, photo, screen), (2112, 1408));
        // Never larger than the picture, and never larger than a texture may be.
        assert_eq!(needed(&d, &still, (640, 480), screen), (640, 480));
        assert_eq!(needed(&Display { fit: Fit::Center, ..d }, &still, (16000, 1000), screen).0, 8192);
        assert_eq!(needed(&Display { resolution: Some(540), ..d }, &still, photo, screen), (960, 640));
    }

    #[test]
    fn photos_are_turned_the_right_way_up() {
        let dir = tmp("picture-exif");
        two_tone(64, 32).save_jpeg(&dir.join("a.jpg"), 95).unwrap();
        // Insert an EXIF block that says "rotate 90 degrees clockwise".
        let jpeg = std::fs::read(dir.join("a.jpg")).unwrap();
        let mut exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        exif.extend([0, 6, 0, 0, 0, 0, 0, 0]);
        let turned: Vec<u8> = [&jpeg[..2], &exif, &jpeg[2..]].concat();
        std::fs::write(dir.join("b.jpg"), turned).unwrap();
        assert_eq!(size(&dir.join("b.jpg")).unwrap(), (32, 64));
        let p = load(&dir.join("b.jpg"), |s| s).unwrap();
        assert_eq!((p.width, p.height), (32, 64));
        // The red left half is on top now.
        assert!(p.rgba[0] > 200 && p.rgba[(63 * 32 * 4) as usize] < 60);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_files_are_errors() {
        let dir = tmp("picture-bad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), b"not a picture").unwrap();
        assert!(load(&dir.join("a.png"), |s| s).is_err());
        assert!(size(&dir.join("missing.png")).is_err());
        // A header that asks for 100000 x 100000 pixels.
        let mut png = Vec::new();
        two_tone(4, 4).save_png(&dir.join("b.png")).unwrap();
        png.extend(std::fs::read(dir.join("b.png")).unwrap());
        png[16..24].copy_from_slice(&[0, 1, 0x86, 0xa0, 0, 1, 0x86, 0xa0]);
        std::fs::write(dir.join("b.png"), png).unwrap();
        assert!(load(&dir.join("b.png"), |s| s).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
