//! Unit tests for `tiff_write`.

use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use image::metadata::Orientation;
use image::{DynamicImage, RgbaImage};
use tiff::decoder::Decoder;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::RGB8;
use tiff::tags::Tag;

use crate::tiff_io::{TiffRgbaPage, decode_tiff_page, index_tiff_document};

use super::{
    TiffWriteError, compose_exif_orientation, delete_tiff_page, replace_tiff_page_rgba,
    replace_tiff_page_rgba_inner, rotate_tiff_page_lossless, write_u16_endian, write_u32_endian,
};

static TIFF_WRITE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TIFF_WRITE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kadrj_tiff_write_test_{label}_{}_{seq}",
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

const fn exif_to_image_orientation(code: u16) -> Orientation {
    match code {
        2 => Orientation::FlipHorizontal,
        3 => Orientation::Rotate180,
        4 => Orientation::FlipVertical,
        5 => Orientation::Rotate90FlipH,
        6 => Orientation::Rotate90,
        7 => Orientation::Rotate270FlipH,
        8 => Orientation::Rotate270,
        _ => Orientation::NoTransforms,
    }
}

fn push_classic_entry(
    buf: &mut Vec<u8>,
    le: bool,
    tag: u16,
    field_type: u16,
    count: u32,
    val_bytes: [u8; 4],
) {
    buf.extend_from_slice(&write_u16_endian(tag, le));
    buf.extend_from_slice(&write_u16_endian(field_type, le));
    buf.extend_from_slice(&write_u32_endian(count, le));
    buf.extend_from_slice(&val_bytes);
}

fn inline_short(val: u16, le: bool) -> [u8; 4] {
    let b = write_u16_endian(val, le);
    [b[0], b[1], 0, 0]
}

fn build_two_page_1bit_and_rgb_tiff(le: bool, include_sub_ifd: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(if le { b"II" } else { b"MM" });
    bytes.extend_from_slice(&write_u16_endian(42, le));
    bytes.extend_from_slice(&write_u32_endian(8, le));

    // Page 0: 4x2 1-bit WhiteIsZero WITHOUT Orientation tag (triggers slow-path).
    let p0_entries: u16 = if include_sub_ifd { 11 } else { 9 };
    let p0_ifd_len = 2u32 + u32::from(p0_entries) * 12 + 4;
    let p0_px_off = 8 + p0_ifd_len;
    let p1_ifd_off = p0_px_off + 2; // 2 rows * 1 byte

    // Page 1: 2x1 RGB8 WITH Orientation=1, XResolution=300/1, YResolution=300/1, ResolutionUnit=2.
    let p1_entries: u16 = 13;
    let p1_ifd_len = 2u32 + u32::from(p1_entries) * 12 + 4;
    let p1_bps_off = p1_ifd_off + p1_ifd_len;
    let p1_horiz_res_off = p1_bps_off + 6;
    let p1_vert_res_off = p1_horiz_res_off + 8;
    let p1_px_off = p1_vert_res_off + 8;

    bytes.extend_from_slice(&write_u16_endian(p0_entries, le));
    push_classic_entry(&mut bytes, le, 256, 4, 1, write_u32_endian(4, le));
    push_classic_entry(&mut bytes, le, 257, 4, 1, write_u32_endian(2, le));
    push_classic_entry(&mut bytes, le, 258, 3, 1, inline_short(1, le));
    push_classic_entry(&mut bytes, le, 259, 3, 1, inline_short(1, le));
    push_classic_entry(&mut bytes, le, 262, 3, 1, inline_short(0, le));
    push_classic_entry(&mut bytes, le, 273, 4, 1, write_u32_endian(p0_px_off, le));
    push_classic_entry(&mut bytes, le, 277, 3, 1, inline_short(1, le));
    push_classic_entry(&mut bytes, le, 278, 4, 1, write_u32_endian(2, le));
    push_classic_entry(&mut bytes, le, 279, 4, 1, write_u32_endian(2, le));
    if include_sub_ifd {
        push_classic_entry(&mut bytes, le, 330, 4, 1, write_u32_endian(999_999, le));
        push_classic_entry(&mut bytes, le, 34_665, 4, 1, write_u32_endian(888_888, le));
    }
    bytes.extend_from_slice(&write_u32_endian(p1_ifd_off, le));
    // Row 0: black, white, white, white (0b1000_0000); Row 1: all white (0b0000_0000).
    bytes.extend_from_slice(&[0b1000_0000, 0b0000_0000]);

    bytes.extend_from_slice(&write_u16_endian(p1_entries, le));
    push_classic_entry(&mut bytes, le, 256, 4, 1, write_u32_endian(2, le));
    push_classic_entry(&mut bytes, le, 257, 4, 1, write_u32_endian(1, le));
    push_classic_entry(&mut bytes, le, 258, 3, 3, write_u32_endian(p1_bps_off, le));
    push_classic_entry(&mut bytes, le, 259, 3, 1, inline_short(1, le));
    push_classic_entry(&mut bytes, le, 262, 3, 1, inline_short(2, le));
    push_classic_entry(&mut bytes, le, 273, 4, 1, write_u32_endian(p1_px_off, le));
    push_classic_entry(&mut bytes, le, 274, 3, 1, inline_short(1, le));
    push_classic_entry(&mut bytes, le, 277, 3, 1, inline_short(3, le));
    push_classic_entry(&mut bytes, le, 278, 4, 1, write_u32_endian(1, le));
    push_classic_entry(&mut bytes, le, 279, 4, 1, write_u32_endian(6, le));
    push_classic_entry(
        &mut bytes,
        le,
        282,
        5,
        1,
        write_u32_endian(p1_horiz_res_off, le),
    );
    push_classic_entry(
        &mut bytes,
        le,
        283,
        5,
        1,
        write_u32_endian(p1_vert_res_off, le),
    );
    push_classic_entry(&mut bytes, le, 296, 3, 1, inline_short(2, le));
    bytes.extend_from_slice(&write_u32_endian(0, le));

    for _ in 0..3 {
        bytes.extend_from_slice(&write_u16_endian(8, le));
    }
    for _ in 0..2 {
        bytes.extend_from_slice(&write_u32_endian(300, le));
        bytes.extend_from_slice(&write_u32_endian(1, le));
    }
    bytes.extend_from_slice(&[240, 10, 20, 30, 220, 40]);
    bytes
}

