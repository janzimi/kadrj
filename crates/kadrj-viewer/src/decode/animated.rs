//! Animated `GIF`, `WebP`, and `APNG` decoder with frame delays and bounded RAM budget.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, Delay, Frame, ImageResult};
use kadrj_resizer::fs_ops::to_fs_path;

use crate::formats::{DetectedFormat, detect_file_format};

use super::{DecodeError, DecodedMedia, RgbaFrame};

const MAX_ANIMATION_FRAMES: usize = 600;
const MAX_ANIMATION_BYTES: usize = 128 * 1024 * 1024;
const DEFAULT_ZERO_DELAY_MS: u64 = 100;
const MIN_FRAME_DELAY_MS: u64 = 16;
const MAX_FRAME_DELAY_MS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimationFrame {
    pub frame: RgbaFrame,
    pub delay: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimatedImage {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<AnimationFrame>,
    pub truncated: bool,
}

impl AnimatedImage {
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.frames
            .iter()
            .map(|entry| entry.frame.estimated_bytes())
            .sum::<usize>()
            .max(1)
    }

    #[must_use]
    pub fn primary_frame(&self) -> &RgbaFrame {
        &self.frames[0].frame
    }

    #[must_use]
    pub fn next_index(&self, current: usize) -> usize {
        if self.frames.is_empty() {
            return 0;
        }
        (current + 1) % self.frames.len()
    }
}

fn delay_to_duration(delay: Delay) -> Duration {
    let (numer, denom) = delay.numer_denom_ms();
    let ms = if numer == 0 {
        DEFAULT_ZERO_DELAY_MS
    } else {
        u64::from(numer) / u64::from(denom.max(1))
    };
    let clamped = if ms == 0 {
        DEFAULT_ZERO_DELAY_MS
    } else {
        ms.clamp(MIN_FRAME_DELAY_MS, MAX_FRAME_DELAY_MS)
    };
    Duration::from_millis(clamped)
}

fn collect_frames<'a, D>(decoder: D) -> Result<DecodedMedia, DecodeError>
where
    D: AnimationDecoder<'a>,
{
    let mut frames = Vec::new();
    let mut total_bytes = 0usize;
    let mut truncated = false;

    for frame_res in decoder.into_frames() {
        let frame: Frame = frame_res
            .map_err(|err| DecodeError::new(format!("animation frame decode failed: {err}")))?;
        let delay = delay_to_duration(frame.delay());
        let rgba = frame.into_buffer();
        let (width, height) = rgba.dimensions();
        let rgba_frame = RgbaFrame::new(width, height, rgba.into_raw())?;
        let frame_bytes = rgba_frame.estimated_bytes();

        if !frames.is_empty()
            && (frames.len() >= MAX_ANIMATION_FRAMES
                || total_bytes.saturating_add(frame_bytes) > MAX_ANIMATION_BYTES)
        {
            truncated = true;
            break;
        }

        total_bytes = total_bytes.saturating_add(frame_bytes);
        frames.push(AnimationFrame {
            frame: rgba_frame,
            delay,
        });
    }

    if frames.is_empty() {
        return Err(DecodeError::new("animated image contains zero frames"));
    }

    if frames.len() == 1 {
        let single = frames.swap_remove(0).frame;
        return Ok(DecodedMedia::Static(single));
    }

    let width = frames[0].frame.width;
    let height = frames[0].frame.height;
    Ok(DecodedMedia::Animated(AnimatedImage {
        width,
        height,
        frames,
        truncated,
    }))
}

fn decode_gif_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("GIF open failed: {err}")))?;
    let decoder = GifDecoder::new(BufReader::new(file))
        .map_err(|err| DecodeError::new(format!("GIF decode failed: {err}")))?;
    collect_frames(decoder)
}

fn decode_webp_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("WebP open failed: {err}")))?;
    let decoder = WebPDecoder::new(BufReader::new(file))
        .map_err(|err| DecodeError::new(format!("WebP decode failed: {err}")))?;
    if !decoder.has_animation() {
        let frame = super::raster::decode_raster_path(path)?;
        return Ok(DecodedMedia::Static(frame));
    }
    collect_frames(decoder)
}

