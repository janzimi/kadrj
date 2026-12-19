//! JPEG encoding with optimized Huffman tables, DQT quality estimation, and adaptive fitting.

use std::error::Error;
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;

use image::{GrayImage, RgbImage};

use crate::fs_ops::to_fs_path;

const IJG_STD_LUMA_QUANT: [u32; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

pub fn encode_jpeg_rgb<W: Write>(
    img: &RgbImage,
    writer: W,
    quality: u8,
) -> Result<(), Box<dyn Error>> {
    let w = u16::try_from(img.width()).map_err(|_| "JPEG width exceeds 65535 px")?;
    let h = u16::try_from(img.height()).map_err(|_| "JPEG height exceeds 65535 px")?;
    let mut encoder = jpeg_encoder::Encoder::new(writer, quality.clamp(1, 100));
    encoder.set_optimized_huffman_tables(true);
    encoder.encode(img.as_raw(), w, h, jpeg_encoder::ColorType::Rgb)?;
    Ok(())
}

pub fn encode_jpeg_gray<W: Write>(
    img: &GrayImage,
    writer: W,
    quality: u8,
) -> Result<(), Box<dyn Error>> {
    let w = u16::try_from(img.width()).map_err(|_| "JPEG width exceeds 65535 px")?;
    let h = u16::try_from(img.height()).map_err(|_| "JPEG height exceeds 65535 px")?;
    let mut encoder = jpeg_encoder::Encoder::new(writer, quality.clamp(1, 100));
    encoder.set_optimized_huffman_tables(true);
    encoder.encode(img.as_raw(), w, h, jpeg_encoder::ColorType::Luma)?;
    Ok(())
}

pub fn encode_jpeg_rgb_to_vec(img: &RgbImage, quality: u8) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut buf = Vec::new();
    encode_jpeg_rgb(img, &mut buf, quality)?;
    Ok(buf)
}

fn ijg_luma_table_sum(quality: u8) -> u32 {
    let q = u32::from(quality.clamp(1, 100));
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    IJG_STD_LUMA_QUANT
        .iter()
        .map(|&v| ((v * scale + 50) / 100).clamp(1, 255))
        .sum()
}

fn quality_from_luma_sum(sum: u32) -> u8 {
    let mut best_q = 1u8;
    let mut best_diff = u32::MAX;
    for q in 1u8..=100 {
        let diff = ijg_luma_table_sum(q).abs_diff(sum);
        if diff < best_diff {
            best_diff = diff;
            best_q = q;
        }
    }
    best_q
}

fn read_exact_byte<R: Read>(reader: &mut R) -> Option<u8> {
    let mut b = [0u8; 1];
    reader.read_exact(&mut b).ok()?;
    Some(b[0])
}

fn parse_dqt_luma_quality(payload: &[u8]) -> Option<u8> {
    let mut offset = 0;
    while offset < payload.len() {
        let pq_tq = payload[offset];
        offset += 1;
        let precision = pq_tq >> 4;
        let table_id = pq_tq & 0x0F;
        let table_bytes = match precision {
            0 => 64,
            1 => 128,
            _ => return None,
        };
        if offset + table_bytes > payload.len() {
            return None;
        }
        if table_id == 0 {
            let sum: u32 = if precision == 0 {
                payload[offset..offset + 64]
                    .iter()
                    .map(|&v| u32::from(v))
                    .sum()
            } else {
                payload[offset..offset + 128]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u32::from(u16::from_be_bytes(*pair)))
                    .sum()
            };
            return Some(quality_from_luma_sum(sum));
        }
        offset += table_bytes;
    }
    None
}

