//! Cross-platform clipboard helpers for copying and pasting text and RGBA images.

use std::borrow::Cow;
use std::error::Error;
use std::fmt;

use arboard::{Clipboard, ImageData};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardRgba {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    InvalidImageBuffer(&'static str),
    Unavailable(String),
    Empty,
    OperationFailed(String),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidImageBuffer(reason) => {
                write!(formatter, "invalid RGBA clipboard buffer: {reason}")
            }
            Self::Unavailable(reason) => write!(formatter, "clipboard unavailable: {reason}"),
            Self::Empty => write!(formatter, "clipboard does not contain requested data"),
            Self::OperationFailed(reason) => {
                write!(formatter, "clipboard operation failed: {reason}")
            }
        }
    }
}

impl Error for ClipboardError {}

impl ClipboardRgba {
    pub fn new(width: usize, height: usize, bytes: Vec<u8>) -> Result<Self, ClipboardError> {
        let Some(expected) = width.checked_mul(height).and_then(|px| px.checked_mul(4)) else {
            return Err(ClipboardError::InvalidImageBuffer("dimensions overflow"));
        };
        if width == 0 || height == 0 {
            return Err(ClipboardError::InvalidImageBuffer(
                "image dimensions must be non-zero",
            ));
        }
        if bytes.len() != expected {
            return Err(ClipboardError::InvalidImageBuffer(
                "RGBA byte length does not match width * height * 4",
            ));
        }
        Ok(Self {
            width,
            height,
            bytes,
        })
    }
}

fn map_arboard_error(err: &arboard::Error) -> ClipboardError {
    match err {
        arboard::Error::ContentNotAvailable => ClipboardError::Empty,
        arboard::Error::ClipboardNotSupported => ClipboardError::Unavailable(err.to_string()),
        _ => ClipboardError::OperationFailed(err.to_string()),
    }
}

pub fn copy_text(text: &str) -> Result<(), ClipboardError> {
    let mut clipboard =
        Clipboard::new().map_err(|err| ClipboardError::Unavailable(err.to_string()))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|err| map_arboard_error(&err))
}

pub fn paste_text() -> Result<String, ClipboardError> {
    let mut clipboard =
        Clipboard::new().map_err(|err| ClipboardError::Unavailable(err.to_string()))?;
    clipboard.get_text().map_err(|err| map_arboard_error(&err))
}

pub fn copy_rgba_image(image: &ClipboardRgba) -> Result<(), ClipboardError> {
    let expected = image
        .width
        .checked_mul(image.height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(ClipboardError::InvalidImageBuffer("dimensions overflow"))?;
    if image.width == 0 || image.height == 0 || image.bytes.len() != expected {
        return Err(ClipboardError::InvalidImageBuffer(
            "RGBA byte length does not match width * height * 4",
        ));
    }

    let mut clipboard =
        Clipboard::new().map_err(|err| ClipboardError::Unavailable(err.to_string()))?;
    let payload = ImageData {
        width: image.width,
        height: image.height,
        bytes: Cow::Borrowed(&image.bytes),
    };
    clipboard
        .set_image(payload)
        .map_err(|err| map_arboard_error(&err))
}

pub fn paste_rgba_image() -> Result<ClipboardRgba, ClipboardError> {
    let mut clipboard =
        Clipboard::new().map_err(|err| ClipboardError::Unavailable(err.to_string()))?;
    let data = clipboard
        .get_image()
        .map_err(|err| map_arboard_error(&err))?;
    ClipboardRgba::new(data.width, data.height, data.bytes.into_owned())
}

#[cfg(test)]
mod tests {
    use super::{ClipboardError, ClipboardRgba};

    #[test]
    fn clipboard_rgba_validates_dimensions_and_buffer_length() {
        let valid = ClipboardRgba::new(2, 2, vec![255; 16]).unwrap();
        assert_eq!(valid.width, 2);
        assert_eq!(valid.height, 2);

        assert!(matches!(
            ClipboardRgba::new(0, 2, Vec::new()),
            Err(ClipboardError::InvalidImageBuffer(_))
        ));
        assert!(matches!(
            ClipboardRgba::new(2, 2, vec![0; 12]),
            Err(ClipboardError::InvalidImageBuffer(_))
        ));
    }
}
