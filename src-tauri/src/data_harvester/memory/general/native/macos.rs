use super::Reading;
use crate::data_harvester::macos::{check, query, Host};
use std::{io, ptr};

pub(super) fn ram() -> Reading {
    // HW_MEMSIZE is a byte count. Mach supplies active and wired page counts.
    let bytes: u64 = unsafe { query([libc::CTL_HW, libc::HW_MEMSIZE])? };
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let host = Host::new();
    let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    check(unsafe {
        libc::host_statistics64(
            host.0,
            libc::HOST_VM_INFO64,
            ptr::from_mut(&mut stats).cast(),
            &mut count,
        )
    })?;
    if size <= 0 || bytes == 0 || count < 4 {
        return Err(io::Error::other("Incomplete VM statistics"));
    }
    let pages = u64::from(stats.active_count) + u64::from(stats.wire_count);
    Ok((bytes / 1024, pages * size as u64 / 1024))
}

pub(super) fn swap() -> Reading {
    // VM_SWAPUSAGE reports bytes, independent of the host page size.
    let swap: libc::xsw_usage = unsafe { query([libc::CTL_VM, libc::VM_SWAPUSAGE])? };
    Ok((swap.xsu_total / 1024, swap.xsu_used / 1024))
}
