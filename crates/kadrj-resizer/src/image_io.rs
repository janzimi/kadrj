//! Image decoding (standard formats with EXIF orientation + libheif fallback) and alpha flattening.

use std::error::Error;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, RgbaImage};
use libheif_rs::{ColorSpace, HeifContext, LibHeif, RgbChroma};

use crate::fs_ops::to_fs_path;
use crate::settings::MessageLocale;

fn open_standard_image(file_path: &Path) -> Result<DynamicImage, Box<dyn Error>> {
    let fs_path = to_fs_path(file_path);
    let mut decoder = ImageReader::open(&fs_path)?
        .with_guessed_format()?
        .into_decoder()?;

    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);

    Ok(img)
}

pub(crate) fn decode_heif_bytes(
    bytes: &[u8],
    locale: MessageLocale,
) -> Result<DynamicImage, Box<dyn Error>> {
    let ctx = HeifContext::read_from_bytes(bytes)?;
    let handle = ctx.primary_image_handle()?;

    let has_alpha = handle.has_alpha_channel();
    let (chroma, channels) = if has_alpha {
        (RgbChroma::Rgba, 4usize)
    } else {
        (RgbChroma::Rgb, 3usize)
    };

    let lib_heif = LibHeif::new();
    let heif_img = lib_heif.decode(&handle, ColorSpace::Rgb(chroma), None)?;

    let planes = heif_img.planes();
    let interleaved = planes.interleaved.ok_or(locale.pick(
        "Не удалось получить пиксельные данные из HEIC/AVIF",
        "Failed to get pixel data from HEIC/AVIF",
    ))?;

    let width = interleaved.width;
    let height = interleaved.height;
    let stride = interleaved.stride;
    let data = interleaved.data;

    let row_bytes = (width as usize).checked_mul(channels).ok_or(locale.pick(
        "Переполнение размера строки изображения",
        "Image row size overflow",
    ))?;
    let total_bytes = row_bytes.checked_mul(height as usize).ok_or(locale.pick(
        "Переполнение размера буфера изображения",
        "Image buffer size overflow",
    ))?;

    let mut buf = Vec::with_capacity(total_bytes);
    for y in 0..(height as usize) {
        let start = y * stride;
        let row = data.get(start..start + row_bytes).ok_or(locale.pick(
            "Некорректный размер буфера HEIC/AVIF",
            "Invalid HEIC/AVIF buffer size",
        ))?;
        buf.extend_from_slice(row);
    }

    if has_alpha {
        RgbaImage::from_raw(width, height, buf)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| {
                locale
                    .pick(
                        "Не удалось собрать RGBA-изображение из буфера HEIC/AVIF",
                        "Failed to build RGBA image from HEIC/AVIF buffer",
                    )
                    .into()
            })
    } else {
        RgbImage::from_raw(width, height, buf)
            .map(DynamicImage::ImageRgb8)
            .ok_or_else(|| {
                locale
                    .pick(
                        "Не удалось собрать RGB-изображение из буфера HEIC/AVIF",
                        "Failed to build RGB image from HEIC/AVIF buffer",
                    )
                    .into()
            })
    }
}

fn open_heic_image(
    file_path: &Path,
    locale: MessageLocale,
) -> Result<DynamicImage, Box<dyn Error>> {
    let bytes = fs::read(to_fs_path(file_path))?;
    decode_heif_bytes(&bytes, locale)
}

fn is_heif_brand(brand: &[u8]) -> bool {
    matches!(
        brand,
        b"heic"
            | b"heix"
            | b"hevc"
            | b"hevx"
            | b"heim"
            | b"heis"
            | b"hevm"
            | b"hevs"
            | b"mif1"
            | b"msf1"
            | b"miaf"
            | b"avif"
            | b"avis"
    )
}

fn has_heif_ftyp_bytes(header: &[u8]) -> bool {
    if header.len() < 12 || &header[4..8] != b"ftyp" {
        return false;
    }
    if is_heif_brand(&header[8..12]) {
        return true;
    }
    if header.len() < 16 {
        return false;
    }
    let box_size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let scan_end = if box_size >= 16 {
        box_size.min(header.len())
    } else {
        header.len()
    };
    for brand in header[16..scan_end].as_chunks::<4>().0 {
        if is_heif_brand(brand) {
            return true;
        }
    }
    false
}

