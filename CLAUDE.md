# OTA Agent

## Project Overview
Cross-platform OTA terminal agent in Rust. Parent service (`ota-service`) manages Core and UI child processes with 3 threads. Core downloads updates from cloud; launcher performs atomic replacement.

## Build & Test
- `cargo build --workspace` — build all crates and binaries
- `cargo test --workspace` — run all tests
- `cargo check --workspace` — fast type-check
- Requires `protoc` (protobuf compiler) for `ota-grpc` and `ota-types`

## Architecture
- `ota-service` — 3-thread launcher (systemd/Windows Service, auto-start on boot)
  - Thread 1: Core process manager (spawn, watchdog, circuit breaker)
  - Thread 2: UI process manager (spawn, watchdog, circuit breaker)
  - Thread 3: Update watcher (poll staging dir for .flag files, atomic replace)
- `ota-core` — headless daemon: gRPC cloud, monitoring, OTA download, HTTP /metrics
- `ota-ui` — desktop process: IPC display only, no process management
- Core downloads to staging dir + writes .flag → launcher detects + replaces + restarts

## Update Protocol
1. Core downloads `.tar.gz` → verifies SHA256 → extracts to `staging/<target>/`
2. Core writes `staging/<target>/<binary>.flag` (empty file = ready to install)
3. Launcher Thread 3 sees `.flag`: stop child → `mv old .old` → `mv staging install` → remove flag → restart child
4. On failure: rollback `mv .old back`

## Key Conventions
- Async runtime: `tokio` with `rt-multi-thread`
- HTTP: `hyper` only — never use axum/actix/rocket
- gRPC: `tonic` + `prost`
- Monitoring: `sysinfo` with `tokio::sync::watch` channel
- IPC: Unix Domain Socket (Linux) / Named Pipe (Windows), length-prefixed frames
- State persistence: atomic write (tmp file + fsync + rename) to `/var/lib/ota-agent/state.json`
- Anti-brick: always rename old binary to `.old` before replacing; never overwrite OS files
- ota-service has NO network — all downloads happen in ota-core

## Platform Support
- Primary: Linux (Ubuntu), Windows
- Use `#[cfg(target_os = "linux")]` and `#[cfg(target_os = "windows")]` for platform-specific code
- Service management: `systemctl` on Linux, Windows Service Control Manager on Windows
