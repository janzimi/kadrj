//! Fast embedded JPEG preview extractor for 20 camera RAW formats (TIFF/IFD, `CR3` ISO BMFF, `RAF`)
//! with EXIF orientation support and bounded file reads.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use image::ImageReader;
use kadrj_resizer::fs_ops::to_fs_path;

use super::exif_meta::{
    apply_exif_orientation, orientation_swaps_axes, read_exif_from_bytes, read_exif_from_path,
};
use super::{DecodeError, RgbaFrame};

const RAF_MAGIC: &[u8; 16] = b"FUJIFILMCCD-RAW ";
const MAX_IFD_VISITS: usize = 64;
const MAX_PREVIEW_BYTES: usize = 32 * 1024 * 1024;
const FALLBACK_SCAN_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PreviewSpan {
    offset: u64,
    length: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn u16(self, bytes: &[u8]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes([bytes[0], bytes[1]]),
            Self::Big => u16::from_be_bytes([bytes[0], bytes[1]]),
        }
    }

    fn u32(self, bytes: &[u8]) -> u32 {
        match self {
            Self::Little => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            Self::Big => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        }
    }
}

fn read_exact_at<R: Read + Seek>(reader: &mut R, offset: u64, buf: &mut [u8]) -> bool {
    reader.seek(SeekFrom::Start(offset)).is_ok() && reader.read_exact(buf).is_ok()
}

fn is_valid_jpeg_start<R: Read + Seek>(reader: &mut R, span: PreviewSpan, file_len: u64) -> bool {
    if span.length < 64 || span.length > MAX_PREVIEW_BYTES as u64 {
        return false;
    }
    let Some(end) = span.offset.checked_add(span.length) else {
        return false;
    };
    if end > file_len {
        return false;
    }
    let mut soi = [0u8; 2];
    read_exact_at(reader, span.offset, &mut soi) && soi == [0xFF, 0xD8]
}

fn extract_raf_span<R: Read + Seek>(reader: &mut R, file_len: u64) -> Option<PreviewSpan> {
    let mut header = [0u8; 92];
    if !read_exact_at(reader, 0, &mut header) || &header[..16] != RAF_MAGIC {
        return None;
    }
    let offset = u64::from(u32::from_be_bytes([
        header[84], header[85], header[86], header[87],
    ]));
    let length = u64::from(u32::from_be_bytes([
        header[88], header[89], header[90], header[91],
    ]));
    let span = PreviewSpan { offset, length };
    is_valid_jpeg_start(reader, span, file_len).then_some(span)
}

fn read_tiff_entry_u32(
    reader: &mut (impl Read + Seek),
    endian: Endian,
    field_type: u16,
    count: u32,
    raw_val: [u8; 4],
) -> Option<u32> {
    if count == 0 {
        return None;
    }
    if count == 1 {
        return match field_type {
            3 => Some(u32::from(endian.u16(&raw_val[..2]))),
            4 | 13 => Some(endian.u32(&raw_val)),
            _ => None,
        };
    }
    let data_offset = u64::from(endian.u32(&raw_val));
    let mut first = [0u8; 4];
    match field_type {
        3 => {
            let mut two = [0u8; 2];
            read_exact_at(reader, data_offset, &mut two).then(|| u32::from(endian.u16(&two)))
        }
        4 | 13 => read_exact_at(reader, data_offset, &mut first).then(|| endian.u32(&first)),
        _ => None,
    }
}

fn read_sub_ifd_offsets(
    reader: &mut (impl Read + Seek),
    endian: Endian,
    field_type: u16,
    count: u32,
    raw_val: [u8; 4],
) -> Vec<u64> {
    if !matches!(field_type, 4 | 13) || count == 0 {
        return Vec::new();
    }
    let capped = count.min(16) as usize;
    if capped == 1 {
        return vec![u64::from(endian.u32(&raw_val))];
    }
    let table_offset = u64::from(endian.u32(&raw_val));
    let mut buf = vec![0u8; capped * 4];
    if !read_exact_at(reader, table_offset, &mut buf) {
        return Vec::new();
    }
    buf.as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u64::from(endian.u32(chunk)))
        .collect()
}

struct TiffIfdScan {
    candidates: Vec<PreviewSpan>,
    orientation: u16,
}

