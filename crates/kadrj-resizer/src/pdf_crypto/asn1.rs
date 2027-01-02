//! Minimal ASN.1 BER/DER reader (including indefinite-length BER) and canonical DER writer.

use std::fmt::Write as _;

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Timelike, Utc};

use super::CryptoError;

pub const TAG_BOOLEAN: u8 = 0x01;
pub const TAG_INTEGER: u8 = 0x02;
pub const TAG_BIT_STRING: u8 = 0x03;
pub const TAG_OCTET_STRING: u8 = 0x04;
pub const TAG_NULL: u8 = 0x05;
pub const TAG_OID: u8 = 0x06;
pub const TAG_UTF8_STRING: u8 = 0x0C;
pub const TAG_PRINTABLE_STRING: u8 = 0x13;
pub const TAG_TELETEX_STRING: u8 = 0x14;
pub const TAG_IA5_STRING: u8 = 0x16;
pub const TAG_UTC_TIME: u8 = 0x17;
pub const TAG_GEN_TIME: u8 = 0x18;
pub const TAG_BMP_STRING: u8 = 0x1E;
pub const TAG_SEQUENCE: u8 = 0x30;
pub const TAG_SET: u8 = 0x31;

const MAX_ASN1_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy)]
pub struct BerElement<'a> {
    pub tag: u8,
    pub raw: &'a [u8],
    pub content: &'a [u8],
}

pub fn read_ber(input: &[u8]) -> Result<(BerElement<'_>, &[u8]), CryptoError> {
    read_ber_depth(input, 0)
}

fn read_ber_depth(input: &[u8], depth: usize) -> Result<(BerElement<'_>, &[u8]), CryptoError> {
    if depth > MAX_ASN1_DEPTH {
        return Err(CryptoError::InvalidAsn1(
            "nesting depth exceeded".to_string(),
        ));
    }
    if input.len() < 2 {
        return Err(CryptoError::InvalidAsn1("truncated TLV header".to_string()));
    }
    let tag = input[0];
    if (tag & 0x1F) == 0x1F {
        return Err(CryptoError::InvalidAsn1(
            "multi-byte tags unsupported".to_string(),
        ));
    }
    let len_byte = input[1];
    if len_byte == 0x80 {
        if (tag & 0x20) == 0 {
            return Err(CryptoError::InvalidAsn1(
                "indefinite length on primitive tag".to_string(),
            ));
        }
        let mut cursor = &input[2..];
        let mut content_len = 0usize;
        loop {
            if cursor.len() < 2 {
                return Err(CryptoError::InvalidAsn1(
                    "missing BER EOC marker".to_string(),
                ));
            }
            if cursor[0] == 0x00 && cursor[1] == 0x00 {
                let raw_end = 2 + content_len + 2;
                let elem = BerElement {
                    tag,
                    raw: &input[..raw_end],
                    content: &input[2..2 + content_len],
                };
                return Ok((elem, &input[raw_end..]));
            }
            let (child, next) = read_ber_depth(cursor, depth + 1)?;
            content_len += child.raw.len();
            cursor = next;
        }
    }
    let (header_len, body_len) = if (len_byte & 0x80) == 0 {
        (2usize, usize::from(len_byte))
    } else {
        let count = usize::from(len_byte & 0x7F);
        if count == 0 || count > 4 || input.len() < 2 + count {
            return Err(CryptoError::InvalidAsn1("invalid TLV length".to_string()));
        }
        let mut parsed = 0usize;
        for &byte in &input[2..2 + count] {
            parsed = (parsed << 8) | usize::from(byte);
        }
        (2 + count, parsed)
    };
    let total = header_len
        .checked_add(body_len)
        .ok_or_else(|| CryptoError::InvalidAsn1("TLV length overflow".to_string()))?;
    if total > input.len() {
        return Err(CryptoError::InvalidAsn1("truncated TLV body".to_string()));
    }
    let elem = BerElement {
        tag,
        raw: &input[..total],
        content: &input[header_len..total],
    };
    Ok((elem, &input[total..]))
}

pub fn read_children(content: &[u8]) -> Result<Vec<BerElement<'_>>, CryptoError> {
    let mut out = Vec::new();
    let mut cursor = content;
    while !cursor.is_empty() {
        let (elem, next) = read_ber(cursor)?;
        out.push(elem);
        cursor = next;
    }
    Ok(out)
}

