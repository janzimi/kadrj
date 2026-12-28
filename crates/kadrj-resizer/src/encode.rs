//! Image encoding (JPG, PNG, WebP, AVIF) and atomic temporary-file commits.

use std::error::Error;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use image::DynamicImage;
use image::codecs::avif::AvifEncoder;
use image::codecs::png::PngEncoder;

use crate::fs_ops::{commit_temp_file, next_temp_path, to_fs_path};
use crate::image_io::flatten_to_rgb_white;
use crate::jpeg_opt::encode_jpeg_rgb;
use crate::settings::{MessageLocale, OutputFormat, ResizerSettings};

pub const WEBP_MAX_DIMENSION: u32 = 16_383;
const AVIF_ENCODE_SPEED: u8 = 10;

const fn avif_threads_for_cores(cores: usize) -> usize {
    if cores <= 2 {
        1
    } else {
        let half = cores / 2;
        if half > 6 { 6 } else { half }
    }
}

static AVIF_ENCODE_POOL: LazyLock<Option<rayon::ThreadPool>> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(2, NonZeroUsize::get);
    let threads = avif_threads_for_cores(cores);
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|idx| format!("kadrj-avif-{idx}"))
        .build()
        .ok()
});

fn encode_avif_with_pool<W: Write + Send>(
    img: &DynamicImage,
    writer: &mut W,
    quality: u8,
    has_alpha: bool,
) -> Result<(), Box<dyn Error>> {
    let run = || -> Result<(), String> {
        let encoder = AvifEncoder::new_with_speed_quality(writer, AVIF_ENCODE_SPEED, quality);
        let res = if has_alpha {
            img.to_rgba8().write_with_encoder(encoder)
        } else {
            img.to_rgb8().write_with_encoder(encoder)
        };
        res.map_err(|err| err.to_string())
    };
    match AVIF_ENCODE_POOL.as_ref() {
        Some(pool) => pool.install(run).map_err(Into::into),
        None => run().map_err(Into::into),
    }
}

fn image_has_transparency(img: &DynamicImage) -> bool {
    if !img.color().has_alpha() {
        return false;
    }
    match img {
        DynamicImage::ImageRgba8(buf) => buf
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] != 255),
        DynamicImage::ImageLumaA8(buf) => buf
            .as_raw()
            .as_chunks::<2>()
            .0
            .iter()
            .any(|px| px[1] != 255),
        _ => img
            .to_rgba8()
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] != 255),
    }
}

fn encode_webp_bytes(
    img: &DynamicImage,
    quality: u8,
    locale: MessageLocale,
) -> Result<Vec<u8>, Box<dyn Error>> {
    if img.width() > WEBP_MAX_DIMENSION || img.height() > WEBP_MAX_DIMENSION {
        return Err(locale
            .pick(
                "WebP не поддерживает изображения больше 16383 px по стороне",
                "WebP does not support dimensions larger than 16383 px",
            )
            .into());
    }
    let webp_data = if image_has_transparency(img) {
        let rgba = img.to_rgba8();
        webp::Encoder::from_rgba(rgba.as_raw(), rgba.width(), rgba.height())
            .encode(f32::from(quality))
    } else {
        let rgb = img.to_rgb8();
        webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height()).encode(f32::from(quality))
    };
    let bytes: &[u8] = &webp_data;
    if bytes.is_empty() {
        return Err(locale
            .pick(
                "Кодировщик WebP вернул пустой результат",
                "WebP encoder returned empty data",
            )
            .into());
    }
    Ok(bytes.to_vec())
}

pub fn encode_image_to_vec(
    img: &DynamicImage,
    format: OutputFormat,
    quality: u8,
    locale: MessageLocale,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let clamped_q = quality.clamp(1, 100);
    let has_alpha = image_has_transparency(img);
    let mut out = Vec::new();

    match format {
        OutputFormat::Jpg => {
            let flat = flatten_to_rgb_white(img);
            encode_jpeg_rgb(&flat, &mut out, clamped_q)?;
        }
        OutputFormat::Png => {
            let encoder = PngEncoder::new(&mut out);
            if has_alpha {
                img.to_rgba8().write_with_encoder(encoder)?;
            } else {
                img.to_rgb8().write_with_encoder(encoder)?;
            }
        }
        OutputFormat::Webp => {
            return encode_webp_bytes(img, clamped_q, locale);
        }
        OutputFormat::Avif => {
            encode_avif_with_pool(img, &mut out, clamped_q, has_alpha)?;
        }
    }

    Ok(out)
}