fn parse_tiff_ifd_tree<R: Read + Seek>(reader: &mut R, file_len: u64) -> Option<TiffIfdScan> {
    let mut head = [0u8; 8];
    if !read_exact_at(reader, 0, &mut head) {
        return None;
    }
    let endian = match &head[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return None,
    };
    let magic = endian.u16(&head[2..4]);
    // 42 = standard TIFF/CR2/NEF/DNG/ARW; 0x0055 = Panasonic RW2; 0x4F52/0x5352 = Olympus ORF.
    if !matches!(magic, 42 | 0x0055 | 0x4F52 | 0x5352) {
        return None;
    }

    let first_ifd = if magic == 0x0055 {
        let mut rw2_off = [0u8; 4];
        if !read_exact_at(reader, 4, &mut rw2_off) {
            return None;
        }
        u64::from(endian.u32(&rw2_off))
    } else {
        u64::from(endian.u32(&head[4..8]))
    };

    let mut stack = vec![first_ifd];
    let mut visited = HashSet::new();
    let mut candidates = Vec::new();
    let mut orientation = 1u16;

    while let Some(ifd_offset) = stack.pop() {
        if ifd_offset == 0
            || ifd_offset >= file_len
            || visited.len() >= MAX_IFD_VISITS
            || !visited.insert(ifd_offset)
        {
            continue;
        }

        let mut count_bytes = [0u8; 2];
        if !read_exact_at(reader, ifd_offset, &mut count_bytes) {
            continue;
        }
        let entry_count = usize::from(endian.u16(&count_bytes)).min(256);
        let mut table = vec![0u8; entry_count * 12];
        if !read_exact_at(reader, ifd_offset + 2, &mut table) {
            continue;
        }

        let mut jpg_off: Option<u64> = None;
        let mut jpg_len: Option<u64> = None;
        let mut strip_off: Option<u64> = None;
        let mut strip_len: Option<u64> = None;

        for entry in table.as_chunks::<12>().0 {
            let tag = endian.u16(&entry[0..2]);
            let field_type = endian.u16(&entry[2..4]);
            let count = endian.u32(&entry[4..8]);
            let raw_val = [entry[8], entry[9], entry[10], entry[11]];

            match tag {
                0x0112 if orientation == 1 => {
                    if let Some(val) =
                        read_tiff_entry_u32(reader, endian, field_type, count, raw_val)
                        && (1..=8).contains(&val)
                    {
                        orientation = val as u16;
                    }
                }
                0x0201 => {
                    jpg_off = read_tiff_entry_u32(reader, endian, field_type, count, raw_val)
                        .map(u64::from);
                }
                0x0202 => {
                    jpg_len = read_tiff_entry_u32(reader, endian, field_type, count, raw_val)
                        .map(u64::from);
                }
                0x0111 => {
                    strip_off = read_tiff_entry_u32(reader, endian, field_type, count, raw_val)
                        .map(u64::from);
                }
                0x0117 => {
                    strip_len = read_tiff_entry_u32(reader, endian, field_type, count, raw_val)
                        .map(u64::from);
                }
                0x002E if magic == 0x0055 && count > 64 => {
                    let span = PreviewSpan {
                        offset: u64::from(endian.u32(&raw_val)),
                        length: u64::from(count),
                    };
                    if is_valid_jpeg_start(reader, span, file_len) {
                        candidates.push(span);
                    }
                }
                0x014A | 0x8769 => {
                    for sub in read_sub_ifd_offsets(reader, endian, field_type, count, raw_val) {
                        stack.push(sub);
                    }
                }
                _ => {}
            }
        }

        if let (Some(offset), Some(length)) = (jpg_off, jpg_len) {
            let span = PreviewSpan { offset, length };
            if is_valid_jpeg_start(reader, span, file_len) {
                candidates.push(span);
            }
        }
        if let (Some(offset), Some(length)) = (strip_off, strip_len) {
            let span = PreviewSpan { offset, length };
            if is_valid_jpeg_start(reader, span, file_len) {
                candidates.push(span);
            }
        }

        let next_ifd_pos = ifd_offset + 2 + (entry_count as u64) * 12;
        let mut next_bytes = [0u8; 4];
        if read_exact_at(reader, next_ifd_pos, &mut next_bytes) {
            let next_off = u64::from(endian.u32(&next_bytes));
            if next_off != 0 {
                stack.push(next_off);
            }
        }
    }

    Some(TiffIfdScan {
        candidates,
        orientation,
    })
}