pub fn collect_octet_bytes(elem: &BerElement<'_>) -> Result<Vec<u8>, CryptoError> {
    if elem.tag == TAG_OCTET_STRING {
        return Ok(elem.content.to_vec());
    }
    if elem.tag == (TAG_OCTET_STRING | 0x20) {
        let mut out = Vec::new();
        for child in read_children(elem.content)? {
            out.extend_from_slice(&collect_octet_bytes(&child)?);
        }
        return Ok(out);
    }
    Err(CryptoError::InvalidAsn1(
        "expected OCTET STRING".to_string(),
    ))
}

#[must_use]
pub fn decode_oid(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let mut components = Vec::new();
    let mut acc = 0u64;
    let mut in_vlq = false;
    for &byte in bytes {
        acc = acc.checked_shl(7)?.checked_add(u64::from(byte & 0x7F))?;
        in_vlq = true;
        if (byte & 0x80) == 0 {
            components.push(acc);
            acc = 0;
            in_vlq = false;
        }
    }
    if in_vlq || components.is_empty() {
        return None;
    }
    let first_pair = components[0];
    let (root_arc, branch_arc) = if first_pair < 80 {
        (first_pair / 40, first_pair % 40)
    } else {
        (2, first_pair - 80)
    };
    let mut out = format!("{root_arc}.{branch_arc}");
    for &item in &components[1..] {
        let _ = write!(out, ".{item}");
    }
    Some(out)
}

#[must_use]
pub fn decode_asn1_string(elem: &BerElement<'_>) -> String {
    match elem.tag {
        TAG_BMP_STRING => {
            let units: Vec<u16> = elem
                .content
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        TAG_UTF8_STRING | TAG_PRINTABLE_STRING | TAG_IA5_STRING => {
            String::from_utf8_lossy(elem.content).into_owned()
        }
        TAG_TELETEX_STRING => match std::str::from_utf8(elem.content) {
            Ok(valid) => valid.to_string(),
            Err(_) => elem.content.iter().map(|&byte| char::from(byte)).collect(),
        },
        _ => String::from_utf8_lossy(elem.content).into_owned(),
    }
}

fn parse_digits(slice: &str) -> Option<u32> {
    if slice.bytes().all(|b| b.is_ascii_digit()) {
        slice.parse::<u32>().ok()
    } else {
        None
    }
}

fn parse_tz_suffix(tail: &str) -> Option<FixedOffset> {
    if tail == "Z" {
        return FixedOffset::east_opt(0);
    }
    let sign = tail.as_bytes().first().copied()?;
    if tail.len() != 5 || (sign != b'+' && sign != b'-') {
        return None;
    }
    let hours = i32::try_from(parse_digits(&tail[1..3])?).ok()?;
    let mins = i32::try_from(parse_digits(&tail[3..5])?).ok()?;
    let secs = hours * 3600 + mins * 60;
    if sign == b'+' {
        FixedOffset::east_opt(secs)
    } else {
        FixedOffset::west_opt(secs)
    }
}

#[must_use]
pub fn parse_asn1_time(elem: &BerElement<'_>) -> Option<DateTime<Utc>> {
    let raw = std::str::from_utf8(elem.content).ok()?.trim();
    let (year, rest) = match elem.tag {
        TAG_UTC_TIME if raw.len() >= 11 => {
            let yy = i32::try_from(parse_digits(&raw[0..2])?).ok()?;
            let full_year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (full_year, &raw[2..])
        }
        TAG_GEN_TIME if raw.len() >= 13 => {
            let yyyy = i32::try_from(parse_digits(&raw[0..4])?).ok()?;
            (yyyy, &raw[4..])
        }
        _ => return None,
    };
    if rest.len() < 9 {
        return None;
    }
    let month = parse_digits(&rest[0..2])?;
    let day = parse_digits(&rest[2..4])?;
    let hour = parse_digits(&rest[4..6])?;
    let minute = parse_digits(&rest[6..8])?;
    let after_min = &rest[8..];
    let (second, after_sec) = if after_min.len() >= 2
        && after_min.as_bytes()[0].is_ascii_digit()
        && after_min.as_bytes()[1].is_ascii_digit()
    {
        (parse_digits(&after_min[0..2])?, &after_min[2..])
    } else {
        (0, after_min)
    };
    let tz_part = if let Some(stripped) = after_sec.strip_prefix('.') {
        let frac_end = stripped
            .bytes()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(stripped.len());
        &stripped[frac_end..]
    } else {
        after_sec
    };
    let offset = parse_tz_suffix(tz_part)?;
    let naive = NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, second)?;
    offset
        .from_local_datetime(&naive)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
}

