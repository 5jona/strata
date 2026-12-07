# Strata Architecture Map

This document is the primary architectural navigation map for contributors and AI agents working in `strata`.
For empirical Android 16+ / 17+ GKI constraints and architectural decision records, see `docs/architecture-decisions.md`.
For coding standards and workspace rules, see `AGENTS.md`, `daemon/crates/AGENTS.md`, and `desktop/AGENTS.md`.

## 1. System Role & Standalone-First Invariant

Strata is a pure-Rust, multi-container Linux runtime and KernelSU module targeting stock Android 16+ / 17+ (`aarch64-linux-android`) GKI kernels.
It replaces shell-based `ruri` wrappers with direct Linux syscall orchestration:

- Native `/dev/loop-control` ioctls, SELinux xattr labeling (`u:object_r:vold_data_file:s0`), and ext4 mounting with `(st_dev, st_ino)` duplicate-mount protection (`IMAGE_BUSY`).
- Full namespace isolation (`USER_NS`, `PID_NS`, `IPC_NS`, `CGROUP_NS`, `NET_NS`, optional `CLONE_NEWTIME`), `MOUNT_ATTR_IDMAP` idmapped rootfs attachment, minimal `tmpfs /dev`, container-owned `devpts` (`newinstance`), `pivot_root(".", ".")`, and Linux v3 capability bounding (with explicit `hostRuntime` debug mode opting into host namespaces).
- Host `uid=0` TUN userspace network stack (`strata-sys::tun` + `stratad::netstack` using `smoltcp` over `/dev/tun` inside `NET_NS`), providing dynamic host DNS proxying (`10.200.0.1:53`), inbound SSH, and automatic port forwarding without kernel patches or `.ko` modules.
- Zero-polling `pidfd` + Tokio `AsyncFd` supervision in `stratad`, paired with a synchronous CLI (`strata`) for native interactive TTY sessions.

**Standalone-First Invariant**: `stratad`, `strata`, and in-container SSH (`openssh-server` in `USER_NS`, or `dropbear` fallback if `USER_NS` is unavailable) operate 100% independently of SideVeil.
SideVeil integration (`strata.manager`) is an optional, auto-reconnecting plugin seam over `/data/system/sideveil/run/hub.sock`.
When SideVeil is absent, stopped, crashed, or disabled in `/data/adb/strata/config.json`, container boot, `strata.sock` JSON-RPC, interactive CLI sessions, and SSH/SFTP access continue without degradation.

```text
[PC AI Agent / Dev Host]
   |-- SSH ControlMaster ---> [openssh-server in USER_NS] ---> host-exec (SCM_RIGHTS / nsenter)
   |-- strata-mcp (Rust) ---> [strata-debug (musl)]       ---> /data/adb/ksu/bin/strata
                                                                       |
                                                          /data/adb/strata/run/strata.sock
                                                                       v
[SideVeil hub.sock (optional)] <--- sideveil_seam ---> [stratad (UID 0 Tokio)]
                                                         |        |        |
                                           netstack (TUN)|  __init|        |__exec
                                                         v        v        v
                                               [NET_NS] [Container Init] [Headless Task]
```

## 2. Subsystem & File Ownership Map

### 2.1 Android Rust Workspace (`daemon/`)

Dependency direction is strictly acyclic:
`strata-protocol` (leaf) <- `strata-sys` <- `strata-runtime` <- `stratad` & `strata-ctl`.
Every crate inherits `[lints] workspace = true`, forbids `mod.rs` (uses `foo.rs` + sibling `foo/bar.rs`), and keeps source files `<= 300` lines (hard limit `400`).