pub fn try_decode_apng_path(path: &Path) -> Result<Option<DecodedMedia>, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("PNG open failed: {err}")))?;
    let decoder = PngDecoder::new(BufReader::new(file))
        .map_err(|err| DecodeError::new(format!("PNG header decode failed: {err}")))?;
    let is_apng: ImageResult<bool> = decoder.is_apng();
    if !is_apng.unwrap_or(false) {
        return Ok(None);
    }
    let apng = decoder
        .apng()
        .map_err(|err| DecodeError::new(format!("APNG decode failed: {err}")))?;
    collect_frames(apng).map(Some)
}

pub fn decode_animated_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    match detect_file_format(path) {
        Some(DetectedFormat::Gif) => return decode_gif_path(path),
        Some(DetectedFormat::Webp) => return decode_webp_path(path),
        Some(DetectedFormat::Png) => {
            if let Some(media) = try_decode_apng_path(path)? {
                return Ok(media);
            }
            return super::raster::decode_raster_path(path).map(DecodedMedia::Static);
        }
        Some(_) => return super::raster::decode_raster_path(path).map(DecodedMedia::Static),
        None => {}
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

    match ext.as_deref() {
        Some("gif") => decode_gif_path(path),
        Some("webp") => decode_webp_path(path),
        Some("apng" | "png") => {
            if let Some(media) = try_decode_apng_path(path)? {
                Ok(media)
            } else {
                super::raster::decode_raster_path(path).map(DecodedMedia::Static)
            }
        }
        _ => super::raster::decode_raster_path(path).map(DecodedMedia::Static),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};

    use crate::decode::DecodedMedia;

    use super::decode_animated_path;

    static ANIM_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = ANIM_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_anim_test_{label}_{}_{seq}",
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
    fn decodes_multiframe_gif_as_animated_and_single_frame_as_static() {
        let dir = TempDir::new("gif");
        let anim_path = dir.path.join("anim.gif");
        {
            let file = File::create(&anim_path).unwrap();
            let mut enc = GifEncoder::new(file);
            let frame1 = Frame::from_parts(
                RgbaImage::from_pixel(16, 12, Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(120, 1),
            );
            let frame2 = Frame::from_parts(
                RgbaImage::from_pixel(16, 12, Rgba([0, 0, 255, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(250, 1),
            );
            enc.encode_frame(frame1).unwrap();
            enc.encode_frame(frame2).unwrap();
        }

        let decoded = decode_animated_path(&anim_path).unwrap();
        let DecodedMedia::Animated(anim) = decoded else {
            panic!("expected DecodedMedia::Animated for 2-frame GIF");
        };
        assert_eq!(anim.frames.len(), 2);
        assert_eq!((anim.width, anim.height), (16, 12));
        assert_eq!(anim.frames[0].delay, Duration::from_millis(120));
        assert_eq!(anim.frames[1].delay, Duration::from_millis(250));
        assert_eq!(anim.next_index(1), 0);

        let static_path = dir.path.join("single.gif");
        {
            let file = File::create(&static_path).unwrap();
            let mut enc = GifEncoder::new(file);
            let only = Frame::from_parts(
                RgbaImage::from_pixel(10, 8, Rgba([10, 20, 30, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            enc.encode_frame(only).unwrap();
        }
        assert!(matches!(
            decode_animated_path(&static_path).unwrap(),
            DecodedMedia::Static(_)
        ));
    }

    #[test]
    fn decodes_renamed_animated_gif_by_magic_bytes() {
        let dir = TempDir::new("renamed_gif");
        let renamed_path = dir.path.join("disguised.png");
        {
            let file = File::create(&renamed_path).unwrap();
            let mut enc = GifEncoder::new(file);
            let frame1 = Frame::from_parts(
                RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            let frame2 = Frame::from_parts(
                RgbaImage::from_pixel(8, 8, Rgba([0, 255, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(150, 1),
            );
            enc.encode_frame(frame1).unwrap();
            enc.encode_frame(frame2).unwrap();
        }
        let decoded = decode_animated_path(&renamed_path).unwrap();
        let DecodedMedia::Animated(anim) = decoded else {
            panic!("expected DecodedMedia::Animated for renamed GIF");
        };
        assert_eq!(anim.frames.len(), 2);
    }
}
