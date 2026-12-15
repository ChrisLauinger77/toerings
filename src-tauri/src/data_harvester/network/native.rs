use super::{NetworkHarvest, NetworkHistory};

pub async fn get_network_data(
    history: &mut NetworkHistory,
) -> crate::error::Result<Option<NetworkHarvest>> {
    #[cfg(target_os = "linux")]
    let counters = procfs::net::dev_status()?
        .into_iter()
        .map(|(name, stats)| (name, stats.recv_bytes, stats.sent_bytes));
    #[cfg(target_os = "macos")]
    let sample = read_interfaces(history)?;
    #[cfg(target_os = "linux")]
    let sample = history.sample(counters, std::time::Instant::now());
    Ok(Some(sample))
}

#[cfg(target_os = "macos")]
fn read_interfaces(history: &mut NetworkHistory) -> std::io::Result<NetworkHarvest> {
    use crate::data_harvester::macos::query;
    use std::{ffi::CStr, io};

    struct Interfaces(*mut libc::if_nameindex);
    impl Drop for Interfaces {
        fn drop(&mut self) {
            unsafe { libc::if_freenameindex(self.0) };
        }
    }

    let list = unsafe { libc::if_nameindex() };
    if list.is_null() {
        return Err(io::Error::last_os_error());
    }
    let interfaces = Interfaces(list);
    let mut entry = interfaces.0;
    // The sentinel-terminated list stays alive until all counters have been read.
    let entries = std::iter::from_fn(|| unsafe {
        if (*entry).if_index == 0 {
            return None;
        }
        let name = CStr::from_ptr((*entry).if_name)
            .to_string_lossy()
            .into_owned();
        let index = (*entry).if_index;
        entry = entry.add(1);
        Some((name, index))
    });
    sample_interfaces(history, std::time::Instant::now(), entries, |index| {
        // IFDATA_GENERAL returns the 64-bit counters for one interface.
        let data: libc::ifmibdata = unsafe {
            query([
                libc::CTL_NET,
                libc::PF_LINK,
                libc::NETLINK_GENERIC,
                libc::IFMIB_IFDATA,
                index as i32,
                libc::IFDATA_GENERAL,
            ])?
        };
        Ok((data.ifmd_data.ifi_ibytes, data.ifmd_data.ifi_obytes))
    })
}

#[cfg(any(target_os = "macos", test))]
fn sample_interfaces(
    history: &mut NetworkHistory,
    now: std::time::Instant,
    entries: impl IntoIterator<Item = (String, u32)>,
    mut read: impl FnMut(u32) -> std::io::Result<(u64, u64)>,
) -> std::io::Result<NetworkHarvest> {
    let mut readings = Vec::new();
    let mut failure = None;
    let mut any_success = false;
    for (name, index) in entries {
        match read(index) {
            Ok(counters) => {
                any_success = true;
                readings.push((name, Some(counters)));
            }
            Err(err) => {
                failure = Some(err);
                readings.push((name, None));
            }
        }
    }
    // A genuinely empty enumeration is valid. An unreadable one is not.
    if !any_success {
        if let Some(err) = failure {
            return Err(err);
        }
    }
    Ok(history.sample_readings(readings, now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io,
        time::{Duration, Instant},
    };

    #[test]
    fn failed_interface_keeps_its_own_baseline_during_partial_samples() {
        let entries = [("en0".into(), 1), ("utun0".into(), 2)];
        let now = Instant::now();
        for code in [libc::ENOENT, libc::ENXIO, libc::EACCES] {
            let mut history = NetworkHistory::default();
            sample_interfaces(&mut history, now, entries.clone(), |_| Ok((100, 1 << 40))).unwrap();
            let partial = sample_interfaces(
                &mut history,
                now + Duration::from_secs(1),
                entries.clone(),
                |index| match index {
                    2 => Err(io::Error::from_raw_os_error(code)),
                    _ => Ok((200, (1 << 40) + 10)),
                },
            )
            .unwrap();
            assert_eq!((partial.rx, partial.tx), (100, 10));
            let recovered = sample_interfaces(
                &mut history,
                now + Duration::from_secs(2),
                entries.clone(),
                |_| Ok((400, (1 << 40) + 40)),
            )
            .unwrap();
            assert_eq!((recovered.rx, recovered.tx), (200 + 150, 30 + 20));
        }
    }

    #[test]
    fn total_failure_is_unavailable_and_does_not_commit_history() {
        let mut history = NetworkHistory::default();
        let now = Instant::now();
        let entries = [("en0".into(), 1), ("en1".into(), 2)];
        sample_interfaces(&mut history, now, entries.clone(), |_| Ok((10, 20))).unwrap();
        let failed = sample_interfaces(
            &mut history,
            now + Duration::from_secs(1),
            entries.clone(),
            |_| Err(io::ErrorKind::PermissionDenied.into()),
        );
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        let recovered =
            sample_interfaces(&mut history, now + Duration::from_secs(2), entries, |_| {
                Ok((110, 220))
            })
            .unwrap();
        assert_eq!((recovered.rx, recovered.tx), (100, 200));
        sample_interfaces(
            &mut history,
            now + Duration::from_secs(3),
            [],
            |_| unreachable!(),
        )
        .unwrap();
        assert!(history.interfaces.is_empty());
    }
}