#[must_use]
pub fn parse_jpeg_dqt_quality<R: Read>(reader: &mut R) -> Option<u8> {
    let mut soi = [0u8; 2];
    reader.read_exact(&mut soi).ok()?;
    if soi != [0xFF, 0xD8] {
        return None;
    }

    for _ in 0..1024 {
        let mut marker = read_exact_byte(reader)?;
        if marker != 0xFF {
            return None;
        }
        while marker == 0xFF {
            marker = read_exact_byte(reader)?;
        }

        if matches!(marker, 0xD9 | 0xDA) {
            return None;
        }
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD8) {
            continue;
        }

        let mut len_bytes = [0u8; 2];
        reader.read_exact(&mut len_bytes).ok()?;
        let seg_len = usize::from(u16::from_be_bytes(len_bytes));
        if seg_len < 2 {
            return None;
        }
        let payload_len = seg_len - 2;

        if marker == 0xDB {
            if payload_len > 4096 {
                return None;
            }
            let mut payload = vec![0u8; payload_len];
            reader.read_exact(&mut payload).ok()?;
            if let Some(q) = parse_dqt_luma_quality(&payload) {
                return Some(q);
            }
        } else {
            let to_skip = u64::try_from(payload_len).ok()?;
            let skipped = io::copy(&mut reader.by_ref().take(to_skip), &mut io::sink()).ok()?;
            if skipped < to_skip {
                return None;
            }
        }
    }

    None
}

#[must_use]
pub fn estimate_jpeg_quality(file_path: &Path) -> Option<u8> {
    let file = File::open(to_fs_path(file_path)).ok()?;
    let mut reader = BufReader::new(file);
    parse_jpeg_dqt_quality(&mut reader)
}

pub fn fit_downscaled_jpeg(
    img: &RgbImage,
    initial_bytes: Vec<u8>,
    target_quality: u8,
    original_bytes: u64,
    estimated_orig_quality: Option<u8>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let limit = usize::try_from(original_bytes).unwrap_or(usize::MAX);
    if limit == 0 || initial_bytes.len() < limit {
        return Ok(initial_bytes);
    }

    let upper = target_quality.clamp(1, 100).saturating_sub(1);
    if upper == 0 {
        return Ok(initial_bytes);
    }

    let floor_q = estimated_orig_quality
        .map_or(35, |q| q.clamp(20, 45))
        .min(upper);

    let mut best_fitting: Option<Vec<u8>> = None;
    let mut smallest = initial_bytes;
    let mut low = floor_q;
    let mut high = upper;

    if let Some(orig_q) = estimated_orig_quality
        && orig_q >= floor_q
        && orig_q <= upper
    {
        let probe = encode_jpeg_rgb_to_vec(img, orig_q)?;
        if probe.len() < limit {
            best_fitting = Some(probe);
            low = orig_q.saturating_add(1);
        } else {
            if probe.len() < smallest.len() {
                smallest = probe;
            }
            high = orig_q.saturating_sub(1);
        }
    }

    while low <= high {
        let mid = low.midpoint(high);
        let candidate = encode_jpeg_rgb_to_vec(img, mid)?;
        if candidate.len() < limit {
            best_fitting = Some(candidate);
            low = mid.saturating_add(1);
        } else {
            if candidate.len() < smallest.len() {
                smallest = candidate;
            }
            if mid == 0 {
                break;
            }
            high = mid - 1;
        }
    }

    Ok(best_fitting.unwrap_or(smallest))
}

#[cfg(test)]
mod tests {
    use image::{Rgb, RgbImage};

    use super::{encode_jpeg_rgb, encode_jpeg_rgb_to_vec, parse_jpeg_dqt_quality};

    #[test]
    fn optimized_huffman_jpeg_is_smaller_and_decodable() {
        let mut img = RgbImage::new(256, 256);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = Rgb([(x % 256) as u8, (y % 256) as u8, ((x ^ y) % 256) as u8]);
        }

        let mut opt_buf = Vec::new();
        encode_jpeg_rgb(&img, &mut opt_buf, 85).unwrap();

        let mut std_buf = Vec::new();
        img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut std_buf,
            85,
        ))
        .unwrap();

        assert!(opt_buf.len() < std_buf.len());
        let decoded =
            image::load_from_memory_with_format(&opt_buf, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (256, 256));
    }

    #[test]
    fn parse_jpeg_dqt_quality_estimates_encoded_quality() {
        let img = RgbImage::from_pixel(64, 64, Rgb([120, 80, 200]));
        for target_q in [30u8, 75, 92] {
            let buf = encode_jpeg_rgb_to_vec(&img, target_q).unwrap();
            let estimated = parse_jpeg_dqt_quality(&mut buf.as_slice()).unwrap();
            assert!(
                estimated.abs_diff(target_q) <= 2,
                "target={target_q}, estimated={estimated}"
            );
        }
        assert_eq!(parse_jpeg_dqt_quality(&mut b"not jpeg".as_slice()), None);
    }
}
