//! Lazy multi-page `TIFF` decoder delegating pixel/IFD decoding to `kadrj_resizer::tiff_io`.

use std::path::{Path, PathBuf};

use kadrj_resizer::tiff_io::{
    self, TiffRgbaPage, decode_tiff_first_page, decode_tiff_page, open_tiff_with_first_page,
};

use super::{DecodeError, DecodedMedia, RgbaFrame};

pub use kadrj_resizer::TiffPageInfo;

pub fn index_tiff_pages(path: &Path) -> Result<Vec<TiffPageInfo>, DecodeError> {
    tiff_io::index_tiff_pages(path).map_err(DecodeError::new)
}

fn into_rgba_frame(page: TiffRgbaPage) -> Result<RgbaFrame, DecodeError> {
    RgbaFrame::new(page.width, page.height, page.pixels)
}

#[derive(Debug, Clone)]
pub struct LazyTiffDocument {
    path: PathBuf,
    pages: Vec<TiffPageInfo>,
    first_page: RgbaFrame,
}

impl LazyTiffDocument {
    pub fn decode_first_page(path: &Path) -> Result<RgbaFrame, DecodeError> {
        let page = decode_tiff_first_page(path).map_err(DecodeError::new)?;
        into_rgba_frame(page)
    }

    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let (pages, first_raw) = open_tiff_with_first_page(path).map_err(DecodeError::new)?;
        let first_page = into_rgba_frame(first_raw)?;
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
        let page = decode_tiff_page(&self.path, page_index).map_err(DecodeError::new)?;
        into_rgba_frame(page)
    }
}

pub fn probe_tiff_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    tiff_io::probe_tiff_dimensions(path).map_err(DecodeError::new)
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

    fn push_ifd_entry(buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, value: u32) {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&field_type.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn decodes_8bit_rgb_palette_tiff_despite_tiff_colortype_rejection() {
        let dir = TempDir::new("palette8");
        let tiff_path = dir.path.join("palette.tiff");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());

        let num_entries: u16 = 10;
        let pixel_offset = 8u32 + 2 + u32::from(num_entries) * 12 + 4;
        let colormap_offset = pixel_offset + 4;
        bytes.extend_from_slice(&num_entries.to_le_bytes());
        push_ifd_entry(&mut bytes, 256, 4, 1, 2); // ImageWidth = 2
        push_ifd_entry(&mut bytes, 257, 4, 1, 2); // ImageLength = 2
        push_ifd_entry(&mut bytes, 258, 3, 1, 8); // BitsPerSample = 8
        push_ifd_entry(&mut bytes, 259, 3, 1, 1); // Compression = None
        push_ifd_entry(&mut bytes, 262, 3, 1, 3); // Photometric = RGBPalette
        push_ifd_entry(&mut bytes, 273, 4, 1, pixel_offset); // StripOffsets
        push_ifd_entry(&mut bytes, 277, 3, 1, 1); // SamplesPerPixel = 1
        push_ifd_entry(&mut bytes, 278, 4, 1, 2); // RowsPerStrip = 2
        push_ifd_entry(&mut bytes, 279, 4, 1, 4); // StripByteCounts = 4
        push_ifd_entry(&mut bytes, 320, 3, 768, colormap_offset); // ColorMap
        bytes.extend_from_slice(&0u32.to_le_bytes());

        // 2x2 palette indices: [0 (red), 1 (green), 2 (blue), 0 (red)]
        bytes.extend_from_slice(&[0u8, 1, 2, 0]);
        let mut cmap = vec![0u16; 768];
        cmap[0] = 65535; // red channel for idx 0
        cmap[256 + 1] = 65535; // green channel for idx 1
        cmap[512 + 2] = 65535; // blue channel for idx 2
        for val in cmap {
            bytes.extend_from_slice(&val.to_le_bytes());
        }
        fs::write(&tiff_path, &bytes).unwrap();

        let media = decode_tiff_path(&tiff_path).unwrap();
        let frame = media.primary_frame();
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(&frame.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frame.pixels[4..8], &[0, 255, 0, 255]);
        assert_eq!(&frame.pixels[8..12], &[0, 0, 255, 255]);
        assert_eq!(&frame.pixels[12..16], &[255, 0, 0, 255]);
    }

    #[test]
    fn decodes_1bit_white_is_zero_packed_tiff() {
        let dir = TempDir::new("gray1");
        let tiff_path = dir.path.join("bilevel.tif");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());

        let num_entries: u16 = 9;
        let pixel_offset = 8u32 + 2 + u32::from(num_entries) * 12 + 4;
        bytes.extend_from_slice(&num_entries.to_le_bytes());
        push_ifd_entry(&mut bytes, 256, 4, 1, 4); // ImageWidth = 4
        push_ifd_entry(&mut bytes, 257, 4, 1, 1); // ImageLength = 1
        push_ifd_entry(&mut bytes, 258, 3, 1, 1); // BitsPerSample = 1
        push_ifd_entry(&mut bytes, 259, 3, 1, 1); // Compression = None
        push_ifd_entry(&mut bytes, 262, 3, 1, 0); // Photometric = WhiteIsZero
        push_ifd_entry(&mut bytes, 273, 4, 1, pixel_offset);
        push_ifd_entry(&mut bytes, 277, 3, 1, 1);
        push_ifd_entry(&mut bytes, 278, 4, 1, 1);
        push_ifd_entry(&mut bytes, 279, 4, 1, 1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        // Bits: 1010_0000 -> WhiteIsZero: [black, white, black, white]
        bytes.push(0b1010_0000);
        fs::write(&tiff_path, &bytes).unwrap();

        let media = decode_tiff_path(&tiff_path).unwrap();
        let frame = media.primary_frame();
        assert_eq!((frame.width, frame.height), (4, 1));
        assert_eq!(&frame.pixels[0..4], &[0, 0, 0, 255]);
        assert_eq!(&frame.pixels[4..8], &[255, 255, 255, 255]);
        assert_eq!(&frame.pixels[8..12], &[0, 0, 0, 255]);
        assert_eq!(&frame.pixels[12..16], &[255, 255, 255, 255]);
    }
}
