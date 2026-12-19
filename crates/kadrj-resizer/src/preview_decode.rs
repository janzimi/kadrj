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
}
