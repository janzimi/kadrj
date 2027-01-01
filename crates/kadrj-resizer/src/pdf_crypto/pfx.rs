//! Pure-Rust `PKCS#12` (`.pfx` / `.p12`) builder (`PBES2` + `AES-256-CBC` + `HMAC-SHA256`) and
//! reader (supporting modern `PBES2` and legacy Foxit/Windows `3DES`/`RC2-40` containers).

use rand::TryRng;
use rand::rngs::SysRng;
use rsa::PrivateKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use sha1::{Digest as Sha1Digest, Sha1};

use super::CryptoError;
use super::asn1::{
    BerElement, TAG_BMP_STRING, TAG_OCTET_STRING, TAG_OID, TAG_SEQUENCE, TAG_SET,
    collect_octet_bytes, decode_oid, der_ctx_explicit, der_ctx_implicit, der_integer_u64, der_null,
    der_octet_string, der_oid, der_seq, der_set_sorted, der_tlv, read_ber, read_children,
};
use super::pbe::{
    OID_SHA256, compute_pfx_mac, decrypt_with_alg_id, encrypt_pbes2_aes256, verify_pfx_mac,
};
use super::x509::{
    CertInfo, GeneratedIdentity, SelfSignedCertParams, generate_self_signed_identity,
    parse_x509_cert_info,
};

const OID_DATA: &[u32] = &[1, 2, 840, 113_549, 1, 7, 1];
const OID_ENCRYPTED_DATA: &[u32] = &[1, 2, 840, 113_549, 1, 7, 6];
const OID_FRIENDLY_NAME: &[u32] = &[1, 2, 840, 113_549, 1, 9, 20];
const OID_LOCAL_KEY_ID: &[u32] = &[1, 2, 840, 113_549, 1, 9, 21];
const OID_X509_CERT_TYPE: &[u32] = &[1, 2, 840, 113_549, 1, 9, 22, 1];
const OID_SHROUDED_KEY_BAG: &[u32] = &[1, 2, 840, 113_549, 1, 12, 10, 1, 2];
const OID_CERT_BAG: &[u32] = &[1, 2, 840, 113_549, 1, 12, 10, 1, 3];

const OID_DATA_STR: &str = "1.2.840.113549.1.7.1";
const OID_ENCRYPTED_DATA_STR: &str = "1.2.840.113549.1.7.6";
const OID_LOCAL_KEY_ID_STR: &str = "1.2.840.113549.1.9.21";
const OID_X509_CERT_TYPE_STR: &str = "1.2.840.113549.1.9.22.1";
const OID_KEY_BAG_STR: &str = "1.2.840.113549.1.12.10.1.1";
const OID_SHROUDED_KEY_BAG_STR: &str = "1.2.840.113549.1.12.10.1.2";
const OID_CERT_BAG_STR: &str = "1.2.840.113549.1.12.10.1.3";

const PFX_MAC_ITERATIONS: u32 = 10_000;

#[derive(Debug, Clone)]
pub struct PfxIdentity {
    pub private_key: PrivateKey,
    pub cert_der: Vec<u8>,
    pub extra_certs_der: Vec<Vec<u8>>,
    pub info: CertInfo,
}

fn der_bmp_string(text: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        body.extend_from_slice(&unit.to_be_bytes());
    }
    der_tlv(TAG_BMP_STRING, &body)
}

fn build_bag_attrs(friendly_name: &str, local_key_id: &[u8]) -> Vec<u8> {
    let key_id_attr = der_seq(&[
        &der_oid(OID_LOCAL_KEY_ID),
        &der_set_sorted(&[der_octet_string(local_key_id)]),
    ]);
    if friendly_name.trim().is_empty() {
        return der_set_sorted(&[key_id_attr]);
    }
    let name_attr = der_seq(&[
        &der_oid(OID_FRIENDLY_NAME),
        &der_set_sorted(&[der_bmp_string(friendly_name.trim())]),
    ]);
    der_set_sorted(&[key_id_attr, name_attr])
}

