use super::{capacity, disk, DiskHarvest};
use std::{
    borrow::Cow,
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::Path,
};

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

fn device_name(name: &OsStr) -> String {
    // Resolve mapper symlinks for encrypted disks, leaving dataset names alone.
    let path = Path::new(name);
    if path.is_absolute() && path.is_symlink() {
        if let Ok(device) = path.canonicalize() {
            return device.to_string_lossy().into_owned();
        }
    }
    name.to_string_lossy().into_owned()
}

fn mount_field(mut field: &[u8]) -> Cow<'_, OsStr> {
    if !field.contains(&b'\\') {
        return Cow::Borrowed(OsStr::from_bytes(field));
    }
    // Decode each kernel escape once. A literal \040 encoded as \134040 stays literal.
    let mut decoded = Vec::with_capacity(field.len());
    while !field.is_empty() {
        let (byte, len) = match field.get(..4) {
            Some(br"\040") => (b' ', 4),
            Some(br"\011") => (b'\t', 4),
            Some(br"\012") => (b'\n', 4),
            Some(br"\043") => (b'#', 4),
            Some(br"\134") => (b'\\', 4),
            _ => (field[0], 1),
        };
        decoded.push(byte);
        field = &field[len..];
    }
    Cow::Owned(OsString::from_vec(decoded))
}

fn mounted_disks(mounts: &[u8], physical: &HashSet<&str>) -> Vec<DiskHarvest> {
    mounts
        .split(|&byte| byte == b'\n')
        .filter_map(|line| {
            let mut fields = line.split(|&byte| byte == b' ');
            let source = fields.next()?;
            let path = fields.next()?;
            let fs_type = std::str::from_utf8(fields.next()?).ok()?;
            if source == b"none" || !physical.contains(fs_type) {
                return None;
            }
            // Only the labels sent to the frontend require UTF-8.
            let path = mount_field(path);
            let usage = capacity(&path);
            Some(disk(
                device_name(&mount_field(source)),
                path.to_string_lossy().into_owned(),
                usage,
            ))
        })
        .collect()
}

pub(super) fn collect() -> crate::error::Result<Vec<DiskHarvest>> {
    let filesystems = fs::read_to_string("/proc/filesystems")?;
    let mounts = fs::read("/proc/self/mounts")?;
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
        mount_field(br"My\040Disk\011a\012b\043c\134040").as_bytes(),
        b"My Disk\ta\nb#c\\040"
    );
}

#[cfg(test)]
fn sample_test_mount(label: &[u8]) -> Vec<DiskHarvest> {
    let mut name = OsString::from(format!("toerings-{}-", std::process::id()));
    name.push(OsStr::from_bytes(label));
    let path = std::env::temp_dir().join(name);
    fs::create_dir(&path).unwrap();
    let mut mounts = b"/dev/".to_vec();
    for field in [label, path.as_os_str().as_bytes()] {
        for &byte in field {
            match byte {
                b' ' => mounts.extend_from_slice(br"\040"),
                b'\\' => mounts.extend_from_slice(br"\134"),
                b'\t' => mounts.extend_from_slice(br"\011"),
                b'\n' => mounts.extend_from_slice(br"\012"),
                _ => mounts.push(byte),
            }
        }
        mounts.push(b' ');
    }
    mounts.extend_from_slice(b"ext4 rw 0 0\n/dev/root / ext4 rw 0 0\n");
    let disks = mounted_disks(&mounts, &HashSet::from(["ext4"]));
    fs::remove_dir(&path).unwrap();
    assert_eq!(disks.len(), 2);
    assert_eq!(disks[0].mount_point, path.to_string_lossy());
    assert_eq!(disks[1].mount_point, "/");
    assert!(disks
        .iter()
        .all(|disk| disk.total_space.is_some_and(|size| size > 0)));
    disks
}

#[test]
fn capacity_uses_the_decoded_mount_path() {
    let disks = sample_test_mount(b"My Disk");
    assert_eq!(disks[0].name, "/dev/My Disk");
}

#[test]
fn non_utf8_mount_keeps_its_capacity_and_other_disks() {
    let disks = sample_test_mount(b"caf\xe9 disk");
    assert_eq!(disks[0].name, "/dev/caf\u{fffd} disk");
}
