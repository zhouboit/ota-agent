use serde::Serialize;
use sysinfo::{Disks, System};
use tokio::sync::watch;
use tokio::time::{interval, Duration};

#[derive(Debug, Clone, Serialize)]
pub struct SystemMetrics {
    pub cpu_usage: f64,
    pub memory_usage: f64,
    pub disk_usage: f64,
}

impl Default for SystemMetrics {
    fn default() -> Self {
        Self {
            cpu_usage: 0.0,
            memory_usage: 0.0,
            disk_usage: 0.0,
        }
    }
}

pub struct MonitorAgent {
    system: System,
    disks: Disks,
}

impl MonitorAgent {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_all();
        let disks = Disks::new_with_refreshed_list();
        Self { system, disks }
    }

    fn collect(&mut self) -> SystemMetrics {
        self.system.refresh_all();
        self.disks.refresh(true);

        let cpu_usage = self.system.global_cpu_usage() as f64;
        let memory_usage = {
            let total = self.system.total_memory() as f64;
            let used = self.system.used_memory() as f64;
            if total > 0.0 {
                (used / total) * 100.0
            } else {
                0.0
            }
        };
        let disk_usage = {
            let mut total_disk = 0u64;
            let mut available_disk = 0u64;
            for disk in self.disks.list() {
                total_disk += disk.total_space();
                available_disk += disk.available_space();
            }
            let used_disk = total_disk.saturating_sub(available_disk);
            if total_disk > 0 {
                (used_disk as f64 / total_disk as f64) * 100.0
            } else {
                0.0
            }
        };

        SystemMetrics {
            cpu_usage,
            memory_usage,
            disk_usage,
        }
    }
}

pub fn spawn_monitor() -> (watch::Sender<SystemMetrics>, watch::Receiver<SystemMetrics>) {
    let (tx, rx) = watch::channel(SystemMetrics::default());
    let tx_clone = tx.clone();

    tokio::spawn(async move {
        let mut agent = MonitorAgent::new();
        let mut ticker = interval(Duration::from_secs(5));

        tracing::info!("monitor agent started, collecting metrics every 5s");

        loop {
            ticker.tick().await;
            let metrics = agent.collect();
            tracing::trace!(?metrics, "metrics collected");

            if tx_clone.send(metrics).is_err() {
                tracing::warn!("metrics receiver dropped, stopping monitor");
                break;
            }
        }
    });

    (tx, rx)
}