pub fn build_pfx_bytes(
    identity: &GeneratedIdentity,
    password: &str,
) -> Result<Vec<u8>, CryptoError> {
    let local_key_id: [u8; 20] = Sha1::digest(&identity.cert_der).into();
    let bag_attrs = build_bag_attrs(&identity.info.owner_name, &local_key_id);

    let cert_val = der_seq(&[
        &der_oid(OID_X509_CERT_TYPE),
        &der_ctx_explicit(0, &der_octet_string(&identity.cert_der)),
    ]);
    let cert_bag = der_seq(&[
        &der_oid(OID_CERT_BAG),
        &der_ctx_explicit(0, &cert_val),
        &bag_attrs,
    ]);
    let cert_safe_contents = der_seq(&[&cert_bag]);
    let (cert_alg, cert_enc_bytes) = encrypt_pbes2_aes256(&cert_safe_contents, password)?;
    let enc_content_info = der_seq(&[
        &der_oid(OID_DATA),
        &cert_alg,
        &der_ctx_implicit(0, false, &cert_enc_bytes),
    ]);
    let enc_data = der_seq(&[&der_integer_u64(0), &enc_content_info]);
    let cert_content_info = der_seq(&[
        &der_oid(OID_ENCRYPTED_DATA),
        &der_ctx_explicit(0, &enc_data),
    ]);

    let pkcs8_doc = identity
        .private_key
        .to_pkcs8_der()
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;
    let (key_alg, key_enc_bytes) = encrypt_pbes2_aes256(pkcs8_doc.as_bytes(), password)?;
    let epki = der_seq(&[&key_alg, &der_octet_string(&key_enc_bytes)]);
    let key_bag = der_seq(&[
        &der_oid(OID_SHROUDED_KEY_BAG),
        &der_ctx_explicit(0, &epki),
        &bag_attrs,
    ]);
    let key_safe_contents = der_seq(&[&key_bag]);
    let key_content_info = der_seq(&[
        &der_oid(OID_DATA),
        &der_ctx_explicit(0, &der_octet_string(&key_safe_contents)),
    ]);

    let auth_safe_bytes = der_seq(&[&cert_content_info, &key_content_info]);
    let auth_safe = der_seq(&[
        &der_oid(OID_DATA),
        &der_ctx_explicit(0, &der_octet_string(&auth_safe_bytes)),
    ]);

    let mut mac_salt = [0u8; 16];
    SysRng
        .try_fill_bytes(&mut mac_salt)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;
    let mac_digest = compute_pfx_mac(
        "2.16.840.1.101.3.4.2.1",
        password,
        &mac_salt,
        PFX_MAC_ITERATIONS,
        &auth_safe_bytes,
        true,
    )?;
    let digest_alg = der_seq(&[&der_oid(OID_SHA256), &der_null()]);
    let digest_info = der_seq(&[&digest_alg, &der_octet_string(&mac_digest)]);
    let mac_data = der_seq(&[
        &digest_info,
        &der_octet_string(&mac_salt),
        &der_integer_u64(u64::from(PFX_MAC_ITERATIONS)),
    ]);

    Ok(der_seq(&[&der_integer_u64(3), &auth_safe, &mac_data]))
}

pub fn generate_pfx_bundle(
    params: &SelfSignedCertParams,
    password: &str,
) -> Result<(Vec<u8>, PfxIdentity), CryptoError> {
    let generated = generate_self_signed_identity(params)?;
    let pfx_bytes = build_pfx_bytes(&generated, password)?;
    let identity = PfxIdentity {
        private_key: generated.private_key,
        cert_der: generated.cert_der,
        extra_certs_der: Vec::new(),
        info: generated.info,
    };
    Ok((pfx_bytes, identity))
}

fn parse_bag_local_key_id(attrs_elem: &BerElement<'_>) -> Option<Vec<u8>> {
    if attrs_elem.tag != TAG_SET {
        return None;
    }
    let attrs = read_children(attrs_elem.content).ok()?;
    for attr in attrs {
        if attr.tag != TAG_SEQUENCE {
            continue;
        }
        let parts = read_children(attr.content).ok()?;
        if parts.len() < 2 || parts[0].tag != TAG_OID {
            continue;
        }
        if decode_oid(parts[0].content).as_deref() == Some(OID_LOCAL_KEY_ID_STR)
            && let Ok(values) = read_children(parts[1].content)
            && let Some(first_val) = values.first()
            && let Ok(id_bytes) = collect_octet_bytes(first_val)
        {
            return Some(id_bytes);
        }
    }
    None
}

fn extract_cert_spki_raw(cert_der: &[u8]) -> Option<Vec<u8>> {
    let (cert_seq, _) = read_ber(cert_der).ok()?;
    let cert_parts = read_children(cert_seq.content).ok()?;
    let tbs = cert_parts.first()?;
    let fields = read_children(tbs.content).ok()?;
    let offset = usize::from(fields.first().is_some_and(|e| e.tag == 0xA0));
    fields.get(offset + 5).map(|e| e.raw.to_vec())
}

