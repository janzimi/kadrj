//! Lazy multi-page `TIFF` decoder: fast `IFD` directory indexing + on-demand page decoding.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbaImage};
use kadrj_resizer::fs_ops::to_fs_path;
use tiff::ColorType;
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use super::exif_meta::{apply_exif_orientation, orientation_swaps_axes};
use super::{DecodeError, DecodedMedia, RgbaFrame};

const MAX_TIFF_PAGES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TiffPageInfo {
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
}

fn open_tiff_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("TIFF open failed: {err}")))?;
    Decoder::new(BufReader::new(file))
        .map(|dec| dec.with_limits(Limits::default()))
        .map_err(|err| DecodeError::new(format!("TIFF header parse failed: {err}")))
}

fn read_ifd_orientation(decoder: &mut Decoder<BufReader<File>>) -> u16 {
    decoder
        .get_tag_u32(Tag::Orientation)
        .ok()
        .and_then(|val| u16::try_from(val).ok())
        .filter(|val| (1..=8).contains(val))
        .unwrap_or(1)
}

fn read_ifd_page_info(decoder: &mut Decoder<BufReader<File>>) -> Result<TiffPageInfo, DecodeError> {
    let (raw_w, raw_h) = decoder
        .dimensions()
        .map_err(|err| DecodeError::new(format!("TIFF dimensions failed: {err}")))?;
    let orientation = read_ifd_orientation(decoder);
    let (width, height) = if orientation_swaps_axes(orientation) {
        (raw_h, raw_w)
    } else {
        (raw_w, raw_h)
    };
    Ok(TiffPageInfo {
        width,
        height,
        orientation,
    })
}

pub fn index_tiff_pages(path: &Path) -> Result<Vec<TiffPageInfo>, DecodeError> {
    let mut decoder = open_tiff_decoder(path)?;
    let mut pages = Vec::new();

    loop {
        pages.push(read_ifd_page_info(&mut decoder)?);
        if pages.len() >= MAX_TIFF_PAGES || !decoder.more_images() {
            break;
        }
        if decoder.next_image().is_err() {
            break;
        }
    }

    if pages.is_empty() {
        return Err(DecodeError::new("TIFF contains zero readable pages"));
    }
    Ok(pages)
}

