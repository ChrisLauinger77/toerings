use super::{capacity, disk, DiskHarvest};
use std::{collections::HashSet, fs, path::Path};

fn physical_filesystems(input: &str) -> HashSet<&str> {
    input
        .lines()
        .filter_map(|line| match line.split_once('\t') {
            Some(("", fs)) => Some(fs),
            Some(("nodev", "zfs")) => Some("zfs"),
            _ => None,
        })
        .collect()
}

fn device_name(name: String) -> String {
    // Resolve mapper symlinks for encrypted disks, leaving dataset names alone.
    let path = Path::new(&name);
    if path.is_absolute() && path.is_symlink() {
        if let Ok(device) = path.canonicalize() {
            return device.to_string_lossy().into_owned();
        }
    }
    name
}

pub(super) fn collect() -> crate::error::Result<Vec<DiskHarvest>> {
    let filesystems = fs::read_to_string("/proc/filesystems")?;
    let physical = physical_filesystems(&filesystems);
    Ok(procfs::mounts()?
        .into_iter()
        .filter(|mount| mount.fs_spec != "none" && physical.contains(mount.fs_vfstype.as_str()))
        .map(|mount| {
            let usage = capacity(&mount.fs_file);
            disk(device_name(mount.fs_spec), mount.fs_file, usage)
        })
        .collect())
}

#[test]
fn keeps_block_devices_and_zfs_only() {
    let fs = physical_filesystems("nodev\tproc\n\text4\nnodev\tzfs\nnodev\ttmpfs\n");
    assert_eq!(fs, HashSet::from(["ext4", "zfs"]));
}
