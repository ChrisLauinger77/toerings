//! Disk capacity and usage by physical mount.

use serde::Serialize;

cfg_if::cfg_if! {
    if #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))] {
        pub mod native;
        pub use self::native::*;
    } else if #[cfg(target_os = "freebsd")] {
        pub mod freebsd;
        pub use self::freebsd::*;
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DiskHarvest {
    pub name: String,
    pub mount_point: String,
    pub free_space: Option<u64>,
    pub used_space: Option<u64>,
    pub total_space: Option<u64>,
}
