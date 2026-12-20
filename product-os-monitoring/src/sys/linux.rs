//! Linux probes; parsing never substitutes missing values with zero.
use super::RawMemoryInfo;
use crate::types::MonitoringError;
#[cfg(not(feature = "std"))]
use crate::types::ProbeFailureKind;
#[cfg(feature = "std")]
use alloc::format;

#[cfg(feature = "std")]
fn read_probe(path: &str, pid: Option<u32>) -> Result<alloc::string::String, MonitoringError> {
    std::fs::read_to_string(path).map_err(|error| super::classify_io_error(&error, pid))
}

#[cfg(feature = "std")]
pub(crate) fn get_memory_info() -> Result<RawMemoryInfo, MonitoringError> {
    super::linux_parse::memory_info(&read_probe("/proc/meminfo", None)?)
}

#[cfg(not(feature = "std"))]
pub(crate) fn get_memory_info() -> Result<RawMemoryInfo, MonitoringError> {
    Err(MonitoringError::ProbeFailure(
        ProbeFailureKind::MissingFeature,
    ))
}

#[cfg(feature = "std")]
pub(crate) fn get_total_memory() -> Result<u64, MonitoringError> {
    super::linux_parse::meminfo_field(&read_probe("/proc/meminfo", None)?, "MemTotal")
}

#[cfg(feature = "std")]
pub(crate) fn get_process_info(pid: u32) -> Result<super::RawProcessInfo, MonitoringError> {
    let statm = read_probe(&format!("/proc/{pid}/statm"), Some(pid))?;
    let stat = read_probe(&format!("/proc/{pid}/stat"), Some(pid))?;
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let mut uptime = core::mem::MaybeUninit::<libc::timespec>::uninit();
    // Linux reports process start ticks relative to the boot-time clock.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, uptime.as_mut_ptr()) } != 0 {
        return Err(super::classify_io_error(
            &std::io::Error::last_os_error(),
            None,
        ));
    }
    let uptime = unsafe { uptime.assume_init() };
    let uptime_ns = u64::try_from(uptime.tv_sec)
        .ok()
        .and_then(|seconds| seconds.checked_mul(1_000_000_000))
        .and_then(|seconds| {
            u64::try_from(uptime.tv_nsec)
                .ok()
                .and_then(|ns| seconds.checked_add(ns))
        })
        .ok_or(MonitoringError::ProbeFailure(
            crate::ProbeFailureKind::InvalidMeasurement,
        ))?;
    super::linux_parse::process_info(
        &statm,
        &stat,
        page_size as i64,
        ticks_per_second as i64,
        uptime_ns,
    )
}
