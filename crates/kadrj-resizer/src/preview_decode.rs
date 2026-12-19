//! Fast header-only dimension probing (EXIF-aware) and bounded preview decoding.

use std::error::Error;
use std::fs;
use std::path::Path;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};
use libheif_rs::HeifContext;

use crate::fs_ops::to_fs_path;
use crate::image_io::{has_ftyp_signature, open_any_image};
use crate::resize::resize_to_target;
use crate::settings::{MessageLocale, ResizeMode};

fn swaps_axes(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

fn read_standard_dimensions(file_path: &Path) -> Result<(u32, u32), Box<dyn Error>> {
    let fs_path = to_fs_path(file_path);
    let mut decoder = ImageReader::open(&fs_path)?
        .with_guessed_format()?
        .into_decoder()?;
    let (width, height) = decoder.dimensions();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    if swaps_axes(orientation) {
        Ok((height, width))
    } else {
        Ok((width, height))
    }
}

fn read_heif_dimensions(file_path: &Path) -> Result<(u32, u32), Box<dyn Error>> {
    let bytes = fs::read(to_fs_path(file_path))?;
    let ctx = HeifContext::read_from_bytes(&bytes)?;
    let handle = ctx.primary_image_handle()?;
    Ok((handle.width(), handle.height()))
}

pub fn read_image_dimensions(
    file_path: &Path,
    locale: MessageLocale,
) -> Result<(u32, u32), Box<dyn Error>> {
    match read_standard_dimensions(file_path) {
        Ok(dims) => Ok(dims),
        Err(std_err) => {
            if !has_ftyp_signature(file_path) {
                let prefix = locale.pick(
                    "Не удалось прочитать размеры изображения",
                    "Failed to read image dimensions",
                );
                return Err(format!("{prefix} ({std_err})").into());
            }
            read_heif_dimensions(file_path).map_err(|heic_err| {
                let prefix = locale.pick(
                    "Не удалось прочитать размеры изображения",
                    "Failed to read image dimensions",
                );
                format!("{prefix} ({std_err}; HEIC: {heic_err})").into()
            })
        }
    }
}

pub fn decode_preview_image(
    file_path: &Path,
    max_side: u32,
    locale: MessageLocale,
) -> Result<DynamicImage, Box<dyn Error>> {
    let img = open_any_image(file_path, locale)?;
    Ok(resize_to_target(
        img,
        max_side.max(1),
        ResizeMode::MaxSide,
        true,
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{Rgb, RgbImage};

    use crate::jpeg_opt::encode_jpeg_rgb_to_vec;
    use crate::settings::MessageLocale;

    use super::{decode_preview_image, read_image_dimensions};

    static PREVIEW_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = PREVIEW_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_preview_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn read_image_dimensions_and_decode_preview_bound_max_side() {
        let dir = TempDir::new("preview");
        let path = dir.path().join("sample.png");
        RgbImage::from_pixel(320, 160, Rgb([40, 120, 200]))
            .save(&path)
            .unwrap();

        assert_eq!(
            read_image_dimensions(&path, MessageLocale::En).unwrap(),
            (320, 160)
        );

        let thumb = decode_preview_image(&path, 128, MessageLocale::En).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (128, 64));

        let unchanged = decode_preview_image(&path, 512, MessageLocale::En).unwrap();
        assert_eq!((unchanged.width(), unchanged.height()), (320, 160));
    }

    #[test]
    fn read_image_dimensions_applies_exif_axis_swap_and_guards_heif_fallback() {
        let dir = TempDir::new("exif_ftyp");
        let rotated_path = dir.path().join("rotated.jpg");
        let raw_jpeg =
            encode_jpeg_rgb_to_vec(&RgbImage::from_pixel(32, 16, Rgb([10, 20, 30])), 90).unwrap();
        assert_eq!(&raw_jpeg[..2], &[0xFF, 0xD8]);

        let exif_app1: [u8; 36] = [
            0xFF, 0xE1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 0x2A, 0, 0, 0, 8,
            0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0,
        ];
        let mut with_exif = Vec::with_capacity(raw_jpeg.len() + exif_app1.len());
        with_exif.extend_from_slice(&raw_jpeg[..2]);
        with_exif.extend_from_slice(&exif_app1);
        with_exif.extend_from_slice(&raw_jpeg[2..]);
        fs::write(&rotated_path, with_exif).unwrap();

        assert_eq!(
            read_image_dimensions(&rotated_path, MessageLocale::En).unwrap(),
            (16, 32)
        );

        let broken_path = dir.path().join("broken.jpg");
        fs::write(&broken_path, b"not a valid jpeg").unwrap();
        let err = read_image_dimensions(&broken_path, MessageLocale::En).unwrap_err();
        assert!(!err.to_string().contains("HEIC:"));
    }
}
