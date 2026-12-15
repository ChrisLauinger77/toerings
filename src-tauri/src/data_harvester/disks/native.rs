use super::DiskHarvest;
#[cfg(any(target_os = "macos", test))]
mod lifs;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub async fn get_disk_usage() -> crate::error::Result<Option<Vec<DiskHarvest>>> {
    #[cfg(target_os = "linux")]
    let disks = linux::collect()?;
    #[cfg(target_os = "macos")]
    let disks = macos::collect()?;
    #[cfg(target_os = "windows")]
    let disks = windows::collect()?;
    Ok(Some(disks))
}

fn disk(name: String, mount_point: String, capacity: Option<(u64, u64, u64)>) -> DiskHarvest {
    let mut disk = DiskHarvest {
        name,
        mount_point,
        ..Default::default()
    };
    // A failed usage query must not discard the mount or reuse stale sizes.
    if let Some((total, free, available)) = capacity {
        if let Some(used) = total.checked_sub(free) {
            disk.total_space = Some(total);
            disk.used_space = Some(used);
            disk.free_space = Some(available);
        }
    }
    disk
}

#[cfg(any(target_os = "windows", test))]
fn windows_capacity(total: u64, free: u64, available: u64) -> (u64, u64, u64) {
    // GetDiskFreeSpaceExW returns a caller-specific total and a volume-wide free count.
    let usable = available.min(free);
    (total, usable, usable)
}

#[test]
fn windows_quota_limits_both_free_and_used_space() {
    let d = disk("dev".into(), "C:".into(), Some(windows_capacity(10, 5, 1)));
    assert_eq!((d.used_space, d.free_space), (Some(9), Some(1)));
    assert_eq!(windows_capacity(10, 14, 3), (10, 3, 3));
    assert_eq!(windows_capacity(10, 5, 5), (10, 5, 5));
}

#[cfg(unix)]
fn capacity(path: impl AsRef<std::ffi::OsStr>) -> Option<(u64, u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_ref().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::uninit();
    // statvfs initializes the output on success. Reserved blocks count as
    // neither used nor available to an unprivileged user.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return None;
    }
    let stats = unsafe { stats.assume_init() };
    let bytes = |blocks: u64| blocks.checked_mul(stats.f_frsize as u64);
    Some((
        bytes(stats.f_blocks as u64)?,
        bytes(stats.f_bfree as u64)?,
        bytes(stats.f_bavail as u64)?,
    ))
}

#[test]
fn reserved_space_is_not_used_and_invalid_usage_preserves_identity() {
    let d = disk("dev".into(), "/".into(), Some((100, 30, 20)));
    assert_eq!((d.used_space, d.free_space), (Some(70), Some(20)));
    for capacity in [None, Some((10, 20, 5))] {
        let d = disk("dev".into(), "/".into(), capacity);
        assert_eq!(d.mount_point, "/");
        assert_eq!(
            (d.total_space, d.used_space, d.free_space),
            (None, None, None)
        );
    }
}
