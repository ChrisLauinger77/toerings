use super::{NetworkHarvest, NetworkHistory};

pub async fn get_network_data(
    history: &mut NetworkHistory,
) -> crate::error::Result<Option<NetworkHarvest>> {
    #[cfg(target_os = "linux")]
    let counters = procfs::net::dev_status()?
        .into_iter()
        .map(|(name, stats)| (name, stats.recv_bytes, stats.sent_bytes));
    #[cfg(target_os = "macos")]
    let counters = read_interfaces()?;
    Ok(Some(history.sample(counters, std::time::Instant::now())))
}

#[cfg(target_os = "macos")]
fn read_interfaces() -> std::io::Result<Vec<(String, u64, u64)>> {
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
    Ok(interface_counters(entries, |index| {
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
    }))
}

#[cfg(any(target_os = "macos", test))]
fn interface_counters(
    entries: impl IntoIterator<Item = (String, u32)>,
    mut read: impl FnMut(u32) -> std::io::Result<(u64, u64)>,
) -> Vec<(String, u64, u64)> {
    // A VPN or bridge can disappear between enumeration and its individual query.
    entries
        .into_iter()
        .filter_map(|(name, index)| {
            let (rx, tx) = read(index).ok()?;
            Some((name, rx, tx))
        })
        .collect()
}

#[test]
fn failed_interface_does_not_hide_other_counters() {
    let entries = [("en0".into(), 1), ("utun0".into(), 2), ("en1".into(), 3)];
    for code in [libc::ENOENT, libc::ENXIO, libc::EACCES] {
        let counters = interface_counters(entries.clone(), |index| match index {
            2 => Err(std::io::Error::from_raw_os_error(code)),
            _ => Ok((u64::from(index), 1 << 40)),
        });
        assert_eq!(
            counters,
            [("en0".into(), 1, 1 << 40), ("en1".into(), 3, 1 << 40)]
        );
    }
}