fn result_to_u8_samples(result: DecodingResult) -> Result<Vec<u8>, DecodeError> {
    match result {
        DecodingResult::U8(buf) => Ok(buf),
        DecodingResult::U16(buf) => Ok(buf.into_iter().map(|val| (val >> 8) as u8).collect()),
        DecodingResult::U32(buf) => Ok(buf.into_iter().map(|val| (val >> 24) as u8).collect()),
        DecodingResult::F32(buf) => Ok(buf
            .into_iter()
            .map(|val| {
                if val.is_finite() {
                    (val.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    0
                }
            })
            .collect()),
        DecodingResult::F64(buf) => Ok(buf
            .into_iter()
            .map(|val| {
                if val.is_finite() {
                    (val.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    0
                }
            })
            .collect()),
        _ => Err(DecodeError::new("unsupported TIFF pixel sample format")),
    }
}

fn cmyk_to_rgba(samples: &[u8], pixel_count: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for quad in samples.as_chunks::<4>().0.iter().take(pixel_count) {
        let inv_k = 255 - u16::from(quad[3]);
        let red = (((255 - u16::from(quad[0])) * inv_k + 127) / 255) as u8;
        let green = (((255 - u16::from(quad[1])) * inv_k + 127) / 255) as u8;
        let blue = (((255 - u16::from(quad[2])) * inv_k + 127) / 255) as u8;
        rgba.extend_from_slice(&[red, green, blue, 255]);
    }
    rgba
}

fn palette_to_rgba(
    samples: &[u8],
    pixel_count: usize,
    color_map: &[u16],
) -> Result<Vec<u8>, DecodeError> {
    if color_map.len() < 3 || !color_map.len().is_multiple_of(3) {
        return Err(DecodeError::new("invalid TIFF palette color map"));
    }
    let entries = color_map.len() / 3;
    let reds = &color_map[..entries];
    let greens = &color_map[entries..entries * 2];
    let blues = &color_map[entries * 2..];

    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for &idx in samples.iter().take(pixel_count) {
        let pos = usize::from(idx).min(entries - 1);
        rgba.extend_from_slice(&[
            (reds[pos] >> 8) as u8,
            (greens[pos] >> 8) as u8,
            (blues[pos] >> 8) as u8,
            255,
        ]);
    }
    Ok(rgba)
}

fn samples_to_rgba(
    color_type: ColorType,
    samples: &[u8],
    pixel_count: usize,
    decoder: &mut Decoder<BufReader<File>>,
) -> Result<Vec<u8>, DecodeError> {
    match color_type {
        ColorType::Gray(_) => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for &gray in samples.iter().take(pixel_count) {
                rgba.extend_from_slice(&[gray, gray, gray, 255]);
            }
            Ok(rgba)
        }
        ColorType::GrayA(_) => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for pair in samples.as_chunks::<2>().0.iter().take(pixel_count) {
                rgba.extend_from_slice(&[pair[0], pair[0], pair[0], pair[1]]);
            }
            Ok(rgba)
        }
        ColorType::RGB(_) => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for triple in samples.as_chunks::<3>().0.iter().take(pixel_count) {
                rgba.extend_from_slice(&[triple[0], triple[1], triple[2], 255]);
            }
            Ok(rgba)
        }
        ColorType::RGBA(_) => Ok(samples.iter().copied().take(pixel_count * 4).collect()),
        ColorType::CMYK(_) => Ok(cmyk_to_rgba(samples, pixel_count)),
        ColorType::Palette(_) => {
            let color_map = decoder
                .get_tag(Tag::ColorMap)
                .and_then(tiff::decoder::ifd::Value::into_u16_vec)
                .map_err(|err| DecodeError::new(format!("TIFF ColorMap read failed: {err}")))?;
            palette_to_rgba(samples, pixel_count, &color_map)
        }
        _ => Err(DecodeError::new(format!(
            "unsupported TIFF color type: {color_type:?}"
        ))),
    }
}

fn decode_current_ifd_frame(
    decoder: &mut Decoder<BufReader<File>>,
) -> Result<RgbaFrame, DecodeError> {
    let (raw_w, raw_h) = decoder
        .dimensions()
        .map_err(|err| DecodeError::new(format!("TIFF page dimensions failed: {err}")))?;
    let orientation = read_ifd_orientation(decoder);
    let color_type = decoder
        .colortype()
        .map_err(|err| DecodeError::new(format!("TIFF color type failed: {err}")))?;
    let raw_image = decoder
        .read_image()
        .map_err(|err| DecodeError::new(format!("TIFF page decode failed: {err}")))?;

    let pixel_count = (raw_w as usize)
        .checked_mul(raw_h as usize)
        .ok_or_else(|| DecodeError::new("TIFF page dimensions overflow"))?;
    let samples = result_to_u8_samples(raw_image)?;
    let rgba = samples_to_rgba(color_type, &samples, pixel_count, decoder)?;

    if orientation == 1 {
        return RgbaFrame::new(raw_w, raw_h, rgba);
    }

    let img = RgbaImage::from_raw(raw_w, raw_h, rgba)
        .ok_or_else(|| DecodeError::new("TIFF RGBA buffer size mismatch"))?;
    let oriented = apply_exif_orientation(DynamicImage::ImageRgba8(img), orientation);
    Ok(RgbaFrame::from_dynamic_image(&oriented))
}

#[derive(Debug, Clone)]
pub struct LazyTiffDocument {
    path: PathBuf,
    pages: Vec<TiffPageInfo>,
    first_page: RgbaFrame,
}