#### `daemon/crates/strata-protocol/src/` — Platform-Agnostic Schema & Wire Types (Zero Syscalls / Zero Tokio)
- `constants.rs`: Single source of truth for module ID (`strata`), default container (`main`), host/container paths, SELinux label, cgroup v2 root, DNS fallbacks, canonical container layout/env, and opt-in kernel diagnostic mount paths (`kernel_diag_paths`).
- `config.rs`, `config/validate*.rs`: Multi-container `StrataConfig` schema, per-container `ContainerConfig` (`defaultUser`, `uidMapStart`, `uidMapCount`, `initMode`, `hostRuntime`), SideVeil bridge settings, and pure host-tested validation rules.
- `rpc.rs`, `rpc/payloads.rs`, `rpc/tasks.rs`: JSON-RPC 2.0 envelopes (`RpcRequest`, `RpcResponse`, `EventEnvelope`), method/event/error-code constants, and typed request/response payloads.
- `state.rs`: `ContainerPhase` state machine, status/disk/daemon snapshots, and deterministic `RestartBackoff`.
- `capabilities.rs`: Linux capability profile bitmasks (`Isolated`, `HostBridge`, `FullHostRuntime`) scoped by `InitMode` and `USER_NS` isolation.

#### `daemon/crates/strata-sys/src/` — Audited Linux/Android Syscall Layer
- `loopdev.rs`, `mount.rs`, `mount/idmap.rs`, `devfs.rs`, `selinux.rs`: Loop device attach/detach ioctls, ext4 mount/unmount/`FITRIM`, `open_tree` + `mount_setattr(MOUNT_ATTR_IDMAP)` + `move_mount`, minimal `tmpfs /dev` and container-owned `devpts` (`newinstance`), explicit `hostRuntime` virtual FS bind mounts, and SELinux xattr labeling.
- `namespace.rs`, `namespace/userns.rs`, `caps.rs`, `cgroup.rs`, `pidfd.rs`, `inotify.rs`: `USER_NS` UID/GID mapping, `unshare`/`setns`, `capset`, cgroup v2 migration/delegation and `cgroup.kill`, `pidfd_open`/`pidfd_send_signal`, and config file watching.
- `kernel_caps.rs`, `pty.rs`, `rootfs_io.rs`, `rootfs_io/*`: Stock GKI capability probing, PTY master/slave allocation & window sizing, `SCM_RIGHTS` FD passing, and `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)` jailed host-side rootfs I/O.
- `tun.rs`, `net.rs`, `net/netlink.rs`, `procfs.rs`, `error.rs`: `/dev/tun` interface provisioning inside `NET_NS`, interface IPv4 lookup, netlink address/route events, `/proc` mountinfo/namespace parsers, and typed OS error mapping.

#### `daemon/crates/strata-runtime/src/` — Single-Threaded Isolation & Storage Engine
- `stage2.rs`, `stage2/{setup,pid1,reaper}.rs`: Two-phase single-threaded `stratad __init` bootstrap (`USER_NS` creation, `MOUNT_ATTR_IDMAP`, `tmpfs /dev`, `unshare`, `pivot_root`, `/proc`/`/sys`/`cgroup2`/`devpts` mounts, capability bounding, `systemd` or `lightweight` init, and explicit `hostRuntime` debug path).
- `enter.rs`, `enter/user.rs`: Single-threaded `setns` enter path (`user -> ipc -> uts -> cgroup -> pid -> net -> time -> mnt`) and target user resolution shared by `stratad __exec` and local `strata` CLI sessions.
- `spec_pipe.rs`: Inherited read-only spec pipe (`Stage2Spec`/`EnterSpec`) and `O_CLOEXEC` pre-exec error pipe.
- `storage.rs`, `storage/maintenance.rs`, `provision.rs`, `provision/*`: Ext4 mount (preserving setuid for `sudo`/`su`/`passwd` in `USER_NS`), dual-signal zero-residual teardown, `FITRIM` compaction, `e2fsck`, gzip image backup, sparse clone, resize, and streaming archive import/export.
- `fs_atomic.rs`, `sync.rs`, `sync/{android_groups,debug_tools,layout,ssh_keys}.rs`: Atomic write-sync-chmod-rename persistence, `/etc/resolv.conf` + `/run/strata/host.env` + canonical `/etc/profile.d/strata-env.sh` + `/etc/strata/layout.json` sync, Android supplementary GID mapping, OpenSSH `sshd_config.d` / `systemd` `ssh.socket` / multi-user key sync, and static musl `strata-debug` staging.

