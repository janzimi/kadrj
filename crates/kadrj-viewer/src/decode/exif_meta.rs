//! EXIF metadata extraction (`kamadak-exif`) for the properties panel and orientation transforms.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;

use exif::{Exif, In, Reader, Tag, Value};
use image::DynamicImage;
use image::metadata::Orientation;
use kadrj_resizer::fs_ops::to_fs_path;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExifSummary {
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub focal_length: Option<String>,
    pub aperture: Option<String>,
    pub shutter_speed: Option<String>,
    pub iso: Option<String>,
    pub date_taken: Option<String>,
    pub orientation: u16,
    pub details: Vec<(String, String)>,
}

impl ExifSummary {
    #[must_use]
    pub fn has_camera_info(&self) -> bool {
        self.camera.is_some()
            || self.lens.is_some()
            || self.focal_length.is_some()
            || self.aperture.is_some()
            || self.shutter_speed.is_some()
            || self.iso.is_some()
    }
}

fn clean_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn clean_ascii_values(slices: &[Vec<u8>]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for raw in slices {
        for segment in raw.split(|&byte| byte == 0) {
            let text = String::from_utf8_lossy(segment);
            if let Some(cleaned) = clean_text(&text)
                && !parts.iter().any(|existing| existing == &cleaned)
            {
                parts.push(cleaned);
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

fn format_exposure_time(num: u32, denom: u32) -> String {
    if num == 0 || denom == 0 {
        return String::new();
    }
    let secs = f64::from(num) / f64::from(denom);
    if secs < 0.67 {
        let inv = (f64::from(denom) / f64::from(num)).round().max(1.0) as u64;
        return format!("1/{inv} s");
    }
    if (secs - secs.round()).abs() < 0.05 {
        format!("{} s", secs.round().max(1.0) as u64)
    } else {
        format!("{secs:.1} s")
    }
}

fn field_display(exif: &Exif, tag: Tag) -> Option<String> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    if let Value::Ascii(slices) = &field.value {
        return clean_ascii_values(slices);
    }
    if tag == Tag::ExposureTime
        && let Value::Rational(values) = &field.value
        && let Some(rat) = values.first()
        && rat.num > 0
        && rat.denom > 0
    {
        return Some(format_exposure_time(rat.num, rat.denom));
    }
    let rendered = field.display_value().with_unit(exif).to_string();
    clean_text(&rendered)
}

fn combine_make_model(make: Option<String>, model: Option<String>) -> Option<String> {
    match (make, model) {
        (Some(mk), Some(md)) => {
            if md
                .to_ascii_lowercase()
                .starts_with(&mk.to_ascii_lowercase())
            {
                Some(md)
            } else {
                Some(format!("{mk} {md}"))
            }
        }
        (Some(mk), None) => Some(mk),
        (None, Some(md)) => Some(md),
        (None, None) => None,
    }
}

fn extract_summary(exif: &Exif) -> ExifSummary {
    let make = field_display(exif, Tag::Make);
    let model = field_display(exif, Tag::Model);
    let camera = combine_make_model(make, model);
    let lens = field_display(exif, Tag::LensModel);
    let focal_length = field_display(exif, Tag::FocalLength);
    let aperture = field_display(exif, Tag::FNumber);
    let shutter_speed = field_display(exif, Tag::ExposureTime);
    let iso = field_display(exif, Tag::PhotographicSensitivity).map(|val| format!("ISO {val}"));
    let date_taken =
        field_display(exif, Tag::DateTimeOriginal).or_else(|| field_display(exif, Tag::DateTime));

    let orientation = exif
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .and_then(|val| u16::try_from(val).ok())
        .filter(|val| (1..=8).contains(val))
        .unwrap_or(1);

    let detail_tags = [
        ("Camera", Tag::Model),
        ("Make", Tag::Make),
        ("Lens", Tag::LensModel),
        ("Focal Length", Tag::FocalLength),
        ("Aperture", Tag::FNumber),
        ("Exposure", Tag::ExposureTime),
        ("ISO", Tag::PhotographicSensitivity),
        ("Date Taken", Tag::DateTimeOriginal),
        ("Color Space", Tag::ColorSpace),
        ("White Balance", Tag::WhiteBalance),
        ("Flash", Tag::Flash),
        ("Software", Tag::Software),
    ];

    let mut details = Vec::new();
    for (label, tag) in detail_tags {
        if let Some(value) = field_display(exif, tag) {
            details.push((label.to_string(), value));
        }
    }

    ExifSummary {
        camera,
        lens,
        focal_length,
        aperture,
        shutter_speed,
        iso,
        date_taken,
        orientation,
        details,
    }
}

#[must_use]
pub fn read_exif_from_reader<R: Read + Seek>(reader: R) -> Option<ExifSummary> {
    let mut buffered = BufReader::new(reader);
    let exif = Reader::new().read_from_container(&mut buffered).ok()?;
    Some(extract_summary(&exif))
}

#[must_use]
pub fn read_exif_from_bytes(bytes: &[u8]) -> Option<ExifSummary> {
    read_exif_from_reader(Cursor::new(bytes))
}

#[must_use]
pub fn read_exif_from_path(path: &Path) -> Option<ExifSummary> {
    let file = File::open(to_fs_path(path)).ok()?;
    read_exif_from_reader(file)
}

#[must_use]
pub const fn orientation_from_exif_code(code: u16) -> Orientation {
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

#[must_use]
pub const fn orientation_swaps_axes(code: u16) -> bool {
    matches!(code, 5..=8)
}

#[must_use]
pub fn apply_exif_orientation(mut img: DynamicImage, code: u16) -> DynamicImage {
    let orientation = orientation_from_exif_code(code);
    if orientation != Orientation::NoTransforms {
        img.apply_orientation(orientation);
    }
    img
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, Rgb, RgbImage};

    use super::{
        apply_exif_orientation, clean_ascii_values, format_exposure_time, orientation_swaps_axes,
        read_exif_from_bytes,
    };

    #[test]
    fn reads_exif_orientation_and_applies_axis_swap() {
        let mut jpeg = Vec::new();
        let img = RgbImage::from_pixel(24, 12, Rgb([10, 20, 30]));
        let mut cursor = std::io::Cursor::new(&mut jpeg);
        img.write_to(&mut cursor, image::ImageFormat::Jpeg).unwrap();

        let exif_app1: [u8; 36] = [
            0xFF, 0xE1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 0x2A, 0, 0, 0, 8,
            0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0,
        ];
        let mut with_exif = Vec::with_capacity(jpeg.len() + exif_app1.len());
        with_exif.extend_from_slice(&jpeg[..2]);
        with_exif.extend_from_slice(&exif_app1);
        with_exif.extend_from_slice(&jpeg[2..]);

        let summary = read_exif_from_bytes(&with_exif).expect("EXIF block should parse");
        assert_eq!(summary.orientation, 6);
        assert!(orientation_swaps_axes(summary.orientation));

        let rotated = apply_exif_orientation(DynamicImage::ImageRgb8(img), summary.orientation);
        assert_eq!((rotated.width(), rotated.height()), (12, 24));
    }

    #[test]
    fn clean_ascii_values_strips_nul_padding_and_empty_slices() {
        let padded = vec![
            b"samsung\0\0".to_vec(),
            Vec::new(),
            b"\0\0\0".to_vec(),
            b"   ".to_vec(),
        ];
        assert_eq!(clean_ascii_values(&padded), Some("samsung".to_string()));

        let empty = vec![Vec::new(), b"\0\0".to_vec()];
        assert_eq!(clean_ascii_values(&empty), None);
    }

    #[test]
    fn format_exposure_time_rounds_fractional_shutter_speeds() {
        assert_eq!(format_exposure_time(20_007, 1_000_000), "1/50 s");
        assert_eq!(format_exposure_time(1, 250), "1/250 s");
        assert_eq!(format_exposure_time(1, 1), "1 s");
        assert_eq!(format_exposure_time(5, 2), "2.5 s");
    }
}
