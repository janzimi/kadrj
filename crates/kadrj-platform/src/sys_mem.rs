//! System RAM detection and adaptive `Preloader` memory budget calculation.

pub const BUDGET_LOW_RAM_BYTES: usize = 160 * 1024 * 1024;
pub const BUDGET_MID_RAM_BYTES: usize = 256 * 1024 * 1024;
pub const BUDGET_HIGH_RAM_BYTES: usize = 448 * 1024 * 1024;
pub const BUDGET_UNKNOWN_RAM_BYTES: usize = 192 * 1024 * 1024;

pub const PDF_CACHE_LOW_RAM_BYTES: usize = 32 * 1024 * 1024;
pub const PDF_CACHE_MID_RAM_BYTES: usize = 48 * 1024 * 1024;
pub const PDF_CACHE_HIGH_RAM_BYTES: usize = 64 * 1024 * 1024;
pub const PDF_CACHE_UNKNOWN_RAM_BYTES: usize = 48 * 1024 * 1024;

pub const PDF_RENDERED_LOW_RAM_BYTES: usize = 64 * 1024 * 1024;
pub const PDF_RENDERED_HIGH_RAM_BYTES: usize = 128 * 1024 * 1024;

pub const PDF_MAX_SIDE_LOW_RAM: u32 = 2560;
pub const PDF_MAX_SIDE_HIGH_RAM: u32 = 3520;

const LOW_RAM_THRESHOLD_MIB: u64 = 4_608;
const MID_RAM_THRESHOLD_MIB: u64 = 7_168;

#[must_use]
pub fn parse_proc_meminfo_mib(content: &str) -> Option<u64> {
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    for raw_line in clean.lines() {
        let trimmed = raw_line.trim();
        let Some(rest) = trimmed.strip_prefix("MemTotal:") else {
            continue;
        };
        let mut tokens = rest.split_whitespace();
        let amount = tokens.next()?.parse::<u64>().ok()?;
        let unit = tokens.next().unwrap_or("kB");
        let mib = if unit.eq_ignore_ascii_case("mb") || unit.eq_ignore_ascii_case("mib") {
            amount
        } else if unit.eq_ignore_ascii_case("gb") || unit.eq_ignore_ascii_case("gib") {
            amount.saturating_mul(1024)
        } else {
            amount / 1024
        };
        return (mib > 0).then_some(mib);
    }
    None
}

#[must_use]
pub const fn recommended_preloader_budget_bytes(total_mib: Option<u64>) -> usize {
    match total_mib {
        None => BUDGET_UNKNOWN_RAM_BYTES,
        Some(mib) if mib <= LOW_RAM_THRESHOLD_MIB => BUDGET_LOW_RAM_BYTES,
        Some(mib) if mib <= MID_RAM_THRESHOLD_MIB => BUDGET_MID_RAM_BYTES,
        Some(_) => BUDGET_HIGH_RAM_BYTES,
    }
}

#[must_use]
pub const fn recommended_pdf_cache_budget_bytes(total_mib: Option<u64>) -> usize {
    match total_mib {
        None => PDF_CACHE_UNKNOWN_RAM_BYTES,
        Some(mib) if mib <= LOW_RAM_THRESHOLD_MIB => PDF_CACHE_LOW_RAM_BYTES,
        Some(mib) if mib <= MID_RAM_THRESHOLD_MIB => PDF_CACHE_MID_RAM_BYTES,
        Some(_) => PDF_CACHE_HIGH_RAM_BYTES,
    }
}

#[must_use]
pub const fn recommended_pdf_rendered_budget_bytes(total_mib: Option<u64>) -> usize {
    match total_mib {
        Some(mib) if mib <= LOW_RAM_THRESHOLD_MIB => PDF_RENDERED_LOW_RAM_BYTES,
        _ => PDF_RENDERED_HIGH_RAM_BYTES,
    }
}

#[must_use]
pub const fn recommended_pdf_max_interactive_side(total_mib: Option<u64>) -> u32 {
    match total_mib {
        Some(mib) if mib <= LOW_RAM_THRESHOLD_MIB => PDF_MAX_SIDE_LOW_RAM,
        _ => PDF_MAX_SIDE_HIGH_RAM,
    }
}

#[cfg(windows)]
#[must_use]
pub fn total_memory_mib() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };

    // SAFETY: `status` is valid, aligned, and initialized with its exact byte size in `dwLength`.
    let res = unsafe { GlobalMemoryStatusEx(&raw mut status) };
    if res.is_err() || status.ullTotalPhys == 0 {
        return None;
    }

    Some(status.ullTotalPhys / (1024 * 1024))
}

#[cfg(target_os = "linux")]
#[must_use]
pub fn total_memory_mib() -> Option<u64> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_proc_meminfo_mib(&content)
}

