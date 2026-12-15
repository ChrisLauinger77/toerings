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
    let mut counters = Vec::new();
    // if_nameindex returns a terminated array owned by interfaces. Query the
    // 64-bit MIB counters and only commit history after a complete enumeration.
    unsafe {
        while (*entry).if_index != 0 {
            let name = CStr::from_ptr((*entry).if_name)
                .to_string_lossy()
                .into_owned();
            let data: libc::ifmibdata = query([
                libc::CTL_NET,
                libc::PF_LINK,
                libc::NETLINK_GENERIC,
                libc::IFMIB_IFDATA,
                (*entry).if_index as i32,
                libc::IFDATA_GENERAL,
            ])?;
            counters.push((name, data.ifmd_data.ifi_ibytes, data.ifmd_data.ifi_obytes));
            entry = entry.add(1);
        }
    }
    Ok(counters)
}
