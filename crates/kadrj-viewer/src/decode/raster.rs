//! Raster, `HEIF`/`AVIF`, and pure-Rust `JXL` (`jxl-oxide`) decoding and header probing.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use jxl_oxide::JxlImage;
use kadrj_resizer::MessageLocale;
use kadrj_resizer::fs_ops::to_fs_path;
use kadrj_resizer::image_io::open_any_image;
use kadrj_resizer::preview_decode::read_image_dimensions;

use super::{DecodeError, RgbaFrame};

const JXL_CODESTREAM_MAGIC: [u8; 2] = [0xFF, 0x0A];
const JXL_CONTAINER_MAGIC: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

#[must_use]
pub fn has_jxl_signature(path: &Path) -> bool {
    let Ok(mut file) = File::open(to_fs_path(path)) else {
        return false;
    };
    let mut header = [0u8; 12];
    let Ok(read_len) = file.read(&mut header) else {
        return false;
    };
    (read_len >= 2 && header[..2] == JXL_CODESTREAM_MAGIC)
        || (read_len == 12 && header == JXL_CONTAINER_MAGIC)
}

fn is_jxl_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jxl"))
        || has_jxl_signature(path)
}

fn float_to_u8(sample: f32) -> u8 {
    if !sample.is_finite() {
        return 0;
    }
    (sample.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn decode_jxl_path(path: &Path) -> Result<RgbaFrame, DecodeError> {
    let fs_path = to_fs_path(path);
    let image = JxlImage::builder()
        .open(&fs_path)
        .map_err(|err| DecodeError::new(format!("JXL open failed: {err}")))?;

    let render = image
        .render_frame(0)
        .map_err(|err| DecodeError::new(format!("JXL render failed: {err}")))?;
    let fb = render.image_all_channels();
    let width = u32::try_from(fb.width()).map_err(|_| DecodeError::new("JXL width exceeds u32"))?;
    let height =
        u32::try_from(fb.height()).map_err(|_| DecodeError::new("JXL height exceeds u32"))?;
    let channels = fb.channels();
    let samples = fb.buf();

    let pixel_count = fb
        .width()
        .checked_mul(fb.height())
        .ok_or_else(|| DecodeError::new("JXL pixel count overflow"))?;
    let byte_len = pixel_count
        .checked_mul(4)
        .ok_or_else(|| DecodeError::new("JXL RGBA byte size overflow"))?;
    let mut rgba = Vec::with_capacity(byte_len);

    match channels {
        1 => {
            for &gray in samples.iter().take(pixel_count) {
                let lum = float_to_u8(gray);
                rgba.extend_from_slice(&[lum, lum, lum, 255]);
            }
        }
        2 => {
            for pair in samples.as_chunks::<2>().0.iter().take(pixel_count) {
                let lum = float_to_u8(pair[0]);
                rgba.extend_from_slice(&[lum, lum, lum, float_to_u8(pair[1])]);
            }
        }
        3 => {
            for triple in samples.as_chunks::<3>().0.iter().take(pixel_count) {
                rgba.extend_from_slice(&[
                    float_to_u8(triple[0]),
                    float_to_u8(triple[1]),
                    float_to_u8(triple[2]),
                    255,
                ]);
            }
        }
        4.. => {
            for chunk in samples.chunks_exact(channels).take(pixel_count) {
                rgba.extend_from_slice(&[
                    float_to_u8(chunk[0]),
                    float_to_u8(chunk[1]),
                    float_to_u8(chunk[2]),
                    float_to_u8(chunk[3]),
                ]);
            }
        }
        0 => return Err(DecodeError::new("JXL frame has zero channels")),
    }

    RgbaFrame::new(width, height, rgba)
}

fn probe_jxl_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    let fs_path = to_fs_path(path);
    let image = JxlImage::builder()
        .open(&fs_path)
        .map_err(|err| DecodeError::new(format!("JXL header probe failed: {err}")))?;
    Ok((image.width(), image.height()))
}

pub fn probe_raster_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    if is_jxl_path(path) {
        return probe_jxl_dimensions(path);
    }
    read_image_dimensions(path, MessageLocale::En).map_err(|err| DecodeError::new(err.to_string()))
}

pub fn decode_raster_path(path: &Path) -> Result<RgbaFrame, DecodeError> {
    if is_jxl_path(path) {
        return decode_jxl_path(path);
    }
    let img =
        open_any_image(path, MessageLocale::En).map_err(|err| DecodeError::new(err.to_string()))?;
    Ok(RgbaFrame::from_dynamic_image(&img))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{Rgba, RgbaImage};

    use super::{decode_raster_path, has_jxl_signature, probe_raster_dimensions};

    static RASTER_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = RASTER_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_raster_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn probes_and_decodes_png_to_rgba_frame() {
        let dir = TempDir::new("png");
        let path = dir.path.join("alpha.png");
        let mut img = RgbaImage::new(16, 10);
        img.put_pixel(0, 0, Rgba([12, 34, 56, 128]));
        img.save(&path).unwrap();

        assert_eq!(probe_raster_dimensions(&path).unwrap(), (16, 10));
        let frame = decode_raster_path(&path).unwrap();
        assert_eq!((frame.width, frame.height), (16, 10));
        assert_eq!(&frame.pixels[..4], &[12, 34, 56, 128]);
    }

    #[test]
    fn detects_jxl_codestream_and_container_signatures() {
        let dir = TempDir::new("jxl_sig");
        let codestream = dir.path.join("a.bin");
        let container = dir.path.join("b.bin");
        let plain = dir.path.join("c.bin");

        fs::write(&codestream, [0xFF, 0x0A, 0x00, 0x00]).unwrap();
        fs::write(
            &container,
            [
                0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
            ],
        )
        .unwrap();
        fs::write(&plain, b"not jxl").unwrap();

        assert!(has_jxl_signature(&codestream));
        assert!(has_jxl_signature(&container));
        assert!(!has_jxl_signature(&plain));
    }
}