pub fn encode_image_to_path(
    img: &DynamicImage,
    path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
) -> Result<(), Box<dyn Error>> {
    let fs_path = to_fs_path(path);
    let quality = settings.quality.clamp(1, 100);
    let has_alpha = image_has_transparency(img);

    match settings.format {
        OutputFormat::Jpg => {
            let flat = flatten_to_rgb_white(img);
            let file = File::create(&fs_path)?;
            let mut writer = BufWriter::new(file);
            encode_jpeg_rgb(&flat, &mut writer, quality)?;
            writer.flush()?;
        }
        OutputFormat::Png => {
            let file = File::create(&fs_path)?;
            let mut writer = BufWriter::new(file);
            let encoder = PngEncoder::new(&mut writer);
            if has_alpha {
                img.to_rgba8().write_with_encoder(encoder)?;
            } else {
                img.to_rgb8().write_with_encoder(encoder)?;
            }
            writer.flush()?;
        }
        OutputFormat::Webp => {
            let bytes = encode_webp_bytes(img, quality, locale)?;
            fs::write(&fs_path, &bytes)?;
        }
        OutputFormat::Avif => {
            let file = File::create(&fs_path)?;
            let mut writer = BufWriter::new(file);
            encode_avif_with_pool(img, &mut writer, quality, has_alpha)?;
            writer.flush()?;
        }
    }

    Ok(())
}

pub fn encode_to_temp_file(
    img: &DynamicImage,
    parent: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
) -> Result<(PathBuf, u64), Box<dyn Error>> {
    let tmp_path = next_temp_path(parent);
    let fs_tmp = to_fs_path(&tmp_path);

    if let Err(err) = encode_image_to_path(img, &fs_tmp, settings, locale) {
        let _ = fs::remove_file(&fs_tmp);
        return Err(err);
    }

    let out_bytes = match fs::metadata(&fs_tmp) {
        Ok(meta) => meta.len(),
        Err(err) => {
            let _ = fs::remove_file(&fs_tmp);
            return Err(err.into());
        }
    };

    Ok((tmp_path, out_bytes))
}

