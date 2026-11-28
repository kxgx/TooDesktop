//! In-process resource readings for the benchmark JSON. The authoritative
//! idle/playback numbers in REPORT.md come from external PowerShell sampling;
//! these values are a cross-check.

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct ProcessUsage {
    pub working_set_mb: f64,
    pub private_mb: f64,
    pub cpu_seconds: f64,
}

#[cfg(windows)]
pub fn usage() -> ProcessUsage {
    use std::mem::size_of;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    unsafe {
        let process = GetCurrentProcess();
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let mut usage = ProcessUsage::default();
        if GetProcessMemoryInfo(
            process,
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .is_ok()
        {
            usage.working_set_mb = counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
            usage.private_mb = counters.PagefileUsage as f64 / (1024.0 * 1024.0);
        }
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user).is_ok() {
            let to_u64 = |value: FILETIME| {
                ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
            };
            usage.cpu_seconds = (to_u64(kernel) + to_u64(user)) as f64 / 10_000_000.0;
        }
        usage
    }
}

#[cfg(not(windows))]
pub fn usage() -> ProcessUsage {
    ProcessUsage::default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn usage_is_a_sane_non_negative_snapshot() {
        let usage = super::usage();
        assert!(usage.working_set_mb >= 0.0);
        assert!(usage.cpu_seconds >= 0.0);
    }
}
