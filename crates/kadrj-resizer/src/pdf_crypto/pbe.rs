//! `PKCS#12` key derivation (`RFC 7292`), `MAC` verification, and `PBES2` / legacy `PBE`
//! (`AES-CBC`, `3DES-CBC`, `RC2-40-CBC`, `RC2-128-CBC`) encryption and decryption.

use aes::{Aes128, Aes192, Aes256};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use des::TdesEde3;
use hmac::{Hmac, KeyInit, Mac};
use pbkdf2::pbkdf2_hmac;
use rand::TryRng;
use rand::rngs::SysRng;
use rc2::Rc2;
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha384, Sha512};

use super::CryptoError;
use super::asn1::{
    BerElement, TAG_INTEGER, TAG_OCTET_STRING, TAG_OID, TAG_SEQUENCE, decode_oid, der_integer_u64,
    der_null, der_octet_string, der_oid, der_seq, read_children,
};

pub const OID_PBKDF2: &[u32] = &[1, 2, 840, 113_549, 1, 5, 12];
pub const OID_PBES2: &[u32] = &[1, 2, 840, 113_549, 1, 5, 13];
pub const OID_HMAC_SHA256: &[u32] = &[1, 2, 840, 113_549, 2, 9];
pub const OID_AES256_CBC: &[u32] = &[2, 16, 840, 1, 101, 3, 4, 1, 42];
pub const OID_SHA256: &[u32] = &[2, 16, 840, 1, 101, 3, 4, 2, 1];

const OID_SHA1_STR: &str = "1.3.14.3.2.26";
const OID_SHA256_STR: &str = "2.16.840.1.101.3.4.2.1";
const OID_SHA384_STR: &str = "2.16.840.1.101.3.4.2.2";
const OID_SHA512_STR: &str = "2.16.840.1.101.3.4.2.3";

const OID_PBKDF2_STR: &str = "1.2.840.113549.1.5.12";
const OID_PBES2_STR: &str = "1.2.840.113549.1.5.13";
const OID_HMAC_SHA1_STR: &str = "1.2.840.113549.2.7";
const OID_HMAC_SHA256_STR: &str = "1.2.840.113549.2.9";
const OID_HMAC_SHA384_STR: &str = "1.2.840.113549.2.10";
const OID_HMAC_SHA512_STR: &str = "1.2.840.113549.2.11";

const OID_AES128_CBC_STR: &str = "2.16.840.1.101.3.4.1.2";
const OID_AES192_CBC_STR: &str = "2.16.840.1.101.3.4.1.22";
const OID_AES256_CBC_STR: &str = "2.16.840.1.101.3.4.1.42";
const OID_DES_EDE3_CBC_STR: &str = "1.2.840.113549.3.7";

const OID_PBE_SHA1_3DES_STR: &str = "1.2.840.113549.1.12.1.3";
const OID_PBE_SHA1_RC2_128_STR: &str = "1.2.840.113549.1.12.1.5";
const OID_PBE_SHA1_RC2_40_STR: &str = "1.2.840.113549.1.12.1.6";

const DEFAULT_KDF_ITERATIONS: u32 = 10_000;
const MAX_KDF_ITERATIONS: u32 = 2_000_000;
const MAX_PBES2_KEY_LEN: usize = 64;

fn validate_kdf_iterations(iterations: u32) -> Result<u32, CryptoError> {
    if iterations == 0 || iterations > MAX_KDF_ITERATIONS {
        return Err(CryptoError::UnsupportedFormat(format!(
            "KDF iteration count {iterations} exceeds supported limit"
        )));
    }
    Ok(iterations)
}

pub(super) fn read_asn1_u32(elem: &BerElement<'_>) -> Option<u32> {
    if elem.tag != TAG_INTEGER || elem.content.is_empty() || elem.content.len() > 5 {
        return None;
    }
    let mut acc = 0u64;
    for &byte in elem.content {
        acc = (acc << 8) | u64::from(byte);
    }
    u32::try_from(acc).ok()
}