#[test]
fn compose_exif_orientation_matches_image_crate_for_all_32_combinations() {
    let mut base = RgbaImage::new(3, 2);
    for y in 0..2u32 {
        for x in 0..3u32 {
            base.put_pixel(
                x,
                y,
                image::Rgba([
                    (x * 60 + 10) as u8,
                    (y * 100 + 20) as u8,
                    (x + y * 3) as u8,
                    255,
                ]),
            );
        }
    }
    for start_code in 1..=8u16 {
        for turns in 0..4u8 {
            let mut expected = DynamicImage::ImageRgba8(base.clone());
            expected.apply_orientation(exif_to_image_orientation(start_code));
            for _ in 0..turns {
                expected = expected.rotate90();
            }
            let composed = compose_exif_orientation(start_code, turns);
            let mut actual = DynamicImage::ImageRgba8(base.clone());
            actual.apply_orientation(exif_to_image_orientation(composed));
            assert_eq!(
                actual.to_rgba8(),
                expected.to_rgba8(),
                "mismatch for start={start_code}, turns={turns}, composed={composed}"
            );
        }
    }
}

#[test]
fn lossless_rotate_handles_fast_path_and_slow_path_without_bloating_1bit() {
    let dir = TempDir::new("rotate");
    let path = dir.path.join("scan.tif");
    let initial = build_two_page_1bit_and_rgb_tiff(true, false);
    fs::write(&path, &initial).unwrap();
    let cancel = AtomicBool::new(false);

    // Fast-path on page 1 (already has Orientation = 1): size stays byte-identical.
    let fast_out = rotate_tiff_page_lossless(&path, 1, 1, None, &cancel, |_| {}).unwrap();
    assert_eq!(fast_out.bytes_written, initial.len() as u64);
    let idx = index_tiff_document(&path).unwrap();
    assert_eq!(
        idx.page_info(1).map(|p| (p.width, p.height, p.orientation)),
        Some((1, 2, 6))
    );
    let p1 = decode_tiff_page(&path, 1).unwrap();
    assert_eq!((p1.width, p1.height), (1, 2));
    assert_eq!(&p1.pixels[0..4], &[240, 10, 20, 255]);
    assert_eq!(&p1.pixels[4..8], &[30, 220, 40, 255]);

    // Slow-path on page 0 (no Orientation tag): adds tag without inflating 1-bit strip.
    let slow_out = rotate_tiff_page_lossless(&path, 0, 1, None, &cancel, |_| {}).unwrap();
    assert!(slow_out.bytes_written < initial.len() as u64 + 64);
    let p0 = decode_tiff_page(&path, 0).unwrap();
    assert_eq!((p0.width, p0.height), (2, 4));
    // Top-left black pixel rotated +90 CW moves to top-right (x=1, y=0).
    assert_eq!(&p0.pixels[0..4], &[255, 255, 255, 255]);
    assert_eq!(&p0.pixels[4..8], &[0, 0, 0, 255]);

    // 3 more CW turns bring page 0 back to Orientation = 1 (now using fast-path).
    let back = rotate_tiff_page_lossless(&path, 0, 3, None, &cancel, |_| {}).unwrap();
    assert_eq!(back.bytes_written, slow_out.bytes_written);
    assert_eq!(
        index_tiff_document(&path)
            .unwrap()
            .page_info(0)
            .unwrap()
            .orientation,
        1
    );
}