#### `daemon/crates/stratad/src/` — UID 0 Tokio Supervisor Daemon
- `main.rs`: Pre-Tokio `__init`/`__exec` helper dispatch, daemon startup, signal handling, and clean shutdown.
- `rpc_server.rs`, `dispatcher.rs`, `dispatcher/*`: Bounded-frame `strata.sock` server (`SO_PEERCRED` `uid == 0`) and transport-agnostic JSON-RPC router (`RpcCaller::LocalCtl` vs. `RpcCaller::SideVeilBridge` vs. `RpcCaller::WebApi`).
- `netstack.rs`, `netstack/*`: Host `uid=0` userspace TCP/IP stack (`smoltcp` over `/dev/tun`) bridging each container's `NET_NS` to host sockets, serving dynamic DNS at `10.200.0.1:53`, and forwarding inbound SSH and container ports.
- `web.rs`, `web/*`: Embedded `axum` Bearer-authenticated HTTP/WebSocket control plane (`GET /api/info`, `POST /api/rpc`, `GET /ws/events`, `GET/DELETE /ws/pty/:id`), CORS + `http://tauri.localhost` origin allowlist, and detached PTY session eviction.
- `manager.rs`, `manager/{host_exec,launch,leases,lifecycle_ops,ops,snapshot,state,supervisor}.rs`: Multi-container lifecycle serialization, slot/port reservation locks, `host-exec` Unix `SCM_RIGHTS` bridge, session/temp-mount leases, maintenance operations, status snapshots, and `pidfd` + `AsyncFd` restart supervision.
- `services.rs`, `services/*`, `tools.rs`, `tools/*`, `catalog.rs`, `catalog/*`, `jobs.rs`, `jobs/*`, `wakelock.rs`: In-container managed autostart services, passive container tool discovery and maintenance (`tools.status`/`list`/`upgrade`/`uninstall`/`versions`/`use`), HTTPS simplestreams image catalog, background provisioning jobs, and serialized wake-lock manager.
- `task_runner.rs`, `task_runner/io.rs`: Headless streaming command/Python runner with ordered `task.output` -> `task.exit` delivery and ring-buffer log replay.
- `config_store.rs`, `config_store/*`, `net_watcher.rs`: Atomic config persistence, shutdown-aware `inotify` reloader, and netlink DNS re-sync trigger.
- `sideveil_seam.rs`, `sideveil_seam/{bridge,session}.rs`, `sideveil_hud.rs`: Dual-channel `EventHub`, `sideveil-plugin-sdk`-backed auto-reconnecting `hub.sock` NDJSON bridge (`PluginBackendRunner` / `PluginBackendHandle`), and Native HUD publisher.

#### `daemon/crates/strata-ctl/src/` — Synchronous CLI (`strata`)
- `main.rs`, `client.rs`: Synchronous Unix socket NDJSON client talking to `/data/adb/strata/run/strata.sock` with streaming event output.
- `commands.rs`, `commands/{config,tools,tools_args,web}.rs`, `format.rs`: Subcommands for `start`, `stop`, `restart`, `status`, `list`, `logs`, `dns`, `ssh-key`, `compact`, `fsck`, `backup`, `tools`, `web`, `daemon`, `rpc` (explicit `-` only for stdin), and `config` patching (`set-init-mode`, `set-default-user`, `set-host-runtime`, `set-kernel-diag`, etc.).
- `interactive.rs`: Local single-threaded `setns` TTY execution for `strata enter|exec|py|debug` after acquiring a connection-scoped lease via `session.acquire`.
- Installed via KernelSU symlink at `/data/adb/ksu/bin/strata` pointing to `${MODDIR}/bin/strata`.