struct ParsedBagEntry {
    local_key_id: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

fn unpack_safe_bags(
    safe_contents_der: &[u8],
    password: &str,
    keys: &mut Vec<ParsedBagEntry>,
    certs: &mut Vec<ParsedBagEntry>,
) -> Result<(), CryptoError> {
    let (seq, _) = read_ber(safe_contents_der)?;
    if seq.tag != TAG_SEQUENCE {
        return Err(CryptoError::InvalidAsn1(
            "SafeContents must be SEQUENCE".to_string(),
        ));
    }
    for bag in read_children(seq.content)? {
        if bag.tag != TAG_SEQUENCE {
            continue;
        }
        let parts = read_children(bag.content)?;
        if parts.len() < 2 || parts[0].tag != TAG_OID {
            continue;
        }
        let Some(bag_oid) = decode_oid(parts[0].content) else {
            continue;
        };
        let local_key_id = parts.get(2).and_then(parse_bag_local_key_id);
        let (bag_val, _) = read_ber(parts[1].content)?;
        match bag_oid.as_str() {
            OID_KEY_BAG_STR => keys.push(ParsedBagEntry {
                local_key_id,
                bytes: bag_val.raw.to_vec(),
            }),
            OID_SHROUDED_KEY_BAG_STR => {
                let epki_parts = read_children(bag_val.content)?;
                if epki_parts.len() >= 2 {
                    let enc_bytes = collect_octet_bytes(&epki_parts[1])?;
                    let pkcs8 = decrypt_with_alg_id(&epki_parts[0], &enc_bytes, password)?;
                    keys.push(ParsedBagEntry {
                        local_key_id,
                        bytes: pkcs8,
                    });
                }
            }
            OID_CERT_BAG_STR => {
                let cb_parts = read_children(bag_val.content)?;
                if cb_parts.len() >= 2
                    && decode_oid(cb_parts[0].content).as_deref() == Some(OID_X509_CERT_TYPE_STR)
                {
                    let (inner_octet, _) = read_ber(cb_parts[1].content)?;
                    let cert_der = collect_octet_bytes(&inner_octet)?;
                    certs.push(ParsedBagEntry {
                        local_key_id,
                        bytes: cert_der,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn extract_encrypted_content_octets(elem: &BerElement<'_>) -> Result<Vec<u8>, CryptoError> {
    if elem.tag == 0x80 || elem.tag == TAG_OCTET_STRING {
        return Ok(elem.content.to_vec());
    }
    if elem.tag == 0xA0 {
        let mut out = Vec::new();
        for child in read_children(elem.content)? {
            out.extend_from_slice(&collect_octet_bytes(&child)?);
        }
        return Ok(out);
    }
    Err(CryptoError::InvalidAsn1(
        "missing encryptedContent octets".to_string(),
    ))
}

pub fn load_pfx_identity(pfx_bytes: &[u8], password: &str) -> Result<PfxIdentity, CryptoError> {
    let (root, _) = read_ber(pfx_bytes)?;
    if root.tag != TAG_SEQUENCE {
        return Err(CryptoError::InvalidAsn1(
            "PFX root must be SEQUENCE".to_string(),
        ));
    }
    let root_parts = read_children(root.content)?;
    if root_parts.len() < 2 {
        return Err(CryptoError::InvalidAsn1(
            "truncated PFX structure".to_string(),
        ));
    }
    let auth_parts = read_children(root_parts[1].content)?;
    if auth_parts.len() < 2 || decode_oid(auth_parts[0].content).as_deref() != Some(OID_DATA_STR) {
        return Err(CryptoError::UnsupportedFormat(
            "PFX authSafe must be Data ContentInfo".to_string(),
        ));
    }
    let (auth_octet, _) = read_ber(auth_parts[1].content)?;
    let auth_safe_bytes = collect_octet_bytes(&auth_octet)?;
    if let Some(mac_elem) = root_parts.get(2) {
        verify_pfx_mac(mac_elem, &auth_safe_bytes, password)?;
    }

    let (safe_list, _) = read_ber(&auth_safe_bytes)?;
    let mut keys = Vec::new();
    let mut certs = Vec::new();
    for content_info in read_children(safe_list.content)? {
        let ci_parts = read_children(content_info.content)?;
        if ci_parts.len() < 2 {
            continue;
        }
        let Some(ci_oid) = decode_oid(ci_parts[0].content) else {
            continue;
        };
        let (ci_body, _) = read_ber(ci_parts[1].content)?;
        if ci_oid == OID_DATA_STR {
            let safe_bytes = collect_octet_bytes(&ci_body)?;
            unpack_safe_bags(&safe_bytes, password, &mut keys, &mut certs)?;
        } else if ci_oid == OID_ENCRYPTED_DATA_STR {
            let ed_parts = read_children(ci_body.content)?;
            if ed_parts.len() >= 2 {
                let eci_parts = read_children(ed_parts[1].content)?;
                if eci_parts.len() >= 3 {
                    let ciphertext = extract_encrypted_content_octets(&eci_parts[2])?;
                    let decrypted = decrypt_with_alg_id(&eci_parts[1], &ciphertext, password)?;
                    unpack_safe_bags(&decrypted, password, &mut keys, &mut certs)?;
                }
            }
        }
    }

    let key_entry = keys
        .first()
        .ok_or_else(|| CryptoError::InvalidAsn1("no private key found in PFX".to_string()))?;
    let private_key = PrivateKey::from_pkcs8_der(&key_entry.bytes).map_err(|err| {
        CryptoError::UnsupportedFormat(format!("unsupported RSA private key: {err}"))
    })?;
    if certs.is_empty() {
        return Err(CryptoError::InvalidAsn1(
            "no X.509 certificate found in PFX".to_string(),
        ));
    }
    let expected_spki = private_key
        .to_public_key()
        .to_public_key_der()
        .ok()
        .map(|doc| doc.as_bytes().to_vec());
    let primary_idx = key_entry
        .local_key_id
        .as_ref()
        .and_then(|kid| {
            certs
                .iter()
                .position(|c| c.local_key_id.as_ref() == Some(kid))
        })
        .or_else(|| {
            expected_spki.as_ref().and_then(|spki| {
                certs
                    .iter()
                    .position(|c| extract_cert_spki_raw(&c.bytes).as_ref() == Some(spki))
            })
        })
        .unwrap_or(0);
    let cert_der = certs[primary_idx].bytes.clone();
    let extra_certs_der = certs
        .into_iter()
        .enumerate()
        .filter_map(|(idx, entry)| (idx != primary_idx).then_some(entry.bytes))
        .collect();
    let info = parse_x509_cert_info(&cert_der)?;
    Ok(PfxIdentity {
        private_key,
        cert_der,
        extra_certs_der,
        info,
    })
}

#[cfg(test)]
mod tests {
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockModeEncrypt, KeyIvInit};
    use des::TdesEde3;
    use rc2::Rc2;
    use rsa::pkcs8::EncodePrivateKey;

    use super::super::asn1::{
        der_ctx_explicit, der_ctx_implicit, der_integer_u64, der_null, der_octet_string, der_oid,
        der_seq,
    };
    use super::super::pbe::{compute_pfx_mac, encode_bmp_password, pkcs12_kdf};
    use super::super::x509::{SelfSignedCertParams, generate_self_signed_identity};
    use super::{CryptoError, generate_pfx_bundle, load_pfx_identity};

    #[test]
    fn pfx_generation_roundtrips_and_rejects_wrong_password() {
        let params = SelfSignedCertParams {
            common_name: "Сидорова Анна Ивановна".to_string(),
            title: "Заместитель директора".to_string(),
            organization: "ГБОУ Лицей № 2".to_string(),
            ..SelfSignedCertParams::default()
        };
        let (pfx_bytes, created) = generate_pfx_bundle(&params, "secret-123").unwrap();
        let loaded = load_pfx_identity(&pfx_bytes, "secret-123").unwrap();
        assert_eq!(loaded.info.serial_hex, created.info.serial_hex);
        assert_eq!(loaded.info.owner_name, "Сидорова Анна Ивановна");
        assert_eq!(loaded.info.title, "Заместитель директора");
        assert_eq!(loaded.info.organization, "ГБОУ Лицей № 2");

        let wrong = load_pfx_identity(&pfx_bytes, "wrong-pass");
        assert_eq!(wrong.unwrap_err(), CryptoError::WrongPassword);

        let (empty_pfx, _) = generate_pfx_bundle(&params, "").unwrap();
        let loaded_empty = load_pfx_identity(&empty_pfx, "").unwrap();
        assert_eq!(loaded_empty.info.owner_name, "Сидорова Анна Ивановна");
    }

    #[test]
    fn loads_legacy_foxit_style_rc2_40_and_3des_sha1_pfx() {
        let params = SelfSignedCertParams {
            common_name: "Фёдорова Александра Сергеевна".to_string(),
            title: "Руководитель".to_string(),
            ..SelfSignedCertParams::default()
        };
        let identity = generate_self_signed_identity(&params).unwrap();
        let pass = "foxit-pass";
        let bmp_pass = encode_bmp_password(pass, true);
        let salt = [0x42u8; 8];
        let iterations = 2000u32;

        // CertBag encrypted with legacy pbeWithSHA1And40BitRC2-CBC (Foxit/Windows default).
        let cert_val = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 9, 22, 1]),
            &der_ctx_explicit(0, &der_octet_string(&identity.cert_der)),
        ]);
        let cert_bag = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 12, 10, 1, 3]),
            &der_ctx_explicit(0, &cert_val),
        ]);
        let cert_sc = der_seq(&[&cert_bag]);
        let rc2_key = pkcs12_kdf("1.3.14.3.2.26", 1, &bmp_pass, &salt, iterations, 5).unwrap();
        let rc2_iv = pkcs12_kdf("1.3.14.3.2.26", 2, &bmp_pass, &salt, iterations, 8).unwrap();
        let rc2_ct = cbc::Encryptor::<Rc2>::new_from_slices(&rc2_key, &rc2_iv)
            .unwrap()
            .encrypt_padded_vec::<Pkcs7>(&cert_sc);
        let pbe_params = der_seq(&[
            &der_octet_string(&salt),
            &der_integer_u64(u64::from(iterations)),
        ]);
        let rc2_alg = der_seq(&[&der_oid(&[1, 2, 840, 113_549, 1, 12, 1, 6]), &pbe_params]);
        let enc_ci = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 7, 1]),
            &rc2_alg,
            &der_ctx_implicit(0, false, &rc2_ct),
        ]);
        let cert_ci = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 7, 6]),
            &der_ctx_explicit(0, &der_seq(&[&der_integer_u64(0), &enc_ci])),
        ]);

        // ShroudedKeyBag encrypted with legacy pbeWithSHA1And3-KeyTripleDES-CBC.
        let pkcs8 = identity.private_key.to_pkcs8_der().unwrap();
        let tdes_key = pkcs12_kdf("1.3.14.3.2.26", 1, &bmp_pass, &salt, iterations, 24).unwrap();
        let tdes_iv = pkcs12_kdf("1.3.14.3.2.26", 2, &bmp_pass, &salt, iterations, 8).unwrap();
        let tdes_ct = cbc::Encryptor::<TdesEde3>::new_from_slices(&tdes_key, &tdes_iv)
            .unwrap()
            .encrypt_padded_vec::<Pkcs7>(pkcs8.as_bytes());
        let tdes_alg = der_seq(&[&der_oid(&[1, 2, 840, 113_549, 1, 12, 1, 3]), &pbe_params]);
        let epki = der_seq(&[&tdes_alg, &der_octet_string(&tdes_ct)]);
        let key_bag = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 12, 10, 1, 2]),
            &der_ctx_explicit(0, &epki),
        ]);
        let key_ci = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 7, 1]),
            &der_ctx_explicit(0, &der_octet_string(&der_seq(&[&key_bag]))),
        ]);

        let auth_safe_bytes = der_seq(&[&cert_ci, &key_ci]);
        let auth_safe = der_seq(&[
            &der_oid(&[1, 2, 840, 113_549, 1, 7, 1]),
            &der_ctx_explicit(0, &der_octet_string(&auth_safe_bytes)),
        ]);
        let mac = compute_pfx_mac(
            "1.3.14.3.2.26",
            pass,
            &salt,
            iterations,
            &auth_safe_bytes,
            true,
        )
        .unwrap();
        let mac_data = der_seq(&[
            &der_seq(&[
                &der_seq(&[&der_oid(&[1, 3, 14, 3, 2, 26]), &der_null()]),
                &der_octet_string(&mac),
            ]),
            &der_octet_string(&salt),
            &der_integer_u64(u64::from(iterations)),
        ]);
        let legacy_pfx = der_seq(&[&der_integer_u64(3), &auth_safe, &mac_data]);

        let loaded = load_pfx_identity(&legacy_pfx, pass).unwrap();
        assert_eq!(loaded.info.owner_name, "Фёдорова Александра Сергеевна");
        assert_eq!(loaded.info.serial_hex, identity.info.serial_hex);
    }
}