#[must_use]
pub fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let len = content.len();
    let mut out = Vec::with_capacity(len + 6);
    out.push(tag);
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xFFFF {
        out.push(0x82);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else if len <= 0x00FF_FFFF {
        out.push(0x83);
        let bytes = (len as u32).to_be_bytes();
        out.extend_from_slice(&bytes[1..]);
    } else {
        out.push(0x84);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(content);
    out
}

#[must_use]
pub fn der_seq(items: &[&[u8]]) -> Vec<u8> {
    let total: usize = items.iter().map(|part| part.len()).sum();
    let mut body = Vec::with_capacity(total);
    for part in items {
        body.extend_from_slice(part);
    }
    der_tlv(TAG_SEQUENCE, &body)
}

#[must_use]
pub fn der_set_sorted(items: &[Vec<u8>]) -> Vec<u8> {
    let mut sorted = items.to_vec();
    sorted.sort();
    let total: usize = sorted.iter().map(Vec::len).sum();
    let mut body = Vec::with_capacity(total);
    for item in &sorted {
        body.extend_from_slice(item);
    }
    der_tlv(TAG_SET, &body)
}

#[must_use]
pub fn der_integer_u64(val: u64) -> Vec<u8> {
    let bytes = val.to_be_bytes();
    der_integer_unsigned_be(&bytes)
}

#[must_use]
pub fn der_integer_unsigned_be(bytes: &[u8]) -> Vec<u8> {
    let first_nonzero = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    let trimmed = &bytes[first_nonzero..];
    if trimmed.is_empty() {
        return der_tlv(TAG_INTEGER, &[0x00]);
    }
    if (trimmed[0] & 0x80) != 0 {
        let mut padded = Vec::with_capacity(trimmed.len() + 1);
        padded.push(0x00);
        padded.extend_from_slice(trimmed);
        return der_tlv(TAG_INTEGER, &padded);
    }
    der_tlv(TAG_INTEGER, trimmed)
}

#[must_use]
pub fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(bytes.len() + 1);
    body.push(0x00);
    body.extend_from_slice(bytes);
    der_tlv(TAG_BIT_STRING, &body)
}

#[must_use]
pub fn der_octet_string(bytes: &[u8]) -> Vec<u8> {
    der_tlv(TAG_OCTET_STRING, bytes)
}

#[must_use]
pub fn der_null() -> Vec<u8> {
    vec![TAG_NULL, 0x00]
}

fn push_vlq(out: &mut Vec<u8>, mut value: u64) {
    let mut rev = [0u8; 10];
    let mut count = 0usize;
    loop {
        rev[count] = (value & 0x7F) as u8;
        count += 1;
        value >>= 7;
        if value == 0 {
            break;
        }
    }
    for idx in (0..count).rev() {
        let marker = if idx == 0 { 0x00 } else { 0x80 };
        out.push(rev[idx] | marker);
    }
}

#[must_use]
pub fn der_oid(arcs: &[u32]) -> Vec<u8> {
    if arcs.len() < 2 {
        return der_tlv(TAG_OID, &[]);
    }
    let mut body = Vec::with_capacity(arcs.len() * 2);
    let combined = u64::from(arcs[0]) * 40 + u64::from(arcs[1]);
    push_vlq(&mut body, combined);
    for &arc in &arcs[2..] {
        push_vlq(&mut body, u64::from(arc));
    }
    der_tlv(TAG_OID, &body)
}

#[must_use]
pub fn der_utf8_string(text: &str) -> Vec<u8> {
    der_tlv(TAG_UTF8_STRING, text.as_bytes())
}

#[must_use]
pub fn der_printable_string(text: &str) -> Vec<u8> {
    der_tlv(TAG_PRINTABLE_STRING, text.as_bytes())
}

#[must_use]
pub fn der_ia5_string(text: &str) -> Vec<u8> {
    der_tlv(TAG_IA5_STRING, text.as_bytes())
}

