use super::Reading;
use std::io;

#[cfg(target_os = "windows")]
pub(super) fn read() -> (Reading, Reading) {
    (ram(), pagefiles())
}

#[cfg(target_os = "windows")]
fn ram() -> Reading {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let total = status.ullTotalPhys / 1024;
    let used = total
        .checked_sub(status.ullAvailPhys / 1024)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Inconsistent RAM counters"))?;
    Ok((total, used))
}

#[derive(Default)]
struct Pages {
    total: u64,
    used: u64,
}

impl Pages {
    fn add(&mut self, total: u64, used: u64) -> Option<()> {
        if used > total {
            return None;
        }
        *self = Self {
            total: self.total.checked_add(total)?,
            used: self.used.checked_add(used)?,
        };
        Some(())
    }

    fn kib(&self, page_bytes: u32) -> Reading {
        let scale = |pages: u64| {
            pages
                .checked_mul(u64::from(page_bytes))
                .filter(|_| page_bytes != 0)
                .map(|bytes| bytes / 1024)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid pagefile size"))
        };
        Ok((scale(self.total)?, scale(self.used)?))
    }
}

#[cfg(target_os = "windows")]
fn pagefiles() -> Reading {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32EnumPageFilesW, ENUM_PAGE_FILE_INFORMATION},
        SystemInformation::{GetSystemInfo, SYSTEM_INFO},
    };

    // The synchronous enumerator supplies one record per pagefile. Keep the
    // callback infallible across the ABI and reject invalid totals afterwards.
    unsafe extern "system" fn accumulate(
        context: *mut std::ffi::c_void,
        info: *mut ENUM_PAGE_FILE_INFORMATION,
        _name: *const u16,
    ) -> i32 {
        // The context points to our stack accumulator until enumeration returns.
        let pages = unsafe { &mut *context.cast::<Option<Pages>>() };
        let info = unsafe { &*info };
        if let Some(counts) = pages {
            if counts
                .add(info.TotalSize as u64, info.TotalInUse as u64)
                .is_none()
            {
                *pages = None;
                return 0;
            }
        }
        1
    }

    let mut pages = Some(Pages::default());
    let ok = unsafe { K32EnumPageFilesW(Some(accumulate), std::ptr::from_mut(&mut pages).cast()) };
    let pages = pages
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid pagefile counters"))?;
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut system = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut system) };
    pages.kib(system.dwPageSize)
}

#[test]
fn small_pagefile_reports_actual_usage_independent_of_commit_headroom() {
    // A 64 MiB pagefile with only 1 MiB used, even if RAM exceeds the commit limit.
    let mut pages = Pages::default();
    pages.add(16384, 256).unwrap();
    assert_eq!(pages.kib(4096).unwrap(), (65536, 1024));
    pages.add(8192, 0).unwrap();
    assert_eq!(pages.kib(4096).unwrap(), (98304, 1024));
}

#[test]
fn no_pagefiles_is_zero_but_invalid_counters_are_unavailable() {
    let mut pages = Pages::default();
    assert_eq!(pages.kib(4096).unwrap(), (0, 0));
    assert!(pages.add(1, 2).is_none());
    pages.add(u64::MAX, 0).unwrap();
    assert!(pages.add(1, 0).is_none());
    assert!(pages.kib(4096).is_err());
}
