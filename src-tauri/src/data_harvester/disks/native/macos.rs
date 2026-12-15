use super::{capacity, disk, DiskHarvest};
use std::{io, os::unix::fs::FileTypeExt, ptr};

fn string(field: &[libc::c_char]) -> String {
    let bytes: Vec<_> = field
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn physical(fs: &str, flags: u32, source: &str) -> bool {
    // FSKit can present local FAT and exFAT mounts under the generic LIFS type.
    if fs.eq_ignore_ascii_case("lifs") {
        // A local flag alone also admits cloud and SSH mounts. Resolve only
        // strict BSD disk identifiers and check the local device before statvfs.
        return super::lifs::is_local_disk(source, flags & libc::MNT_LOCAL as u32 != 0, |path| {
            std::fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.file_type().is_block_device())
        });
    }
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
        .filter_map(|m| {
            let source = string(&m.f_mntfromname);
            if !physical(&string(&m.f_fstypename), m.f_flags, &source) {
                return None;
            }
            let path = string(&m.f_mntonname);
            let usage = capacity(&path);
            Some(disk(source, path, usage))
        })
        .collect())
}

#[test]
fn includes_apfs_and_excludes_virtual_mounts() {
    for fs in ["apfs", "HFS", "msdos", "exfat"] {
        assert!(physical(fs, 0, "/dev/disk1s2"));
    }
    assert!(!physical("devfs", 0, "devfs") && !physical("autofs", 0, "map"));
}

#[test]
fn lifs_requires_a_local_disk_source_before_capacity_lookup() {
    let local = libc::MNT_LOCAL as u32;
    assert!(!physical("lifs", 0, "/dev/disk4s1"));
    for source in ["user@host:/path", "cloud", "/dev/fuse0", ""] {
        assert!(!physical("lifs", local, source));
    }
}