### 2.2 WebUI, Desktop Companion, Rust Debug Tools & KernelSU Module Sources

| Subsystem | Paths | Responsibility |
| --- | --- | --- |
| SideVeil Plugin & KSU WebUI | `webui/`, `module/plugins/strata.manager/manifest.json`, `out/stage/` | React 19 + TS + Tailwind v4 frontends built into `out/stage/plugins/strata.manager/web/` and `out/stage/webroot/` (invoking `strata rpc ... </dev/null`). |
| Desktop Companion | `desktop/` (`src/`, `crates/strata-desktop-core/`, `src-tauri/`) | Cross-platform Tauri v2 desktop manager featuring USB ADB forwarding, LAN Bearer pairing, xterm.js WebGL2 binary-flow-controlled PTY shell, container provisioning, tool management, and managed service controls. |
| In-Container Bridge | `module/container/host-exec`, `module/container/setup-container.sh` | Host bridge (`strata-debug host-exec` via `SCM_RIGHTS` socket or `nsenter -t 1`) and canonical Ubuntu/Debian provisioning helper (`systemd` + `openssh-server` + `sudo` + `defaultUser`). |
| Device Debug Agent | `tools/strata-debug-agent/` | Pure-Rust static musl (`aarch64-unknown-linux-musl`, zero `PT_INTERP`) single binary `strata-debug` covering WebView CDP, logcat, input injection, visual capture, UI automation, Perfetto tracing, and kernel diagnostics. |
| PC-Side MCP Server | `tools/strata-mcp/` | Async Rust stdio MCP server (`strata-mcp`) exposing device debugging tools over SSH ControlMaster with multi-device failover. |
| Live Verification | `scripts/verify-live.py`, `scripts/verify_live/` | On-device integration checks (`runner.py`, `core_checks.py`, `debug_checks.py`, `sideveil_checks.py`) over `auto\|ssh\|adb\|host-exec\|local`. |
| KernelSU Lifecycle | `module/{module.prop,config.json,post-fs-data.sh,service.sh,customize.sh,uninstall.sh}`, `scripts/sync-sideveil-plugin.sh` | Early directory/symlink setup, daemon supervision loop, module install/uninstall hooks, and plugin asset staging. |

## 3. Core Runtime Flows

### 3.1 Boot, Stage-2 Init, TUN Networking & `pidfd`/`AsyncFd` Supervision
1. `post-fs-data.sh` creates `/data/adb/strata/run` (`0700 root:root`), default mount dir `/data/local/strata/containers/main/mnt`, and `/data/adb/ksu/bin/strata`.
2. `service.sh` waits for `sys.boot_completed=1` (skipped with `--now`), seeds `/data/adb/strata/config.json`, stages `plugins/strata.manager`, and supervises `stratad`.
3. `stratad` checks `argv[1]` **before** creating any Tokio runtime so `__init` and `__exec` run purely single-threaded (`ADR-002`).
4. On `container.start` (`manager/launch.rs`), `stratad` attaches the ext4 image via `storage.rs` (rejecting duplicate `(st_dev, st_ino)` mounts with `IMAGE_BUSY`), syncs `/etc/resolv.conf`, `/run/strata/host.env`, `host-exec`, `sshd` config, and `strata-debug`, starts the `host-exec` socket bridge (`manager/host_exec.rs`) when `hostBridge=true`, and spawns `stratad __init --spec-fd <fd> --err-fd <fd> --ready-fd <fd>`.
5. For regular containers (`hostRuntime=false`), `stage2/setup.rs` creates a per-container `USER_NS` (`uidMapStart`..`+uidMapCount`), delegates `/sys/fs/cgroup/strata/<id>`, clones and idmaps the ext4 mount tree via `MOUNT_ATTR_IDMAP`, builds minimal `tmpfs /dev` + `tmpfs /dev/shm`, runs `pivot_root(".", ".")`, and hands off to the intermediate launcher in `stage2/pid1.rs` which enters `USER_NS` and unshares `NEWNS | NEWUTS | NEWIPC | NEWPID | NEWCGROUP | NEWNET` (plus optional `NEWTIME`), mounts container `/proc`, `/sys`, `/sys/fs/cgroup`, and `devpts` (`newinstance`), drops capabilities, and `execve`s container init (`systemd` `/sbin/init` or `lightweight` reaper). `hostRuntime=true` runs directly in host namespaces with host `/proc`, `/sys`, and `/dev` bind-mounts for debugging.
6. `stratad::netstack` opens `/dev/tun` inside the container's `NET_NS` via `strata-sys::tun` and runs a host `uid=0` `smoltcp` userspace TCP/IP stack serving dynamic DNS at `10.200.0.1:53`, outbound connectivity, inbound SSH, and automatic port forwarding.
7. `manager/supervisor.rs` wraps `pidfd_open(reaper_pid)` in Tokio `AsyncFd` for zero-polling exit notification, scheduling exponential `RestartBackoff` restarts while `desired_running == true`.

