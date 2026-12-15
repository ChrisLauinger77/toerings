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

fn mount_field(field: &str) -> String {
    if !field.contains('\\') {
        return field.to_owned();
    }
    // procfs 0.18 unescapes backslashes but leaves \040 in place. Decode the
    // raw fields with backslashes last so a literal \040 survives as text.
    field
        .replace(r"\040", " ")
        .replace(r"\011", "\t")
        .replace(r"\012", "\n")
        .replace(r"\043", "#")
        .replace(r"\134", "\\")
}

fn mounted_disks(mounts: &str, physical: &HashSet<&str>) -> Vec<DiskHarvest> {
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let source = fields.next()?;
            let path = fields.next()?;
            if source == "none" || !physical.contains(fields.next()?) {
                return None;
            }
            let path = mount_field(path);
            let usage = capacity(&path);
            Some(disk(device_name(mount_field(source)), path, usage))
        })
        .collect()
}

pub(super) fn collect() -> crate::error::Result<Vec<DiskHarvest>> {
    let filesystems = fs::read_to_string("/proc/filesystems")?;
    let mounts = fs::read_to_string("/proc/self/mounts")?;
    Ok(mounted_disks(&mounts, &physical_filesystems(&filesystems)))
}

#[test]
fn keeps_block_devices_and_zfs_only() {
    let fs = physical_filesystems("nodev\tproc\n\text4\nnodev\tzfs\nnodev\ttmpfs\n");
    assert_eq!(fs, HashSet::from(["ext4", "zfs"]));
}

#[test]
fn mount_fields_decode_once() {
    assert_eq!(
        mount_field(r"My\040Disk\011a\012b\043c\134040"),
        "My Disk\ta\nb#c\\040"
    );
}

#[test]
fn capacity_uses_the_decoded_mount_path() {
    let path = std::env::temp_dir().join(format!("toerings disk {}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let encoded = path
        .to_str()
        .unwrap()
        .replace('\\', r"\134")
        .replace(' ', r"\040");
    let mounts = format!(r"/dev/My\040Disk {encoded} ext4 rw 0 0");
    let disks = mounted_disks(&mounts, &HashSet::from(["ext4"]));
    fs::remove_dir(&path).unwrap();
    assert_eq!(disks.len(), 1);
    assert_eq!(disks[0].name, "/dev/My Disk");
    assert_eq!(Path::new(&disks[0].mount_point), path);
    assert!(disks[0].total_space.is_some_and(|size| size > 0));
}
