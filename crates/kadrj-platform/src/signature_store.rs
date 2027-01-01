//! Local PDF signature profile library (`signatures/profiles.json` + PNG assets)
//! and signature workflow settings.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use chrono::Local;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::config::{KadrjConfig, deserialize_lenient_enum};
use crate::locale::ResolvedLanguage;

pub const DEFAULT_STAMP_WIDTH_RATIO: f32 = 0.28;
pub const MIN_STAMP_WIDTH_RATIO: f32 = 0.05;
pub const MAX_STAMP_WIDTH_RATIO: f32 = 0.80;
pub const DEFAULT_STAMP_FONT_SCALE_PCT: u8 = 100;
pub const MIN_STAMP_FONT_SCALE_PCT: u8 = 80;
pub const MAX_STAMP_FONT_SCALE_PCT: u8 = 150;
pub const SIGNATURE_BUNDLE_VERSION: u32 = 1;
pub const SIGNATURE_LIBRARY_BUNDLE_VERSION: u32 = 2;

const MAX_SIGNATURE_BUNDLE_BYTES: u64 = 32 * 1024 * 1024;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static SIG_TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[must_use]
pub fn current_signing_timestamp() -> String {
    Local::now().format("%d.%m.%Y %H:%M:%S").to_string()
}

#[must_use]
pub const fn default_signed_copy_suffix(lang: ResolvedLanguage) -> &'static str {
    match lang {
        ResolvedLanguage::Ru => "_подписан",
        ResolvedLanguage::En => "_signed",
    }
}

