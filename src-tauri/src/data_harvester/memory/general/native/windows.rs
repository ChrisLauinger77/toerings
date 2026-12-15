use super::Reading;
use std::io;

#[cfg(target_os = "windows")]
pub(super) fn read() -> (Reading, Reading) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // A single snapshot keeps available RAM and commit headroom consistent.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        let err = io::Error::last_os_error();
        return (Err(err.kind().into()), Err(err));
    }
    readings(
        status.ullTotalPhys,
        status.ullAvailPhys,
        status.ullTotalPageFile,
        status.ullAvailPageFile,
    )
}

fn readings(total: u64, available: u64, limit: u64, headroom: u64) -> (Reading, Reading) {
    let ram = (total / 1024)
        .checked_sub(available / 1024)
        .map(|used| (total / 1024, used))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Inconsistent memory counters"));
    // A disabled pagefile can leave the commit limit below physical RAM.
    // Under heavy commit pressure the remaining headroom can also fall below available RAM.
    let capacity = limit.saturating_sub(total);
    let free = headroom.saturating_sub(available);
    (
        ram,
        Ok((capacity / 1024, capacity.saturating_sub(free) / 1024)),
    )
}

#[test]
fn estimates_commit_beyond_physical_memory_without_wrapping() {
    let (ram, swap) = readings(16384, 4096, 24576, 10240);
    assert_eq!(ram.unwrap(), (16, 12));
    assert_eq!(swap.unwrap(), (8, 2));
}

#[test]
fn disabled_pagefile_and_exhausted_commit_headroom_are_valid_samples() {
    for limit in [12288, 16384] {
        assert_eq!(readings(16384, 4096, limit, 5120).1.unwrap(), (0, 0));
    }
    let (ram, swap) = readings(16384, 4096, 24576, 3072);
    assert_eq!(ram.unwrap(), (16, 12));
    assert_eq!(swap.unwrap(), (8, 8));
    assert_eq!(readings(16384, 4096, 24576, 16384).1.unwrap(), (8, 0));
}
