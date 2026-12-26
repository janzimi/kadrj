//! Pure-Rust image-to-PDF assembly with natural sorting and streaming output.

use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use image::DynamicImage;
use lopdf::{Dictionary, Document, Object, Stream};

use crate::fs_ops::{commit_temp_file, next_temp_path, to_fs_path};
use crate::image_io::{flatten_to_rgb_white, open_any_image};
use crate::jpeg_opt::encode_jpeg_rgb;
use crate::pdf_render::is_pdf_path;
use crate::resize::{resize_rgb_fast, resize_to_target};
use crate::settings::{MessageLocale, ResizerSettings};

const A4_SHORT_SIDE_PT: f64 = 595.28;
const MAX_PDF_PAGE_PT: f64 = 14_400.0;
const ORIGINALS_JPEG_QUALITY: u8 = 95;

#[derive(Debug, Clone)]
pub struct PreparedPage {
    pub width: u32,
    pub height: u32,
    pub jpeg_bytes: Vec<u8>,
}

#[must_use]
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ca = a.chars().peekable();
    let mut cb = b.chars().peekable();

    while let (Some(&xa), Some(&xb)) = (ca.peek(), cb.peek()) {
        if xa.is_ascii_digit() && xb.is_ascii_digit() {
            let mut da = String::new();
            while let Some(&ch) = ca.peek() {
                if ch.is_ascii_digit() {
                    da.push(ch);
                    ca.next();
                } else {
                    break;
                }
            }

            let mut db = String::new();
            while let Some(&ch) = cb.peek() {
                if ch.is_ascii_digit() {
                    db.push(ch);
                    cb.next();
                } else {
                    break;
                }
            }

            let sa = da.trim_start_matches('0');
            let sb = db.trim_start_matches('0');
            let ord = sa.len().cmp(&sb.len()).then_with(|| sa.cmp(sb));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            ca.next();
            cb.next();
            let ord = xa.to_lowercase().cmp(xb.to_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
        }
    }

    ca.next()
        .is_some()
        .cmp(&cb.next().is_some())
        .then_with(|| a.cmp(b))
}

#[must_use]
pub fn compare_paths_naturally(a: &Path, b: &Path) -> Ordering {
    let name_a = a.file_name().map_or_default(|s| s.to_string_lossy());
    let name_b = b.file_name().map_or_default(|s| s.to_string_lossy());

    natural_cmp(&name_a, &name_b)
        .then_with(|| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()))
}

#[must_use]
pub fn compute_page_size_pt(width: u32, height: u32) -> (f64, f64) {
    let w = f64::from(width.max(1));
    let h = f64::from(height.max(1));

    let (mut page_w, mut page_h) = if w <= h {
        (A4_SHORT_SIDE_PT, A4_SHORT_SIDE_PT * (h / w))
    } else {
        (A4_SHORT_SIDE_PT * (w / h), A4_SHORT_SIDE_PT)
    };

    let max_dim = page_w.max(page_h);
    if max_dim > MAX_PDF_PAGE_PT {
        let scale = MAX_PDF_PAGE_PT / max_dim;
        page_w *= scale;
        page_h *= scale;
    }

    (page_w.max(1.0), page_h.max(1.0))
}

#[must_use]
pub fn compute_dpi_target_dimensions(width: u32, height: u32, dpi: u32) -> (u32, u32) {
    let safe_w = width.max(1);
    let safe_h = height.max(1);
    let safe_dpi = dpi.clamp(36, 600);
    let (page_width, page_height) = compute_page_size_pt(safe_w, safe_h);
    let max_w = ((page_width / 72.0) * f64::from(safe_dpi)).round().max(1.0) as u32;
    let max_h = ((page_height / 72.0) * f64::from(safe_dpi))
        .round()
        .max(1.0) as u32;
    if safe_w <= max_w && safe_h <= max_h {
        return (safe_w, safe_h);
    }
    let scale = (f64::from(max_w) / f64::from(safe_w)).min(f64::from(max_h) / f64::from(safe_h));
    if !scale.is_finite() || scale >= 1.0 {
        return (safe_w, safe_h);
    }
    let dst_w = ((f64::from(safe_w) * scale).round() as u32).clamp(1, safe_w);
    let dst_h = ((f64::from(safe_h) * scale).round() as u32).clamp(1, safe_h);
    (dst_w, dst_h)
}

