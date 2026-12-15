use super::Reading;
use std::io;
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, ERROR_SUCCESS},
    System::ProcessStatus::ENUM_PAGE_FILE_INFORMATION,
};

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
    seen_record: bool,
    total: u64,
    used: u64,
}

impl Pages {
    fn add(&mut self, total: u64, used: u64) -> Option<()> {
        if used > total {
            return None;
        }
        *self = Self {
            seen_record: true,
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

// Safety: K32EnumPageFilesW calls this synchronously with a valid record
// and the exclusive accumulator pointer supplied by pagefiles().
unsafe extern "system" fn accumulate(
    context: *mut std::ffi::c_void,
    info: *mut ENUM_PAGE_FILE_INFORMATION,
    _name: *const u16,
) -> i32 {
    let pages = unsafe { &mut *context.cast::<Option<Pages>>() };
    let info = unsafe { &*info };
    let Some(counts) = pages else {
        return 0;
    };
    if counts
        .add(info.TotalSize as u64, info.TotalInUse as u64)
        .is_none()
    {
        *pages = None;
        return 0;
    }
    1
}

fn finish_enumeration(pages: Option<Pages>, failure: Option<u32>, page_bytes: u32) -> Reading {
    // Invalid records stop the callback and must never look like an empty enumeration.
    let pages = pages
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid pagefile counters"))?;
    match failure {
        None => pages.kib(page_bytes),
        Some(ERROR_SUCCESS | ERROR_NO_MORE_FILES) if !pages.seen_record => Ok((0, 0)),
        // After a callback the totals may be incomplete, even if Windows left
        // the last error clear or reported NO_MORE_FILES.
        Some(ERROR_SUCCESS) => Err(io::Error::other(
            "K32EnumPageFilesW failed without setting an error code",
        )),
        Some(code) => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

#[cfg(target_os = "windows")]
fn pagefiles() -> Reading {
    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError},
        System::{
            ProcessStatus::K32EnumPageFilesW,
            SystemInformation::{GetSystemInfo, SYSTEM_INFO},
        },
    };

    let mut system = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut system) };
    let mut pages = Some(Pages::default());
    // Clear stale thread state and capture the error before any other API call.
    let failure = unsafe {
        SetLastError(ERROR_SUCCESS);
        let ok = K32EnumPageFilesW(Some(accumulate), std::ptr::from_mut(&mut pages).cast());
        (ok == 0).then(|| GetLastError())
    };
    finish_enumeration(pages, failure, system.dwPageSize)
}

#[cfg(test)]
fn invoke_callback(pages: &mut Option<Pages>, total: usize, used: usize) -> i32 {
    let mut record = ENUM_PAGE_FILE_INFORMATION {
        cb: size_of::<ENUM_PAGE_FILE_INFORMATION>() as u32,
        TotalSize: total,
        TotalInUse: used,
        PeakUsage: total,
        ..Default::default()
    };
    unsafe {
        accumulate(
            std::ptr::from_mut(pages).cast(),
            &mut record,
            std::ptr::null(),
        )
    }
}

#[test]
fn callback_sums_current_usage_across_pagefiles_in_kib() {
    let mut pages = Some(Pages::default());
    // A 64 MiB pagefile with 1 MiB used and a second empty 32 MiB pagefile.
    assert_eq!(invoke_callback(&mut pages, 16384, 256), 1);
    assert_eq!(pages.as_ref().unwrap().kib(4096).unwrap(), (65536, 1024));
    assert_eq!(invoke_callback(&mut pages, 8192, 0), 1);
    assert_eq!(pages.unwrap().kib(4096).unwrap(), (98304, 1024));
}

#[test]
fn callback_stops_and_discards_partial_totals_on_error() {
    let mut pages = Some(Pages {
        seen_record: true,
        total: u64::MAX,
        used: 0,
    });
    assert_eq!(invoke_callback(&mut pages, 1, 0), 0);
    assert!(pages.is_none());
    let mut pages = Some(Pages::default());
    assert_eq!(invoke_callback(&mut pages, 1, 2), 0);
    assert!(pages.is_none());
}

#[test]
fn empty_enumeration_fallback_requires_no_callback_and_a_known_status() {
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

    for code in [ERROR_SUCCESS, ERROR_NO_MORE_FILES] {
        assert_eq!(
            finish_enumeration(Some(Pages::default()), Some(code), 4096).unwrap(),
            (0, 0)
        );
        // A zero-size record still proves that the callback ran.
        let mut pages = Some(Pages::default());
        assert_eq!(invoke_callback(&mut pages, 0, 0), 1);
        assert!(finish_enumeration(pages, Some(code), 4096).is_err());
        assert!(finish_enumeration(None, Some(code), 4096).is_err());
    }
    let err =
        finish_enumeration(Some(Pages::default()), Some(ERROR_ACCESS_DENIED), 4096).unwrap_err();
    assert_eq!(err.raw_os_error(), Some(ERROR_ACCESS_DENIED as i32));
}

#[test]
fn pagefile_failure_without_a_code_has_a_descriptive_error() {
    let mut pages = Some(Pages::default());
    assert_eq!(invoke_callback(&mut pages, 16384, 256), 1);
    let error = finish_enumeration(pages, Some(ERROR_SUCCESS), 4096).unwrap_err();
    assert_eq!(error.raw_os_error(), None);
    assert!(error.to_string().contains("K32EnumPageFilesW failed"));
}

#[test]
fn failed_enumeration_never_publishes_partial_pagefile_totals() {
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

    for code in [ERROR_ACCESS_DENIED, ERROR_NO_MORE_FILES] {
        let mut pages = Some(Pages::default());
        assert_eq!(invoke_callback(&mut pages, 16384, 256), 1);
        assert_eq!(
            finish_enumeration(pages, Some(code), 4096)
                .unwrap_err()
                .raw_os_error(),
            Some(code as i32)
        );
    }
}

#[test]
fn empty_totals_are_zero_and_byte_conversion_checks_overflow() {
    let mut pages = Pages::default();
    assert_eq!(pages.kib(4096).unwrap(), (0, 0));
    pages.add(u64::MAX, 0).unwrap();
    assert!(pages.kib(4096).is_err());
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "Requires PowerShell and access to Win32_PageFileUsage through CIM"]
fn windows_pagefiles_match_the_running_host() {
    use std::{process::Command, time::Duration};

    // Check the host independently so a spurious empty enumeration cannot pass.
    let output = crate::utils::process::capture_stdout(
        Command::new("powershell.exe").args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "@(Get-CimInstance -ClassName Win32_PageFileUsage -ErrorAction Stop).Count",
        ]),
        Duration::from_secs(30),
        1024,
    )
    .expect("query active pagefiles through Windows CIM");
    let count: usize = std::str::from_utf8(&output)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let (total, used) = pagefiles().expect("enumerate active pagefiles with K32EnumPageFilesW");
    println!("CIM reports {count} pagefiles, K32EnumPageFilesW reports {total} KiB");
    if count == 0 {
        assert_eq!((total, used), (0, 0));
    } else {
        assert!(total > 0 && used <= total);
    }
}
