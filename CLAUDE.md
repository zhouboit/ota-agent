# OTA Agent

## Project Overview
Cross-platform OTA terminal agent in Rust. Two-process architecture (Core + UI) with mutual watchdog, gRPC cloud communication, and anti-brick self-update.

## Build & Test
- `cargo build --workspace` — build all crates and binaries
- `cargo test --workspace` — run all tests
- `cargo check --workspace` — fast type-check
- Requires `protoc` (protobuf compiler) installed for `ota-grpc` and `ota-types`

## Key Conventions
- Async runtime: `tokio` with `rt-multi-thread`
- HTTP: `hyper` only — never use axum/actix/rocket
- gRPC: `tonic` + `prost`
- Monitoring: `sysinfo` with `tokio::sync::watch` channel
- IPC: Unix Domain Socket (Linux) / Named Pipe (Windows), length-prefixed frames
- State persistence: atomic write (tmp file + fsync + rename) to `/var/lib/ota-agent/state.json`
- Anti-brick: always rename old binary to `.old` before replacing; never overwrite OS files
- Self-update: separate Updater process breaks mutual watchdog cycle

## Architecture
- `crates/` — library crates (state, monitor, http, ipc, grpc, engine, types, updater)
- `bins/` — binary crates (ota-core, ota-ui)
- `proto/ota.proto` — protobuf service definitions
- Core spawns UI and watches it; UI connects to Core via IPC and watches Core back

## Platform Support
- Primary: Linux (Ubuntu), Windows
- Use `#[cfg(target_os = "linux")]` and `#[cfg(target_os = "windows")]` for platform-specific code
- Service management: `systemctl` on Linux, Windows Service Control Manager on Windows