pub fn prepare_dynamic_page_for_dpi(
    img: &DynamicImage,
    dpi: u32,
    quality: u8,
    locale: MessageLocale,
) -> Result<PreparedPage, String> {
    if img.width() == 0 || img.height() == 0 {
        return Err(locale
            .pick(
                "Изображение имеет нулевой размер",
                "Image has zero dimensions",
            )
            .to_string());
    }
    let rgb_full = flatten_to_rgb_white(img);
    let (dst_w, dst_h) = compute_dpi_target_dimensions(rgb_full.width(), rgb_full.height(), dpi);
    let rgb = if dst_w == rgb_full.width() && dst_h == rgb_full.height() {
        rgb_full
    } else {
        resize_rgb_fast(&rgb_full, dst_w, dst_h)
    };
    let mut jpeg_bytes = Vec::new();
    encode_jpeg_rgb(&rgb, &mut jpeg_bytes, quality.clamp(1, 100)).map_err(|err| err.to_string())?;
    Ok(PreparedPage {
        width: rgb.width(),
        height: rgb.height(),
        jpeg_bytes,
    })
}

pub fn prepare_image_page(
    file_path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
) -> Result<(PreparedPage, u64), String> {
    let fs_path = to_fs_path(file_path);
    if !fs_path.is_file() {
        return Err(locale.pick("Файл не найден", "File not found").to_string());
    }
    if is_pdf_path(file_path) {
        return Err(locale
            .pick(
                "Файл является PDF, а не изображением",
                "File is a PDF, not an image",
            )
            .to_string());
    }

    let original_bytes = fs::metadata(&fs_path)
        .map(|m| m.len())
        .map_err(|e| e.to_string())?;

    let img = open_any_image(file_path, locale).map_err(|e| e.to_string())?;
    if img.width() == 0 || img.height() == 0 {
        return Err(locale
            .pick(
                "Изображение имеет нулевой размер",
                "Image has zero dimensions",
            )
            .to_string());
    }

    let (prepared, quality) = if settings.images_to_pdf_use_originals {
        (img, ORIGINALS_JPEG_QUALITY)
    } else {
        let resized = resize_to_target(
            img,
            settings.target_width,
            settings.resize_mode,
            settings.no_upscale,
        );
        (resized, settings.quality.clamp(1, 100))
    };
    let rgb = flatten_to_rgb_white(&prepared);

    let mut jpeg_bytes = Vec::new();
    encode_jpeg_rgb(&rgb, &mut jpeg_bytes, quality).map_err(|e| e.to_string())?;

    Ok((
        PreparedPage {
            width: rgb.width(),
            height: rgb.height(),
            jpeg_bytes,
        },
        original_bytes,
    ))
}

pub fn write_pdf<W: Write>(
    pages: Vec<PreparedPage>,
    writer: &mut W,
    locale: MessageLocale,
) -> Result<(), String> {
    if pages.is_empty() {
        return Err(locale
            .pick(
                "Нет изображений для создания PDF",
                "No images available to build PDF",
            )
            .to_string());
    }

    let page_count = pages.len();
    let mut doc = Document::with_version("1.5");
    let pages_tree_id = doc.new_object_id();
    let mut page_refs = Vec::with_capacity(page_count);

    for page in pages {
        let mut img_dict = Dictionary::new();
        img_dict.set("Type", Object::Name(b"XObject".to_vec()));
        img_dict.set("Subtype", Object::Name(b"Image".to_vec()));
        img_dict.set("Width", Object::Integer(i64::from(page.width)));
        img_dict.set("Height", Object::Integer(i64::from(page.height)));
        img_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        img_dict.set("BitsPerComponent", Object::Integer(8));
        img_dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        img_dict.set("Length", Object::Integer(page.jpeg_bytes.len() as i64));

        let mut img_stream = Stream::new(img_dict, page.jpeg_bytes);
        img_stream.allows_compression = false;
        let img_id = doc.add_object(Object::Stream(img_stream));

        let (raw_w, raw_h) = compute_page_size_pt(page.width, page.height);
        let page_w = (raw_w * 100.0).round() / 100.0;
        let page_h = (raw_h * 100.0).round() / 100.0;
        let content_bytes = format!("q {page_w:.2} 0 0 {page_h:.2} 0 0 cm /Im0 Do Q").into_bytes();
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            content_bytes,
        )));

        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(img_id));

        let mut resources = Dictionary::new();
        resources.set("XObject", Object::Dictionary(xobjects));

        let mut page_dict = Dictionary::new();
        page_dict.set("Type", Object::Name(b"Page".to_vec()));
        page_dict.set("Parent", Object::Reference(pages_tree_id));
        page_dict.set(
            "MediaBox",
            Object::Array(vec![
                0.into(),
                0.into(),
                Object::Real(page_w as f32),
                Object::Real(page_h as f32),
            ]),
        );
        page_dict.set("Resources", Object::Dictionary(resources));
        page_dict.set("Contents", Object::Reference(content_id));

        let page_id = doc.add_object(Object::Dictionary(page_dict));
        page_refs.push(Object::Reference(page_id));
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set("Kids", Object::Array(page_refs));
    pages_dict.set("Count", Object::Integer(page_count as i64));
    doc.objects
        .insert(pages_tree_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_tree_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    doc.compress();

    doc.save_to(writer).map_err(|e| {
        let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
        format!("{prefix}: {e}")
    })?;
    writer.flush().map_err(|e| {
        let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
        format!("{prefix}: {e}")
    })?;

    Ok(())
}