#[test]
fn replace_page_deflate_rgb_and_rgba_preserves_resolution_and_strips_dangling_subifds() {
    let dir = TempDir::new("replace");
    let path = dir.path.join("doc.tif");
    fs::write(&path, build_two_page_1bit_and_rgb_tiff(true, true)).unwrap();
    let cancel = AtomicBool::new(false);

    // Replace page 1 with opaque RGB gradient (should encode as 3-channel Deflate + Predictor=2).
    let mut rgb_pixels = Vec::with_capacity(6 * 4 * 4);
    for y in 0..4u8 {
        for x in 0..6u8 {
            rgb_pixels.extend_from_slice(&[x * 40, y * 60, x * 20 + y * 30, 255]);
        }
    }
    let opaque_frame = TiffRgbaPage {
        width: 6,
        height: 4,
        pixels: rgb_pixels.clone(),
    };
    let mut steps = Vec::new();
    let out =
        replace_tiff_page_rgba(&path, 1, &opaque_frame, None, &cancel, |p| steps.push(p)).unwrap();
    assert_eq!(out.page_count, 2);
    assert_eq!(steps.last().copied(), Some(100));

    let decoded_p1 = decode_tiff_page(&path, 1).unwrap();
    assert_eq!((decoded_p1.width, decoded_p1.height), (6, 4));
    assert_eq!(decoded_p1.pixels, rgb_pixels);
    let decoded_p0 = decode_tiff_page(&path, 0).unwrap();
    assert_eq!((decoded_p0.width, decoded_p0.height), (4, 2));
    assert_eq!(&decoded_p0.pixels[0..4], &[0, 0, 0, 255]);

    // Verify compression, predictor, preserved resolution, and stripped dangling SubIFD/ExifIFD.
    let mut dec = Decoder::new(File::open(&path).unwrap()).unwrap();
    assert!(dec.get_tag(Tag::Unknown(330)).is_err());
    assert!(dec.get_tag(Tag::Unknown(34_665)).is_err());
    dec.next_image().unwrap();
    assert_eq!(dec.get_tag_u32(Tag::Compression).unwrap(), 8);
    assert_eq!(dec.get_tag_u32(Tag::Predictor).unwrap(), 2);
    assert_eq!(dec.get_tag_u32(Tag::SamplesPerPixel).unwrap(), 3);
    assert_eq!(dec.get_tag_u32(Tag::ResolutionUnit).unwrap(), 2);
    assert!(dec.get_tag(Tag::XResolution).is_ok());
    assert!(dec.get_tag(Tag::YResolution).is_ok());
    drop(dec);

    // Replace page 1 with semi-transparent RGBA (should encode as 4-channel with ExtraSamples=2).
    let alpha_pixels = vec![
        10, 20, 30, 128, 200, 150, 100, 255, 50, 60, 70, 0, 255, 0, 128, 64,
    ];
    let alpha_frame = TiffRgbaPage {
        width: 2,
        height: 2,
        pixels: alpha_pixels.clone(),
    };
    replace_tiff_page_rgba(&path, 1, &alpha_frame, None, &cancel, |_| {}).unwrap();
    let decoded_alpha = decode_tiff_page(&path, 1).unwrap();
    assert_eq!(decoded_alpha.pixels, alpha_pixels);
    let mut dec2 = Decoder::new(File::open(&path).unwrap()).unwrap();
    dec2.next_image().unwrap();
    assert_eq!(dec2.get_tag_u32(Tag::SamplesPerPixel).unwrap(), 4);
    assert_eq!(dec2.get_tag_u32(Tag::ExtraSamples).unwrap(), 2);
}

