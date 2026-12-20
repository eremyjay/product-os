//! macOS-specific system monitoring via Mach kernel APIs and libproc.

use core::mem;
use core::ptr;

use libc::c_int;
use mach2::kern_return;
use mach2::mach_port;
use mach2::traps::mach_task_self;
use mach2::vm_types::{integer_t, natural_t};

use super::RawMemoryInfo;
use crate::types::{MonitoringError, ProbeFailureKind};

const CTL_HW: c_int = 6;
const HW_MEMSIZE: c_int = 24;
const HOST_VM_INFO64: c_int = 4;
const HOST_VM_INFO64_COUNT: u32 = 38;

#[allow(non_camel_case_types)]
type host_flavor_t = integer_t;
#[allow(non_camel_case_types)]
type host_info64_t = *mut integer_t;

extern "C" {
    fn mach_host_self() -> u32;

    fn host_statistics64(
        host_priv: u32,
        flavor: host_flavor_t,
        host_info_out: host_info64_t,
        host_info_out_cnt: *const u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VmStatistics64 {
    free_count: natural_t,
    active_count: natural_t,
    inactive_count: natural_t,
    wire_count: natural_t,
    zero_fill_count: u64,
    reactivations: u64,
    pageins: u64,
    pageouts: u64,
    faults: u64,
    cow_faults: u64,
    lookups: u64,
    hits: u64,
    purges: u64,
    purgeable_count: natural_t,
    speculative_count: natural_t,
    decompressions: u64,
    compressions: u64,
    swapins: u64,
    swapouts: u64,
    compressor_page_count: natural_t,
    throttled_count: natural_t,
    external_page_count: natural_t,
    internal_page_count: natural_t,
    total_uncompressed_pages_in_compressor: u64,
}

unsafe fn hw_memsize() -> Result<u64, MonitoringError> {
    let mut name: [c_int; 2] = [CTL_HW, HW_MEMSIZE];
    let mut value: u64 = 0;
    let mut length = mem::size_of::<u64>();

    let result = libc::sysctl(
        name.as_mut_ptr(),
        2,
        &mut value as *mut u64 as *mut libc::c_void,
        &mut length,
        ptr::null_mut(),
        0,
    );

    if result == 0 {
        if value == 0 || length != mem::size_of::<u64>() {
            Err(MonitoringError::ProbeFailure(
                ProbeFailureKind::InvalidMeasurement,
            ))
        } else {
            Ok(value)
        }
    } else {
        let kind = match *libc::__error() {
            libc::EACCES | libc::EPERM => ProbeFailureKind::PermissionDenied,
            libc::ENOENT => ProbeFailureKind::Unavailable,
            libc::ENOTSUP | libc::ENOSYS => ProbeFailureKind::UnsupportedPlatform,
            _ => ProbeFailureKind::ReadFailed,
        };
        Err(MonitoringError::ProbeFailure(kind))
    }
}

unsafe fn host_vm_info() -> Result<VmStatistics64, MonitoringError> {
    let port = mach_host_self();
    let mut stats = VmStatistics64::default();
    let count = HOST_VM_INFO64_COUNT;

    let result = host_statistics64(
        port,
        HOST_VM_INFO64,
        &mut stats as *mut _ as host_info64_t,
        &count,
    );

    let port_result = mach_port::mach_port_deallocate(mach_task_self(), port);
    if port_result != kern_return::KERN_SUCCESS {
        return Err(MonitoringError::MemoryReadError(
            "failed to deallocate mach port".into(),
        ));
    }

    if result != kern_return::KERN_SUCCESS {
        Err(MonitoringError::ProbeFailure(
            if result == kern_return::KERN_PROTECTION_FAILURE {
                ProbeFailureKind::PermissionDenied
            } else {
                ProbeFailureKind::ReadFailed
            },
        ))
    } else {
        Ok(stats)
    }
}

fn page_size() -> Result<u64, MonitoringError> {
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    u64::try_from(size)
        .ok()
        .filter(|size| *size > 0)
        .ok_or(MonitoringError::ProbeFailure(
            ProbeFailureKind::InvalidMeasurement,
        ))
}

pub(crate) fn get_memory_info() -> Result<RawMemoryInfo, MonitoringError> {
    let total = unsafe { hw_memsize()? };
    let vm_stats = unsafe { host_vm_info()? };
    let ps = page_size()?;

    let invalid = || MonitoringError::ProbeFailure(ProbeFailureKind::InvalidMeasurement);
    let available = (u64::from(vm_stats.active_count) + u64::from(vm_stats.free_count))
        .checked_mul(ps)
        .ok_or_else(invalid)?;
    let used = (u64::from(vm_stats.active_count) + u64::from(vm_stats.wire_count))
        .checked_mul(ps)
        .ok_or_else(invalid)?;
    if available > total || used > total {
        return Err(invalid());
    }
    let percent = (((total as f64 - available as f64) / total as f64) * 100.0) as f32;

    Ok(RawMemoryInfo { used, percent })
}

// Process-related functionality requires std
#[cfg(feature = "std")]
mod process_impl {
    use super::super::RawProcessInfo;
    use crate::types::MonitoringError;
    use core::mem;
    use libc::c_int;

    const PROC_PIDTASKINFO: c_int = 4;

    extern "C" {
        fn proc_pidinfo(
            pid: c_int,
            flavor: c_int,
            arg: u64,
            buffer: *mut libc::c_void,
            buffersize: c_int,
        ) -> c_int;
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct ProcTaskInfo {
        pti_virtual_size: u64,
        pti_resident_size: u64,
        pti_total_user: u64,
        pti_total_system: u64,
        pti_threads_user: u64,
        pti_threads_system: u64,
        pti_policy: i32,
        pti_faults: i32,
        pti_pageins: i32,
        pti_cow_faults: i32,
        pti_messages_sent: i32,
        pti_messages_received: i32,
        pti_syscalls_mach: i32,
        pti_syscalls_unix: i32,
        pti_csw: i32,
        pti_threadnum: i32,
        pti_numrunning: i32,
        pti_priority: i32,
    }

    pub(crate) fn get_total_memory() -> Result<u64, MonitoringError> {
        unsafe { super::hw_memsize() }
    }

    pub(crate) fn get_process_info(pid: u32) -> Result<RawProcessInfo, MonitoringError> {
        let pid_native = c_int::try_from(pid).map_err(|_| MonitoringError::ProcessNotFound(pid))?;
        let mut info = mem::MaybeUninit::<ProcTaskInfo>::uninit();
        let size = mem::size_of::<ProcTaskInfo>() as c_int;

        let result = unsafe {
            proc_pidinfo(
                pid_native,
                PROC_PIDTASKINFO,
                0,
                info.as_mut_ptr() as *mut libc::c_void,
                size,
            )
        };

        if result <= 0 {
            let error = std::io::Error::last_os_error();
            return Err(if error.raw_os_error() == Some(libc::ESRCH) {
                MonitoringError::ProcessNotFound(pid)
            } else {
                super::super::classify_io_error(&error, Some(pid))
            });
        }
        if result != size {
            return Err(MonitoringError::ProbeFailure(
                crate::ProbeFailureKind::MalformedData,
            ));
        }

        let info = unsafe { info.assume_init() };

        let mut bsd = mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let bsd_size = mem::size_of::<libc::proc_bsdinfo>() as c_int;
        let result = unsafe {
            proc_pidinfo(
                pid_native,
                libc::PROC_PIDTBSDINFO,
                0,
                bsd.as_mut_ptr().cast(),
                bsd_size,
            )
        };
        if result <= 0 {
            let error = std::io::Error::last_os_error();
            return Err(if error.raw_os_error() == Some(libc::ESRCH) {
                MonitoringError::ProcessNotFound(pid)
            } else {
                super::super::classify_io_error(&error, Some(pid))
            });
        }
        if result != bsd_size {
            return Err(MonitoringError::ProbeFailure(
                crate::ProbeFailureKind::MalformedData,
            ));
        }
        let bsd = unsafe { bsd.assume_init() };
        let invalid = || MonitoringError::ProbeFailure(crate::ProbeFailureKind::InvalidMeasurement);
        if bsd.pbi_start_tvusec >= 1_000_000 {
            return Err(invalid());
        }
        let start_ns = u128::from(bsd.pbi_start_tvsec) * 1_000_000_000
            + u128::from(bsd.pbi_start_tvusec) * 1_000;
        let now_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| invalid())?
            .as_nanos();
        let elapsed_ns = now_ns
            .checked_sub(start_ns)
            .and_then(|age| u64::try_from(age).ok())
            .filter(|age| *age > 0)
            .ok_or_else(invalid)?;

        Ok(RawProcessInfo {
            rss: info.pti_resident_size,
            vms: info.pti_virtual_size,
            total_user: info.pti_total_user,
            total_system: info.pti_total_system,
            elapsed_ns,
        })
    }
}

#[cfg(feature = "std")]
pub(crate) use process_impl::get_process_info;
#[cfg(feature = "std")]
pub(crate) use process_impl::get_total_memory;