fn find_largest_jpeg_in_slice(data: &[u8]) -> Option<&[u8]> {
    let mut best: Option<&[u8]> = None;
    let mut pos = 0usize;

    while pos + 4 < data.len() {
        let Some(rel_soi) = data[pos..]
            .windows(3)
            .position(|win| win[0] == 0xFF && win[1] == 0xD8 && win[2] == 0xFF)
        else {
            break;
        };
        let start = pos + rel_soi;
        let search_from = start + 3;
        if let Some(rel_eoi) = data[search_from..]
            .windows(2)
            .position(|win| win == [0xFF, 0xD9])
        {
            let end = search_from + rel_eoi + 2;
            let slice = &data[start..end];
            if slice.len() >= 128 && best.is_none_or(|prev| slice.len() > prev.len()) {
                best = Some(slice);
            }
            pos = end;
        } else {
            break;
        }
    }

    best
}

fn scan_isobmff_for_preview<R: Read + Seek>(
    reader: &mut R,
    range_start: u64,
    range_end: u64,
    depth: u8,
    out: &mut Vec<PreviewSpan>,
) {
    if depth > 4 || range_start + 8 > range_end {
        return;
    }

    let mut cursor = range_start;
    let mut box_count = 0usize;
    while cursor + 8 <= range_end && box_count < 64 {
        box_count += 1;
        let mut header = [0u8; 8];
        if !read_exact_at(reader, cursor, &mut header) {
            break;
        }
        let size32 = u64::from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]));
        let box_type = [header[4], header[5], header[6], header[7]];
        let (box_size, header_len) = if size32 == 1 {
            let mut ext = [0u8; 8];
            if !read_exact_at(reader, cursor + 8, &mut ext) {
                break;
            }
            (u64::from_be_bytes(ext), 16u64)
        } else if size32 == 0 {
            (range_end - cursor, 8u64)
        } else {
            (size32, 8u64)
        };

        if box_size < header_len || cursor.saturating_add(box_size) > range_end {
            break;
        }
        let payload_start = cursor + header_len;
        let box_end = cursor + box_size;

        if matches!(&box_type, b"moov" | b"trak" | b"mdia" | b"udta") {
            scan_isobmff_for_preview(reader, payload_start, box_end, depth + 1, out);
        } else if &box_type == b"uuid" && box_end > payload_start + 24 {
            // Canon CR3 stores a PRVW box inside a 16-byte UUID box (often preceded by 8-byte header).
            scan_isobmff_for_preview(reader, payload_start + 16, box_end, depth + 1, out);
            scan_isobmff_for_preview(reader, payload_start + 24, box_end, depth + 1, out);
        } else if &box_type == b"PRVW" && box_end > payload_start + 16 {
            let mut prvw_meta = [0u8; 16];
            if read_exact_at(reader, payload_start, &mut prvw_meta) {
                let jpeg_len = u64::from(u32::from_be_bytes([
                    prvw_meta[12],
                    prvw_meta[13],
                    prvw_meta[14],
                    prvw_meta[15],
                ]));
                let span = PreviewSpan {
                    offset: payload_start + 16,
                    length: jpeg_len,
                };
                if is_valid_jpeg_start(reader, span, box_end) {
                    out.push(span);
                }
            }
        } else if &box_type == b"THMB" && box_end > payload_start + 16 {
            let mut thmb_meta = [0u8; 16];
            if read_exact_at(reader, payload_start, &mut thmb_meta) {
                let jpeg_len = u64::from(u32::from_be_bytes([
                    thmb_meta[8],
                    thmb_meta[9],
                    thmb_meta[10],
                    thmb_meta[11],
                ]));
                let span = PreviewSpan {
                    offset: payload_start + 16,
                    length: jpeg_len,
                };
                if is_valid_jpeg_start(reader, span, box_end) {
                    out.push(span);
                }
            }
        }

        cursor = box_end;
    }
}

fn is_isobmff<R: Read + Seek>(reader: &mut R) -> bool {
    let mut head = [0u8; 12];
    read_exact_at(reader, 0, &mut head) && &head[4..8] == b"ftyp"
}

fn read_span_bytes<R: Read + Seek>(
    reader: &mut R,
    span: PreviewSpan,
) -> Result<Vec<u8>, DecodeError> {
    let len = usize::try_from(span.length)
        .map_err(|_| DecodeError::new("RAW preview span exceeds usize"))?;
    let mut bytes = vec![0u8; len];
    if !read_exact_at(reader, span.offset, &mut bytes) {
        return Err(DecodeError::new("failed to read RAW embedded JPEG bytes"));
    }
    Ok(bytes)
}

#[derive(Debug, Clone)]
pub struct ExtractedRawPreview {
    pub jpeg_bytes: Vec<u8>,
    pub orientation: u16,
}