pub fn save_image_atomic(
    img: &DynamicImage,
    target_path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
) -> Result<u64, Box<dyn Error>> {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let (tmp_path, out_bytes) = encode_to_temp_file(img, parent, settings, locale)?;
    commit_temp_file(&tmp_path, target_path)?;
    Ok(out_bytes)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{DynamicImage, GenericImageView, Rgb, RgbImage, Rgba, RgbaImage};

    use crate::settings::{MessageLocale, OutputFormat, ResizerSettings};

    use super::{
        WEBP_MAX_DIMENSION, avif_threads_for_cores, encode_image_to_path, encode_image_to_vec,
        image_has_transparency, save_image_atomic,
    };

    static ENCODE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = ENCODE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_encode_test_{label}_{}_{seq}",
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
    fn webp_dimension_limit_returns_error_without_panic() {
        let dir = TempDir::new("webp_limit");
        let out = dir.path().join("wide.webp");
        let huge = DynamicImage::ImageRgb8(RgbImage::new(WEBP_MAX_DIMENSION + 1, 1));
        let settings = ResizerSettings {
            format: OutputFormat::Webp,
            ..ResizerSettings::default()
        };

        let err = encode_image_to_path(&huge, &out, &settings, MessageLocale::En).unwrap_err();
        assert!(err.to_string().contains("16383"));
        assert!(!out.exists());
    }

    #[test]
    fn save_image_atomic_writes_jpg_png_and_webp() {
        let dir = TempDir::new("formats");
        let mut alpha = RgbaImage::new(4, 4);
        for px in alpha.pixels_mut() {
            *px = Rgba([0, 0, 0, 0]);
        }
        alpha.put_pixel(1, 0, Rgba([255, 0, 0, 255]));
        let img = DynamicImage::ImageRgba8(alpha);

        let jpg_path = dir.path().join("out.jpg");
        let jpg_cfg = ResizerSettings {
            format: OutputFormat::Jpg,
            quality: 100,
            ..ResizerSettings::default()
        };
        let jpg_len = save_image_atomic(&img, &jpg_path, &jpg_cfg, MessageLocale::En).unwrap();
        assert!(jpg_len > 0);
        let decoded_jpg = image::open(&jpg_path).unwrap().to_rgb8();
        let bg = decoded_jpg.get_pixel(0, 0).0;
        assert!(bg[0] >= 245 && bg[1] >= 245 && bg[2] >= 245);

        let png_path = dir.path().join("out.png");
        let png_cfg = ResizerSettings {
            format: OutputFormat::Png,
            ..ResizerSettings::default()
        };
        assert!(save_image_atomic(&img, &png_path, &png_cfg, MessageLocale::En).unwrap() > 0);
        assert_eq!(image::open(&png_path).unwrap().dimensions(), (4, 4));

        let webp_path = dir.path().join("out.webp");
        let webp_cfg = ResizerSettings {
            format: OutputFormat::Webp,
            quality: 85,
            ..ResizerSettings::default()
        };
        let solid = DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([30, 120, 210])));
        assert!(save_image_atomic(&solid, &webp_path, &webp_cfg, MessageLocale::En).unwrap() > 0);
        assert!(webp_path.is_file());
    }

    #[test]
    fn save_image_atomic_writes_avif() {
        let dir = TempDir::new("avif");
        let avif_path = dir.path().join("out.avif");
        let solid = DynamicImage::ImageRgb8(RgbImage::from_pixel(16, 16, Rgb([30, 120, 210])));
        let avif_cfg = ResizerSettings {
            format: OutputFormat::Avif,
            quality: 80,
            ..ResizerSettings::default()
        };

        let written = save_image_atomic(&solid, &avif_path, &avif_cfg, MessageLocale::En).unwrap();
        assert!(written > 12);
        let bytes = fs::read(&avif_path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
    }

    #[test]
    fn encode_image_to_vec_covers_all_formats_and_webp_limit() {
        let solid = DynamicImage::ImageRgb8(RgbImage::from_pixel(16, 16, Rgb([40, 140, 220])));

        let jpg = encode_image_to_vec(&solid, OutputFormat::Jpg, 85, MessageLocale::En).unwrap();
        assert_eq!(&jpg[..2], &[0xFF, 0xD8]);

        let png = encode_image_to_vec(&solid, OutputFormat::Png, 100, MessageLocale::En).unwrap();
        assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);

        let webp = encode_image_to_vec(&solid, OutputFormat::Webp, 80, MessageLocale::En).unwrap();
        assert_eq!(&webp[..4], b"RIFF");

        let avif = encode_image_to_vec(&solid, OutputFormat::Avif, 75, MessageLocale::En).unwrap();
        assert_eq!(&avif[4..8], b"ftyp");

        let huge = DynamicImage::ImageRgb8(RgbImage::new(WEBP_MAX_DIMENSION + 1, 1));
        let err =
            encode_image_to_vec(&huge, OutputFormat::Webp, 80, MessageLocale::En).unwrap_err();
        assert!(err.to_string().contains("16383"));
    }

    #[test]
    fn image_has_transparency_detects_opaque_rgba_buffers() {
        let opaque = DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 255])));
        assert!(!image_has_transparency(&opaque));

        let mut semi = RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 255]));
        semi.put_pixel(2, 1, Rgba([10, 20, 30, 200]));
        assert!(image_has_transparency(&DynamicImage::ImageRgba8(semi)));
    }

    #[test]
    fn avif_threads_for_cores_leaves_cpu_headroom() {
        assert_eq!(avif_threads_for_cores(1), 1);
        assert_eq!(avif_threads_for_cores(2), 1);
        assert_eq!(avif_threads_for_cores(4), 2);
        assert_eq!(avif_threads_for_cores(6), 3);
        assert_eq!(avif_threads_for_cores(8), 4);
        assert_eq!(avif_threads_for_cores(16), 6);
    }
}
