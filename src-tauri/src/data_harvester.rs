//! This is the main file to house data collection functions.

use std::{
    net::IpAddr,
    time::{Duration, Instant},
};

use futures::join;

#[cfg(target_os = "linux")]
use fxhash::FxHashMap;

use serde::Serialize;
#[cfg(feature = "battery")]
use starship_battery::{Battery, Manager};

use sysinfo::System;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
use sysinfo::Components;
#[cfg(any(target_os = "windows", target_os = "freebsd"))]
use sysinfo::Networks;

#[cfg(feature = "nvidia")]
pub mod nvidia;

#[cfg(feature = "battery")]
pub mod batteries;
#[cfg(target_os = "macos")]
mod macos;
pub mod cpu;
pub mod disks;
pub mod memory;
pub mod network;
pub mod processes;
pub mod rates;
pub mod temperature;

#[derive(Clone, Debug, Serialize)]
pub struct Data {
    pub cpu: Option<cpu::CpuHarvest>,
    pub memory: Option<memory::MemHarvest>,
    pub swap: Option<memory::MemHarvest>,
    pub temperature_sensors: Option<Vec<temperature::TempHarvest>>,
    pub network: Option<network::NetworkHarvest>,
    pub list_of_processes: Option<Vec<processes::ProcessHarvest>>,
    pub disks: Option<Vec<disks::DiskHarvest>>,
    #[serde(with = "humantime_serde")]
    #[serde(default)]
    pub uptime: Duration,
    pub hostname: Option<String>,
    pub kernel_name: Option<String>,
    pub kernel_version: Option<String>,
    pub os_version: Option<String>,
    pub local_ip: Option<IpAddr>,
    #[cfg(feature = "battery")]
    pub list_of_batteries: Option<Vec<batteries::BatteryHarvest>>,
    #[cfg(feature = "zfs")]
    pub arc: Option<memory::MemHarvest>,
    #[cfg(feature = "gpu")]
    pub gpu: Option<Vec<(String, memory::MemHarvest)>>,
}

impl Default for Data {
    fn default() -> Self {
        Data {
            cpu: None,
            memory: None,
            swap: None,
            temperature_sensors: None,
            list_of_processes: None,
            disks: None,
            network: None,
            uptime: Duration::ZERO,
            hostname: None,
            kernel_name: None,
            kernel_version: None,
            os_version: None,
            local_ip: None,
            #[cfg(feature = "battery")]
            list_of_batteries: None,
            #[cfg(feature = "zfs")]
            arc: None,
            #[cfg(feature = "gpu")]
            gpu: None,
        }
    }
}

impl Data {
    pub fn cleanup(&mut self) {
        self.temperature_sensors = None;
        self.list_of_processes = None;
        self.disks = None;
        self.memory = None;
        self.swap = None;
        self.cpu = None;

        self.network = None;
        #[cfg(feature = "battery")]
        { self.list_of_batteries = None; }
        #[cfg(feature = "zfs")]
        {
            self.arc = None;
        }
        #[cfg(feature = "gpu")]
        {
            self.gpu = None;
        }
    }
}

#[derive(Debug)]
pub struct DataCollector {
    pub data: Data,
    #[cfg(not(target_os = "linux"))]
    sys: System,
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    components: Components,
    #[cfg(any(target_os = "windows", target_os = "freebsd"))]
    networks: Networks,
    previous_cpu_times: Vec<(cpu::PastCpuWork, cpu::PastCpuTotal)>,
    previous_average_cpu_time: Option<(cpu::PastCpuWork, cpu::PastCpuTotal)>,
    #[cfg(target_os = "linux")]
    pid_mapping: FxHashMap<crate::Pid, processes::PrevProcDetails>,
    #[cfg(target_os = "linux")]
    prev_idle: f64,
    #[cfg(target_os = "linux")]
    prev_non_idle: f64,
    use_current_cpu_total: bool,
    unnormalized_cpu: bool,
    last_collection_time: Instant,
    network_history: network::NetworkHistory,
    show_average_cpu: bool,
    #[cfg(feature = "battery")]
    battery_manager: Option<Manager>,
    #[cfg(feature = "battery")]
    battery_list: Option<Vec<Battery>>,
}