#[cfg(not(any(windows, target_os = "linux")))]
#[must_use]
pub const fn total_memory_mib() -> Option<u64> {
    None
}

#[must_use]
pub fn detect_preloader_budget_bytes() -> usize {
    recommended_preloader_budget_bytes(total_memory_mib())
}

#[must_use]
pub fn detect_pdf_cache_budget_bytes() -> usize {
    recommended_pdf_cache_budget_bytes(total_memory_mib())
}

#[must_use]
pub fn detect_pdf_rendered_budget_bytes() -> usize {
    recommended_pdf_rendered_budget_bytes(total_memory_mib())
}

#[must_use]
pub fn detect_pdf_max_interactive_side() -> u32 {
    recommended_pdf_max_interactive_side(total_memory_mib())
}

#[cfg(test)]
mod tests {
    use super::{
        BUDGET_HIGH_RAM_BYTES, BUDGET_LOW_RAM_BYTES, BUDGET_MID_RAM_BYTES,
        BUDGET_UNKNOWN_RAM_BYTES, PDF_CACHE_HIGH_RAM_BYTES, PDF_CACHE_LOW_RAM_BYTES,
        PDF_CACHE_MID_RAM_BYTES, PDF_CACHE_UNKNOWN_RAM_BYTES, PDF_MAX_SIDE_HIGH_RAM,
        PDF_MAX_SIDE_LOW_RAM, PDF_RENDERED_HIGH_RAM_BYTES, PDF_RENDERED_LOW_RAM_BYTES,
        parse_proc_meminfo_mib, recommended_pdf_cache_budget_bytes,
        recommended_pdf_max_interactive_side, recommended_pdf_rendered_budget_bytes,
        recommended_preloader_budget_bytes,
    };

    #[test]
    fn parse_proc_meminfo_extracts_mem_total_in_mib() {
        let sample = "\
MemTotal:       16284512 kB
MemFree:         4210000 kB
MemAvailable:   11020000 kB
";
        assert_eq!(parse_proc_meminfo_mib(sample), Some(15_902));

        let low_ram = "\u{feff}MemTotal:        3981312 kB\n";
        assert_eq!(parse_proc_meminfo_mib(low_ram), Some(3_888));

        assert_eq!(parse_proc_meminfo_mib("MemFree: 1024 kB\n"), None);
        assert_eq!(parse_proc_meminfo_mib("MemTotal: 0 kB\n"), None);
    }

    #[test]
    fn preloader_budget_scales_for_4gb_6gb_8gb_and_unknown_ram() {
        assert_eq!(
            recommended_preloader_budget_bytes(Some(3_888)),
            BUDGET_LOW_RAM_BYTES
        );
        assert_eq!(
            recommended_preloader_budget_bytes(Some(4_096)),
            BUDGET_LOW_RAM_BYTES
        );
        assert_eq!(
            recommended_preloader_budget_bytes(Some(6_144)),
            BUDGET_MID_RAM_BYTES
        );
        assert_eq!(
            recommended_preloader_budget_bytes(Some(7_800)),
            BUDGET_HIGH_RAM_BYTES
        );
        assert_eq!(
            recommended_preloader_budget_bytes(Some(16_384)),
            BUDGET_HIGH_RAM_BYTES
        );
        assert_eq!(
            recommended_preloader_budget_bytes(None),
            BUDGET_UNKNOWN_RAM_BYTES
        );
    }

    #[test]
    fn pdf_budgets_and_max_side_scale_with_system_ram() {
        assert_eq!(
            recommended_pdf_cache_budget_bytes(Some(4_096)),
            PDF_CACHE_LOW_RAM_BYTES
        );
        assert_eq!(
            recommended_pdf_cache_budget_bytes(Some(6_144)),
            PDF_CACHE_MID_RAM_BYTES
        );
        assert_eq!(
            recommended_pdf_cache_budget_bytes(Some(16_384)),
            PDF_CACHE_HIGH_RAM_BYTES
        );
        assert_eq!(
            recommended_pdf_cache_budget_bytes(None),
            PDF_CACHE_UNKNOWN_RAM_BYTES
        );
        assert_eq!(
            recommended_pdf_rendered_budget_bytes(Some(4_096)),
            PDF_RENDERED_LOW_RAM_BYTES
        );
        assert_eq!(
            recommended_pdf_rendered_budget_bytes(Some(8_192)),
            PDF_RENDERED_HIGH_RAM_BYTES
        );
        assert_eq!(
            recommended_pdf_max_interactive_side(Some(4_096)),
            PDF_MAX_SIDE_LOW_RAM
        );
        assert_eq!(
            recommended_pdf_max_interactive_side(Some(8_192)),
            PDF_MAX_SIDE_HIGH_RAM
        );
    }
}
