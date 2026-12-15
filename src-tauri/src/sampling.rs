//! One worker owns all mutable collector state. IPC only reads published snapshots.
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::data_harvester::{Data, DataCollector};

#[derive(Serialize)]
pub struct Snapshot {
    #[serde(flatten)]
    pub data: Data,
    pub sequence: u64,
    /// Time since the last successful sample, or startup before the first sample.
    pub age_ms: u64,
    pub failed: bool,
}

struct Published {
    data: Data,
    sequence: u64,
    published_at: Option<Instant>,
    failed: bool,
}

pub struct Sampler {
    started_at: Instant,
    published: Arc<Mutex<Published>>,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
}

impl Sampler {
    pub fn start() -> std::io::Result<Self> {
        Self::spawn(Duration::from_secs(1), || {
            // Construction and the initial baseline can perform blocking OS calls too.
            let mut collector = DataCollector::new().map_err(std::io::Error::other)?;
            collector.init();
            Ok(move || {
                futures::executor::block_on(collector.update_data());
                collector.data.clone()
            })
        })
    }

    fn spawn<F, S>(interval: Duration, factory: F) -> std::io::Result<Self>
    where
        F: Fn() -> std::io::Result<S> + Send + 'static,
        S: FnMut() -> Data,
    {
        let started_at = Instant::now();
        let published = Arc::new(Mutex::new(Published {
            data: Data::default(),
            sequence: 0,
            published_at: None,
            failed: false,
        }));
        let shared = Arc::clone(&published);
        let (stop, stopped) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("toerings-sampler".into())
            .spawn(move || {
                let mut sample = None;
                loop {
                    if stopped.try_recv().is_ok() {
                        break;
                    }
                    let started = Instant::now();
                    let result = catch_unwind(AssertUnwindSafe(|| -> std::io::Result<Data> {
                        let mut next = match sample.take() {
                            Some(sample) => sample,
                            None => factory()?,
                        };
                        let data = next();
                        sample = Some(next);
                        Ok(data)
                    }));
                    if !matches!(&result, Ok(Ok(_))) {
                        // Drop collector resources outside the snapshot lock.
                        sample = None;
                    }
                    {
                        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                        match result {
                            Ok(Ok(data)) => {
                                state.data = data;
                                state.sequence += 1;
                                state.published_at = Some(Instant::now());
                                state.failed = false;
                            }
                            Ok(Err(_)) | Err(_) => {
                                // The next tick recreates the collector and its baselines.
                                state.failed = true;
                            }
                        }
                    }
                    let delay = interval.saturating_sub(started.elapsed());
                    if !matches!(stopped.recv_timeout(delay), Err(mpsc::RecvTimeoutError::Timeout)) {
                        break;
                    }
                }
            })?;
        Ok(Self { started_at, published, stop, worker: Some(worker) })
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.published.lock().unwrap_or_else(|e| e.into_inner());
        Snapshot {
            data: state.data.clone(),
            sequence: state.sequence,
            age_ms: state.published_at.unwrap_or(self.started_at).elapsed().as_millis() as u64,
            failed: state.failed,
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        // An OS read cannot safely be cancelled. Never block application exit on it;
        // the worker owns its resources and exits after the outstanding sample returns.
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_serializes_displayed_values_and_freshness_without_unused_telemetry() {
        use crate::data_harvester::{
            cpu::{CpuData, CpuDataType},
            memory::MemHarvest,
            network::NetworkHarvest,
            processes::ProcessHarvest,
        };
        let snapshot = Snapshot {
            data: Data {
                cpu: Some(vec![CpuData { data_type: CpuDataType::Cpu(0), cpu_usage: 25.0 }]),
                memory: Some(MemHarvest {
                    mem_total_in_kib: 1024, mem_used_in_kib: 512, use_percent: Some(50.0),
                }),
                network: Some(NetworkHarvest { rx: 1000, tx: 2000, partial: false }),
                list_of_processes: Some(vec![ProcessHarvest {
                    pid: 42,
                    name: "worker".into(),
                    command: "/usr/bin/worker --flag".into(),
                    cpu_usage_percent: 12.5,
                    mem_usage_bytes: 4096,
                    read_bytes_per_sec: 100,
                    write_bytes_per_sec: 200,
                    process_state: ("Running".into(), 'R'),
                }]),
                uptime: Duration::from_secs(3600),
                ..Data::default()
            },
            sequence: 7,
            age_ms: 1250,
            failed: false,
        };
        let json = serde_json::to_value(snapshot).unwrap();
        assert_eq!(json["sequence"], 7);
        assert_eq!(json["age_ms"], 1250);
        assert_eq!(json["failed"], false);
        assert_eq!(json["uptime"], "1h");
        assert_eq!(json["cpu"][0]["cpu_usage"], 25.0);
        assert_eq!(json["memory"]["mem_used_in_kib"], 512);
        assert_eq!(json["network"], serde_json::json!({"rx": 1000, "tx": 2000}));
        assert_eq!(json["list_of_processes"][0], serde_json::json!({
            "pid": 42,
            "name": "worker",
            "command": "/usr/bin/worker --flag",
            "cpu_usage_percent": 12.5,
            "mem_usage_bytes": 4096,
            "read_bytes_per_sec": 100,
            "write_bytes_per_sec": 200,
            "process_state": ["Running", "R"],
        }));
        for field in ["last_collection_time", "load_avg", "io"] {
            assert!(json.get(field).is_none(), "unexpected transport field: {field}");
        }
    }

    #[test]
    fn blocked_initialization_and_first_sample_keep_startup_age_until_publication() {
        let (entered, entry) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let blocked = Arc::new(Mutex::new(blocked));
        let mut sampler = Sampler::spawn(Duration::from_secs(60), move || {
            entered.send("init").unwrap();
            blocked.lock().unwrap().recv().unwrap();
            let entered = entered.clone();
            let blocked = Arc::clone(&blocked);
            Ok(move || {
                entered.send("sample").unwrap();
                blocked.lock().unwrap().recv().unwrap();
                Data::default()
            })
        }).unwrap();
        assert_eq!(entry.recv_timeout(Duration::from_secs(2)).unwrap(), "init");
        // Advance startup age without sleeping through the UI's stale threshold.
        sampler.started_at = Instant::now() - Duration::from_secs(6);
        let snapshot = sampler.snapshot();
        assert_eq!(snapshot.sequence, 0);
        assert!(snapshot.age_ms >= 6000);
        assert!(!snapshot.failed);

        release.send(()).unwrap();
        assert_eq!(entry.recv_timeout(Duration::from_secs(2)).unwrap(), "sample");
        let snapshot = sampler.snapshot();
        assert_eq!(snapshot.sequence, 0);
        assert!(snapshot.age_ms >= 6000);
        assert!(!snapshot.failed);

        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while sampler.snapshot().sequence == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        let snapshot = sampler.snapshot();
        assert_eq!(snapshot.sequence, 1);
        assert!(snapshot.age_ms < 6000);
        assert!(!snapshot.failed);
    }

    #[test]
    fn reads_and_shutdown_do_not_wait_for_a_blocked_collector() {
        let (entered, entry) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let blocked = Arc::new(Mutex::new(blocked));
        let sampler = Sampler::spawn(Duration::from_millis(1), move || {
            let entered = entered.clone();
            let blocked = Arc::clone(&blocked);
            Ok(move || {
                entered.send(()).unwrap();
                blocked.lock().unwrap().recv().unwrap();
                Data::default()
            })
        }).unwrap();
        entry.recv_timeout(Duration::from_secs(2)).unwrap();
        let (finished, completion) = mpsc::channel();
        thread::spawn(move || {
            let sequence = sampler.snapshot().sequence;
            drop(sampler);
            let _ = finished.send(sequence);
        });
        let result = completion.recv_timeout(Duration::from_secs(2));
        // Release even on a regression, so the test cannot leave a blocked worker.
        release.send(()).unwrap();
        assert_eq!(result.unwrap(), 0);
    }

    #[test]
    fn initialization_error_is_reported_and_retried() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&attempts);
        let (entered, retrying) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let blocked = Arc::new(Mutex::new(blocked));
        let sampler = Sampler::spawn(Duration::from_millis(2), move || {
            if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(std::io::Error::other("simulated initialization failure"));
            }
            entered.send(()).unwrap();
            blocked.lock().unwrap().recv().unwrap();
            Ok(|| Data { hostname: Some("ready".into()), ..Data::default() })
        }).unwrap();
        retrying.recv_timeout(Duration::from_secs(2)).unwrap();
        let failed = sampler.snapshot();
        // Release the retry before asserting, so a regression cannot block the worker.
        release.send(()).unwrap();
        assert!(failed.failed);
        assert_eq!(failed.sequence, 0);
        assert!(failed.data.hostname.is_none());

        let deadline = Instant::now() + Duration::from_secs(2);
        while sampler.snapshot().sequence == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        let recovered = sampler.snapshot();
        assert!(recovered.sequence > 0);
        assert!(!recovered.failed);
        assert_eq!(recovered.data.hostname.as_deref(), Some("ready"));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn panic_recreates_collector_and_publishes_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&attempts);
        let sampler = Sampler::spawn(Duration::from_millis(2), move || {
            let attempt = counter.fetch_add(1, Ordering::SeqCst);
            Ok(move || {
                assert_ne!(attempt, 0, "simulated collector failure");
                Data::default()
            })
        }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while sampler.snapshot().sequence == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(sampler.snapshot().sequence > 0);
        assert!(!sampler.snapshot().failed);
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }
}