impl DataCollector {
    pub fn new() -> Result<Self, sysinfo::Error> {
        Ok(DataCollector {
            data: Data::default(),
            #[cfg(not(target_os = "linux"))]
            sys: System::new_with_specifics(
                sysinfo::RefreshKind::nothing()
                    .with_cpu(sysinfo::CpuRefreshKind::everything()),
            )?,
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            components: Components::new_with_refreshed_list()?,
            #[cfg(any(target_os = "windows", target_os = "freebsd"))]
            networks: Networks::new_with_refreshed_list()?,
            previous_cpu_times: vec![],
            previous_average_cpu_time: None,
            #[cfg(target_os = "linux")]
            pid_mapping: FxHashMap::default(),
            #[cfg(target_os = "linux")]
            prev_idle: 0_f64,
            #[cfg(target_os = "linux")]
            prev_non_idle: 0_f64,
            use_current_cpu_total: false,
            unnormalized_cpu: false,
            last_collection_time: Instant::now(),
            network_history: network::NetworkHistory::default(),
            show_average_cpu: false,
            #[cfg(feature = "battery")]
            battery_manager: None,
            #[cfg(feature = "battery")]
            battery_list: None,
        })
    }

    pub fn init(&mut self) {
        #[cfg(not(target_os = "linux"))]
        {
            self.sys.refresh_cpu_all();
        }

        #[cfg(feature = "battery")]
        {
            if let Ok(battery_manager) = Manager::new() {
                if let Ok(batteries) = battery_manager.batteries() {
                    let battery_list: Vec<Battery> = batteries.filter_map(Result::ok).collect();
                    if !battery_list.is_empty() {
                        self.battery_list = Some(battery_list);
                        self.battery_manager = Some(battery_manager);
                    }
                }
            }
        }

        futures::executor::block_on(self.update_data());

        std::thread::sleep(std::time::Duration::from_millis(250));

        self.data.cleanup();
    }

    pub async fn update_data(&mut self) {
        // A failed source is unavailable for this sample, never silently stale.
        self.data.cleanup();
        #[cfg(not(target_os = "linux"))]
        {
            self.sys.refresh_cpu_all();
            self.sys.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::All,
                true,
                sysinfo::ProcessRefreshKind::everything().without_user(),
            );
            #[cfg(not(target_os = "windows"))]
            self.components.refresh(true);

            #[cfg(any(target_os = "windows", target_os = "freebsd"))]
            {
                self.networks.refresh(true);
            }

            #[cfg(target_os = "freebsd")]
            {
                self.sys.refresh_memory();
            }
        }

        let current_instant = std::time::Instant::now();