pub fn extract_raw_preview_from_reader<R: Read + Seek>(
    reader: &mut R,
) -> Result<ExtractedRawPreview, DecodeError> {
    let file_len = reader
        .seek(SeekFrom::End(0))
        .map_err(|err| DecodeError::new(format!("RAW seek failed: {err}")))?;

    if let Some(raf_span) = extract_raf_span(reader, file_len) {
        let jpeg_bytes = read_span_bytes(reader, raf_span)?;
        let orientation = read_exif_from_bytes(&jpeg_bytes).map_or(1, |meta| meta.orientation);
        return Ok(ExtractedRawPreview {
            jpeg_bytes,
            orientation,
        });
    }

    if is_isobmff(reader) {
        let mut spans = Vec::new();
        scan_isobmff_for_preview(reader, 0, file_len, 0, &mut spans);
        if let Some(best) = spans.into_iter().max_by_key(|span| span.length) {
            let jpeg_bytes = read_span_bytes(reader, best)?;
            let orientation = read_exif_from_bytes(&jpeg_bytes).map_or(1, |meta| meta.orientation);
            return Ok(ExtractedRawPreview {
                jpeg_bytes,
                orientation,
            });
        }
    }

    let mut raw_orientation = 1u16;
    if let Some(scan) = parse_tiff_ifd_tree(reader, file_len) {
        raw_orientation = scan.orientation;
        if let Some(best) = scan.candidates.into_iter().max_by_key(|span| span.length) {
            let jpeg_bytes = read_span_bytes(reader, best)?;
            let orientation = if raw_orientation == 1 {
                read_exif_from_bytes(&jpeg_bytes).map_or(1, |meta| meta.orientation)
            } else {
                raw_orientation
            };
            return Ok(ExtractedRawPreview {
                jpeg_bytes,
                orientation,
            });
        }
    }

    let scan_len = usize::try_from(file_len.min(FALLBACK_SCAN_LIMIT as u64)).unwrap_or(0);
    let mut prefix = vec![0u8; scan_len];
    if scan_len > 0
        && read_exact_at(reader, 0, &mut prefix)
        && let Some(jpeg) = find_largest_jpeg_in_slice(&prefix)
    {
        let jpeg_bytes = jpeg.to_vec();
        let orientation = if raw_orientation == 1 {
            read_exif_from_bytes(&jpeg_bytes).map_or(1, |meta| meta.orientation)
        } else {
            raw_orientation
        };
        return Ok(ExtractedRawPreview {
            jpeg_bytes,
            orientation,
        });
    }

    Err(DecodeError::new(
        "no embedded JPEG preview found in RAW file",
    ))
}

pub fn probe_raw_preview_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    let mut file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("RAW open failed: {err}")))?;
    let extracted = extract_raw_preview_from_reader(&mut file)?;
    let reader = ImageReader::new(Cursor::new(&extracted.jpeg_bytes))
        .with_guessed_format()
        .map_err(|err| DecodeError::new(format!("RAW preview probe failed: {err}")))?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|err| DecodeError::new(format!("RAW preview dimensions failed: {err}")))?;

    let orientation = if extracted.orientation == 1 {
        read_exif_from_path(path).map_or(1, |meta| meta.orientation)
    } else {
        extracted.orientation
    };
    if orientation_swaps_axes(orientation) {
        Ok((height, width))
    } else {
        Ok((width, height))
    }
}

