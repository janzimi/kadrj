//! Self-signed X.509 v3 certificate builder (`CN`, `title`, `O`, `OU`, `C`) and BER/DER parser.

use std::fmt::Write as _;

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use rand::TryRng;
use rand::rngs::SysRng;
use rsa::PrivateKey;
use rsa::pkcs8::EncodePublicKey;
use sha2::{Digest, Sha256};

use super::CryptoError;
use super::asn1::{
    BerElement, TAG_BOOLEAN, TAG_INTEGER, TAG_OID, TAG_SEQUENCE, TAG_SET, decode_asn1_string,
    decode_oid, der_asn1_time, der_bit_string, der_ctx_explicit, der_ia5_string, der_integer_u64,
    der_integer_unsigned_be, der_null, der_octet_string, der_oid, der_printable_string, der_seq,
    der_set_sorted, der_tlv, der_utf8_string, parse_asn1_time, read_ber, read_children,
};

const OID_COMMON_NAME: &[u32] = &[2, 5, 4, 3];
const OID_COUNTRY: &[u32] = &[2, 5, 4, 6];
const OID_ORGANIZATION: &[u32] = &[2, 5, 4, 10];
const OID_ORG_UNIT: &[u32] = &[2, 5, 4, 11];
const OID_TITLE: &[u32] = &[2, 5, 4, 12];
const OID_EMAIL: &[u32] = &[1, 2, 840, 113_549, 1, 9, 1];
const OID_SHA256_RSA: &[u32] = &[1, 2, 840, 113_549, 1, 1, 11];
const OID_EXT_SKI: &[u32] = &[2, 5, 29, 14];
const OID_EXT_KEY_USAGE: &[u32] = &[2, 5, 29, 15];
const OID_EXT_BASIC_CONSTRAINTS: &[u32] = &[2, 5, 29, 19];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfSignedCertParams {
    pub common_name: String,
    pub title: String,
    pub organization: String,
    pub organizational_unit: String,
    pub country: String,
    pub email: String,
    pub validity_years: u32,
    pub key_bits: usize,
}