        // CPU
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            if let Ok(cpu_data) = cpu::get_cpu_data_list(
                self.show_average_cpu,
                &mut self.previous_cpu_times,
                &mut self.previous_average_cpu_time,
            )
            .await
            {
                self.data.cpu = Some(cpu_data);
            }
        }
        #[cfg(any(target_os = "windows", target_os = "freebsd"))]
        {
            if let Ok(cpu_data) = cpu::get_cpu_data_list(
                &self.sys,
                self.show_average_cpu,
                &mut self.previous_cpu_times,
                &mut self.previous_average_cpu_time,
            )
            .await
            {
                self.data.cpu = Some(cpu_data);
            }
        }

        // Batteries
        #[cfg(feature = "battery")]
        {
            if let Some(battery_manager) = &self.battery_manager {
                if let Some(battery_list) = &mut self.battery_list {
                    self.data.list_of_batteries =
                        Some(batteries::refresh_batteries(battery_manager, battery_list));
                }
            }
        }

        if let Ok(mut process_list) = {
            #[cfg(target_os = "linux")]
            {
                use self::processes::CpuUsageStrategy;

                // The history contains one entry per logical CPU, excluding the average.
                let normalize_cpu = if self.unnormalized_cpu && self.data.cpu.is_some() {
                    CpuUsageStrategy::NonNormalized(self.previous_cpu_times.len() as f64)
                } else {
                    CpuUsageStrategy::Normalized
                };

                processes::get_process_data(
                    &mut self.prev_idle,
                    &mut self.prev_non_idle,
                    &mut self.pid_mapping,
                    self.use_current_cpu_total,
                    normalize_cpu,
                    current_instant,
                )
            }
            #[cfg(not(target_os = "linux"))]
            {
                processes::get_process_data(
                    &self.sys,
                    self.use_current_cpu_total,
                    self.unnormalized_cpu,
                    current_instant.duration_since(self.last_collection_time),
                )
            }
        } {
            // NB: To avoid duplicate sorts on rerenders/events, we sort the processes by PID here.
            // We also want to avoid re-sorting *again* later on if we're sorting by PID, since we already
            // did it here!
            process_list.sort_unstable_by_key(|p| p.pid);
            self.data.list_of_processes = Some(process_list);
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            if let Ok(data) = temperature::get_temperature_data(&self.components) {
                self.data.temperature_sensors = data;
            }
        }

        #[cfg(target_os = "windows")]
        {
            self.data.temperature_sensors = Some(Vec::new());
        }

        #[cfg(target_os = "linux")]
        {
            if let Ok(data) = temperature::get_temperature_data() {
                self.data.temperature_sensors = data;
            }
        }

        let network_data_fut = {
            #[cfg(any(target_os = "windows", target_os = "freebsd"))]
            {
                network::get_network_data(
                    &self.networks,
                    &mut self.network_history,
                    current_instant,
                )
            }
            #[cfg(not(any(target_os = "windows", target_os = "freebsd")))]
            {
                network::get_network_data(
                    &mut self.network_history,
                )
            }
        };
        let mem_data_fut = {
            #[cfg(not(target_os = "freebsd"))]
            {
                memory::get_mem_data()
            }
            #[cfg(target_os = "freebsd")]
            {
                memory::get_mem_data(&self.sys)
            }
        };
        let disk_data_fut = disks::get_disk_usage();

        let (net_data, mem_res, disk_res) = join!(
            network_data_fut,
            mem_data_fut,
            disk_data_fut,
        );

        if let Ok(net_data) = net_data {
            self.data.network = net_data;
        }

        if let Ok(memory) = mem_res.ram {
            self.data.memory = memory;
        }

        if let Ok(swap) = mem_res.swap {
            self.data.swap = swap;
        }

        #[cfg(feature = "zfs")]
        if let Ok(arc) = mem_res.arc {
            self.data.arc = arc;
        }

        #[cfg(feature = "gpu")]
        if let Ok(gpu) = mem_res.gpus {
            self.data.gpu = gpu;
        }

        if let Ok(disks) = disk_res {
            self.data.disks = disks;
        }

        self.data.uptime = System::uptime().map(Duration::from_secs).unwrap_or_default();
        self.data.hostname = System::host_name().ok();
        self.data.kernel_name = System::name().ok();
        self.data.kernel_version = System::kernel_version().ok();
        self.data.os_version = System::long_os_version().ok();
        self.data.local_ip = local_ip_address::local_ip().ok();

        // Update time
        self.last_collection_time = current_instant;
    }
}

#[cfg(target_os = "freebsd")]
/// Deserialize [libxo](https://www.freebsd.org/cgi/man.cgi?query=libxo&apropos=0&sektion=0&manpath=FreeBSD+13.1-RELEASE+and+Ports&arch=default&format=html) JSON data
fn deserialize_xo<T>(key: &str, data: &[u8]) -> Result<T, std::io::Error>
where
    T: serde::de::DeserializeOwned,
{
    let mut value: serde_json::Value = serde_json::from_slice(data)?;
    value
        .as_object_mut()
        .and_then(|map| map.remove(key))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "key not found"))
        .and_then(|val| serde_json::from_value(val).map_err(|err| err.into()))
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[test]
fn native_collectors_read_the_running_host() {
    futures::executor::block_on(async {
        #[cfg(not(target_os = "windows"))]
        {
            let cpus = cpu::get_cpu_data_list(true, &mut Vec::new(), &mut None)
                .await
                .unwrap();
            assert!(matches!(cpus[0].data_type, cpu::CpuDataType::Avg));
            assert!(cpus.len() > 1);
            assert!(cpus.iter().all(|cpu| (0.0..=100.0).contains(&cpu.cpu_usage)));
            let mut history = network::NetworkHistory::default();
            let first = network::get_network_data(&mut history)
                .await
                .unwrap()
                .unwrap();
            assert_eq!((first.rx, first.tx), (0, 0));
        }

        let memory = memory::get_mem_data().await;
        assert!(memory.ram.unwrap().unwrap().mem_total_in_kib > 0);
        // Windows process commit limits can prevent estimating swap.
        #[cfg(not(target_os = "windows"))]
        {
            let swap = memory.swap.unwrap().unwrap();
            assert!(swap.mem_used_in_kib <= swap.mem_total_in_kib);
        }

        let mounts = disks::get_disk_usage().await.unwrap().unwrap();
        // Containerized Linux may only expose virtual filesystems.
        #[cfg(not(target_os = "linux"))]
        assert!(mounts.iter().any(|disk| disk.total_space.is_some_and(|size| size > 0)));
        for disk in mounts {
            assert!(!disk.mount_point.is_empty());
            assert!(disk.used_space <= disk.total_space);
        }
    });
}