#[must_use]
pub fn has_ftyp_signature(file_path: &Path) -> bool {
    // ISO BMFF `ftyp` brand guard prevents passing corrupted files or MP4/MOV video into libheif.
    let Ok(mut file) = File::open(to_fs_path(file_path)) else {
        return false;
    };
    let mut header = [0u8; 64];
    let mut filled = 0usize;
    while filled < header.len() {
        match file.read(&mut header[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    has_heif_ftyp_bytes(&header[..filled])
}

pub fn open_any_image(
    file_path: &Path,
    locale: MessageLocale,
) -> Result<DynamicImage, Box<dyn Error>> {
    match open_standard_image(file_path) {
        Ok(img) => Ok(img),
        Err(std_err) => {
            if !has_ftyp_signature(file_path) {
                let prefix = locale.pick("Не удалось открыть файл", "Failed to open file");
                return Err(format!("{prefix} ({std_err})").into());
            }
            open_heic_image(file_path, locale).map_err(|heic_err| {
                let prefix = locale.pick("Не удалось открыть файл", "Failed to open file");
                format!("{prefix} ({std_err}; HEIC: {heic_err})").into()
            })
        }
    }
}

#[must_use]
pub fn flatten_to_rgb_white(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }

    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut out = RgbImage::new(width, height);

    for (src, dst) in rgba.pixels().zip(out.pixels_mut()) {
        let alpha = u16::from(src[3]);
        let inv_alpha = 255 - alpha;
        let red = ((u16::from(src[0]) * alpha + 255 * inv_alpha + 127) / 255) as u8;
        let green = ((u16::from(src[1]) * alpha + 255 * inv_alpha + 127) / 255) as u8;
        let blue = ((u16::from(src[2]) * alpha + 255 * inv_alpha + 127) / 255) as u8;
        *dst = Rgb([red, green, blue]);
    }

    out
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{DynamicImage, Rgba, RgbaImage};

    use crate::settings::MessageLocale;

    use super::{flatten_to_rgb_white, has_ftyp_signature, open_any_image};

    static IO_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = IO_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_io_test_{label}_{}_{seq}",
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
    fn ftyp_signature_check_guards_libheif_fallback() {
        let dir = TempDir::new("ftyp");
        let broken = dir.path().join("broken.jpg");
        let fake_heic = dir.path().join("sample.heic");
        let fake_avif = dir.path().join("sample.avif");
        let mp4_video = dir.path().join("clip.mp4");
        let short_file = dir.path().join("short.bin");

        fs::write(&broken, b"not a valid jpeg").unwrap();
        fs::write(&fake_heic, b"\x00\x00\x00\x18ftypheic").unwrap();
        fs::write(&fake_avif, b"\x00\x00\x00\x18ftypisom\x00\x00\x00\x00avif").unwrap();
        fs::write(&mp4_video, b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00isom").unwrap();
        fs::write(&short_file, b"ftyp").unwrap();

        assert!(!has_ftyp_signature(&broken));
        assert!(has_ftyp_signature(&fake_heic));
        assert!(has_ftyp_signature(&fake_avif));
        assert!(!has_ftyp_signature(&mp4_video));
        assert!(!has_ftyp_signature(&short_file));

        let err = open_any_image(&broken, MessageLocale::En).unwrap_err();
        assert!(!err.to_string().contains("HEIC:"));
    }

    #[test]
    fn flatten_to_rgb_white_composites_transparency() {
        let mut rgba = RgbaImage::new(2, 1);
        rgba.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        rgba.put_pixel(1, 0, Rgba([255, 0, 0, 255]));

        let flat = flatten_to_rgb_white(&DynamicImage::ImageRgba8(rgba));
        assert_eq!(flat.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(flat.get_pixel(1, 0).0, [255, 0, 0]);
    }
}
