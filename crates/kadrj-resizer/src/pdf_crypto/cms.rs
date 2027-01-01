//! CMS / `PKCS#7` `SignedData` (`1.2.840.113549.1.7.2`) detached signature builder and parser
//! with `id-aa-signatureTimeStampToken` (`1.2.840.113549.1.9.16.2.14`) detection.

use chrono::{DateTime, Local, Utc};
use rsa::PrivateKey;
use sha2::Sha256;

use super::CryptoError;
use super::asn1::{
    BerElement, TAG_OID, TAG_SEQUENCE, TAG_SET, decode_der_or_pem_or_base64, decode_oid,
    der_asn1_time, der_ctx_explicit, der_ctx_implicit, der_integer_u64, der_null, der_octet_string,
    der_oid, der_seq, der_set_sorted, parse_asn1_time, read_ber, read_children,
};
use super::x509::{CertInfo, parse_x509_cert_info};

const OID_SIGNED_DATA: &[u32] = &[1, 2, 840, 113_549, 1, 7, 2];
const OID_DATA: &[u32] = &[1, 2, 840, 113_549, 1, 7, 1];
const OID_SHA256: &[u32] = &[2, 16, 840, 1, 101, 3, 4, 2, 1];
const OID_RSA_ENCRYPTION: &[u32] = &[1, 2, 840, 113_549, 1, 1, 1];
const OID_CONTENT_TYPE: &[u32] = &[1, 2, 840, 113_549, 1, 9, 3];
const OID_MESSAGE_DIGEST: &[u32] = &[1, 2, 840, 113_549, 1, 9, 4];
const OID_SIGNING_TIME: &[u32] = &[1, 2, 840, 113_549, 1, 9, 5];

const OID_SIGNED_DATA_STR: &str = "1.2.840.113549.1.7.2";
const OID_SIGNING_TIME_STR: &str = "1.2.840.113549.1.9.5";
const OID_TSP_TOKEN_STR: &str = "1.2.840.113549.1.9.16.2.14";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachedSigInfo {
    pub cert: CertInfo,
    pub signing_time: Option<String>,
    pub has_timestamp_token: bool,
}

fn build_cms_attribute(oid_arcs: &[u32], value_der: &[u8]) -> Vec<u8> {
    let oid = der_oid(oid_arcs);
    let val_set = der_set_sorted(&[value_der.to_vec()]);
    der_seq(&[&oid, &val_set])
}

pub fn create_detached_cms_signature(
    data_sha256: &[u8; 32],
    private_key: &PrivateKey,
    cert_der: &[u8],
    extra_certs_der: &[Vec<u8>],
    signing_time_utc: DateTime<Utc>,
) -> Result<Vec<u8>, CryptoError> {
    let cert_info = parse_x509_cert_info(cert_der)?;
    let sha256_alg = der_seq(&[&der_oid(OID_SHA256), &der_null()]);
    let rsa_alg = der_seq(&[&der_oid(OID_RSA_ENCRYPTION), &der_null()]);

    let attr_content_type = build_cms_attribute(OID_CONTENT_TYPE, &der_oid(OID_DATA));
    let attr_signing_time = build_cms_attribute(OID_SIGNING_TIME, &der_asn1_time(signing_time_utc));
    let attr_digest = build_cms_attribute(OID_MESSAGE_DIGEST, &der_octet_string(data_sha256));
    let signed_attrs_set = der_set_sorted(&[attr_content_type, attr_signing_time, attr_digest]);

    let sig_bytes = private_key
        .pkcs1v15_sign::<Sha256>(&signed_attrs_set)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;

    let (parsed_set, _) = read_ber(&signed_attrs_set)?;
    let signed_attrs_implicit = der_ctx_implicit(0, true, parsed_set.content);

    let signer_version = der_integer_u64(1);
    let sid = der_seq(&[&cert_info.issuer_raw_der, &cert_info.serial_raw_der]);
    let sig_octet = der_octet_string(&sig_bytes);
    let signer_info = der_seq(&[
        &signer_version,
        &sid,
        &sha256_alg,
        &signed_attrs_implicit,
        &rsa_alg,
        &sig_octet,
    ]);

    let sd_version = der_integer_u64(1);
    let digest_algs = der_set_sorted(&[sha256_alg]);
    let encap_content = der_seq(&[&der_oid(OID_DATA)]);
    let mut certs_body = cert_der.to_vec();
    for extra in extra_certs_der {
        certs_body.extend_from_slice(extra);
    }
    let certs_field = der_ctx_implicit(0, true, &certs_body);
    let signer_infos = der_set_sorted(&[signer_info]);
    let signed_data = der_seq(&[
        &sd_version,
        &digest_algs,
        &encap_content,
        &certs_field,
        &signer_infos,
    ]);

    let content_info = der_seq(&[
        &der_oid(OID_SIGNED_DATA),
        &der_ctx_explicit(0, &signed_data),
    ]);
    Ok(content_info)
}

