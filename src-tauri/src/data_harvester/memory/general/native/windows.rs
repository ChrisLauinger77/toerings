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
    let difference = |a: u64, b| {
        a.checked_sub(b).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Inconsistent memory counters")
        })
    };
    let ram = difference(total / 1024, available / 1024).map(|used| (total / 1024, used));
    // Preserve the existing estimate based on commit headroom beyond RAM.
    let swap = difference(limit, total).and_then(|capacity| {
        let free = difference(headroom, available)?;
        Ok((capacity / 1024, capacity.saturating_sub(free) / 1024))
    });
    (ram, swap)
}

#[test]
fn estimates_commit_beyond_physical_memory_without_wrapping() {
    let (ram, swap) = readings(16384, 4096, 24576, 10240);
    assert_eq!(ram.unwrap(), (16, 12));
    assert_eq!(swap.unwrap(), (8, 2));
    assert_eq!(readings(16384, 4096, 16384, 5120).1.unwrap(), (0, 0));
    let (ram, swap) = readings(16384, 4096, 24576, 3072);
    assert!(ram.is_ok() && swap.is_err());
    assert!(readings(16384, 4096, 12288, 5120).1.is_err());
}