### 3.2 Interactive `session.acquire` vs. Headless `TaskRunner`
- **Interactive CLI (`strata enter|exec|py|debug`)**: Calls `session.acquire` on `strata.sock` (restricted to `RpcCaller::LocalCtl`; denied over `SideVeilBridge`). `manager/leases.rs` tracks connection-scoped leases and, for `Oneshot`/`Debug` modes on stopped containers, mounts the image temporarily. The single-threaded `strata` binary then executes `strata_runtime::enter` locally (`user -> ipc -> uts -> cgroup -> pid -> net -> time -> mnt`) for full PTY, `SIGWINCH`, and job-control fidelity, releasing the lease on exit or automatically on socket disconnect.
- **Headless Streaming (`task.run`)**: Accessible over both `strata.sock` and SideVeil `hub.sock`. `TaskRunner` spawns `stratad __exec`, captures stdout/stderr lines into a bounded ring buffer (`task.logs`) and `EventHub` (`task.output`), awaits both stream readers to EOF before emitting `task.exit`, and supports `task.cancel` via `pidfd_send_signal(SIGTERM)`.

### 3.3 Dual-Signal Zero-Residual Teardown
`storage.rs::teardown_container_graceful`:
1. Migrates the teardown thread out of any `/strata/` cgroup.
2. For `InitMode::Systemd`, sends `SIGRTMIN+3` to container PID 1 and waits briefly (up to 2.5s) for graceful unit shutdown.
3. Collects remaining PIDs from `/sys/fs/cgroup/strata/<id>/cgroup.procs` and from `/proc/[0-9]*/ns/mnt` (and `ns/pid`) matching the container's namespace inodes (verified distinct from PID 1).
4. Sends `SIGTERM`, waits up to 3s for exit, then escalates to `cgroup.kill` + `SIGKILL`.
5. Removes the container cgroup bottom-up, unmounts all mountpoints deepest-first, and detaches matching loop devices until `residual_mounts == 0 && residual_loops == 0`.

### 3.4 Container Lifecycle State Machine & On-Device Paths

```text
Stopped / Failed ---> Starting ---> Running ---> Stopping ---> Stopped
                          |             |            |
                          +-------------+------------+-------> Failed
```