struct ParsedSignerMeta {
    issuer_and_serial: Option<(Vec<u8>, Vec<u8>)>,
    signing_time: Option<String>,
    has_timestamp_token: bool,
}

fn parse_signed_attrs(attrs_elem: &BerElement<'_>) -> Option<String> {
    let attrs = read_children(attrs_elem.content).ok()?;
    for attr in attrs {
        if attr.tag != TAG_SEQUENCE {
            continue;
        }
        let parts = read_children(attr.content).ok()?;
        if parts.len() < 2 || parts[0].tag != TAG_OID {
            continue;
        }
        if decode_oid(parts[0].content).as_deref() == Some(OID_SIGNING_TIME_STR)
            && let Ok(values) = read_children(parts[1].content)
            && let Some(first_val) = values.first()
            && let Some(dt_utc) = parse_asn1_time(first_val)
        {
            let local_dt = DateTime::<Local>::from(dt_utc);
            return Some(local_dt.format("%d.%m.%Y %H:%M:%S").to_string());
        }
    }
    None
}

fn has_tsp_attribute(attrs_elem: &BerElement<'_>) -> bool {
    let Ok(attrs) = read_children(attrs_elem.content) else {
        return false;
    };
    for attr in attrs {
        if attr.tag != TAG_SEQUENCE {
            continue;
        }
        if let Ok(parts) = read_children(attr.content)
            && let Some(oid_elem) = parts.first()
            && oid_elem.tag == TAG_OID
            && decode_oid(oid_elem.content).as_deref() == Some(OID_TSP_TOKEN_STR)
        {
            return true;
        }
    }
    false
}

fn parse_first_signer_info(signer_infos_set: &BerElement<'_>) -> ParsedSignerMeta {
    let mut meta = ParsedSignerMeta {
        issuer_and_serial: None,
        signing_time: None,
        has_timestamp_token: false,
    };
    let Ok(signers) = read_children(signer_infos_set.content) else {
        return meta;
    };
    let Some(first) = signers.first().filter(|e| e.tag == TAG_SEQUENCE) else {
        return meta;
    };
    let Ok(fields) = read_children(first.content) else {
        return meta;
    };
    if let Some(sid) = fields.get(1)
        && sid.tag == TAG_SEQUENCE
        && let Ok(sid_parts) = read_children(sid.content)
        && sid_parts.len() >= 2
    {
        meta.issuer_and_serial = Some((sid_parts[0].raw.to_vec(), sid_parts[1].raw.to_vec()));
    }
    for field in fields.iter().skip(3) {
        if field.tag == 0xA0 {
            meta.signing_time = parse_signed_attrs(field);
        } else if field.tag == 0xA1 && has_tsp_attribute(field) {
            meta.has_timestamp_token = true;
        }
    }
    meta
}