#[test]
fn delete_page_removes_target_and_rejects_last_page() {
    let dir = TempDir::new("delete");
    let path = dir.path.join("three.tif");
    {
        let mut file = File::create(&path).unwrap();
        let mut enc = TiffEncoder::new(&mut file).unwrap();
        enc.write_image::<RGB8>(4, 4, &[210, 10, 10].repeat(16))
            .unwrap();
        enc.write_image::<RGB8>(6, 4, &[10, 210, 10].repeat(24))
            .unwrap();
        enc.write_image::<RGB8>(4, 6, &[10, 10, 210].repeat(24))
            .unwrap();
    }
    let cancel = AtomicBool::new(false);
    let out = delete_tiff_page(&path, 1, None, &cancel, |_| {}).unwrap();
    assert_eq!(out.page_count, 2);
    let p0 = decode_tiff_page(&path, 0).unwrap();
    let p1 = decode_tiff_page(&path, 1).unwrap();
    assert_eq!((p0.width, p0.height), (4, 4));
    assert_eq!(&p0.pixels[0..4], &[210, 10, 10, 255]);
    assert_eq!((p1.width, p1.height), (4, 6));
    assert_eq!(&p1.pixels[0..4], &[10, 10, 210, 255]);

    let out2 = delete_tiff_page(&path, 0, None, &cancel, |_| {}).unwrap();
    assert_eq!(out2.page_count, 1);
    assert_eq!(
        delete_tiff_page(&path, 0, None, &cancel, |_| {}),
        Err(TiffWriteError::CannotDeleteLastPage)
    );
}

#[test]
fn big_endian_and_classic_to_bigtiff_upgrade_roundtrip() {
    let dir = TempDir::new("be_bigtiff");
    let path = dir.path.join("be.tif");
    fs::write(&path, build_two_page_1bit_and_rgb_tiff(false, false)).unwrap();
    let cancel = AtomicBool::new(false);

    // Rotate Big-Endian page 1 via fast-path.
    rotate_tiff_page_lossless(&path, 1, 2, None, &cancel, |_| {}).unwrap();
    let p1_rot = decode_tiff_page(&path, 1).unwrap();
    assert_eq!(&p1_rot.pixels[0..4], &[30, 220, 40, 255]);
    assert_eq!(&p1_rot.pixels[4..8], &[240, 10, 20, 255]);

    // Force Classic -> BigTIFF upgrade while replacing page 0.
    let frame = TiffRgbaPage {
        width: 3,
        height: 2,
        pixels: [90, 140, 200, 255].repeat(6),
    };
    let out =
        replace_tiff_page_rgba_inner(&path, 0, &frame, true, None, &cancel, &mut |_| {}).unwrap();
    assert!(out.is_bigtiff);
    assert_eq!(out.page_count, 2);
    let idx = index_tiff_document(&path).unwrap();
    assert!(idx.is_bigtiff());
    let p0 = decode_tiff_page(&path, 0).unwrap();
    assert_eq!((p0.width, p0.height), (3, 2));
    assert_eq!(&p0.pixels[0..4], &[90, 140, 200, 255]);
    let p1 = decode_tiff_page(&path, 1).unwrap();
    assert_eq!(&p1.pixels[0..4], &[30, 220, 40, 255]);
}

#[test]
fn cancel_and_backup_failure_preserve_original_and_clean_temp_files() {
    let dir = TempDir::new("cancel_backup");
    let path = dir.path.join("guard.tif");
    let original = build_two_page_1bit_and_rgb_tiff(true, false);
    fs::write(&path, &original).unwrap();

    let backup_called = AtomicBool::new(false);
    let mid_cancel = AtomicBool::new(false);
    let mut backup_ok = |_: &std::path::Path| {
        backup_called.store(true, Ordering::Relaxed);
        Ok(true)
    };
    let res = rotate_tiff_page_lossless(&path, 1, 1, Some(&mut backup_ok), &mid_cancel, |pct| {
        if pct >= 85 {
            mid_cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(res, Err(TiffWriteError::Cancelled));
    assert!(!backup_called.load(Ordering::Relaxed));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);

    let no_cancel = AtomicBool::new(false);
    let mut backup_err = |_: &std::path::Path| Err("trash unavailable".to_string());
    let err_res = delete_tiff_page(&path, 0, Some(&mut backup_err), &no_cancel, |_| {});
    assert_eq!(
        err_res,
        Err(TiffWriteError::BackupFailed(
            "trash unavailable".to_string()
        ))
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
}
