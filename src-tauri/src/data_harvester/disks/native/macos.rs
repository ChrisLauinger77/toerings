use super::{capacity, disk, DiskHarvest};
use std::{io, ptr};

fn string(field: &[libc::c_char]) -> String {
    let bytes: Vec<_> = field
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn physical(fs: &str) -> bool {
    // Preserve the physical filesystem filter, including separate APFS mounts.
    matches!(
        fs.to_ascii_lowercase().as_str(),
        "ext2"
            | "ext3"
            | "ext4"
            | "vfat"
            | "msdos"
            | "ntfs"
            | "zfs"
            | "hfs"
            | "reiserfs"
            | "reiser4"
            | "exfat"
            | "f2fs"
            | "hfsplus"
            | "jfs"
            | "btrfs"
            | "minix"
            | "nilfs"
            | "xfs"
            | "apfs"
            | "fuseblk"
    )
}

pub(super) fn collect() -> io::Result<Vec<DiskHarvest>> {
    // Request cached mount metadata, then sample capacity only for physical mounts.
    let count = unsafe { libc::getfsstat(ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    let slots = count as usize + 1;
    let bytes = i32::try_from(slots * size_of::<libc::statfs>()).map_err(io::Error::other)?;
    let mut mounts = vec![unsafe { std::mem::zeroed::<libc::statfs>() }; slots];
    let actual = unsafe { libc::getfsstat(mounts.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    if actual < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(mounts
        .iter()
        .take(actual as usize)
        .filter(|m| physical(&string(&m.f_fstypename)))
        .map(|m| {
            let path = string(&m.f_mntonname);
            let usage = capacity(&path);
            disk(string(&m.f_mntfromname), path, usage)
        })
        .collect())
}

#[test]
fn includes_apfs_and_excludes_virtual_mounts() {
    assert!(physical("apfs") && physical("HFS") && physical("msdos"));
    assert!(!physical("devfs") && !physical("autofs"));
}