pub fn build_pdf_bytes(pages: Vec<PreparedPage>, locale: MessageLocale) -> Result<Vec<u8>, String> {
    let mut out_bytes = Vec::new();
    write_pdf(pages, &mut out_bytes, locale)?;
    Ok(out_bytes)
}

pub fn save_pdf_pages_atomic(
    pages: Vec<PreparedPage>,
    target_path: &Path,
    locale: MessageLocale,
) -> Result<u64, String> {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let tmp_path = next_temp_path(parent);
    let fs_tmp = to_fs_path(&tmp_path);

    let write_res = (|| -> Result<(), String> {
        let file = File::create(&fs_tmp).map_err(|err| {
            let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
            format!("{prefix}: {err}")
        })?;
        let mut writer = BufWriter::new(file);
        write_pdf(pages, &mut writer, locale)
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&fs_tmp);
        return Err(err);
    }

    let out_bytes = match fs::metadata(&fs_tmp) {
        Ok(meta) => meta.len(),
        Err(err) => {
            let _ = fs::remove_file(&fs_tmp);
            let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
            return Err(format!("{prefix}: {err}"));
        }
    };

    commit_temp_file(&tmp_path, target_path).map_err(|err| {
        let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
        format!("{prefix}: {err}")
    })?;

    Ok(out_bytes)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};
    use lopdf::Document;

    use crate::jpeg_opt::encode_jpeg_rgb;
    use crate::settings::{MessageLocale, ResizeMode, ResizerSettings};

    use super::{
        A4_SHORT_SIDE_PT, MAX_PDF_PAGE_PT, PreparedPage, build_pdf_bytes,
        compute_dpi_target_dimensions, compute_page_size_pt, natural_cmp,
        prepare_dynamic_page_for_dpi, prepare_image_page, save_pdf_pages_atomic,
    };

    static MERGE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = MERGE_TEST_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_merge_test_{label}_{}_{seq}",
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
    fn natural_cmp_sorts_numbers_and_cyrillic_naturally() {
        let mut names = vec![
            "scan_10.jpg",
            "scan_2.jpg",
            "scan_1.jpg",
            "Scan_20.jpg",
            "скан 12.png",
            "скан 3.png",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec![
                "scan_1.jpg",
                "scan_2.jpg",
                "scan_10.jpg",
                "Scan_20.jpg",
                "скан 3.png",
                "скан 12.png",
            ]
        );
    }

    #[test]
    fn compute_page_size_pt_normalizes_portrait_landscape_and_caps_extremes() {
        let (pw, ph) = compute_page_size_pt(600, 800);
        assert!((pw - A4_SHORT_SIDE_PT).abs() < 1e-3);
        assert!((ph - A4_SHORT_SIDE_PT * (800.0 / 600.0)).abs() < 1e-3);

        let (lw, lh) = compute_page_size_pt(1600, 800);
        assert!((lh - A4_SHORT_SIDE_PT).abs() < 1e-3);
        assert!((lw - A4_SHORT_SIDE_PT * 2.0).abs() < 1e-3);

        let (ew, eh) = compute_page_size_pt(100, 10_000);
        assert!((eh - MAX_PDF_PAGE_PT).abs() < 1e-2);
        assert!((ew - 144.0).abs() < 1e-2);
    }

    #[test]
    fn build_pdf_bytes_creates_valid_multipage_pdf_with_dct_images() {
        let img1 = RgbImage::from_pixel(300, 400, Rgb([220, 40, 40]));
        let img2 = RgbImage::from_pixel(400, 200, Rgb([40, 140, 220]));

        let mut jpg1 = Vec::new();
        let mut jpg2 = Vec::new();
        encode_jpeg_rgb(&img1, &mut jpg1, 85).unwrap();
        encode_jpeg_rgb(&img2, &mut jpg2, 85).unwrap();

        let pages = vec![
            PreparedPage {
                width: 300,
                height: 400,
                jpeg_bytes: jpg1,
            },
            PreparedPage {
                width: 400,
                height: 200,
                jpeg_bytes: jpg2,
            },
        ];

        let pdf_bytes = build_pdf_bytes(pages, MessageLocale::En).unwrap();
        let doc = Document::load_mem(&pdf_bytes).unwrap();
        assert_eq!(doc.get_pages().len(), 2);

        let first_page_id = *doc.get_pages().values().next().unwrap();
        let first_dict = doc.get_object(first_page_id).unwrap().as_dict().unwrap();
        let media_box = first_dict.get(b"MediaBox").unwrap().as_array().unwrap();
        assert!((media_box[2].as_float().unwrap() - 595.28).abs() < 1e-3);
        assert!((media_box[3].as_float().unwrap() - 793.71).abs() < 1e-3);
        let first_content_bytes = doc.get_page_content(first_page_id);
        let first_content = String::from_utf8_lossy(&first_content_bytes);
        assert!(first_content.contains("595.28 0 0 793.71"));

        let image_streams = doc
            .objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .filter(|s| {
                s.dict.get(b"Subtype").ok().and_then(|v| v.as_name().ok()) == Some(b"Image")
            })
            .collect::<Vec<_>>();
        assert_eq!(image_streams.len(), 2);
        for s in image_streams {
            assert_eq!(
                s.dict.get(b"Filter").unwrap().as_name().unwrap(),
                b"DCTDecode"
            );
        }
    }

    #[test]
    fn prepare_image_page_resizes_flattens_alpha_and_rejects_pdf() {
        let dir = TempDir::new("prepare");
        let png = dir.path.join("alpha.png");
        let pdf_file = dir.path.join("doc.pdf");

        let mut rgba = RgbaImage::new(400, 800);
        for px in rgba.pixels_mut() {
            *px = Rgba([0, 0, 0, 0]);
        }
        rgba.save(&png).unwrap();
        fs::write(&pdf_file, b"%PDF-1.5").unwrap();

        let cfg = ResizerSettings {
            target_width: 400,
            resize_mode: ResizeMode::MaxSide,
            no_upscale: true,
            quality: 90,
            ..ResizerSettings::default()
        };

        let (page, orig_bytes) = prepare_image_page(&png, &cfg, MessageLocale::En).unwrap();
        assert_eq!((page.width, page.height), (200, 400));
        assert!(orig_bytes > 0);
        assert!(page.jpeg_bytes.starts_with(&[0xFF, 0xD8]));

        let decoded = image::load_from_memory(&page.jpeg_bytes).unwrap().to_rgb8();
        let px = decoded.get_pixel(10, 10).0;
        assert!(px[0] >= 245 && px[1] >= 245 && px[2] >= 245);

        let err = prepare_image_page(&pdf_file, &cfg, MessageLocale::En).unwrap_err();
        assert!(err.contains("not an image"));
    }

    #[test]
    fn prepare_image_page_preserves_original_dimensions_when_enabled() {
        let dir = TempDir::new("originals");
        let png = dir.path.join("photo.png");
        let img = RgbImage::from_pixel(400, 800, Rgb([60, 120, 180]));
        img.save(&png).unwrap();

        let cfg = ResizerSettings {
            target_width: 200,
            resize_mode: ResizeMode::Width,
            no_upscale: true,
            quality: 60,
            images_to_pdf_use_originals: true,
            ..ResizerSettings::default()
        };

        let (page, orig_bytes) = prepare_image_page(&png, &cfg, MessageLocale::En).unwrap();
        assert_eq!((page.width, page.height), (400, 800));
        assert!(orig_bytes > 0);
        assert!(page.jpeg_bytes.starts_with(&[0xFF, 0xD8]));
    }

    #[test]
    fn dpi_target_dimensions_downscale_scans_without_upscaling_small_pages() {
        let (w200, h200) = compute_dpi_target_dimensions(2480, 3508, 200);
        assert!((1650..=1660).contains(&w200));
        assert!((2335..=2345).contains(&h200));

        assert_eq!(compute_dpi_target_dimensions(800, 1200, 300), (800, 1200));
    }

    #[test]
    fn prepare_dynamic_page_for_dpi_and_atomic_save_write_clean_pdf() {
        let dir = TempDir::new("dpi_atomic");
        let mut rgba = RgbaImage::new(2480, 3508);
        for px in rgba.pixels_mut() {
            *px = Rgba([20, 60, 180, 128]);
        }
        let page = prepare_dynamic_page_for_dpi(
            &DynamicImage::ImageRgba8(rgba),
            144,
            75,
            MessageLocale::En,
        )
        .unwrap();
        assert!(page.width <= 1200 && page.height <= 1700);

        let out_pdf = dir.path.join("scan.pdf");
        let written = save_pdf_pages_atomic(vec![page], &out_pdf, MessageLocale::En).unwrap();
        assert!(written > 0 && out_pdf.is_file());
        let doc = Document::load(&out_pdf).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
    }
}
