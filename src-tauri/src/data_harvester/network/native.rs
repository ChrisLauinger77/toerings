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
    let mut partial = false;
    for (name, index) in entries {
        let interface = (name, Some(index));
        let reading = match read(index) {
            Ok(counters) => {
                any_success = true;
                Some(counters)
            }
            Err(err) => {
                // A new interface can disappear between enumeration and sysctl
                // before it could contribute a rate. Other failures always warn.
                let gone = matches!(err.raw_os_error(), Some(libc::ENOENT | libc::ENXIO));
                partial |= !gone || history.baseline(&interface, now).is_some();
                failure = Some(err);
                None
            }
        };
        readings.push((interface, reading));
    }
    // Record missed queries even if all failed, without advancing their counters.
    let mut sample = history.sample_readings(readings, now);
    if !any_success {
        if let Some(err) = failure {
            return Err(err);
        }
    }
    sample.partial = partial;
    Ok(sample)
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
            assert_eq!(serde_json::to_value(partial).unwrap()["partial"], true);
            let recovered = sample_interfaces(
                &mut history,
                now + Duration::from_secs(2),
                entries.clone(),
                |_| Ok((400, (1 << 40) + 40)),
            )
            .unwrap();
            assert!(!recovered.partial);
            assert_eq!((recovered.rx, recovered.tx), (200 + 150, 30 + 20));
        }
    }

    #[test]
    fn total_failure_is_unavailable_and_preserves_recent_counters() {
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

    #[test]
    fn slow_successful_polls_use_the_full_elapsed_interval() {
        let mut history = NetworkHistory::default();
        let start = Instant::now();
        let entries = [("en0".into(), 1)];
        sample_interfaces(&mut history, start, entries.clone(), |_| Ok((10, 20))).unwrap();
        let sample = sample_interfaces(
            &mut history,
            start + Duration::from_secs(30),
            entries,
            |_| Ok((3010, 6020)),
        )
        .unwrap();
        assert_eq!((sample.rx, sample.tx, sample.partial), (100, 200, false));
    }

    #[test]
    fn disappearing_interface_without_a_matching_baseline_does_not_warn() {
        let start = Instant::now();
        for code in [libc::ENOENT, libc::ENXIO] {
            let mut history = NetworkHistory::default();
            sample_interfaces(
                &mut history,
                start,
                [("en0".into(), 1), ("utun0".into(), 2)],
                |_| Ok((100, 200)),
            )
            .unwrap();
            // Both a new name and a reused name with a different index lack a baseline.
            let sample = sample_interfaces(
                &mut history,
                start + Duration::from_secs(1),
                [("en0".into(), 1), ("utun0".into(), 3), ("awdl0".into(), 4)],
                |index| match index {
                    1 => Ok((200, 400)),
                    _ => Err(io::Error::from_raw_os_error(code)),
                },
            )
            .unwrap();
            assert_eq!((sample.rx, sample.tx, sample.partial), (100, 200, false));
            assert_eq!(history.interfaces.len(), 1);
        }
    }

    #[test]
    fn disappearing_interface_does_not_mask_another_failure() {
        let mut history = NetworkHistory::default();
        let sample = sample_interfaces(
            &mut history,
            Instant::now(),
            [("en0".into(), 1), ("utun0".into(), 2), ("awdl0".into(), 3)],
            |index| match index {
                1 => Ok((100, 200)),
                2 => Err(io::ErrorKind::PermissionDenied.into()),
                _ => Err(io::Error::from_raw_os_error(libc::ENXIO)),
            },
        )
        .unwrap();
        assert!(sample.partial);
    }

    #[test]
    fn never_readable_interface_warns_until_it_disappears() {
        let mut history = NetworkHistory::default();
        let start = Instant::now();
        for sec in 0..=8 {
            let sample = sample_interfaces(
                &mut history,
                start + Duration::from_secs(sec),
                [("en0".into(), 1), ("utun0".into(), 2)],
                |index| match index {
                    1 => Ok((100 * sec, 0)),
                    _ => Err(io::Error::from_raw_os_error(libc::EACCES)),
                },
            )
            .unwrap();
            assert!(sample.partial);
            assert_eq!(sample.rx, if sec == 0 { 0 } else { 100 });
        }
        let next = sample_interfaces(
            &mut history,
            start + Duration::from_secs(9),
            [("en0".into(), 1)],
            |_| Ok((900, 0)),
        )
        .unwrap();
        assert_eq!((next.rx, next.partial), (100, false));
    }

    #[test]
    fn first_failure_after_sleep_starts_a_fresh_recovery_window() {
        let mut history = NetworkHistory::default();
        let start = Instant::now();
        let entries = [("en0".into(), 1)];
        sample_interfaces(&mut history, start, entries.clone(), |_| Ok((10, 20))).unwrap();
        let failed = sample_interfaces(
            &mut history,
            start + Duration::from_secs(60),
            entries.clone(),
            |_| Err(io::ErrorKind::PermissionDenied.into()),
        );
        assert!(failed.is_err());
        let sample = sample_interfaces(
            &mut history,
            start + Duration::from_secs(61),
            entries,
            |_| Ok((6110, 12220)),
        )
        .unwrap();
        assert_eq!((sample.rx, sample.tx, sample.partial), (100, 200, false));
    }

    #[test]
    fn only_the_failed_interface_expires_five_seconds_after_first_failure() {
        let start = Instant::now();
        let entries = [("en0".into(), 1), ("utun0".into(), 2)];
        for (elapsed, expected) in [
            (Duration::from_secs(6), 300),
            (Duration::from_secs(6) + Duration::from_nanos(1), 100),
        ] {
            let mut history = NetworkHistory::default();
            sample_interfaces(&mut history, start, entries.clone(), |_| Ok((0, 0))).unwrap();
            let partial = sample_interfaces(
                &mut history,
                start + Duration::from_secs(1),
                entries.clone(),
                |index| match index {
                    1 => Ok((100, 0)),
                    _ => Err(io::ErrorKind::PermissionDenied.into()),
                },
            )
            .unwrap();
            assert!(partial.partial);
            let recovered =
                sample_interfaces(&mut history, start + elapsed, entries.clone(), |index| {
                    // The healthy interface contributes 100 B/s on both sides of the boundary.
                    Ok((if index == 1 { 601 } else { 1200 }, 0))
                })
                .unwrap();
            assert_eq!((recovered.rx, recovered.partial), (expected, false));
        }
    }

    #[test]
    fn repeated_partial_failures_expire_the_baseline_but_keep_the_warning() {
        let mut history = NetworkHistory::default();
        let start = Instant::now();
        let entries = [("en0".into(), 1), ("utun0".into(), 2)];
        sample_interfaces(&mut history, start, entries.clone(), |_| Ok((0, 0))).unwrap();
        for sec in 1..=7 {
            let sample = sample_interfaces(
                &mut history,
                start + Duration::from_secs(sec),
                entries.clone(),
                |index| match index {
                    1 => Ok((100 * sec, 0)),
                    _ => Err(io::ErrorKind::PermissionDenied.into()),
                },
            )
            .unwrap();
            assert_eq!(sample.rx, 100);
            assert!(sample.partial);
            assert_eq!(history.interfaces.len(), if sec <= 6 { 2 } else { 1 });
        }
        let recovered = sample_interfaces(
            &mut history,
            start + Duration::from_secs(8),
            entries,
            |index| Ok((if index == 1 { 800 } else { 90000 }, 0)),
        )
        .unwrap();
        assert_eq!((recovered.rx, recovered.partial), (100, false));
    }

    #[test]
    fn recreated_or_stale_interfaces_start_with_a_new_baseline() {
        let start = Instant::now();
        for (index, seconds) in [(7, 2), (1, 7)] {
            let mut history = NetworkHistory::default();
            let entries = [("utun0".into(), 1)];
            sample_interfaces(&mut history, start, entries.clone(), |_| Ok((1, 2))).unwrap();
            for sec in 1..seconds {
                let failed = sample_interfaces(
                    &mut history,
                    start + Duration::from_secs(sec),
                    entries.clone(),
                    |_| Err(io::ErrorKind::PermissionDenied.into()),
                );
                assert!(failed.is_err());
            }
            let now = start + Duration::from_secs(seconds);
            let restored = [("utun0".into(), index)];
            let first =
                sample_interfaces(&mut history, now, restored.clone(), |_| Ok((90000, 80000)))
                    .unwrap();
            assert_eq!((first.rx, first.tx), (0, 0));
            let next =
                sample_interfaces(&mut history, now + Duration::from_secs(1), restored, |_| {
                    Ok((90001, 80002))
                })
                .unwrap();
            assert_eq!((next.rx, next.tx), (1, 2));
        }
    }
}
