# Strata Kernel Patches (GKI 6.12)

This directory is the single source of truth for Strata-specific Linux kernel patches targeting Android 16 GKI (`android16-6.12`). All patches here preserve the Android GKI KMI ABI (`abi.stg` / `gendwarfksyms` / `CONFIG_KMI_STRICT_MODE`).

## Patch Inventory

1. `0001-ANDROID-configs-enable-strata-container-runtime.patch` (**Required for full container runtime**)
   - Updates `arch/arm64/configs/gki_defconfig` to enable KMI-safe namespaces, filesystems, and virtual networking needed for full standard Linux / `systemd` / OCI containers:
     - `CONFIG_PID_NS=y` (isolated PID namespace for container PID 1)
     - `CONFIG_USER_NS=y` (isolated UID/GID mapping and idmapped mounts)
     - `CONFIG_POSIX_MQUEUE=y` (selects `CONFIG_IPC_NS=y` and `CONFIG_POSIX_MQUEUE_SYSCTL=y` without `CONFIG_SYSVIPC`)
     - `CONFIG_FHANDLE=y` (`name_to_handle_at` / `open_by_handle_at` required by `systemd`)
     - `CONFIG_TMPFS_POSIX_ACL=y`, `CONFIG_TMPFS_XATTR=y` (ACLs and extended attributes/capabilities on `tmpfs`)
     - `CONFIG_SQUASHFS=y`, `CONFIG_SQUASHFS_XZ=y`, `CONFIG_SQUASHFS_ZSTD=y`
     - `CONFIG_MACVLAN=y`, `CONFIG_VXLAN=y`, `CONFIG_NETFILTER_XT_MATCH_ADDRTYPE=y`
   - Exports `init_ipc_ns` (`ipc/msgutil.c`) and `put_ipc_ns` (`ipc/namespace.c`) via `EXPORT_SYMBOL_GPL` so the in-tree `rust_binder.ko` module links cleanly when `CONFIG_IPC_NS=y`.

2. `0002-ANDROID-kprobes-exempt-strata-container-from-oem-guard.patch` (**Optional — required on OEM GKI devices with kprobe security guards**)
   - Modifies `kernel/kprobes.c` and `arch/arm64/kernel/probes/kprobes.c` to skip OEM security-guard module kprobes/kretprobes (`oplus_secure_guard_new`, `oplus_secure_guard`, `secure_guard`, `rootguard`) strictly when the current task satisfies all three unforgeable conditions in `strata_is_container_task()`:
     1. Non-interrupt userspace task context (`!in_interrupt() && current && current->mm`).
     2. Non-init `PID_NS` and non-init `USER_NS`.
     3. Cgroup v2 default hierarchy `level >= 2` with `ancestors[1]` named `"strata"` (`/sys/fs/cgroup/strata/<id>/...`, owned by host UID 0).
   - Host Android processes and `host-exec` bridges run in `init_pid_ns` / `init_user_ns` / root cgroup and receive no exemption.
   - Standard eBPF kprobes, `kprobe_events`, and kernel debugging probes remain fully active inside containers.
   - Zero KMI impact: no changes to `struct kprobe`, `struct kretprobe`, `struct task_struct`, or exported kernel symbols.

## KMI ABI Guarantees

The following KMI-breaking options are intentionally **not** enabled and must remain disabled to preserve compatibility with stock `vendor_dlkm` modules:
- `CONFIG_SYSVIPC` (mutates `struct task_struct`)
- `CONFIG_CGROUP_PIDS`, `CONFIG_CGROUP_DEVICE` (mutate `enum cgroup_subsys_id`)
- `CONFIG_CHECKPOINT_RESTORE` (mutates `struct ipc_ids`)
- `CONFIG_IPVLAN` (selects `CONFIG_IPVLAN_L3S` -> `CONFIG_NET_L3_MASTER_DEV`, which mutates `struct net_device` and `struct netns_ipv4`)
- `CONFIG_FTRACE_SYSCALLS` (mutates `struct trace_array`)
- `CONFIG_NF_TABLES`, `CONFIG_BRIDGE_NETFILTER` (mutate `struct net` / `struct sk_buff`)
- `CONFIG_FUNCTION_TRACER`, `CONFIG_FUNCTION_ERROR_INJECTION`, `CONFIG_BPF_KPROBE_OVERRIDE` (mutate `struct perf_event` / `struct module`)
- `CONFIG_RSEQ`, `CONFIG_FANOTIFY` (mutate `struct task_struct` / `enum ucount_type`)

## Integration with GKI Workspace

The companion `gki-6.12` workspace references this directory via `patches/layers.conf` and `scripts/apply-patches.sh` (defaulting to relative `../modules/strata/kernel/patches`, overridable via `STRATA_PATCH_DIR`):

```bash
bash scripts/apply-patches.sh --status
bash scripts/apply-patches.sh --check
bash scripts/apply-patches.sh --apply
```