#[must_use]
pub fn der_asn1_time(dt: DateTime<Utc>) -> Vec<u8> {
    let year = dt.year();
    if (1950..=2049).contains(&year) {
        let stamp = format!(
            "{:02}{:02}{:02}{:02}{:02}{:02}Z",
            year.rem_euclid(100),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        );
        der_tlv(TAG_UTC_TIME, stamp.as_bytes())
    } else {
        let stamp = format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}Z",
            year,
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        );
        der_tlv(TAG_GEN_TIME, stamp.as_bytes())
    }
}

#[must_use]
pub fn der_ctx_explicit(tag_num: u8, inner: &[u8]) -> Vec<u8> {
    der_tlv(0xA0 | (tag_num & 0x1F), inner)
}

#[must_use]
pub fn der_ctx_implicit(tag_num: u8, constructed: bool, content: &[u8]) -> Vec<u8> {
    let base = if constructed { 0xA0 } else { 0x80 };
    der_tlv(base | (tag_num & 0x1F), content)
}

const fn base64_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn decode_base64_bytes(input: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let clean: Vec<u8> = input
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() || !clean.len().is_multiple_of(4) {
        return Err(CryptoError::InvalidInput(
            "invalid Base64 length".to_string(),
        ));
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    let (quads, _) = clean.as_chunks::<4>();
    let last_idx = quads.len().saturating_sub(1);
    for (idx, &quad) in quads.iter().enumerate() {
        let pad = if quad[3] == b'=' {
            if quad[2] == b'=' { 2 } else { 1 }
        } else {
            0
        };
        if pad > 0 && idx != last_idx {
            return Err(CryptoError::InvalidInput(
                "unexpected Base64 padding".to_string(),
            ));
        }
        let invalid = || CryptoError::InvalidInput("invalid Base64 character".to_string());
        let v0 = base64_nibble(quad[0]).ok_or_else(invalid)?;
        let v1 = base64_nibble(quad[1]).ok_or_else(invalid)?;
        let v2 = if pad == 2 {
            0
        } else {
            base64_nibble(quad[2]).ok_or_else(invalid)?
        };
        let v3 = if pad > 0 {
            0
        } else {
            base64_nibble(quad[3]).ok_or_else(invalid)?
        };
        out.push((v0 << 2) | (v1 >> 4));
        if pad < 2 {
            out.push((v1 << 4) | (v2 >> 2));
        }
        if pad == 0 {
            out.push((v2 << 6) | v3);
        }
    }
    Ok(out)
}

pub fn decode_der_or_pem_or_base64(input: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if input.first() == Some(&TAG_SEQUENCE) && read_ber(input).is_ok() {
        return Ok(input.to_vec());
    }
    let stripped = input.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(input);
    if stripped.first() == Some(&TAG_SEQUENCE) && read_ber(stripped).is_ok() {
        return Ok(stripped.to_vec());
    }
    let ascii = std::str::from_utf8(stripped)
        .map_err(|_| CryptoError::InvalidAsn1("input is neither DER nor Base64/PEM".to_string()))?;
    let trimmed = ascii.trim();
    if trimmed.contains("-----BEGIN ") {
        let mut body = Vec::new();
        let mut inside = false;
        for line in trimmed.lines() {
            let clean = line.trim();
            if clean.starts_with("-----BEGIN ") {
                inside = true;
                continue;
            }
            if clean.starts_with("-----END ") {
                break;
            }
            if inside {
                body.extend_from_slice(clean.as_bytes());
            }
        }
        let decoded = decode_base64_bytes(&body)?;
        read_ber(&decoded)?;
        return Ok(decoded);
    }
    let decoded = decode_base64_bytes(trimmed.as_bytes())?;
    read_ber(&decoded)?;
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::{TAG_OCTET_STRING, der_tlv, read_ber};

    #[test]
    fn der_tlv_uses_minimal_three_byte_length_for_64k_to_16m_payloads() {
        let payload = vec![0x5Au8; 0x0001_0000];
        let encoded = der_tlv(TAG_OCTET_STRING, &payload);
        assert_eq!(&encoded[..5], &[TAG_OCTET_STRING, 0x83, 0x01, 0x00, 0x00]);
        let (parsed, rest) = read_ber(&encoded).unwrap();
        assert_eq!(parsed.tag, TAG_OCTET_STRING);
        assert_eq!(parsed.content.len(), payload.len());
        assert_eq!(rest, [0u8; 0]);
    }
}
