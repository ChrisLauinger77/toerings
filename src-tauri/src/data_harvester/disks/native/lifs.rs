//! Recognize disk-backed LIFS sources without resolving arbitrary mount URLs.

pub(super) fn is_local_disk(
    source: &str,
    local: bool,
    is_block_device: impl FnOnce(&str) -> bool,
) -> bool {
    local && device_name(source).is_some_and(|name| is_block_device(&format!("/dev/{name}")))
}

fn device_name(source: &str) -> Option<&str> {
    let source = match source.split_once("://") {
        Some((scheme, rest)) => {
            if !["fat", "msdos", "exfat"]
                .iter()
                .any(|fs| scheme.eq_ignore_ascii_case(fs))
            {
                return None;
            }
            let path = if rest.starts_with('/') {
                let path = rest.trim_start_matches('/');
                path.strip_prefix("dev/").unwrap_or(path)
            } else {
                rest
            };
            path.split('/').next()?
        }
        None => source.strip_prefix("/dev/").unwrap_or(source),
    };
    // A disk number, optionally followed by one or more numbered slices.
    let mut parts = source.strip_prefix("disk")?.split('s');
    parts
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        .then_some(source)
}

#[test]
fn accepts_disk_paths_bsd_names_and_fat_urls() {
    for source in [
        "/dev/disk4s1",
        "disk4s1",
        "fat://disk4s1/NO NAME",
        "msdos://disk4s1/USB",
        "exfat://disk4s1/Backup",
        "msdos:///dev/disk4s1",
        "MSDOS://disk4s1/USB",
        "exfat:///disk4s1/Backup",
        "FaT:////dev/disk4s1",
    ] {
        assert!(is_local_disk(source, true, |path| path == "/dev/disk4s1"));
        assert!(!is_local_disk(source, true, |_| false));
        assert!(!is_local_disk(source, false, |_| unreachable!()));
    }
    assert_eq!(device_name("disk12"), Some("disk12"));
}

#[test]
fn rejects_remote_and_malformed_sources() {
    for source in [
        "remote:/share",
        "sshfs://disk4s1/path",
        "cloud://disk4s1",
        "fat://host/disk4s1",
        "fat://dev/disk4s1",
        "EXFAT:///host/disk4s1",
        "/dev/disk",
        "/dev/disk1s",
        "disk4s1/../file",
        "msdos://disk4s1.example.org/share",
        "/dev/disk3evil",
        "disk2ss1",
    ] {
        assert!(!is_local_disk(source, true, |_| unreachable!()));
    }
}