impl Default for SelfSignedCertParams {
    fn default() -> Self {
        Self {
            common_name: String::new(),
            title: String::new(),
            organization: String::new(),
            organizational_unit: String::new(),
            country: "RU".to_string(),
            email: String::new(),
            validity_years: 3,
            key_bits: 2048,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GeneratedIdentity {
    pub private_key: PrivateKey,
    pub cert_der: Vec<u8>,
    pub info: CertInfo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    pub serial_hex: String,
    pub common_name: String,
    pub owner_name: String,
    pub title: String,
    pub organization: String,
    pub organizational_unit: String,
    pub issuer_name: String,
    pub not_before: String,
    pub not_after: String,
    pub validity_gost: String,
    pub issuer_raw_der: Vec<u8>,
    pub serial_raw_der: Vec<u8>,
}

impl CertInfo {
    #[must_use]
    pub fn display_position(&self) -> &str {
        if self.title.is_empty() {
            &self.organizational_unit
        } else {
            &self.title
        }
    }

    #[must_use]
    pub fn validity_localized(&self, ru: bool) -> String {
        if self.not_before.is_empty() || self.not_after.is_empty() {
            return String::new();
        }
        if ru {
            format!("с {} до {}", self.not_before, self.not_after)
        } else {
            format!("{} – {}", self.not_before, self.not_after)
        }
    }
}

fn build_rdn(oid_arcs: &[u32], val_der: &[u8]) -> Vec<u8> {
    let atv = der_seq(&[&der_oid(oid_arcs), val_der]);
    der_set_sorted(&[atv])
}

fn build_subject_name(params: &SelfSignedCertParams) -> Vec<u8> {
    let mut rdns = Vec::new();
    let country_clean: String = params
        .country
        .trim()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    let country = if country_clean.len() == 2 {
        country_clean
    } else {
        "RU".to_string()
    };
    rdns.push(build_rdn(OID_COUNTRY, &der_printable_string(&country)));
    if !params.organization.trim().is_empty() {
        rdns.push(build_rdn(
            OID_ORGANIZATION,
            &der_utf8_string(params.organization.trim()),
        ));
    }
    if !params.organizational_unit.trim().is_empty() {
        rdns.push(build_rdn(
            OID_ORG_UNIT,
            &der_utf8_string(params.organizational_unit.trim()),
        ));
    }
    if !params.title.trim().is_empty() {
        rdns.push(build_rdn(OID_TITLE, &der_utf8_string(params.title.trim())));
    }
    rdns.push(build_rdn(
        OID_COMMON_NAME,
        &der_utf8_string(params.common_name.trim()),
    ));
    if !params.email.trim().is_empty() && params.email.is_ascii() {
        rdns.push(build_rdn(OID_EMAIL, &der_ia5_string(params.email.trim())));
    }
    let refs: Vec<&[u8]> = rdns.iter().map(Vec::as_slice).collect();
    der_seq(&refs)
}

fn build_x509_extensions(spki_der: &[u8]) -> Vec<u8> {
    let crit = der_tlv(TAG_BOOLEAN, &[0xFF]);
    let basic_val = der_octet_string(&der_seq(&[]));
    let ext_basic = der_seq(&[&der_oid(OID_EXT_BASIC_CONSTRAINTS), &crit, &basic_val]);

    // KeyUsage: digitalSignature (bit 0) + nonRepudiation/contentCommitment (bit 1).
    let ku_bits = der_tlv(0x03, &[0x06, 0xC0]);
    let ku_val = der_octet_string(&ku_bits);
    let ext_ku = der_seq(&[&der_oid(OID_EXT_KEY_USAGE), &crit, &ku_val]);

    let spki_hash = Sha256::digest(spki_der);
    let ski_val = der_octet_string(&der_octet_string(&spki_hash[..20]));
    let ext_ski = der_seq(&[&der_oid(OID_EXT_SKI), &ski_val]);

    let ext_seq = der_seq(&[&ext_basic, &ext_ku, &ext_ski]);
    der_ctx_explicit(3, &ext_seq)
}

fn add_years_utc(start: DateTime<Utc>, years: u32) -> DateTime<Utc> {
    let target_year = start.year() + i32::try_from(years).unwrap_or(3);
    let date = NaiveDate::from_ymd_opt(target_year, start.month(), start.day())
        .or_else(|| NaiveDate::from_ymd_opt(target_year, start.month(), 28))
        .unwrap_or_else(|| start.date_naive());
    date.and_hms_opt(start.hour(), start.minute(), start.second())
        .map_or(start, |dt| dt.and_utc())
}

pub fn generate_self_signed_identity(
    params: &SelfSignedCertParams,
) -> Result<GeneratedIdentity, CryptoError> {
    if params.common_name.trim().is_empty() {
        return Err(CryptoError::InvalidInput(
            "certificate common name (owner) cannot be empty".to_string(),
        ));
    }
    let key_bits = if params.key_bits >= 3072 { 3072 } else { 2048 };
    let validity_years = params.validity_years.clamp(1, 10);
    let mut rng = SysRng;
    let private_key = PrivateKey::new(&mut rng, key_bits)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;

    let mut serial_bytes = [0u8; 16];
    rng.try_fill_bytes(&mut serial_bytes)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;
    serial_bytes[0] = (serial_bytes[0] & 0x7F) | 0x01;
    let serial_der = der_integer_unsigned_be(&serial_bytes);

    let version_v3 = der_ctx_explicit(0, &der_integer_u64(2));
    let sig_alg = der_seq(&[&der_oid(OID_SHA256_RSA), &der_null()]);
    let name_der = build_subject_name(params);
    let now = Utc::now();
    let until = add_years_utc(now, validity_years);
    let validity = der_seq(&[&der_asn1_time(now), &der_asn1_time(until)]);

    let spki_doc = private_key
        .to_public_key()
        .to_public_key_der()
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;
    let spki_der = spki_doc.as_bytes();
    let extensions = build_x509_extensions(spki_der);

    let tbs_cert = der_seq(&[
        &version_v3,
        &serial_der,
        &sig_alg,
        &name_der,
        &validity,
        &name_der,
        spki_der,
        &extensions,
    ]);
    let sig_bytes = private_key
        .pkcs1v15_sign::<Sha256>(&tbs_cert)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;
    let cert_der = der_seq(&[&tbs_cert, &sig_alg, &der_bit_string(&sig_bytes)]);
    let info = parse_x509_cert_info(&cert_der)?;
    Ok(GeneratedIdentity {
        private_key,
        cert_der,
        info,
    })
}

#[derive(Default)]
struct ParsedDnFields {
    common_name: String,
    surname: String,
    given_name: String,
    title: String,
    organization: String,
    organizational_unit: String,
}

fn parse_name_dn(elem: &BerElement<'_>) -> ParsedDnFields {
    let mut out = ParsedDnFields::default();
    let Ok(rdns) = read_children(elem.content) else {
        return out;
    };
    for rdn in rdns {
        if rdn.tag != TAG_SET {
            continue;
        }
        let Ok(atvs) = read_children(rdn.content) else {
            continue;
        };
        for atv in atvs {
            if atv.tag != TAG_SEQUENCE {
                continue;
            }
            let Ok(parts) = read_children(atv.content) else {
                continue;
            };
            if parts.len() < 2 || parts[0].tag != TAG_OID {
                continue;
            }
            let Some(oid) = decode_oid(parts[0].content) else {
                continue;
            };
            let val = decode_asn1_string(&parts[1]).trim().to_string();
            if val.is_empty() {
                continue;
            }
            match oid.as_str() {
                "2.5.4.3" if out.common_name.is_empty() => out.common_name = val,
                "2.5.4.4" if out.surname.is_empty() => out.surname = val,
                "2.5.4.42" if out.given_name.is_empty() => out.given_name = val,
                "2.5.4.12" if out.title.is_empty() => out.title = val,
                "2.5.4.10" if out.organization.is_empty() => out.organization = val,
                "2.5.4.11" if out.organizational_unit.is_empty() => out.organizational_unit = val,
                _ => {}
            }
        }
    }
    out
}

fn format_serial_hex(raw_int: &[u8]) -> String {
    let first_nz = raw_int
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(raw_int.len());
    let trimmed = if first_nz == raw_int.len() {
        &[0u8][..]
    } else {
        &raw_int[first_nz..]
    };
    let mut hex = String::with_capacity(trimmed.len() * 2);
    for &byte in trimmed {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub fn parse_x509_cert_info(cert_der: &[u8]) -> Result<CertInfo, CryptoError> {
    let (cert_seq, _) = read_ber(cert_der)?;
    if cert_seq.tag != TAG_SEQUENCE {
        return Err(CryptoError::InvalidAsn1(
            "X.509 certificate must be a SEQUENCE".to_string(),
        ));
    }
    let cert_parts = read_children(cert_seq.content)?;
    let tbs = cert_parts
        .first()
        .filter(|e| e.tag == TAG_SEQUENCE)
        .ok_or_else(|| CryptoError::InvalidAsn1("missing tbsCertificate".to_string()))?;
    let fields = read_children(tbs.content)?;
    let offset = usize::from(fields.first().is_some_and(|e| e.tag == 0xA0));
    if fields.len() < offset + 6 {
        return Err(CryptoError::InvalidAsn1(
            "truncated tbsCertificate".to_string(),
        ));
    }
    let serial_elem = &fields[offset];
    if serial_elem.tag != TAG_INTEGER {
        return Err(CryptoError::InvalidAsn1("missing serialNumber".to_string()));
    }
    let issuer_elem = &fields[offset + 2];
    let validity_elem = &fields[offset + 3];
    let subject_elem = &fields[offset + 4];

    let issuer_dn = parse_name_dn(issuer_elem);
    let subject_dn = parse_name_dn(subject_elem);
    let owner_name = if !subject_dn.surname.is_empty() && !subject_dn.given_name.is_empty() {
        format!("{} {}", subject_dn.surname, subject_dn.given_name)
    } else if !subject_dn.common_name.is_empty() {
        subject_dn.common_name.clone()
    } else {
        subject_dn.organization.clone()
    };
    let issuer_name = if issuer_dn.organization.is_empty() {
        issuer_dn.common_name
    } else {
        issuer_dn.organization
    };
    let val_parts = read_children(validity_elem.content)?;
    let not_before = val_parts
        .first()
        .and_then(parse_asn1_time)
        .map_or_else(String::new, |dt| dt.format("%d.%m.%Y").to_string());
    let not_after = val_parts
        .get(1)
        .and_then(parse_asn1_time)
        .map_or_else(String::new, |dt| dt.format("%d.%m.%Y").to_string());
    let validity_gost = if !not_before.is_empty() && !not_after.is_empty() {
        format!("с {not_before} до {not_after}")
    } else {
        String::new()
    };

    Ok(CertInfo {
        serial_hex: format_serial_hex(serial_elem.content),
        common_name: subject_dn.common_name,
        owner_name,
        title: subject_dn.title,
        organization: subject_dn.organization,
        organizational_unit: subject_dn.organizational_unit,
        issuer_name,
        not_before,
        not_after,
        validity_gost,
        issuer_raw_der: issuer_elem.raw.to_vec(),
        serial_raw_der: serial_elem.raw.to_vec(),
    })
}
