# PRD: 跨平台 OTA 终端软件与管理端系统
## 1. 项目概述
设计并实现一套面向 Windows 和 Ubuntu 设备的 OTA（Over-The-Air）升级与监控系统。系统包含云端管理服务和设备终端软件。终端软件需提供 OTA Master 功能、系统资源监控指标暴露，并支持带 GUI 的自更新及系统其它应用更新。系统需具备极强的鲁棒性，确保在任何断电、进程崩溃场景下设备不变砖、不失联。
## 2. 核心架构设计
### 2.1 整体架构
采用 **云端管控 + 边缘终端** 的 C/S 架构。
- **通信协议**：设备端与云端采用 **gRPC** (HTTP/2 + Protobuf) 进行长连接通信，拒绝 MQTT。
- **监控暴露**：设备端采用 **Hyper** (底层 HTTP 库，不依赖 Axum/Actix) 暴露 Prometheus 格式指标。
- **开发语言**：终端软件使用 **Rust**。
### 2.2 终端进程隔离架构（关键）
终端 Agent 拆分为两个独立进程，**互为 Watchdog（看门狗）**，避免单点崩溃导致设备失联或 UI 闪退：
1. **Agent Core**：无 GUI 的后台守护进程。负责 gRPC 通信、监控采集、OTA 核心逻辑（下载、校验、调度执行）。
2. **Agent UI**：基于 `tao` + `wry` 的桌面进程。负责状态展示、用户交互。
- **启动顺序**：系统 (systemd/Windows Service) 拉起 Core -> Core 派生并拉起 UI。
- **通信机制**：Core 与 UI 通过 **Unix Domain Socket (Linux) / Named Pipe (Windows)** 进行双向 IPC。
## 3. 终端模块详细设计
### 3.1 Agent Core 模块
1. **gRPC Comm Module**：维持与云端的双向流，处理指令下发与状态/指标上报。
2. **Monitor Agent**：使用 `sysinfo` 每 5 秒采集 CPU/MEM/DISK 指标，通过 `tokio::sync::watch` 通道传递给 Hyper Server 和 gRPC 模块。
3. **Hyper HTTP Server**：监听 `0.0.0.0:9527`，仅暴露 `/metrics` (Prometheus 格式) 和 `/health`。必须基于 `hyper` 底层库实现，禁止引入其他 Web 框架。
4. **OTA Engine**：处理自更新和应用更新逻辑。
5. **Watchdog Module**：守护 UI 进程，若 UI 进程崩溃或心跳超时（6秒），负责将其重新拉起（带指数退避和熔断机制）。
### 3.2 Agent UI 模块
1. **GUI Engine**：基于 `tao` + `wry` 实现系统托盘或桌面窗口。
2. **IPC Client**：与 Core 建立 Socket 连接，展示 Core 推送的状态。
3. **Watchdog Module**：守护 Core 进程，若 Core 心跳超时，UI 负责通过系统命令（如 `systemctl restart ota-core`）将其拉起。
### 3.3 IPC 心跳协议
- Core 与 UI 每 2 秒互发 `Ping`/`Pong` 帧结构。
- 若连续 6 秒未收到对方心跳，触发重启对方的逻辑。
## 4. 防砖与自更新设计（极高优）
### 4.1 核心原则
- **绝不碰触 OS 核心文件**：只更新自身应用和系统其它应用，不更新操作系统。
- **永不原地覆盖**：替换二进制文件时，必须先将旧文件重命名为 `.old`，再将新文件 `rename` 过去。
- **状态机持久化**：OTA 的每一步状态必须以原子操作写入磁盘 (`/var/lib/ota-agent/state.json`)，断电重启后根据状态裁决。
### 4.2 自更新防死锁流程（引导式更新）
因 Core 与 UI 互为 Watchdog，自更新时必须打破循环，引入独立的 **Updater 进程**：
1. Core 下载新版本包（包含新的 core 和 ui），校验 SHA256。
2. Core 通知 UI "EnteringMaintenance"，UI 停止 Watchdog 计时器并显示升级中。
3. Core 解压新版本至暂存区，保存状态为 `SelfUpgrading_Executing`。
4. Core 启动暂存区中的独立 `updater.bin`，传入自身 PID 和 UI 的 PID。
5. Core 主动退出。
6. **Updater 接管**：等待 Core PID 退出，向 UI PID 发送 SIGTERM 强制退出。（**此时双 Watchdog 均失效，避免死锁**）。
7. Updater 原子替换文件：`mv current/core.bin current/core.bin.old` -> `mv staging/core.bin current/core.bin`。
8. Updater 启动新 Core，然后 Updater 退出。
9. 新 Core 启动，自检成功后，派生启动新 UI，双 Watchdog 恢复。
10. **终极救援**：如果新 Core 启动崩溃，systemd 检测到多次重启失败，执行 `ExecStartPre=/opt/ota/rescue.sh`，将 `.old` 文件覆盖回来，回滚到旧版本。
### 4.3 应用更新断电恢复
- 若在下载/安装应用时断电，重启后 Core 读取状态，校验目标应用的完整性，损坏则重试下载，完好则重启目标应用。
## 5. 接口定义 (Protobuf)
```text
syntax = "proto3";
package ota.v1;
message DeviceInfo {
  string device_id = 1;
  string os_type = 2;       // Windows / Ubuntu
  string current_version = 3;
}
message UpgradeCommand {
  string task_id = 1;
  string target_version = 2;
  string download_url = 3;
  string sha256 = 4;
  string install_args = 5;
  bool is_self_upgrade = 6; // 标识是否为Agent自更新
}
message UpgradeProgress {
  string task_id = 1;
  enum State {
    DOWNLOADING = 0;
    DOWNLOAD_FAILED = 1;
    VERIFYING = 2;
    INSTALLING = 3;
    INSTALL_FAILED = 4;
    SUCCESS = 5;
    ROLLED_BACK = 6;
  }
  State state = 2;
  int32 progress_percent = 3;
  string error_message = 4;
}
message SystemMetrics {
  double cpu_usage_percent = 1;
  double memory_usage_percent = 2;
  double disk_usage_percent = 3;
}
// 双向流通信
service DeviceStreamService {
  rpc ConnectDevice(stream DeviceUpstream) returns (stream DeviceDownstream);
}
message DeviceUpstream {
  oneof payload {
    DeviceInfo info = 1;
    UpgradeProgress progress = 2;
    SystemMetrics metrics = 3;
  }
}
message DeviceDownstream {
  oneof payload {
    UpgradeCommand upgrade_cmd = 1;
  }
}
```
## 6. 技术栈与依赖限制
### 6.1 必须使用
- 语言：Rust
- 异步运行时：`tokio` (features = ["rt-multi-thread", "macros", "sync", "time", "fs", "process"])
- gRPC：`tonic`, `prost`
- HTTP Server：`hyper` (features = ["server", "http1"]), `http-body-util`
- 监控采集：`sysinfo`
- GUI：`tao`, `wry`
- 序列化：`serde`, `serde_json`
### 6.2 严禁使用
- 严禁使用 Axum, Actix-web, Rocket 等高级 Web 框架来替代 Hyper 实现 HTTP 监控端口。
- 严禁引入 MQTT 相关库。
## 7. 给 Claude Code 的实现指令
请按照以下顺序分模块实现本项目：
**Step 1: 基础设施与状态机**
1. 实现 `OtaState` 状态机及原子化磁盘读写逻辑（`save_state`, `load_state`）。
2. 使用 `hyper` 实现 `/metrics` 和 `/health` 端口暴露，数据源对接 `tokio::sync::watch`。
3. 使用 `sysinfo` 实现指标采集模块，定时推送数据到 `watch` 通道。
**Step 2: gRPC 通信与核心框架**
1. 根据上述 Protobuf 生成 Rust 代码。
2. 实现 gRPC Client 连接逻辑（含断线指数退避重连）。
3. 搭建 Agent Core 的 tokio 异步主框架，整合监控、Hyper Server 和 gRPC 通信。
**Step 3: 互为 Watchdog 与 IPC**
1. 设计并实现基于 Unix Socket / Named Pipe 的 IPC 帧解析（Ping/Pong/BusinessData）。
2. 实现 Core 进程管理 UI 进程的逻辑（启动、心跳检测、崩溃重启带熔断）。
3. 实现 UI 进程监控 Core 进程的逻辑。
**Step 4: OTA 引擎与防砖逻辑**
1. 实现应用更新逻辑（下载、校验、替换、重启服务）。
2. 实现自更新的 Updater 进程派生逻辑（处理传入的 PID，执行原子替换，处理 Windows 锁文件场景）。
3. 实现开机自检恢复逻辑：Core 启动时读取断电前状态，裁决是继续还是触发 rescue 回滚。
**Step 5: Agent UI (Tao + Wry)**
1. 实现基础系统托盘或窗口。
2. 对接 IPC Client，展示设备状态、OTA 进度和监控数据。
请确认理解以上设计，并从 Step 1 开始输出代码实现。