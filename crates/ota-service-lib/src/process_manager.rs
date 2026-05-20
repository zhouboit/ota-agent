use std::path::PathBuf;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::time;
use tracing;

const MAX_RESTART_COUNT: u32 = 5;
const CIRCUIT_BREAKER_WINDOW: Duration = Duration::from_secs(600);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub enum ControlCommand {
    Restart,
    Stop,
}

pub struct ProcessManager {
    name: String,
    binary: PathBuf,
    args: Vec<String>,
    child: Option<Child>,
    restart_count: u32,
    last_restart: Option<time::Instant>,
    restart_delay: Duration,
}

impl ProcessManager {
    pub fn new(name: impl Into<String>, binary: PathBuf, args: Vec<String>) -> Self {
        Self {
            name: name.into(),
            binary,
            args,
            child: None,
            restart_count: 0,
            last_restart: None,
            restart_delay: Duration::from_secs(1),
        }
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
    }

    fn should_restart(&mut self) -> bool {
        if let Some(last) = self.last_restart {
            if last.elapsed() > CIRCUIT_BREAKER_WINDOW {
                self.restart_count = 0;
            }
        }

        if self.restart_count >= MAX_RESTART_COUNT {
            tracing::error!(
                name = %self.name,
                count = self.restart_count,
                "circuit breaker: too many restarts within 10 minutes, giving up"
            );
            return false;
        }

        true
    }

    async fn spawn_process(&mut self) -> Result<(), std::io::Error> {
        tracing::info!(name = %self.name, binary = %self.binary.display(), "spawning process");
        let child = Command::new(&self.binary)
            .args(&self.args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;

        tracing::info!(name = %self.name, pid = child.id(), "process started");
        self.child = Some(child);
        self.restart_count += 1;
        self.last_restart = Some(time::Instant::now());
        Ok(())
    }

    async fn kill_process(&mut self) {
        if let Some(ref mut child) = self.child {
            let pid = child.id().unwrap_or(0);
            tracing::info!(name = %self.name, pid, "sending SIGTERM");

            #[cfg(unix)]
            if pid > 0 {
                use nix::sys::signal;
                use nix::unistd::Pid;
                if let Err(e) = signal::kill(Pid::from_raw(pid as i32), signal::Signal::SIGTERM) {
                    tracing::warn!(name = %self.name, error = %e, "SIGTERM failed, trying SIGKILL");
                    let _ = signal::kill(Pid::from_raw(pid as i32), signal::Signal::SIGKILL);
                }
            }

            match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
                Ok(Ok(status)) => {
                    tracing::info!(name = %self.name, status = %status, "process exited");
                }
                Ok(Err(e)) => {
                    tracing::error!(name = %self.name, error = %e, "wait error");
                }
                Err(_) => {
                    tracing::warn!(name = %self.name, "process did not exit in 5s, force killing");
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
            }
        }
        self.child = None;
    }

    pub async fn run(&mut self, mut control_rx: mpsc::Receiver<ControlCommand>) {
        if let Err(e) = self.spawn_process().await {
            tracing::error!(name = %self.name, error = %e, "failed to spawn on first attempt");
        }

        loop {
            tokio::select! {
                cmd = control_rx.recv() => {
                    match cmd {
                        Some(ControlCommand::Restart) => {
                            tracing::info!(name = %self.name, "restart requested");
                            self.kill_process().await;
                            self.restart_delay = Duration::from_secs(1);
                            self.restart_count = 0;
                            if let Err(e) = self.spawn_process().await {
                                tracing::error!(name = %self.name, error = %e, "failed to restart");
                            }
                        }
                        Some(ControlCommand::Stop) => {
                            tracing::info!(name = %self.name, "stop requested");
                            self.kill_process().await;
                            break;
                        }
                        None => {
                            tracing::info!(name = %self.name, "control channel closed");
                            self.kill_process().await;
                            break;
                        }
                    }
                }

                _ = tokio::time::sleep(HEALTH_POLL_INTERVAL) => {
                    let exited = if let Some(ref mut child) = self.child {
                        child.try_wait().ok().flatten().is_some()
                    } else {
                        true
                    };

                    if exited {
                        if self.child.is_some() {
                            tracing::warn!(name = %self.name, "process exited unexpectedly");
                        }
                        self.child = None;

                        if !self.should_restart() {
                            time::sleep(Duration::from_secs(30)).await;
                            continue;
                        }

                        tracing::info!(
                            name = %self.name,
                            delay_ms = self.restart_delay.as_millis(),
                            "restarting..."
                        );
                        time::sleep(self.restart_delay).await;
                        self.restart_delay = (self.restart_delay * 2).min(Duration::from_secs(60));

                        if let Err(e) = self.spawn_process().await {
                            tracing::error!(name = %self.name, error = %e, "failed to restart");
                        } else {
                            self.restart_delay = Duration::from_secs(1);
                        }
                    }
                }
            }
        }

        tracing::info!(name = %self.name, "process manager stopped");
    }
}
