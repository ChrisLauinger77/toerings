//! CPU usage from native counters on Linux and macOS, sysinfo elsewhere.

use serde::Serialize;

cfg_if::cfg_if! {
    if #[cfg(any(target_os = "linux", target_os = "macos"))] {
        pub mod native;
        pub use self::native::*;
    } else if #[cfg(any(target_os = "windows", target_os = "freebsd"))] {
        pub mod sysinfo;
        pub use self::sysinfo::*;
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub enum CpuDataType {
    Avg,
    Cpu(usize),
}

#[derive(Debug, Clone, Serialize)]
pub struct CpuData {
    pub data_type: CpuDataType,
    pub cpu_usage: f64,
}

pub type CpuHarvest = Vec<CpuData>;

pub type PastCpuWork = f64;
pub type PastCpuTotal = f64;

pub type Point = (f64, f64);

#[cfg(target_os = "linux")]
pub(super) fn parse_ticks<'a>(
    values: impl Iterator<Item = &'a str>,
) -> crate::error::Result<(f64, f64)> {
    use crate::error::ToeError;
    let mut ticks = [0.0; 8];
    let mut count = 0;
    for (slot, value) in ticks.iter_mut().zip(values) {
        *slot = value.parse::<u64>()? as f64;
        count += 1;
    }
    if count < 4 {
        return Err(ToeError::QueryError("Incomplete CPU counters".into()));
    }
    // Guest time is already included in user/nice. Steal remains in the total.
    let [user, nice, system, idle, wait, irq, softirq, steal] = ticks;
    Ok((idle + wait, user + nice + system + irq + softirq + steal))
}
