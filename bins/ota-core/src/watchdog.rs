use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::time;
use tracing;

const MAX_RESTART_COUNT: u32 = 5;
const CIRCUIT_BREAKER_WINDOW: Duration = Duration::from_secs(600); // 10 minutes

pub struct UiWatchdog {
    child: Option<Child>,
    restart_count: u32,
    last_restart: Option<time::Instant>,
}

impl UiWatchdog {
    pub fn new() -> Self {
        Self {
            child: None,
            restart_count: 0,
            last_restart: None,
        }
    }

    fn should_restart(&mut self) -> bool {
        // Reset counter if outside the circuit breaker window
        if let Some(last) = self.last_restart {
            if last.elapsed() > CIRCUIT_BREAKER_WINDOW {
                self.restart_count = 0;
            }
        }

        if self.restart_count >= MAX_RESTART_COUNT {
            tracing::error!(
                count = self.restart_count,
                "circuit breaker triggered: too many UI restarts within 10 minutes"
            );
            return false;
        }

        true
    }

    async fn spawn_ui(&mut self) -> Result<(), std::io::Error> {
        let child = Command::new("ota-ui").spawn()?;
        tracing::info!(pid = child.id(), "UI process spawned");
        self.child = Some(child);
        self.restart_count += 1;
        self.last_restart = Some(time::Instant::now());
        Ok(())
    }

    #[allow(dead_code)]
    pub async fn kill_ui(&mut self) {
        if let Some(ref mut child) = self.child {
            match child.kill().await {
                Ok(()) => tracing::info!("UI process killed"),
                Err(e) => tracing::error!(error = %e, "failed to kill UI process"),
            }
        }
        self.child = None;
    }

    pub async fn run(&mut self) {
        let mut reconnect_delay = Duration::from_secs(1);

        // Initial spawn
        if let Err(e) = self.spawn_ui().await {
            tracing::error!(error = %e, "failed to spawn UI");
        }

        loop {
            // Wait for UI to exit
            let exited = if let Some(ref mut child) = self.child {
                child.try_wait().ok().flatten().is_some()
            } else {
                true
            };

            if exited {
                tracing::warn!("UI process exited");
                self.child = None;

                if !self.should_restart() {
                    tracing::error!("UI watchdog circuit breaker active, not restarting");
                    // Wait indefinitely; could also exit
                    time::sleep(Duration::from_secs(60)).await;
                    continue;
                }

                tracing::info!(
                    delay_ms = reconnect_delay.as_millis(),
                    "restarting UI..."
                );
                time::sleep(reconnect_delay).await;
                reconnect_delay = (reconnect_delay * 2).min(Duration::from_secs(60));

                if let Err(e) = self.spawn_ui().await {
                    tracing::error!(error = %e, "failed to restart UI");
                } else {
                    reconnect_delay = Duration::from_secs(1);
                }
            } else {
                time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}
