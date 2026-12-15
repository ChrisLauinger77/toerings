use super::{disk, windows_capacity, DiskHarvest};
use std::{io, ptr::null_mut};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW,
        GetVolumeNameForVolumeMountPointW,
    },
    System::Diagnostics::Debug::{GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS},
    System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_REMOVABLE},
};

struct ThreadErrorMode(u32);

impl Drop for ThreadErrorMode {
    fn drop(&mut self) {
        unsafe {
            SetThreadErrorMode(self.0, null_mut());
        }
    }
}

pub(super) fn collect() -> io::Result<Vec<DiskHarvest>> {
    // Empty media must not open modal dialogs. Keep the guard on this thread
    // for the entire synchronous scan, including metadata and capacity calls.
    let previous = unsafe { GetThreadErrorMode() };
    let protected =
        unsafe { SetThreadErrorMode(previous | SEM_FAILCRITICALERRORS, null_mut()) } != 0;
    let _restore = protected.then(|| ThreadErrorMode(previous));
    let probe_media = protected || previous & SEM_FAILCRITICALERRORS != 0;

    // At most 26 drive letters, each with a colon, backslash and NUL, then a final NUL.
    let mut roots = [0u16; 26 * 4 + 1];
    let len = unsafe { GetLogicalDriveStringsW(roots.len() as u32, roots.as_mut_ptr()) } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= roots.len() {
        return Err(io::Error::other("Incomplete drive list"));
    }
    Ok(roots[..len]
        .split_inclusive(|&ch| ch == 0)
        .filter_map(|root| drive(root, probe_media))
        .collect())
}

fn should_probe(kind: u32, probe_media: bool) -> bool {
    kind == DRIVE_FIXED || (probe_media && matches!(kind, DRIVE_REMOVABLE | DRIVE_CDROM))
}

fn drive(root: &[u16], probe_media: bool) -> Option<DiskHarvest> {
    let path = root.strip_suffix(&[0])?;
    let ptr = root.as_ptr();
    // All calls use the same NUL-terminated drive root, never a volume label.
    if !should_probe(unsafe { GetDriveTypeW(ptr) }, probe_media) {
        return None;
    }
    if unsafe {
        GetVolumeInformationW(
            ptr,
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        )
    } == 0
    {
        return None; // Empty removable drive or inaccessible media.
    }
    let mut guid = [0u16; 64];
    let name =
        if unsafe { GetVolumeNameForVolumeMountPointW(ptr, guid.as_mut_ptr(), guid.len() as u32) }
            != 0
        {
            let len = guid.iter().position(|&ch| ch == 0).unwrap_or(guid.len());
            String::from_utf16_lossy(&guid[..len])
        } else {
            "Name Unavailable".into()
        };
    let (mut total, mut free, mut available) = (0, 0, 0);
    let ok = unsafe { GetDiskFreeSpaceExW(ptr, &mut available, &mut total, &mut free) };
    let usage = (ok != 0).then(|| windows_capacity(total, free, available));
    Some(disk(name, String::from_utf16_lossy(path), usage))
}

#[test]
fn restores_thread_error_mode_after_scan() {
    let before = unsafe { GetThreadErrorMode() };
    let result = collect();
    assert_eq!(unsafe { GetThreadErrorMode() }, before);
    result.unwrap();
}

#[test]
fn fixed_drives_survive_error_mode_failure() {
    assert!(should_probe(DRIVE_FIXED, false));
    for kind in [DRIVE_REMOVABLE, DRIVE_CDROM] {
        assert!(!should_probe(kind, false));
        assert!(should_probe(kind, true));
    }
}
