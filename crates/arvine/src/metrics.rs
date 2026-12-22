/// Lightweight, zero-dependency OS process memory telemetry (RSS / Working Set).
pub fn process_rss_bytes() -> Option<u64> {
    #[cfg(windows)]
    {
        windows_working_set_bytes()
    }
    #[cfg(target_os = "linux")]
    {
        linux_rss_bytes()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// True when the shown RSS differs by at least 2 MiB, so working-set jitter does not repaint.
pub fn rss_changed(shown: u64, now: u64) -> bool {
    shown.abs_diff(now) >= 2 * 1024 * 1024
}

pub fn format_mib(bytes: u64) -> String {
    let mib = (bytes as f64) / (1024.0 * 1024.0);
    format!("{mib:.1} MB")
}

#[cfg(windows)]
fn windows_working_set_bytes() -> Option<u64> {
    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessMemoryCounters {
        cb: u32,
        PageFaultCount: u32,
        PeakWorkingSetSize: usize,
        WorkingSetSize: usize,
        QuotaPeakPagedPoolUsage: usize,
        QuotaPagedPoolUsage: usize,
        QuotaPeakNonPagedPoolUsage: usize,
        QuotaNonPagedPoolUsage: usize,
        PagefileUsage: usize,
        PeakPagefileUsage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut core::ffi::c_void,
            ppsmem_counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    let mut counters = ProcessMemoryCounters {
        cb: core::mem::size_of::<ProcessMemoryCounters>() as u32,
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };

    // SAFETY: GetCurrentProcess returns a valid pseudo-handle and `counters` is
    // initialized with its exact byte size `cb` for the duration of the call.
    let ok = unsafe {
        let handle = GetCurrentProcess();
        K32GetProcessMemoryInfo(handle, &mut counters, counters.cb)
    };
    if ok != 0 {
        Some(counters.WorkingSetSize as u64)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_rss_bytes() -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = raw.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages.saturating_mul(4096))
}

#[cfg(test)]
mod rss_tests {
    use super::rss_changed;

    #[test]
    fn small_jitter_is_ignored_and_big_moves_count() {
        let mb = 1024 * 1024;
        assert!(!rss_changed(70 * mb, 71 * mb));
        assert!(!rss_changed(71 * mb, 70 * mb));
        assert!(rss_changed(70 * mb, 72 * mb));
        assert!(rss_changed(72 * mb, 70 * mb));
    }
}