fn hash_block_and_digest_len(hash_oid: &str) -> Result<(usize, usize), CryptoError> {
    match hash_oid {
        OID_SHA1_STR => Ok((64, 20)),
        OID_SHA256_STR => Ok((64, 32)),
        OID_SHA384_STR => Ok((128, 48)),
        OID_SHA512_STR => Ok((128, 64)),
        other => Err(CryptoError::UnsupportedFormat(format!(
            "unsupported PKCS#12 hash OID {other}"
        ))),
    }
}

fn hash_bytes(hash_oid: &str, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    match hash_oid {
        OID_SHA1_STR => Ok(Sha1::digest(data).to_vec()),
        OID_SHA256_STR => Ok(Sha256::digest(data).to_vec()),
        OID_SHA384_STR => Ok(Sha384::digest(data).to_vec()),
        OID_SHA512_STR => Ok(Sha512::digest(data).to_vec()),
        other => Err(CryptoError::UnsupportedFormat(format!(
            "unsupported PKCS#12 hash OID {other}"
        ))),
    }
}

fn compute_hmac(hash_oid: &str, mac_key: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let map_err = |_| CryptoError::CryptoFailure("HMAC key setup failed".to_string());
    match hash_oid {
        OID_SHA1_STR => {
            let mut mac = Hmac::<Sha1>::new_from_slice(mac_key).map_err(map_err)?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        OID_SHA256_STR => {
            let mut mac = Hmac::<Sha256>::new_from_slice(mac_key).map_err(map_err)?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        OID_SHA384_STR => {
            let mut mac = Hmac::<Sha384>::new_from_slice(mac_key).map_err(map_err)?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        OID_SHA512_STR => {
            let mut mac = Hmac::<Sha512>::new_from_slice(mac_key).map_err(map_err)?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        other => Err(CryptoError::UnsupportedFormat(format!(
            "unsupported MAC hash OID {other}"
        ))),
    }
}

pub(super) fn encode_bmp_password(password: &str, empty_as_null: bool) -> Vec<u8> {
    if password.is_empty() {
        return if empty_as_null {
            vec![0x00, 0x00]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::with_capacity((password.len() + 1) * 2);
    for unit in password.encode_utf16() {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out.extend_from_slice(&[0x00, 0x00]);
    out
}

fn repeat_to_multiple(source: &[u8], block_size: usize) -> Vec<u8> {
    if source.is_empty() {
        return Vec::new();
    }
    let target_len = block_size * source.len().div_ceil(block_size);
    let mut out = Vec::with_capacity(target_len);
    for idx in 0..target_len {
        out.push(source[idx % source.len()]);
    }
    out
}

pub(super) fn pkcs12_kdf(
    hash_oid: &str,
    id_byte: u8,
    pass_bytes: &[u8],
    salt: &[u8],
    iterations: u32,
    out_len: usize,
) -> Result<Vec<u8>, CryptoError> {
    let (block_size, digest_size) = hash_block_and_digest_len(hash_oid)?;
    let rounds = iterations.max(1);
    let diversifier = vec![id_byte; block_size];
    let mut combined = repeat_to_multiple(salt, block_size);
    combined.extend_from_slice(&repeat_to_multiple(pass_bytes, block_size));

    let blocks_needed = out_len.div_ceil(digest_size);
    let mut derived = Vec::with_capacity(blocks_needed * digest_size);
    let mut round_input = Vec::with_capacity(block_size + combined.len());

    for step in 0..blocks_needed {
        round_input.clear();
        round_input.extend_from_slice(&diversifier);
        round_input.extend_from_slice(&combined);
        let mut digest_buf = hash_bytes(hash_oid, &round_input)?;
        for _ in 1..rounds {
            digest_buf = hash_bytes(hash_oid, &digest_buf)?;
        }
        derived.extend_from_slice(&digest_buf);
        if step + 1 < blocks_needed {
            let addend = repeat_to_multiple(&digest_buf, block_size);
            for chunk in combined.chunks_exact_mut(block_size) {
                let mut carry = 1u16;
                for pos in (0..block_size).rev() {
                    let sum = u16::from(chunk[pos]) + u16::from(addend[pos]) + carry;
                    chunk[pos] = (sum & 0xFF) as u8;
                    carry = sum >> 8;
                }
            }
        }
    }
    derived.truncate(out_len);
    Ok(derived)
}

pub(super) fn compute_pfx_mac(
    hash_oid: &str,
    password: &str,
    salt: &[u8],
    iterations: u32,
    data: &[u8],
    empty_as_null: bool,
) -> Result<Vec<u8>, CryptoError> {
    let (_, digest_size) = hash_block_and_digest_len(hash_oid)?;
    let pass_bytes = encode_bmp_password(password, empty_as_null);
    let mac_key = pkcs12_kdf(hash_oid, 3, &pass_bytes, salt, iterations, digest_size)?;
    compute_hmac(hash_oid, &mac_key, data)
}

pub(super) fn verify_pfx_mac(
    mac_data_elem: &BerElement<'_>,
    auth_safe_bytes: &[u8],
    password: &str,
) -> Result<(), CryptoError> {
    let parts = read_children(mac_data_elem.content)?;
    if parts.len() < 2 || parts[0].tag != TAG_SEQUENCE || parts[1].tag != TAG_OCTET_STRING {
        return Err(CryptoError::InvalidAsn1(
            "malformed PKCS#12 MacData".to_string(),
        ));
    }
    let digest_info = read_children(parts[0].content)?;
    if digest_info.len() < 2 || digest_info[0].tag != TAG_SEQUENCE {
        return Err(CryptoError::InvalidAsn1(
            "malformed MacData DigestInfo".to_string(),
        ));
    }
    let alg_parts = read_children(digest_info[0].content)?;
    let hash_oid = alg_parts
        .first()
        .filter(|e| e.tag == TAG_OID)
        .and_then(|e| decode_oid(e.content))
        .ok_or_else(|| CryptoError::InvalidAsn1("missing MAC hash OID".to_string()))?;
    let expected_mac = digest_info[1].content;
    let salt = parts[1].content;
    let iterations = match parts.get(2) {
        Some(iter_elem) => {
            let raw = read_asn1_u32(iter_elem).ok_or_else(|| {
                CryptoError::InvalidAsn1("invalid PKCS#12 MAC iteration count".to_string())
            })?;
            validate_kdf_iterations(raw)?
        }
        None => 1,
    };

    let primary = compute_pfx_mac(&hash_oid, password, salt, iterations, auth_safe_bytes, true)?;
    if primary == expected_mac {
        return Ok(());
    }
    if password.is_empty() {
        let alt = compute_pfx_mac(
            &hash_oid,
            password,
            salt,
            iterations,
            auth_safe_bytes,
            false,
        )?;
        if alt == expected_mac {
            return Ok(());
        }
    }
    Err(CryptoError::WrongPassword)
}

pub(super) fn encrypt_pbes2_aes256(
    plaintext: &[u8],
    password: &str,
) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
    let mut salt = [0u8; 16];
    let mut init_vec = [0u8; 16];
    SysRng
        .try_fill_bytes(&mut salt)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;
    SysRng
        .try_fill_bytes(&mut init_vec)
        .map_err(|err| CryptoError::CryptoFailure(err.to_string()))?;

    let mut derived_key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(
        password.as_bytes(),
        &salt,
        DEFAULT_KDF_ITERATIONS,
        &mut derived_key,
    );
    let enc = cbc::Encryptor::<Aes256>::new_from_slices(&derived_key, &init_vec)
        .map_err(|_| CryptoError::CryptoFailure("AES-256-CBC init failed".to_string()))?;
    let ciphertext = enc.encrypt_padded_vec::<Pkcs7>(plaintext);

    let prf_alg = der_seq(&[&der_oid(OID_HMAC_SHA256), &der_null()]);
    let pbkdf2_params = der_seq(&[
        &der_octet_string(&salt),
        &der_integer_u64(u64::from(DEFAULT_KDF_ITERATIONS)),
        &der_integer_u64(32),
        &prf_alg,
    ]);
    let kdf_alg = der_seq(&[&der_oid(OID_PBKDF2), &pbkdf2_params]);
    let cipher_alg = der_seq(&[&der_oid(OID_AES256_CBC), &der_octet_string(&init_vec)]);
    let pbes2_params = der_seq(&[&kdf_alg, &cipher_alg]);
    let alg_id = der_seq(&[&der_oid(OID_PBES2), &pbes2_params]);
    Ok((alg_id, ciphertext))
}

fn decrypt_cbc_cipher(
    cipher_oid: &str,
    key: &[u8],
    init_vec: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    match cipher_oid {
        OID_AES128_CBC_STR => cbc::Decryptor::<Aes128>::new_from_slices(key, init_vec)
            .map_err(|_| CryptoError::CryptoFailure("invalid AES-128 key/IV".to_string()))?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| CryptoError::WrongPassword),
        OID_AES192_CBC_STR => cbc::Decryptor::<Aes192>::new_from_slices(key, init_vec)
            .map_err(|_| CryptoError::CryptoFailure("invalid AES-192 key/IV".to_string()))?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| CryptoError::WrongPassword),
        OID_AES256_CBC_STR => cbc::Decryptor::<Aes256>::new_from_slices(key, init_vec)
            .map_err(|_| CryptoError::CryptoFailure("invalid AES-256 key/IV".to_string()))?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| CryptoError::WrongPassword),
        OID_DES_EDE3_CBC_STR => cbc::Decryptor::<TdesEde3>::new_from_slices(key, init_vec)
            .map_err(|_| CryptoError::CryptoFailure("invalid 3DES key/IV".to_string()))?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| CryptoError::WrongPassword),
        other => Err(CryptoError::UnsupportedFormat(format!(
            "unsupported PBES2 cipher OID {other}"
        ))),
    }
}

fn decrypt_pbes2(
    params_elem: &BerElement<'_>,
    ciphertext: &[u8],
    password: &str,
) -> Result<Vec<u8>, CryptoError> {
    let parts = read_children(params_elem.content)?;
    if parts.len() < 2 {
        return Err(CryptoError::InvalidAsn1(
            "malformed PBES2-params".to_string(),
        ));
    }
    let kdf_parts = read_children(parts[0].content)?;
    let kdf_oid = kdf_parts
        .first()
        .and_then(|e| decode_oid(e.content))
        .unwrap_or_default();
    if kdf_oid != OID_PBKDF2_STR || kdf_parts.len() < 2 {
        return Err(CryptoError::UnsupportedFormat(format!(
            "unsupported PBES2 KDF {kdf_oid}"
        )));
    }
    let pbkdf2_fields = read_children(kdf_parts[1].content)?;
    if pbkdf2_fields.len() < 2 || pbkdf2_fields[0].tag != TAG_OCTET_STRING {
        return Err(CryptoError::InvalidAsn1(
            "malformed PBKDF2-params".to_string(),
        ));
    }
    let salt = pbkdf2_fields[0].content;
    let raw_iterations = read_asn1_u32(&pbkdf2_fields[1])
        .ok_or_else(|| CryptoError::InvalidAsn1("invalid PBKDF2 iteration count".to_string()))?;
    let iterations = validate_kdf_iterations(raw_iterations)?;
    let mut explicit_len: Option<usize> = None;
    let mut prf_oid = OID_HMAC_SHA1_STR.to_string();
    for extra in pbkdf2_fields.iter().skip(2) {
        if extra.tag == TAG_INTEGER {
            let parsed_len = read_asn1_u32(extra)
                .ok_or_else(|| CryptoError::InvalidAsn1("invalid PBKDF2 keyLength".to_string()))?;
            explicit_len = Some(parsed_len as usize);
        } else if extra.tag == TAG_SEQUENCE
            && let Ok(prf_parts) = read_children(extra.content)
            && let Some(oid) = prf_parts.first().and_then(|e| decode_oid(e.content))
        {
            prf_oid = oid;
        }
    }

    let enc_parts = read_children(parts[1].content)?;
    if enc_parts.len() < 2 || enc_parts[1].tag != TAG_OCTET_STRING {
        return Err(CryptoError::InvalidAsn1(
            "malformed PBES2 cipher".to_string(),
        ));
    }
    let cipher_oid = decode_oid(enc_parts[0].content).unwrap_or_default();
    let default_key_len = match cipher_oid.as_str() {
        OID_AES128_CBC_STR => 16,
        OID_AES192_CBC_STR | OID_DES_EDE3_CBC_STR => 24,
        OID_AES256_CBC_STR => 32,
        other => {
            return Err(CryptoError::UnsupportedFormat(format!(
                "unsupported PBES2 cipher {other}"
            )));
        }
    };
    let key_len = explicit_len.unwrap_or(default_key_len);
    if key_len == 0 || key_len > MAX_PBES2_KEY_LEN {
        return Err(CryptoError::UnsupportedFormat(format!(
            "unsupported PBES2 derived key length {key_len}"
        )));
    }
    let mut derived_key = vec![0u8; key_len];
    match prf_oid.as_str() {
        OID_HMAC_SHA1_STR => {
            pbkdf2_hmac::<Sha1>(password.as_bytes(), salt, iterations, &mut derived_key);
        }
        OID_HMAC_SHA256_STR => {
            pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iterations, &mut derived_key);
        }
        OID_HMAC_SHA384_STR => {
            pbkdf2_hmac::<Sha384>(password.as_bytes(), salt, iterations, &mut derived_key);
        }
        OID_HMAC_SHA512_STR => {
            pbkdf2_hmac::<Sha512>(password.as_bytes(), salt, iterations, &mut derived_key);
        }
        other => {
            return Err(CryptoError::UnsupportedFormat(format!(
                "unsupported PBKDF2 PRF {other}"
            )));
        }
    }
    decrypt_cbc_cipher(&cipher_oid, &derived_key, enc_parts[1].content, ciphertext)
}

fn decrypt_pkcs12_pbe_once(
    alg_oid: &str,
    salt: &[u8],
    iterations: u32,
    ciphertext: &[u8],
    pass_bytes: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    match alg_oid {
        OID_PBE_SHA1_3DES_STR => {
            let key = pkcs12_kdf(OID_SHA1_STR, 1, pass_bytes, salt, iterations, 24)?;
            let init_vec = pkcs12_kdf(OID_SHA1_STR, 2, pass_bytes, salt, iterations, 8)?;
            cbc::Decryptor::<TdesEde3>::new_from_slices(&key, &init_vec)
                .map_err(|_| CryptoError::CryptoFailure("3DES init failed".to_string()))?
                .decrypt_padded_vec::<Pkcs7>(ciphertext)
                .map_err(|_| CryptoError::WrongPassword)
        }
        OID_PBE_SHA1_RC2_128_STR | OID_PBE_SHA1_RC2_40_STR => {
            let key_len = if alg_oid == OID_PBE_SHA1_RC2_40_STR {
                5
            } else {
                16
            };
            let key = pkcs12_kdf(OID_SHA1_STR, 1, pass_bytes, salt, iterations, key_len)?;
            let init_vec = pkcs12_kdf(OID_SHA1_STR, 2, pass_bytes, salt, iterations, 8)?;
            cbc::Decryptor::<Rc2>::new_from_slices(&key, &init_vec)
                .map_err(|_| CryptoError::CryptoFailure("RC2 init failed".to_string()))?
                .decrypt_padded_vec::<Pkcs7>(ciphertext)
                .map_err(|_| CryptoError::WrongPassword)
        }
        other => Err(CryptoError::UnsupportedFormat(format!(
            "unsupported PKCS#12 PBE OID {other}"
        ))),
    }
}

pub(super) fn decrypt_with_alg_id(
    alg_elem: &BerElement<'_>,
    ciphertext: &[u8],
    password: &str,
) -> Result<Vec<u8>, CryptoError> {
    let parts = read_children(alg_elem.content)?;
    if parts.len() < 2 || parts[0].tag != TAG_OID {
        return Err(CryptoError::InvalidAsn1(
            "malformed encryption AlgorithmIdentifier".to_string(),
        ));
    }
    let alg_oid = decode_oid(parts[0].content)
        .ok_or_else(|| CryptoError::InvalidAsn1("invalid encryption OID".to_string()))?;
    if alg_oid == OID_PBES2_STR {
        return decrypt_pbes2(&parts[1], ciphertext, password);
    }
    let pbe_parts = read_children(parts[1].content)?;
    if pbe_parts.len() < 2 || pbe_parts[0].tag != TAG_OCTET_STRING {
        return Err(CryptoError::InvalidAsn1(
            "malformed PKCS#12 PBE params".to_string(),
        ));
    }
    let salt = pbe_parts[0].content;
    let raw_iterations = read_asn1_u32(&pbe_parts[1]).ok_or_else(|| {
        CryptoError::InvalidAsn1("invalid PKCS#12 PBE iteration count".to_string())
    })?;
    let iterations = validate_kdf_iterations(raw_iterations)?;
    let primary = encode_bmp_password(password, true);
    let first_try = decrypt_pkcs12_pbe_once(&alg_oid, salt, iterations, ciphertext, &primary);
    if first_try.is_ok() || !password.is_empty() {
        return first_try;
    }
    decrypt_pkcs12_pbe_once(&alg_oid, salt, iterations, ciphertext, &[])
}

#[cfg(test)]
mod tests {
    use super::super::CryptoError;
    use super::super::asn1::{
        der_integer_u64, der_null, der_octet_string, der_oid, der_seq, read_ber,
    };
    use super::{
        MAX_KDF_ITERATIONS, OID_AES256_CBC, OID_HMAC_SHA256, OID_PBES2, OID_PBKDF2,
        decrypt_with_alg_id,
    };

    #[test]
    fn rejects_excessive_kdf_iterations_and_key_length() {
        let prf = der_seq(&[&der_oid(OID_HMAC_SHA256), &der_null()]);
        let cipher = der_seq(&[&der_oid(OID_AES256_CBC), &der_octet_string(&[0u8; 16])]);

        let bad_iter_params = der_seq(&[
            &der_octet_string(&[1u8; 16]),
            &der_integer_u64(u64::from(MAX_KDF_ITERATIONS) + 1),
            &der_integer_u64(32),
            &prf,
        ]);
        let bad_iter_alg = der_seq(&[
            &der_oid(OID_PBES2),
            &der_seq(&[&der_seq(&[&der_oid(OID_PBKDF2), &bad_iter_params]), &cipher]),
        ]);
        let (iter_alg_elem, _) = read_ber(&bad_iter_alg).unwrap();
        assert!(matches!(
            decrypt_with_alg_id(&iter_alg_elem, &[0u8; 16], "pw"),
            Err(CryptoError::UnsupportedFormat(_))
        ));

        let bad_keylen_params = der_seq(&[
            &der_octet_string(&[1u8; 16]),
            &der_integer_u64(1000),
            &der_integer_u64(1024),
            &prf,
        ]);
        let bad_keylen_alg = der_seq(&[
            &der_oid(OID_PBES2),
            &der_seq(&[
                &der_seq(&[&der_oid(OID_PBKDF2), &bad_keylen_params]),
                &cipher,
            ]),
        ]);
        let (keylen_alg_elem, _) = read_ber(&bad_keylen_alg).unwrap();
        assert!(matches!(
            decrypt_with_alg_id(&keylen_alg_elem, &[0u8; 16], "pw"),
            Err(CryptoError::UnsupportedFormat(_))
        ));
    }
}