pub fn decode_raw_preview_path(path: &Path) -> Result<RgbaFrame, DecodeError> {
    let mut file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("RAW open failed: {err}")))?;
    let extracted = extract_raw_preview_from_reader(&mut file)?;
    let img = ImageReader::new(Cursor::new(&extracted.jpeg_bytes))
        .with_guessed_format()
        .map_err(|err| DecodeError::new(format!("RAW preview format failed: {err}")))?
        .decode()
        .map_err(|err| DecodeError::new(format!("RAW preview decode failed: {err}")))?;

    let orientation = if extracted.orientation == 1 {
        read_exif_from_path(path).map_or(1, |meta| meta.orientation)
    } else {
        extracted.orientation
    };
    let oriented = apply_exif_orientation(img, orientation);
    Ok(RgbaFrame::from_dynamic_image(&oriented))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageFormat, Rgb, RgbImage};

    use super::extract_raw_preview_from_reader;

    fn make_jpeg(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        let img = RgbImage::from_pixel(width, height, Rgb(color));
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
            .unwrap();
        out
    }

    #[test]
    fn extracts_preview_from_synthetic_fujifilm_raf() {
        let preview = make_jpeg(40, 24, [180, 90, 40]);
        let mut raf = vec![0u8; 128];
        raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        let offset = 128u32;
        let len = u32::try_from(preview.len()).unwrap();
        raf[84..88].copy_from_slice(&offset.to_be_bytes());
        raf[88..92].copy_from_slice(&len.to_be_bytes());
        raf.extend_from_slice(&preview);

        let extracted = extract_raw_preview_from_reader(&mut Cursor::new(raf)).unwrap();
        assert_eq!(extracted.jpeg_bytes, preview);
    }

    #[test]
    fn selects_largest_preview_from_tiff_ifd_chain_and_reads_orientation() {
        let small_thumb = make_jpeg(16, 12, [10, 10, 10]);
        let large_preview = make_jpeg(64, 40, [40, 120, 220]);
        assert!(large_preview.len() > small_thumb.len());

        let mut buf = Vec::new();
        // Little-endian TIFF header, IFD0 at offset 8.
        buf.extend_from_slice(b"II");
        buf.extend_from_slice(&42u16.to_le_bytes());
        buf.extend_from_slice(&8u32.to_le_bytes());

        // IFD0: 3 entries (Orientation=6, JPEGInterchangeFormat, JPEGInterchangeFormatLength) + next IFD1.
        let ifd1_offset: u32 = 8 + 2 + 3 * 12 + 4;
        let thumb_offset: u32 = ifd1_offset + 2 + 2 * 12 + 4;
        let preview_offset: u32 = thumb_offset + u32::try_from(small_thumb.len()).unwrap();

        buf.extend_from_slice(&3u16.to_le_bytes());
        // Tag 0x0112 (Orientation = 6)
        buf.extend_from_slice(&0x0112u16.to_le_bytes());
        buf.extend_from_slice(&3u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&6u32.to_le_bytes());
        // Tag 0x0201 (thumb offset)
        buf.extend_from_slice(&0x0201u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&thumb_offset.to_le_bytes());
        // Tag 0x0202 (thumb length)
        buf.extend_from_slice(&0x0202u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&u32::try_from(small_thumb.len()).unwrap().to_le_bytes());
        buf.extend_from_slice(&ifd1_offset.to_le_bytes());

        // IFD1: 2 entries (large preview)
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&0x0201u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&preview_offset.to_le_bytes());
        buf.extend_from_slice(&0x0202u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&u32::try_from(large_preview.len()).unwrap().to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());

        buf.extend_from_slice(&small_thumb);
        buf.extend_from_slice(&large_preview);

        let extracted = extract_raw_preview_from_reader(&mut Cursor::new(buf)).unwrap();
        assert_eq!(extracted.orientation, 6);
        assert_eq!(extracted.jpeg_bytes, large_preview);
    }

    #[test]
    fn extracts_preview_from_synthetic_cr3_prvw_box() {
        let preview = make_jpeg(48, 32, [200, 150, 50]);
        let mut prvw = Vec::new();
        let prvw_size = u32::try_from(8 + 16 + preview.len()).unwrap();
        prvw.extend_from_slice(&prvw_size.to_be_bytes());
        prvw.extend_from_slice(b"PRVW");
        prvw.extend_from_slice(&[0u8; 12]);
        prvw.extend_from_slice(&u32::try_from(preview.len()).unwrap().to_be_bytes());
        prvw.extend_from_slice(&preview);

        let mut uuid = Vec::new();
        let uuid_size = u32::try_from(8 + 16 + prvw.len()).unwrap();
        uuid.extend_from_slice(&uuid_size.to_be_bytes());
        uuid.extend_from_slice(b"uuid");
        uuid.extend_from_slice(&[0x85; 16]);
        uuid.extend_from_slice(&prvw);

        let mut cr3 = Vec::new();
        cr3.extend_from_slice(&20u32.to_be_bytes());
        cr3.extend_from_slice(b"ftypcrx \x00\x00\x00\x00crx ");
        cr3.extend_from_slice(&uuid);

        let extracted = extract_raw_preview_from_reader(&mut Cursor::new(cr3)).unwrap();
        assert_eq!(extracted.jpeg_bytes, preview);
    }

    #[test]
    fn rejects_non_raw_garbage_bytes() {
        let err = extract_raw_preview_from_reader(&mut Cursor::new(b"plain text without jpeg"))
            .unwrap_err();
        assert!(err.message.contains("no embedded JPEG"));
    }
}