| On-Device Path | Owner & Mode | Role |
| --- | --- | --- |
| `/data/adb/strata/config.json` | `0600 root:root` | Authoritative multi-container and SideVeil bridge configuration (watched via `inotify`). |
| `/data/adb/strata/run/strata.sock` | `0700` dir, UID 0 | Standalone NDJSON JSON-RPC 2.0 control plane (`SO_PEERCRED` verified). |
| `/data/adb/strata/run/bridge/<id>/host-exec.sock` | `0600` mapped UID | Per-container `host-exec` `SCM_RIGHTS` Unix bridge socket bind-mounted at `/run/strata/bridge`. |
| `/data/adb/strata/run/logs/` | `0700 root:root` | Daemon stdout/stderr (`stratad.log`) and rotated per-container init logs (`<id>-init.log`). |
| `/data/local/strata/containers/<id>/` | `0755 root:root` | Container ext4 rootfs image and mountpoint (`mnt/`). |
| `/data/adb/ksu/bin/strata` | symlink | Global PATH entry pointing to `${MODDIR}/bin/strata`. |
| `/sys/fs/cgroup/strata/<id>` | cgroup v2 | Per-container process tracking (delegated to `uidMapStart` in `USER_NS`) and `cgroup.kill` teardown handle. |
| `/run/strata/host.env` (in-container) | `0644` | Atomically synced Android PID 1 environment snapshot for `host-exec`. |

## 4. Protocol Boundaries

### 4.1 `strata.sock` JSON-RPC 2.0 Control Plane
- **Endpoint**: `/data/adb/strata/run/strata.sock` inside `0700 root:root`; every connection is authenticated via `SO_PEERCRED` (`uid == 0`).
- **Framing**: NDJSON requests/responses and server-pushed `EventEnvelope` frames, bounded to `MAX_FRAME_BYTES` before heap growth.
- **Method Families**:
  - `daemon.*`: `ping`, `status`, `health`, `capabilities`, `logs`, `reloadConfig`
  - `web.*` & `distro.*`: `web.status`, `web.configure`, `web.rotateToken`, `distro.catalog`
  - `container.*`: `list`, `status`, `start`, `stop`, `restart`, `create`, `delete`, `setDefault`, `resize`, `clone`, `jobStatus`, `jobCancel`, `logs`, `syncDns`, `compact`, `fsck`, `backup`, `backupStart`, `configGet`, `configPatch`, `sshKeyList`, `sshKeyAdd`, `sshKeyRemove`
  - `service.*` & `tools.*`: managed service CRUD/control and passive container tool discovery/maintenance (`tools.status`, `tools.list`, `tools.upgrade`, `tools.uninstall`, `tools.versions`, `tools.use`)
  - `session.*` (`LocalCtl` only): `acquire`, `release`
  - `task.*`: `run`, `cancel`, `list`, `logs`
  - `hud.*` & events: `hud.state`, `hud.set`, `events.subscribe`
- **Domain Error Codes** (`daemon/crates/strata-protocol/src/generated/constants.rs`):
  - Standard JSON-RPC: `-32700` (`PARSE_ERROR`), `-32600` (`INVALID_REQUEST`), `-32601` (`METHOD_NOT_FOUND`), `-32602` (`INVALID_PARAMS`).
  - Strata runtime: `-32000` (`INTERNAL_ERROR`), `-32001` (`UNAUTHORIZED`), `-32003` (`PERMISSION_DENIED`), `-32020` (`IMAGE_BUSY`), `-32021` (`CONTAINER_NOT_FOUND`), `-32022` (`CONTAINER_ALREADY_RUNNING`), `-32023` (`CONTAINER_NOT_RUNNING`), `-32024` (`INVALID_STATE`), `-32025` (`TASK_NOT_FOUND`), `-32026` (`CONTAINER_ALREADY_EXISTS`), `-32027` (`JOB_NOT_FOUND`), `-32028` (`SERVICE_NOT_FOUND`).

