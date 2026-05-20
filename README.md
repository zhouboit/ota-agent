# OTA Agent

Cross-platform OTA (Over-The-Air) upgrade and monitoring system for Windows and Ubuntu devices.

## Architecture

Cloud-managed C/S architecture with a parent service managing two child processes:

```
ota-service (systemd / Windows Service, auto-start on boot)
├── Thread 1: Core manager   — spawn, health-check, restart (with circuit breaker)
├── Thread 2: UI manager     — spawn, health-check, restart (with circuit breaker)
└── Thread 3: Update watcher — polls staging dir, atomic replace, coordinated restart
    ├── ota-core — headless daemon: gRPC, monitoring, OTA download, /metrics endpoint
    └── ota-ui   — desktop process: IPC status display (tao + wry)
```

**ota-service** has no network stack. Core downloads update packages from the cloud and writes them to a staging directory with `.flag` files. The launcher's Thread 3 watches for `.flag` files and performs atomic binary replacement + restart.

## Crates

| Crate | Description |
|---|---|
| `ota-service-lib` | Process manager (spawn/watchdog/circuit breaker) + update watcher (dir polling, flag-file protocol, atomic replace) |
| `ota-state` | State machine with atomic disk persistence (`/var/lib/ota-agent/state.json`) |
| `ota-monitor` | CPU/MEM/DISK metrics via `sysinfo`, pushed through `tokio::sync::watch` |
| `ota-http` | Hyper server on `:9527` exposing `/health` and `/metrics` (Prometheus format) |
| `ota-ipc` | Length-prefixed IPC frame protocol (Ping/Pong/BusinessData) over Unix socket |
| `ota-grpc` | Tonic gRPC client with exponential backoff reconnection |
| `ota-engine` | OTA download, SHA256 verify, stage to staging dir with .flag file |
| `ota-types` | Shared protobuf-generated types |
| `ota-service` | Launcher binary — 3-thread process manager, auto-start on boot |
| `ota-core` | Core daemon binary — gRPC, monitoring, OTA download, HTTP server |
| `ota-ui` | UI binary — IPC client, status display |

## Update Flow

1. Cloud sends upgrade command via gRPC to Core
2. Core downloads `.tar.gz`, verifies SHA256, extracts to `/var/lib/ota-agent/staging/<target>/`
3. Core writes a `.flag` file (e.g. `staging/core/ota-core.flag`)
4. **ota-service** Thread 3 detects `.flag`, stops the child process, performs atomic replacement (`mv old → .old`, `mv staging → install`), and restarts
5. On failure: rollback by renaming `.old` back

## Boot Auto-Start

Linux (systemd):
```sh
cp deploy/ota-agent.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable ota-agent
systemctl start ota-agent
```

## Anti-Brick Design

- Never overwrite OS files; only update application binaries
- Atomic file replacement: rename current to `.old`, then move new into place
- Every OTA state persisted atomically to disk (tmp + fsync + rename)
- Parent service (ota-service) has full control over child lifecycle — no mutual watchdog deadlock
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
# Service launcher (normal way — auto-starts Core and UI)
cargo run -p ota-service

# Or run individually for development
cargo run -p ota-core -- --device-id my-device --cloud-endpoint localhost:50051
cargo run -p ota-ui
```

## Protobuf

```sh
protoc --proto_path=proto --rust_out=target/proto --tonic_out=target/proto proto/ota.proto
```

Regenerated automatically via `build.rs` in `ota-grpc` and `ota-types`.
