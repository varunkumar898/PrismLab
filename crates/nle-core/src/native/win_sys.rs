//! Isolated Windows OS telemetry helpers (volume free/used %).
#![allow(unsafe_code)]

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::PCWSTR;

/// Returns real-time used percentage (`0..=100`) for the volume containing `path`.
#[must_use]
pub fn disk_usage_percent(path: &Path) -> Option<u32> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() {
        return None;
    }
    wide.push(0);
    let mut free_available = 0_u64;
    let mut total_bytes = 0_u64;
    let mut total_free = 0_u64;
    // SAFETY: `wide` is NUL-terminated UTF-16 and all output pointers are valid stack locals.
    let res = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut free_available),
            Some(&mut total_bytes),
            Some(&mut total_free),
        )
    };
    if res.is_err() || total_bytes == 0 {
        return None;
    }
    let used = total_bytes.saturating_sub(total_free);
    let pct = ((used as f64 / total_bytes as f64) * 100.0).round() as u32;
    Some(pct.min(100))
}
