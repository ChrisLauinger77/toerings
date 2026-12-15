use super::{disk, DiskHarvest};
use std::{io, ptr::null_mut};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW,
        GetVolumeNameForVolumeMountPointW,
    },
    System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_REMOVABLE},
};

pub(super) fn collect() -> io::Result<Vec<DiskHarvest>> {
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
        .filter_map(drive)
        .collect())
}

fn drive(root: &[u16]) -> Option<DiskHarvest> {
    let path = root.strip_suffix(&[0])?;
    let ptr = root.as_ptr();
    // All calls use the same NUL-terminated drive root, never a volume label.
    if !matches!(
        unsafe { GetDriveTypeW(ptr) },
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM
    ) {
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
    // With quotas a user-specific total can be smaller than volume-wide free space.
    let usage = (ok != 0).then(|| {
        let free = if free > total { available } else { free };
        (total, free, free)
    });
    Some(disk(name, String::from_utf16_lossy(path), usage))
}