pub fn parse_cms_signature_bytes(input: &[u8]) -> Result<DetachedSigInfo, CryptoError> {
    let der = decode_der_or_pem_or_base64(input)?;
    let (root, _) = read_ber(&der)?;
    if root.tag != TAG_SEQUENCE {
        return Err(CryptoError::InvalidAsn1(
            "CMS ContentInfo must be a SEQUENCE".to_string(),
        ));
    }
    let root_parts = read_children(root.content)?;
    if root_parts.len() < 2 || root_parts[0].tag != TAG_OID {
        return Err(CryptoError::InvalidAsn1(
            "malformed CMS ContentInfo".to_string(),
        ));
    }
    if decode_oid(root_parts[0].content).as_deref() != Some(OID_SIGNED_DATA_STR) {
        return Err(CryptoError::UnsupportedFormat(
            "CMS content is not SignedData (1.2.840.113549.1.7.2)".to_string(),
        ));
    }
    let (signed_data, _) = read_ber(root_parts[1].content)?;
    if signed_data.tag != TAG_SEQUENCE {
        return Err(CryptoError::InvalidAsn1(
            "CMS SignedData must be a SEQUENCE".to_string(),
        ));
    }
    let sd_parts = read_children(signed_data.content)?;
    let mut certs = Vec::new();
    let mut signer_meta = ParsedSignerMeta {
        issuer_and_serial: None,
        signing_time: None,
        has_timestamp_token: false,
    };
    for part in sd_parts.iter().skip(3) {
        if part.tag == 0xA0 {
            for cert_elem in read_children(part.content)? {
                if cert_elem.tag == TAG_SEQUENCE
                    && let Ok(parsed_cert) = parse_x509_cert_info(cert_elem.raw)
                {
                    certs.push(parsed_cert);
                }
            }
        } else if part.tag == TAG_SET {
            signer_meta = parse_first_signer_info(part);
        }
    }
    if certs.is_empty() {
        return Err(CryptoError::InvalidAsn1(
            "no X.509 certificates embedded in CMS SignedData".to_string(),
        ));
    }
    let chosen = signer_meta
        .issuer_and_serial
        .as_ref()
        .and_then(|(issuer, serial)| {
            certs
                .iter()
                .find(|c| c.issuer_raw_der == *issuer && c.serial_raw_der == *serial)
        })
        .cloned()
        .unwrap_or_else(|| certs[0].clone());
    Ok(DetachedSigInfo {
        cert: chosen,
        signing_time: signer_meta.signing_time,
        has_timestamp_token: signer_meta.has_timestamp_token,
    })
}

#[cfg(test)]
mod tests {
    use super::super::asn1::{der_ctx_implicit, der_oid, der_seq, der_set_sorted};
    use super::{OID_TSP_TOKEN_STR, has_tsp_attribute, read_ber};

    #[test]
    fn detects_tsp_unsigned_attribute_oid() {
        let tsp_oid = der_oid(&[1, 2, 840, 113_549, 1, 9, 16, 2, 14]);
        let val_set = der_set_sorted(&[vec![0x05, 0x00]]);
        let attr = der_seq(&[&tsp_oid, &val_set]);
        let unsigned = der_ctx_implicit(1, true, &attr);
        let (elem, _) = read_ber(&unsigned).unwrap();
        assert!(has_tsp_attribute(&elem));
        assert_eq!(OID_TSP_TOKEN_STR, "1.2.840.113549.1.9.16.2.14");
    }

    #[test]
    fn parses_pem_wrapped_cms_signature() {
        let params = super::super::SelfSignedCertParams {
            common_name: "Петров Пётр Петрович".to_string(),
            ..super::super::SelfSignedCertParams::default()
        };
        let id = super::super::generate_self_signed_identity(&params).unwrap();
        let cms = super::create_detached_cms_signature(
            &[0x11; 32],
            &id.private_key,
            &id.cert_der,
            &[],
            chrono::Utc::now(),
        )
        .unwrap();
        let parsed_der = super::parse_cms_signature_bytes(&cms).unwrap();
        assert_eq!(parsed_der.cert.owner_name, "Петров Пётр Петрович");
    }
}