impl LazyTiffDocument {
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let mut decoder = open_tiff_decoder(path)?;
        let first_info = read_ifd_page_info(&mut decoder)?;
        let first_page = decode_current_ifd_frame(&mut decoder)?;

        let mut pages = vec![first_info];
        while pages.len() < MAX_TIFF_PAGES && decoder.more_images() {
            if decoder.next_image().is_err() {
                break;
            }
            if let Ok(info) = read_ifd_page_info(&mut decoder) {
                pages.push(info);
            } else {
                break;
            }
        }

        Ok(Self {
            path: path.to_path_buf(),
            pages,
            first_page,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn pages(&self) -> &[TiffPageInfo] {
        &self.pages
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    #[must_use]
    pub fn page_dimensions(&self, page_index: usize) -> Option<(u32, u32)> {
        self.pages
            .get(page_index)
            .map(|info| (info.width, info.height))
    }

    #[must_use]
    pub const fn first_page(&self) -> &RgbaFrame {
        &self.first_page
    }

    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.first_page.estimated_bytes()
    }

    pub fn decode_page(&self, page_index: usize) -> Result<RgbaFrame, DecodeError> {
        if page_index >= self.pages.len() {
            return Err(DecodeError::new(format!(
                "TIFF page index {page_index} out of bounds ({})",
                self.pages.len()
            )));
        }
        if page_index == 0 {
            return Ok(self.first_page.clone());
        }
        let mut decoder = open_tiff_decoder(&self.path)?;
        decoder.seek_to_image(page_index).map_err(|err| {
            DecodeError::new(format!("TIFF seek to page {page_index} failed: {err}"))
        })?;
        decode_current_ifd_frame(&mut decoder)
    }
}

pub fn probe_tiff_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    let mut decoder = open_tiff_decoder(path)?;
    let info = read_ifd_page_info(&mut decoder)?;
    Ok((info.width, info.height))
}

pub fn decode_tiff_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    let doc = LazyTiffDocument::open(path)?;
    if doc.page_count() <= 1 {
        return Ok(DecodedMedia::Static(doc.first_page));
    }
    Ok(DecodedMedia::MultiPageTiff(doc))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use crate::decode::DecodedMedia;

    use super::{LazyTiffDocument, decode_tiff_path, index_tiff_pages};

    static TIFF_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TIFF_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_tiff_test_{label}_{}_{seq}",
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
    fn indexes_and_lazily_decodes_multipage_tiff_pages() {
        let dir = TempDir::new("multipage");
        let tiff_path = dir.path.join("scan.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(16, 10, &[200, 10, 10].repeat(16 * 10))
                .unwrap();
            enc.write_image::<RGB8>(24, 12, &[10, 200, 10].repeat(24 * 12))
                .unwrap();
            enc.write_image::<RGB8>(12, 20, &[10, 10, 200].repeat(12 * 20))
                .unwrap();
        }

        let indexed = index_tiff_pages(&tiff_path).unwrap();
        assert_eq!(indexed.len(), 3);
        assert_eq!((indexed[0].width, indexed[0].height), (16, 10));
        assert_eq!((indexed[1].width, indexed[1].height), (24, 12));
        assert_eq!((indexed[2].width, indexed[2].height), (12, 20));

        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        assert_eq!(doc.page_count(), 3);
        assert_eq!(&doc.first_page().pixels[0..4], &[200, 10, 10, 255]);

        let page1 = doc.decode_page(1).unwrap();
        assert_eq!((page1.width, page1.height), (24, 12));
        assert_eq!(&page1.pixels[0..4], &[10, 200, 10, 255]);

        let page2 = doc.decode_page(2).unwrap();
        assert_eq!((page2.width, page2.height), (12, 20));
        assert_eq!(&page2.pixels[0..4], &[10, 10, 200, 255]);

        assert!(doc.decode_page(3).is_err());

        let media = decode_tiff_path(&tiff_path).unwrap();
        assert_eq!(media.page_count(), 3);
        assert!(matches!(media, DecodedMedia::MultiPageTiff(_)));
    }
}