### 4.2 SideVeil `hub.sock` & Native HUD
- **Endpoint**: `/data/system/sideveil/run/hub.sock` via `sideveil_seam/{bridge,session}.rs`, backed by `sideveil-plugin-sdk` (`PluginBackendRunner`, `PluginBackendHandle`, and bounded `LinesCodec` NDJSON framing).
- **Protocol**: NDJSON `pluginBackend` handshake, multiplexed JSON-RPC 2.0 (routed into `Dispatcher` as `RpcCaller::SideVeilBridge`, with `session.*` rejected), Hub system notifications (`appearance.changed`, `panel.visibilityChanged`, `network.contextChanged`), `plugin.event`, and Native HUD `hud.updateScene` / `hud.dismiss` (`sideveil_hud.rs`).
- **Backpressure Isolation**: Dual-channel `EventHub` and `sideveil-plugin-sdk` outbound queues separate reliable lifecycle events (`container.stateChanged`, `container.maintenanceDone`, `task.exit`) from ephemeral high-volume `task.output` and periodic HUD refreshes.
- **Session Lifecycle**: `PluginBackendRunner` backs off automatically when SideVeil is absent or restarting, `bridge.rs` wakes immediately on config reload (`notify_config_changed`), and shutdown/disable emits `hud.dismiss` before cancelling the session token.

### 4.3 `strata-debug` <-> Rust `strata-mcp` Server
- **Transport**: PC stdio MCP server (`tools/strata-mcp/`) <-> SSH ControlMaster with multi-device auto-failover <-> in-container static musl `strata-debug` binary (`tools/strata-debug-agent/`, deployed to `/usr/local/bin/strata-debug`).
- **Tool Coverage**:
  - Multi-device & core: device discovery/select, health snapshot, hot-reload/verify (`scripts/reload.sh`), WebView CDP audit/eval/console/targets/forward, incremental logcat cursor, `/dev/uinput` gesture replay, visual screencap checks, atomic `observe_step`, Perfetto ring-buffer/analyze, and pstore/tracefs/kernel diagnostics and probes.
  - Android host & container: app control/inspect, APK install, UI tree dump/tap, SQLite read-only query, system/kernel diagnostics, container environment introspection, file transfer, and arbitrary host/container exec.

## 5. Android 16+ / 17+ GKI & ColorOS Watchdog Invariants

- **Zero Out-of-Tree Kernel Dependencies** (`ADR-003`, `ADR-004`): Never require kernel patches, `.ko` modules, or `DEVTMPFS`. Regular containers isolate via `USER_NS`, `PID_NS`, `IPC_NS`, `CGROUP_NS`, `NET_NS`, `MOUNT_ATTR_IDMAP`, minimal `tmpfs /dev`, container-owned `devpts` (`newinstance`), and host `uid=0` `/dev/tun` + `smoltcp` userspace networking.
- **ColorOS Watchdog & `hostRuntime` Boundaries** (`ADR-006`): Inside `USER_NS`, standard `systemd` + `openssh-server` + non-root `defaultUser` (`sudo`) run without triggering ColorOS/OPLUS `oplus_secure_guard_new.ko` host UID-escalation alerts. Reserve `hostRuntime=true` strictly for explicit debugging, and use key-only `dropbear` only as a fallback when `USER_NS` is unavailable.
- **Cross-Boundary Execution Hygiene**: Never invoke Android Bionic binaries directly from glibc containers; route host commands through `host-exec` (`strata-debug host-exec` over `host-exec.sock`, or POSIX `nsenter -t 1`). In KernelSU shell scripts, `unset ASH_STANDALONE` and use explicit `/system/bin/*` absolute paths.

## 6. Concurrency, Lock Hierarchy & Safety Rules

