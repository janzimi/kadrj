//! Pure-Rust X.509 v3 certificate generation, ASN.1 BER/DER parsing, and CMS/`PKCS#7`
//! `SignedData` signing and inspection for PDF digital signatures.

pub mod asn1;
pub mod cms;
pub mod inspect;
pub mod pbe;
pub mod pdf_sign;
pub mod pfx;
pub mod x509;

use std::error::Error;
use std::fmt;

pub use cms::{DetachedSigInfo, create_detached_cms_signature, parse_cms_signature_bytes};
pub use inspect::{
    PdfSigIntegrity, PdfSignatureRecord, inspect_pdf_signatures, inspect_pdf_signatures_file,
};
pub use pdf_sign::{
    PdfCryptoSignOutcome, PdfCryptoSignRequest, PdfCryptoVisual, format_signing_timestamp_gost,
    sign_pdf_bytes_with_progress, sign_pdf_file_with_progress,
};
pub use pfx::{PfxIdentity, build_pfx_bytes, generate_pfx_bundle, load_pfx_identity};
pub use x509::{
    CertInfo, GeneratedIdentity, SelfSignedCertParams, generate_self_signed_identity,
    parse_x509_cert_info,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    InvalidInput(String),
    InvalidAsn1(String),
    UnsupportedFormat(String),
    WrongPassword,
    CryptoFailure(String),
}

impl fmt::Display for CryptoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(formatter, "invalid input: {msg}"),
            Self::InvalidAsn1(msg) => write!(formatter, "invalid ASN.1 structure: {msg}"),
            Self::UnsupportedFormat(msg) => write!(formatter, "unsupported crypto format: {msg}"),
            Self::WrongPassword => formatter.write_str("wrong certificate password"),
            Self::CryptoFailure(msg) => write!(formatter, "cryptographic operation failed: {msg}"),
        }
    }
}

impl Error for CryptoError {}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use sha2::{Digest, Sha256};

    use super::{
        SelfSignedCertParams, create_detached_cms_signature, generate_self_signed_identity,
        parse_cms_signature_bytes, parse_x509_cert_info,
    };

    #[test]
    fn self_signed_cert_and_detached_cms_roundtrip_and_match_wp_parser_marker() {
        let params = SelfSignedCertParams {
            common_name: "Иванов Иван Иванович".to_string(),
            title: "Директор".to_string(),
            organization: "МБОУ СОШ № 1".to_string(),
            organizational_unit: "Администрация".to_string(),
            country: "RU".to_string(),
            email: "director@school1.example".to_string(),
            validity_years: 3,
            key_bits: 2048,
        };
        let identity = generate_self_signed_identity(&params).unwrap();
        let info = parse_x509_cert_info(&identity.cert_der).unwrap();
        assert_eq!(info.owner_name, "Иванов Иван Иванович");
        assert_eq!(info.title, "Директор");
        assert_eq!(info.organization, "МБОУ СОШ № 1");
        assert_eq!(info.organizational_unit, "Администрация");
        assert_eq!(info.display_position(), "Директор");
        assert!(info.serial_hex.len().is_multiple_of(2));
        assert_eq!(info.serial_hex, info.serial_hex.to_ascii_lowercase());
        assert!(info.validity_gost.starts_with("с "));
        assert!(info.validity_gost.contains(" до "));
        assert_eq!(info.validity_localized(true), info.validity_gost);
        assert!(info.validity_localized(false).contains(" – "));
        assert!(!info.validity_localized(false).starts_with("с "));
        // Exact X.509 v3 marker at offset 8 relied on by JZM_Docs_PDF_Sig_Parser fallback.
        assert_eq!(identity.cert_der[0], 0x30);
        assert_eq!(identity.cert_der[1], 0x82);
        assert_eq!(&identity.cert_der[8..13], &[0xA0, 0x03, 0x02, 0x01, 0x02]);

        let digest: [u8; 32] = Sha256::digest(b"sample pdf byte range").into();
        let cms_der = create_detached_cms_signature(
            &digest,
            &identity.private_key,
            &identity.cert_der,
            &[],
            Utc::now(),
        )
        .unwrap();
        let parsed = parse_cms_signature_bytes(&cms_der).unwrap();
        assert_eq!(parsed.cert.serial_hex, info.serial_hex);
        assert_eq!(parsed.cert.owner_name, "Иванов Иван Иванович");
        assert!(parsed.signing_time.is_some());
        assert!(!parsed.has_timestamp_token);
    }
}