fn sanitize_copy_suffix(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| {
            !matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !ch.is_control()
        })
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureKind {
    Drawn,
    Image,
    #[default]
    Stamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StampTemplate {
    #[default]
    Classic,
    Gost,
    WithBadge,
    Combined,
    Compact,
}

impl StampTemplate {
    pub const ALL: &'static [Self] = &[
        Self::Classic,
        Self::Gost,
        Self::WithBadge,
        Self::Combined,
        Self::Compact,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StampFields {
    pub header: String,
    pub owner: String,
    pub position: String,
    pub organization: String,
    pub signed_date: String,
    pub note: String,
    pub certificate: String,
    pub issuer: String,
    pub validity: String,
    pub color_hex: String,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub template: StampTemplate,
    pub include_signed_date: bool,
    pub font_scale_pct: u8,
    pub show_owner: bool,
    pub show_position: bool,
    pub show_organization: bool,
    pub show_certificate: bool,
    pub show_issuer: bool,
    pub show_validity: bool,
    pub show_note: bool,
}

impl Default for StampFields {
    fn default() -> Self {
        Self {
            header: "КОПИЯ ВЕРНА".to_string(),
            owner: String::new(),
            position: String::new(),
            organization: String::new(),
            signed_date: String::new(),
            note: String::new(),
            certificate: String::new(),
            issuer: String::new(),
            validity: String::new(),
            color_hex: "#0078D4".to_string(),
            template: StampTemplate::Classic,
            include_signed_date: false,
            font_scale_pct: DEFAULT_STAMP_FONT_SCALE_PCT,
            show_owner: true,
            show_position: true,
            show_organization: true,
            show_certificate: true,
            show_issuer: true,
            show_validity: true,
            show_note: true,
        }
    }
}

impl StampFields {
    #[must_use]
    pub fn clamped_font_scale(&self) -> f32 {
        let pct = if self.font_scale_pct == 0 {
            DEFAULT_STAMP_FONT_SCALE_PCT
        } else {
            self.font_scale_pct
                .clamp(MIN_STAMP_FONT_SCALE_PCT, MAX_STAMP_FONT_SCALE_PCT)
        };
        f32::from(pct) / 100.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignatureProfile {
    pub id: String,
    pub name: String,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub kind: SignatureKind,
    pub image_file: String,
    pub facsimile_file: Option<String>,
    pub default_width_ratio: f32,
    pub stamp: Option<StampFields>,
    pub pfx_path: Option<PathBuf>,
}

impl Default for SignatureProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: SignatureKind::Stamp,
            image_file: String::new(),
            facsimile_file: None,
            default_width_ratio: DEFAULT_STAMP_WIDTH_RATIO,
            stamp: None,
            pfx_path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignatureProfileBundle {
    pub version: u32,
    pub name: String,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub kind: SignatureKind,
    pub default_width_ratio: f32,
    pub stamp: Option<StampFields>,
    pub image_png_base64: String,
    pub facsimile_png_base64: Option<String>,
    pub pfx_base64: Option<String>,
}

impl Default for SignatureProfileBundle {
    fn default() -> Self {
        Self {
            version: 0,
            name: String::new(),
            kind: SignatureKind::Stamp,
            default_width_ratio: DEFAULT_STAMP_WIDTH_RATIO,
            stamp: None,
            image_png_base64: String::new(),
            facsimile_png_base64: None,
            pfx_base64: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignatureLibraryBundle {
    pub version: u32,
    pub profiles: Vec<SignatureProfileBundle>,
}

impl Default for SignatureLibraryBundle {
    fn default() -> Self {
        Self {
            version: SIGNATURE_LIBRARY_BUNDLE_VERSION,
            profiles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureBundleEntryInfo {
    pub name: String,
    pub kind: SignatureKind,
    pub template: Option<StampTemplate>,
    pub has_pfx: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignatureConfig {
    pub auto_save_on_place: bool,
    pub last_profile_id: Option<String>,
    pub remember_last_position: bool,
    pub default_width_ratio: f32,
    pub signed_copy_suffix: Option<String>,
    pub flatten_crypto_stamp: bool,
}

impl Default for SignatureConfig {
    fn default() -> Self {
        Self {
            auto_save_on_place: true,
            last_profile_id: None,
            remember_last_position: true,
            default_width_ratio: DEFAULT_STAMP_WIDTH_RATIO,
            signed_copy_suffix: None,
            flatten_crypto_stamp: false,
        }
    }
}

impl SignatureConfig {
    #[must_use]
    pub fn effective_copy_suffix(&self, lang: ResolvedLanguage) -> &str {
        self.signed_copy_suffix
            .as_deref()
            .map(str::trim)
            .filter(|suffix| !suffix.is_empty())
            .unwrap_or_else(|| default_signed_copy_suffix(lang))
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        if !self.default_width_ratio.is_finite() {
            self.default_width_ratio = DEFAULT_STAMP_WIDTH_RATIO;
        }
        self.default_width_ratio = self
            .default_width_ratio
            .clamp(MIN_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO);
        self.last_profile_id = self
            .last_profile_id
            .take()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        self.signed_copy_suffix = self
            .signed_copy_suffix
            .take()
            .and_then(|val| sanitize_copy_suffix(&val));
        self
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SignatureLibraryFile {
    profiles: Vec<SignatureProfile>,
}

#[derive(Debug, Clone)]
pub struct SignatureStore {
    dir: PathBuf,
    profiles: Vec<SignatureProfile>,
}

fn replace_atomic(tmp_path: &Path, target: &Path) -> io::Result<()> {
    for _ in 0..2 {
        match fs::rename(tmp_path, target) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                thread::sleep(Duration::from_millis(15));
            }
            Err(err) => return Err(err),
        }
    }
    fs::rename(tmp_path, target)
}

fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, rem) = input.as_chunks::<3>();
    for &chunk in chunks {
        let triple = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        out.push(BASE64_TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(BASE64_TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(BASE64_TABLE[((triple >> 6) & 0x3F) as usize] as char);
        out.push(BASE64_TABLE[(triple & 0x3F) as usize] as char);
    }
    match rem {
        [first] => {
            let bits = u32::from(*first) << 16;
            out.push(BASE64_TABLE[((bits >> 18) & 0x3F) as usize] as char);
            out.push(BASE64_TABLE[((bits >> 12) & 0x3F) as usize] as char);
            out.push('=');
            out.push('=');
        }
        [first, second] => {
            let bits = (u32::from(*first) << 16) | (u32::from(*second) << 8);
            out.push(BASE64_TABLE[((bits >> 18) & 0x3F) as usize] as char);
            out.push(BASE64_TABLE[((bits >> 12) & 0x3F) as usize] as char);
            out.push(BASE64_TABLE[((bits >> 6) & 0x3F) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

const fn base64_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn decode_base64_quad(quad: [u8; 4], is_last: bool, out: &mut Vec<u8>) -> io::Result<()> {
    let pad = if quad[3] == b'=' {
        if quad[2] == b'=' { 2 } else { 1 }
    } else {
        0
    };
    if pad > 0 && !is_last {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected base64 padding",
        ));
    }
    let inv = || io::Error::new(io::ErrorKind::InvalidData, "invalid base64 character");
    let c0 = base64_val(quad[0]).ok_or_else(inv)?;
    let c1 = base64_val(quad[1]).ok_or_else(inv)?;
    let c2 = if pad == 2 {
        0
    } else {
        base64_val(quad[2]).ok_or_else(inv)?
    };
    let c3 = if pad > 0 {
        0
    } else {
        base64_val(quad[3]).ok_or_else(inv)?
    };
    out.push((c0 << 2) | (c1 >> 4));
    if pad < 2 {
        out.push((c1 << 4) | (c2 >> 2));
    }
    if pad == 0 {
        out.push((c2 << 6) | c3);
    }
    Ok(())
}

fn decode_base64(input: &str) -> io::Result<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if !clean.len().is_multiple_of(4) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid base64 length",
        ));
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    let (quads, _) = clean.as_chunks::<4>();
    for (idx, &quad) in quads.iter().enumerate() {
        decode_base64_quad(quad, idx + 1 == quads.len(), &mut out)?;
    }
    Ok(out)
}

fn fallback_bundle_name(src_path: &Path, fallback_id: &str) -> String {
    let raw = src_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let trimmed = raw
        .strip_suffix(".kadrj-sig.json")
        .or_else(|| raw.strip_suffix(".json"))
        .unwrap_or(raw)
        .trim();
    if trimmed.is_empty() {
        fallback_id.to_string()
    } else {
        trimmed.to_string()
    }
}

fn decode_optional_pfx_base64(raw: Option<&str>) -> io::Result<Option<Vec<u8>>> {
    let Some(b64) = raw.map(str::trim).filter(|val| !val.is_empty()) else {
        return Ok(None);
    };
    let bytes = decode_base64(b64)?;
    // Valid PKCS#12 PFX containers always start with an ASN.1 SEQUENCE tag (0x30).
    if bytes.len() < 16 || bytes[0] != 0x30 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "signature bundle PFX is not a valid PKCS#12 container",
        ));
    }
    Ok(Some(bytes))
}

fn write_file_atomic(dest_path: &Path, bytes: &[u8], tmp_prefix: &str) -> io::Result<()> {
    let parent = dest_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let seq = SIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{tmp_prefix}.tmp.{}.{seq}", std::process::id()));
    if let Err(err) = fs::write(&tmp_path, bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = replace_atomic(&tmp_path, dest_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

struct ValidatedBundleEntry {
    name: String,
    kind: SignatureKind,
    default_width_ratio: f32,
    stamp: Option<StampFields>,
    image_bytes: Vec<u8>,
    facsimile_bytes: Option<Vec<u8>>,
    pfx_bytes: Option<Vec<u8>>,
}

fn validate_bundle_entry(
    bundle: SignatureProfileBundle,
    fallback_name: &str,
) -> io::Result<ValidatedBundleEntry> {
    let image_bytes = decode_base64(&bundle.image_png_base64)?;
    if !image_bytes.starts_with(PNG_MAGIC) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "signature bundle image is not a valid PNG",
        ));
    }
    let facsimile_bytes = match bundle.facsimile_png_base64.as_deref() {
        Some(raw_b64) if !raw_b64.trim().is_empty() => {
            let bytes = decode_base64(raw_b64)?;
            if !bytes.starts_with(PNG_MAGIC) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "signature bundle facsimile is not a valid PNG",
                ));
            }
            Some(bytes)
        }
        _ => None,
    };
    let pfx_bytes = decode_optional_pfx_base64(bundle.pfx_base64.as_deref())?;
    let default_width_ratio = if bundle.default_width_ratio.is_finite() {
        bundle
            .default_width_ratio
            .clamp(MIN_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO)
    } else {
        DEFAULT_STAMP_WIDTH_RATIO
    };
    let name = if bundle.name.trim().is_empty() {
        fallback_name.to_string()
    } else {
        bundle.name.trim().to_string()
    };
    Ok(ValidatedBundleEntry {
        name,
        kind: bundle.kind,
        default_width_ratio,
        stamp: bundle.stamp,
        image_bytes,
        facsimile_bytes,
        pfx_bytes,
    })
}

fn parse_bundle_file(src_path: &Path) -> io::Result<Vec<ValidatedBundleEntry>> {
    if fs::metadata(src_path)?.len() > MAX_SIGNATURE_BUNDLE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "signature bundle exceeds maximum size",
        ));
    }
    let raw = fs::read_to_string(src_path)?;
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let val: serde_json::Value = serde_json::from_str(clean)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let base_fallback = fallback_bundle_name(src_path, "profile");
    if val
        .get("profiles")
        .and_then(serde_json::Value::as_array)
        .is_some()
    {
        let library: SignatureLibraryBundle = serde_json::from_value(val)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        if library.version == 0 || library.version > SIGNATURE_LIBRARY_BUNDLE_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported signature bundle version",
            ));
        }
        if library.profiles.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "signature bundle contains no profiles",
            ));
        }
        let mut out = Vec::with_capacity(library.profiles.len());
        for (idx, item) in library.profiles.into_iter().enumerate() {
            let fallback = format!("{base_fallback} {}", idx + 1);
            out.push(validate_bundle_entry(item, &fallback)?);
        }
        return Ok(out);
    }
    let bundle: SignatureProfileBundle = serde_json::from_value(val)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if bundle.version == 0 || bundle.version > SIGNATURE_BUNDLE_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported signature bundle version",
        ));
    }
    Ok(vec![validate_bundle_entry(bundle, &base_fallback)?])
}

