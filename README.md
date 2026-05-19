# OTA Agent

Cross-platform OTA (Over-The-Air) upgrade and monitoring system for Windows and Ubuntu devices.

## Architecture

Cloud-managed C/S architecture with two mutually-watchdogged processes:

- **Agent Core** — headless daemon handling gRPC communication, system monitoring, OTA engine, and `/metrics` endpoint
- **Agent UI** — desktop process (tao + wry) displaying status and watching Core health

Communication between Core and UI uses Unix Domain Socket (Linux) / Named Pipe (Windows) with a Ping/Pong heartbeat protocol.

## Crates

| Crate | Description |
|---|---|
| `ota-state` | State machine with atomic disk persistence (`/var/lib/ota-agent/state.json`) |
| `ota-monitor` | CPU/MEM/DISK metrics via `sysinfo`, pushed through `tokio::sync::watch` |
| `ota-http` | Hyper server on `:9527` exposing `/health` and `/metrics` (Prometheus format) |
| `ota-ipc` | Length-prefixed IPC frame protocol (Ping/Pong/BusinessData) over Unix socket |
| `ota-grpc` | Tonic gRPC client with exponential backoff reconnection |
| `ota-engine` | OTA download, SHA256 verify, atomic install, self-update orchestration |
| `ota-updater` | Standalone updater binary — breaks mutual watchdog cycle during self-update |
| `ota-types` | Shared protobuf-generated types |
| `ota-core` | Core daemon binary — wires all crates together |
| `ota-ui` | UI binary — IPC client + Core watchdog |

## Anti-Brick Design

- Never overwrite OS files; only update application binaries
- Atomic file replacement: rename current to `.old`, then move new into place
- Every OTA state persisted atomically to disk (tmp + fsync + rename)
- Self-update uses a separate Updater process to break the mutual watchdog cycle
- Boot recovery: Core reads persisted state on startup and decides continue/rollback

## Build

Requires Rust 1.95+, `protoc` compiler.

```sh
cargo build --workspace
```

## Test

```sh
cargo test --workspace
```

## Run

```sh
# Core daemon
cargo run -p ota-core -- --device-id my-device --cloud-endpoint localhost:50051

# UI (Core spawns this automatically, or run manually)
cargo run -p ota-ui
```

## Protobuf

```sh
protoc --proto_path=proto --rust_out=target/proto --tonic_out=target/proto proto/ota.proto
```

Regenerated automatically via `build.rs` in `ota-grpc` and `ota-types`.