- **Strict Lock Hierarchy**: Always acquire locks in the order `slot.lifecycle_lock` -> `slot.state` -> `manager.leases`. Never hold the `manager.slots` map lock across lifecycle `.await` points.
- **Continuous Maintenance Serialization**: Hold `slot.lifecycle_lock` continuously across stop + maintenance (`stop_locked` + `e2fsck` / `backup_image_gzip`) so concurrent `container.start` cannot mount the ext4 image mid-operation.
- **Lease TOCTOU & Active-Lease Guards**: Inside `cleanup_temp_lease_if_idle`, re-check `has_temp_mount_lease()` *after* acquiring `slot.lifecycle_lock`. Reject `start_container` and `compact_container` while temporary `Oneshot`/`Debug` mount leases are active.
- **`spawn_blocking` Offloading**: Execute blocking syscalls (loop ioctls, ext4 mount/teardown, `e2fsck`, `FITRIM`, gzip backup, `inotify` reads, exec-error pipe reads) on `tokio::task::spawn_blocking`.
- **Cancellation Safety**: Async NDJSON framing over SideVeil `hub.sock` uses `sideveil-plugin-sdk`'s cancellation-safe `Framed<UnixStream, LinesCodec>`, and `strata.sock` readers polled inside `tokio::select!` retain caller-owned line buffers outside `select!` so winning arms never drop partial frames.
- **Zero-Panic, Atomic I/O & Cleanup**: Zero `.unwrap()`/`.expect()`/`panic!` outside `#[cfg(test)]`. Persist config/runtime files atomically (`fs_atomic.rs`), filter self-written `.tmp` inotify events, wire shutdown signals into background watchers, and kill + reap spawned helper `Child` handles on early error paths.

## 7. Quality Gates & Deploy Workflows

| Workflow | Command | Scope |
| --- | --- | --- |
| Full Quality Gate | `mise run check` | `version:check`, `contracts:check`, `rust:check` (`daemon`, `tools/strata-debug-agent`, `tools/strata-mcp`), `webui:check`, `desktop:check`. |
| Desktop Quality Gate | `mise run desktop:check` | Biome lint, TS typecheck, Vite build, desktop transport/PTY/standards tests, and `desktop` Rust fmt/clippy/tests. |
| Android Cross-Build | `mise run build:daemon` & `mise run build:debug-agent` | Release `aarch64-linux-android` (`stratad`, `strata`) and static musl `aarch64-unknown-linux-musl` (`strata-debug`) staged under `out/stage/bin/`. |
| Module Archive | `mise run build` (`bash scripts/build.sh`) | Runs quality gates, cross-compiles binaries, stages `out/stage/`, and packages `out/strata.zip` with exact POSIX modes. |
| Hot-Reload Deploy | `mise run reload` (`bash scripts/reload.sh [...]`) | Builds (unless `--skip-build`), atomically stages module files and plugin assets, updates `strata-debug`, and restarts `stratad` without rebooting. |
| Live Verification | `python3 scripts/verify-live.py [--mode ... \| --ui-only]` | Verifies container runtime, SideVeil backend bridge, and live WebView rendering on-device. |

### Quick Change-Routing Index
- **Adding or changing an RPC method/event**: Update `contracts/strata.contract.json` -> `mise run contracts:gen` -> `daemon/crates/stratad/src/dispatcher.rs` -> `daemon/crates/strata-ctl/src/commands*.rs` and `webui/src/` + `desktop/src/`.
- **Changing container isolation, mounts, or `/dev`**: Update `daemon/crates/strata-sys/src/{devfs,mount,namespace,caps,tun}.rs` -> `daemon/crates/strata-runtime/src/{stage2,enter,storage}.rs` -> verify host tests and GKI invariants (`ADR-003`, `ADR-004`).
- **Changing config schema or defaults**: Update `daemon/crates/strata-protocol/src/config*.rs` -> `module/config.json` -> `daemon/crates/stratad/src/config_store.rs` -> `daemon/crates/strata-ctl/src/commands/config.rs` -> `webui/src/ksu/KsuConfigTab.tsx`.
- **Adding a device debugging tool**: Implement subcommand in `tools/strata-debug-agent/src/` -> expose MCP tool in `tools/strata-mcp/src/` -> verify with `mise run rust:check`.
- **Updating SideVeil WebUI assets**: Edit `webui/src/`, run `mise run webui:check` (rebuilds `out/stage/plugins/strata.manager/web/` and `out/stage/webroot/`), and verify `scripts/sync-sideveil-plugin.sh` staging.