impl SignatureStore {
    #[must_use]
    pub fn default_dir_path() -> PathBuf {
        let base = if let Some(dirs) = ProjectDirs::from("", "", "KadrJ") {
            dirs.data_local_dir().to_path_buf()
        } else {
            std::env::temp_dir().join("KadrJ")
        };
        base.join("signatures")
    }

    #[must_use]
    pub fn default_dir() -> PathBuf {
        KadrjConfig::data_local_dir("signatures")
    }

    #[must_use]
    pub fn empty_default() -> Self {
        Self {
            dir: Self::default_dir_path(),
            profiles: Vec::new(),
        }
    }

    #[must_use]
    pub fn load_default() -> Self {
        Self::load_from_dir(Self::default_dir())
    }

    #[must_use]
    pub fn load_from_dir(dir: PathBuf) -> Self {
        let index_path = dir.join("profiles.json");
        let profiles = fs::read_to_string(&index_path)
            .ok()
            .and_then(|raw| {
                let clean = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
                serde_json::from_str::<SignatureLibraryFile>(clean).ok()
            })
            .map_or_else(Vec::new, |file| file.profiles);
        Self { dir, profiles }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    #[must_use]
    pub fn profiles(&self) -> &[SignatureProfile] {
        &self.profiles
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&SignatureProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    #[must_use]
    pub fn profile_image_path(&self, profile: &SignatureProfile) -> PathBuf {
        self.dir.join(&profile.image_file)
    }

    #[must_use]
    pub fn profile_facsimile_path(&self, profile: &SignatureProfile) -> Option<PathBuf> {
        profile
            .facsimile_file
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(|name| self.dir.join(name))
    }

    #[must_use]
    pub fn profile_pfx_path(&self, profile: &SignatureProfile) -> Option<PathBuf> {
        let raw = profile
            .pfx_path
            .as_deref()
            .filter(|path| !path.as_os_str().is_empty())?;
        if raw.is_absolute() {
            Some(raw.to_path_buf())
        } else {
            Some(self.dir.join(raw))
        }
    }

    pub fn save_profile_pfx(&self, profile_id: &str, pfx_bytes: &[u8]) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let file_name = format!("{profile_id}.pfx");
        let target = self.dir.join(&file_name);
        let seq = SIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self.dir.join(format!(
            ".{profile_id}.pfx.tmp.{}.{seq}",
            std::process::id()
        ));
        if let Err(err) = fs::write(&tmp_path, pfx_bytes) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = replace_atomic(&tmp_path, &target) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        Ok(PathBuf::from(file_name))
    }

    pub fn upsert(&mut self, profile: SignatureProfile) -> io::Result<()> {
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            self.profiles.push(profile);
        }
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> io::Result<bool> {
        let Some(pos) = self.profiles.iter().position(|p| p.id == id) else {
            return Ok(false);
        };
        let removed = self.profiles.remove(pos);
        if !removed.image_file.is_empty() {
            let _ = fs::remove_file(self.dir.join(&removed.image_file));
        }
        if let Some(facsimile_path) = self.profile_facsimile_path(&removed) {
            let _ = fs::remove_file(facsimile_path);
        }
        if let Some(pfx_rel) = removed
            .pfx_path
            .as_deref()
            .filter(|path| !path.as_os_str().is_empty() && !path.is_absolute())
        {
            let _ = fs::remove_file(self.dir.join(pfx_rel));
        }
        self.save()?;
        Ok(true)
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let payload = SignatureLibraryFile {
            profiles: self.profiles.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        let seq = SIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .dir
            .join(format!(".profiles.json.tmp.{}.{seq}", std::process::id()));
        let target = self.dir.join("profiles.json");
        if let Err(err) = fs::write(&tmp_path, json) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = replace_atomic(&tmp_path, &target) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        Ok(())
    }

    fn build_profile_bundle(
        &self,
        profile: &SignatureProfile,
        include_pfx: bool,
    ) -> io::Result<SignatureProfileBundle> {
        let image_bytes = fs::read(self.profile_image_path(profile))?;
        let facsimile_png_base64 = match self.profile_facsimile_path(profile) {
            Some(path) if path.exists() => Some(encode_base64(&fs::read(path)?)),
            _ => None,
        };
        let pfx_base64 = if include_pfx {
            match self.profile_pfx_path(profile) {
                Some(path) if path.exists() => Some(encode_base64(&fs::read(path)?)),
                _ => None,
            }
        } else {
            None
        };
        Ok(SignatureProfileBundle {
            version: SIGNATURE_BUNDLE_VERSION,
            name: profile.name.clone(),
            kind: profile.kind,
            default_width_ratio: profile.default_width_ratio,
            stamp: profile.stamp.clone(),
            image_png_base64: encode_base64(&image_bytes),
            facsimile_png_base64,
            pfx_base64,
        })
    }

    fn install_validated_entry(
        &mut self,
        entry: ValidatedBundleEntry,
        new_id: String,
        include_pfx: bool,
    ) -> io::Result<SignatureProfile> {
        fs::create_dir_all(&self.dir)?;
        let image_file = format!("{new_id}.png");
        let image_path = self.dir.join(&image_file);
        fs::write(&image_path, &entry.image_bytes)?;
        let facsimile_file = if let Some(fac_bytes) = entry.facsimile_bytes {
            let fac_name = format!("{new_id}_facsimile.png");
            if let Err(err) = fs::write(self.dir.join(&fac_name), &fac_bytes) {
                let _ = fs::remove_file(&image_path);
                return Err(err);
            }
            Some(fac_name)
        } else {
            None
        };
        let pfx_path = if include_pfx && let Some(raw_pfx) = entry.pfx_bytes {
            match self.save_profile_pfx(&new_id, &raw_pfx) {
                Ok(rel_path) => Some(rel_path),
                Err(err) => {
                    let _ = fs::remove_file(&image_path);
                    if let Some(fac_name) = &facsimile_file {
                        let _ = fs::remove_file(self.dir.join(fac_name));
                    }
                    return Err(err);
                }
            }
        } else {
            None
        };
        let profile = SignatureProfile {
            id: new_id,
            name: entry.name,
            kind: entry.kind,
            image_file,
            facsimile_file: facsimile_file.clone(),
            default_width_ratio: entry.default_width_ratio,
            stamp: entry.stamp,
            pfx_path: pfx_path.clone(),
        };
        if let Err(err) = self.upsert(profile.clone()) {
            let _ = fs::remove_file(&image_path);
            if let Some(fac_name) = facsimile_file {
                let _ = fs::remove_file(self.dir.join(fac_name));
            }
            if let Some(rel_pfx) = pfx_path {
                let _ = fs::remove_file(self.dir.join(rel_pfx));
            }
            return Err(err);
        }
        Ok(profile)
    }

    pub fn export_profile_bundle(&self, id: &str, dest_path: &Path) -> io::Result<()> {
        self.export_profile_bundle_with_options(id, dest_path, true)
    }

    pub fn export_profile_bundle_with_options(
        &self,
        id: &str,
        dest_path: &Path,
        include_pfx: bool,
    ) -> io::Result<()> {
        let profile = self.get(id).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "signature profile not found")
        })?;
        let bundle = self.build_profile_bundle(profile, include_pfx)?;
        let json = serde_json::to_string_pretty(&bundle)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        write_file_atomic(dest_path, json.as_bytes(), "kadrj-sig")
    }

    pub fn export_library_bundle(&self, dest_path: &Path, include_pfx: bool) -> io::Result<usize> {
        if self.profiles.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no signature profiles to export",
            ));
        }
        let mut exported = Vec::with_capacity(self.profiles.len());
        for profile in &self.profiles {
            exported.push(self.build_profile_bundle(profile, include_pfx)?);
        }
        let count = exported.len();
        let library = SignatureLibraryBundle {
            version: SIGNATURE_LIBRARY_BUNDLE_VERSION,
            profiles: exported,
        };
        let json = serde_json::to_string_pretty(&library)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        write_file_atomic(dest_path, json.as_bytes(), "kadrj-sig-lib")?;
        Ok(count)
    }

    pub fn export_profile_pfx(&self, id: &str, dest_path: &Path) -> io::Result<()> {
        let profile = self.get(id).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "signature profile not found")
        })?;
        let pfx_path = self.profile_pfx_path(profile).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "signature profile has no PFX certificate",
            )
        })?;
        let bytes = fs::read(&pfx_path)?;
        write_file_atomic(dest_path, &bytes, "kadrj-pfx")
    }

    pub fn inspect_bundle(src_path: &Path) -> io::Result<Vec<SignatureBundleEntryInfo>> {
        let entries = parse_bundle_file(src_path)?;
        Ok(entries
            .into_iter()
            .map(|entry| SignatureBundleEntryInfo {
                name: entry.name,
                kind: entry.kind,
                template: entry.stamp.as_ref().map(|s| s.template),
                has_pfx: entry.pfx_bytes.is_some(),
            })
            .collect())
    }

    pub fn import_bundle_selected<F>(
        &mut self,
        src_path: &Path,
        selected_indices: &[usize],
        include_pfx: bool,
        mut next_id: F,
    ) -> io::Result<Vec<SignatureProfile>>
    where
        F: FnMut() -> String,
    {
        let entries = parse_bundle_file(src_path)?;
        let mut imported = Vec::new();
        for (idx, entry) in entries.into_iter().enumerate() {
            if !selected_indices.contains(&idx) {
                continue;
            }
            let profile = self.install_validated_entry(entry, next_id(), include_pfx)?;
            imported.push(profile);
        }
        Ok(imported)
    }

    pub fn import_profile_bundle(
        &mut self,
        src_path: &Path,
        new_id: String,
    ) -> io::Result<SignatureProfile> {
        let entry = parse_bundle_file(src_path)?
            .into_iter()
            .next()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "signature bundle contains no profiles",
                )
            })?;
        self.install_validated_entry(entry, new_id, true)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::locale::ResolvedLanguage;

    use super::{
        DEFAULT_STAMP_FONT_SCALE_PCT, DEFAULT_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO,
        MIN_STAMP_WIDTH_RATIO, PNG_MAGIC, SignatureConfig, SignatureKind, SignatureProfile,
        SignatureStore, StampFields, StampTemplate, current_signing_timestamp, decode_base64,
        default_signed_copy_suffix, encode_base64,
    };

    static STORE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn signature_store_roundtrips_and_deletes_png_asset() {
        let seq = STORE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("kadrj_sig_store_{}_{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let mut store = SignatureStore::load_from_dir(dir.clone());
        assert_eq!(store.profiles(), []);

        let profile = SignatureProfile {
            id: "org_1".to_string(),
            name: "Иванов И.И.".to_string(),
            kind: SignatureKind::Stamp,
            image_file: "org_1.png".to_string(),
            facsimile_file: Some("org_1_facsimile.png".to_string()),
            default_width_ratio: 0.30,
            stamp: Some(StampFields {
                owner: "Иванов Иван Иванович".to_string(),
                position: "Руководитель".to_string(),
                organization: "Организация № 1".to_string(),
                signed_date: "01.02.2026".to_string(),
                template: StampTemplate::Classic,
                ..StampFields::default()
            }),
            pfx_path: None,
        };
        fs::create_dir_all(&dir).unwrap();
        let png_path = store.profile_image_path(&profile);
        fs::write(&png_path, b"fake_png").unwrap();
        let facsimile_path = store.profile_facsimile_path(&profile).unwrap();
        fs::write(&facsimile_path, b"fake_facsimile").unwrap();
        store.upsert(profile).unwrap();

        let mut reloaded = SignatureStore::load_from_dir(dir.clone());
        assert_eq!(reloaded.profiles().len(), 1);
        let loaded_profile = reloaded.get("org_1").unwrap();
        assert_eq!(loaded_profile.name, "Иванов И.И.");
        assert_eq!(
            loaded_profile.stamp.as_ref().unwrap().position,
            "Руководитель"
        );

        assert!(reloaded.remove("org_1").unwrap());
        assert_eq!(reloaded.profiles(), []);
        assert!(!png_path.exists());
        assert!(!facsimile_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn signature_config_normalizes_width_ratio_and_empty_id() {
        let cfg = SignatureConfig {
            auto_save_on_place: true,
            last_profile_id: Some("   ".to_string()),
            remember_last_position: true,
            default_width_ratio: 5.0,
            signed_copy_suffix: Some("  _ЭП/2026: ".to_string()),
            flatten_crypto_stamp: true,
        }
        .normalized();
        assert_eq!(cfg.last_profile_id, None);
        assert!((cfg.default_width_ratio - MAX_STAMP_WIDTH_RATIO).abs() < 1e-6);
        assert_eq!(cfg.signed_copy_suffix.as_deref(), Some("_ЭП2026"));
        assert_eq!(cfg.effective_copy_suffix(ResolvedLanguage::Ru), "_ЭП2026");
        assert!(cfg.flatten_crypto_stamp);

        let default_cfg = SignatureConfig::default();
        assert_eq!(
            default_cfg.effective_copy_suffix(ResolvedLanguage::Ru),
            "_подписан"
        );
        assert_eq!(
            default_cfg.effective_copy_suffix(ResolvedLanguage::En),
            "_signed"
        );
        assert_eq!(
            default_signed_copy_suffix(ResolvedLanguage::Ru),
            "_подписан"
        );

        let nan_cfg = SignatureConfig {
            default_width_ratio: f32::NAN,
            ..SignatureConfig::default()
        }
        .normalized();
        assert!((nan_cfg.default_width_ratio - DEFAULT_STAMP_WIDTH_RATIO).abs() < 1e-6);

        let tiny_cfg = SignatureConfig {
            default_width_ratio: 0.001,
            ..SignatureConfig::default()
        }
        .normalized();
        assert!((tiny_cfg.default_width_ratio - MIN_STAMP_WIDTH_RATIO).abs() < 1e-6);
    }

    #[test]
    fn legacy_stamp_fields_deserialize_with_empty_optional_fields() {
        let raw = r#"{"header":"КОПИЯ ВЕРНА","owner":"Петров П.П.","template":"classic"}"#;
        let parsed: StampFields = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.header, "КОПИЯ ВЕРНА");
        assert_eq!(parsed.owner, "Петров П.П.");
        assert_eq!(parsed.position, "");
        assert_eq!(parsed.signed_date, "");
        assert_eq!(parsed.note, "");
        assert_eq!(parsed.issuer, "");
        assert_eq!(parsed.template, StampTemplate::Classic);
        assert!(!parsed.include_signed_date);
        assert_eq!(parsed.font_scale_pct, DEFAULT_STAMP_FONT_SCALE_PCT);
        assert!(parsed.show_owner);
        assert!(parsed.show_position);
        assert!(parsed.show_organization);
        assert!(parsed.show_certificate);
        assert!(parsed.show_issuer);
        assert!(parsed.show_validity);
        assert!(parsed.show_note);
        assert!((parsed.clamped_font_scale() - 1.0).abs() < 1e-6);

        let clamped = StampFields {
            font_scale_pct: 250,
            ..StampFields::default()
        };
        assert!((clamped.clamped_font_scale() - 1.5).abs() < 1e-6);
    }

    #[test]
    fn signing_timestamp_matches_gost_date_time_format() {
        let ts = current_signing_timestamp();
        let bytes = ts.as_bytes();
        assert_eq!(bytes.len(), 19);
        assert_eq!(bytes[2], b'.');
        assert_eq!(bytes[5], b'.');
        assert_eq!(bytes[10], b' ');
        assert_eq!(bytes[13], b':');
        assert_eq!(bytes[16], b':');
        assert!(
            bytes
                .iter()
                .enumerate()
                .all(|(idx, b)| { matches!(idx, 2 | 5 | 10 | 13 | 16) || b.is_ascii_digit() })
        );
    }

    #[test]
    fn base64_roundtrips_all_padding_remainders() {
        for len in [0usize, 1, 2, 3, 4, 5, 17, 256] {
            let payload: Vec<u8> = (0..len).map(|i| (i * 37 % 251) as u8).collect();
            let encoded = encode_base64(&payload);
            let decoded = decode_base64(&encoded).unwrap();
            assert_eq!(decoded, payload);
        }
        assert!(decode_base64("abc").is_err());
        assert!(decode_base64("ab==cd==").is_err());
        assert!(decode_base64("@@@@").is_err());
    }

    #[test]
    fn export_and_import_profile_bundle_roundtrips_visual_assets() {
        let seq = STORE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("kadrj_sig_bundle_{}_{seq}", std::process::id()));
        let source_dir = root.join("src");
        let target_dir = root.join("dst");
        let bundle_path = root.join("director.kadrj-sig.json");
        let _ = fs::remove_dir_all(&root);

        let mut source_store = SignatureStore::load_from_dir(source_dir.clone());
        let exported_profile = SignatureProfile {
            id: "sig_orig".to_string(),
            name: "Организация № 1".to_string(),
            kind: SignatureKind::Stamp,
            image_file: "sig_orig.png".to_string(),
            facsimile_file: Some("sig_orig_facsimile.png".to_string()),
            default_width_ratio: 0.34,
            stamp: Some(StampFields {
                header: "ДОКУМЕНТ ПОДПИСАН\nЭЛЕКТРОННОЙ ПОДПИСЬЮ".to_string(),
                owner: "Иванов Иван Иванович".to_string(),
                position: "Директор".to_string(),
                color_hex: "#1B3A70".to_string(),
                template: StampTemplate::Combined,
                include_signed_date: true,
                font_scale_pct: 120,
                ..StampFields::default()
            }),
            pfx_path: Some(PathBuf::from("sig_orig.pfx")),
        };
        let mut main_png = PNG_MAGIC.to_vec();
        main_png.extend_from_slice(b"main_payload");
        let mut fac_png = PNG_MAGIC.to_vec();
        fac_png.extend_from_slice(b"facsimile_payload");
        let fake_pfx = [0x30u8; 32];
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(
            source_store.profile_image_path(&exported_profile),
            &main_png,
        )
        .unwrap();
        fs::write(
            source_store
                .profile_facsimile_path(&exported_profile)
                .unwrap(),
            &fac_png,
        )
        .unwrap();
        source_store
            .save_profile_pfx("sig_orig", &fake_pfx)
            .unwrap();
        source_store.upsert(exported_profile).unwrap();
        source_store
            .export_profile_bundle("sig_orig", &bundle_path)
            .unwrap();

        let mut target_store = SignatureStore::load_from_dir(target_dir);
        let imported = target_store
            .import_profile_bundle(&bundle_path, "sig_imported".to_string())
            .unwrap();
        assert_eq!(imported.name, "Организация № 1");
        assert_eq!(imported.stamp.as_ref().unwrap().font_scale_pct, 120);
        assert!(imported.stamp.as_ref().unwrap().include_signed_date);
        assert_eq!(
            fs::read(target_store.profile_image_path(&imported)).unwrap(),
            main_png
        );
        assert_eq!(
            fs::read(target_store.profile_facsimile_path(&imported).unwrap()).unwrap(),
            fac_png
        );
        let imported_pfx_path = target_store.profile_pfx_path(&imported).unwrap();
        assert_eq!(fs::read(&imported_pfx_path).unwrap(), fake_pfx);

        assert!(target_store.remove(&imported.id).unwrap());
        assert!(!imported_pfx_path.exists());

        let bad_bundle = root.join("bad.kadrj-sig.json");
        fs::write(&bad_bundle, r#"{"version":1,"image_png_base64":"AAAA"}"#).unwrap();
        assert!(
            target_store
                .import_profile_bundle(&bad_bundle, "sig_bad".to_string())
                .is_err()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn export_and_import_library_partial_and_raw_pfx() {
        let seq = STORE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kadrj_sig_lib_bundle_{}_{seq}",
            std::process::id()
        ));
        let source_dir = root.join("src");
        let target_dir = root.join("dst");
        let _ = fs::remove_dir_all(&root);

        let mut source_store = SignatureStore::load_from_dir(source_dir.clone());
        let p_with_pfx = SignatureProfile {
            id: "org_a".to_string(),
            name: "Org A".to_string(),
            kind: SignatureKind::Stamp,
            image_file: "org_a.png".to_string(),
            facsimile_file: None,
            default_width_ratio: 0.28,
            stamp: Some(StampFields {
                template: StampTemplate::Gost,
                ..StampFields::default()
            }),
            pfx_path: Some(PathBuf::from("org_a.pfx")),
        };
        let p_visual = SignatureProfile {
            id: "org_b".to_string(),
            name: "Org B".to_string(),
            kind: SignatureKind::Drawn,
            image_file: "org_b.png".to_string(),
            facsimile_file: None,
            default_width_ratio: 0.24,
            stamp: None,
            pfx_path: None,
        };
        let mut png_bytes = PNG_MAGIC.to_vec();
        png_bytes.extend_from_slice(b"payload");
        let fake_pfx = [0x30u8; 24];
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_store.profile_image_path(&p_with_pfx), &png_bytes).unwrap();
        fs::write(source_store.profile_image_path(&p_visual), &png_bytes).unwrap();
        source_store.save_profile_pfx("org_a", &fake_pfx).unwrap();
        source_store.upsert(p_with_pfx).unwrap();
        source_store.upsert(p_visual).unwrap();

        let partial_path = root.join("partial.kadrj-sig.json");
        source_store
            .export_profile_bundle_with_options("org_a", &partial_path, false)
            .unwrap();
        let partial_info = SignatureStore::inspect_bundle(&partial_path).unwrap();
        assert_eq!(partial_info.len(), 1);
        assert_eq!(partial_info[0].template, Some(StampTemplate::Gost));
        assert!(!partial_info[0].has_pfx);

        let raw_pfx_out = root.join("exported.pfx");
        source_store
            .export_profile_pfx("org_a", &raw_pfx_out)
            .unwrap();
        assert_eq!(fs::read(&raw_pfx_out).unwrap(), fake_pfx);
        assert!(
            source_store
                .export_profile_pfx("org_b", &root.join("missing.pfx"))
                .is_err()
        );

        let lib_path = root.join("library.kadrj-sig.json");
        assert_eq!(
            source_store.export_library_bundle(&lib_path, true).unwrap(),
            2
        );
        let lib_info = SignatureStore::inspect_bundle(&lib_path).unwrap();
        assert_eq!(lib_info.len(), 2);
        assert!(lib_info[0].has_pfx);
        assert!(!lib_info[1].has_pfx);

        let mut target_store = SignatureStore::load_from_dir(target_dir);
        let mut counter = 0usize;
        let mut next_id = || {
            counter += 1;
            format!("imp_{counter}")
        };
        let imported_no_pfx = target_store
            .import_bundle_selected(&lib_path, &[0], false, &mut next_id)
            .unwrap();
        assert_eq!(imported_no_pfx.len(), 1);
        assert_eq!(imported_no_pfx[0].pfx_path, None);

        let imported_full = target_store
            .import_bundle_selected(&lib_path, &[0, 1], true, &mut next_id)
            .unwrap();
        assert_eq!(imported_full.len(), 2);
        assert!(imported_full[0].pfx_path.is_some());
        assert_eq!(imported_full[1].pfx_path, None);

        let _ = fs::remove_dir_all(&root);
    }
}
