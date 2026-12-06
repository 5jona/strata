//! Multi-container lifecycle manager owning per-container serialization, supervision, and leases.

mod host_exec;
mod launch;
pub(crate) mod leases;
pub(crate) mod lifecycle_ops;
pub(crate) mod ops;
mod snapshot;
pub(crate) mod state;
pub(crate) mod supervisor;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use strata_protocol::constants::{DEFAULT_UID_MAP_COUNT, DEFAULT_UID_MAP_START};
use strata_protocol::rpc::StorageCleanupReport;
use strata_protocol::{ContainerConfig, ContainerStatusSnapshot, StrataConfig};
use strata_runtime::sync;
use strata_sys::{mount, namespace};
use tokio::sync::RwLock;

use crate::config_store::ConfigStore;
use crate::error::{DaemonError, DaemonResult};
use crate::jobs::create::allocate_ssh_port;
use crate::manager::leases::LeaseRegistry;
pub(crate) use crate::manager::state::ContainerSlot;
use crate::services::ServiceSupervisor;
use crate::sideveil_seam::EventHub;
use crate::web::pty_session::PtyRegistry;

/// RAII reservation preventing concurrent `create`/`import`/`clone` races on ID or SSH port.
#[derive(Debug)]
pub(crate) struct ProvisionReservation {
    manager: Arc<ContainerManager>,
    container_id: String,
}

impl Drop for ProvisionReservation {
    fn drop(&mut self) {
        let mut guard = self
            .manager
            .in_flight_provisions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(&self.container_id);
    }
}

#[derive(Debug, Clone, Copy)]
struct InFlightProvision {
    ssh_port: Option<u16>,
    uid_range: (u32, u32),
}

/// Central multi-container orchestrator.
#[derive(Debug)]
pub(crate) struct ContainerManager {
    pub(crate) config_store: Arc<ConfigStore>,
    pub(crate) event_hub: Arc<EventHub>,
    pub(crate) self_exe: PathBuf,
    pub(crate) logs_dir: PathBuf,
    pub(crate) module_dir: Option<PathBuf>,
    slots: RwLock<HashMap<String, Arc<ContainerSlot>>>,
    in_flight_provisions: StdMutex<HashMap<String, InFlightProvision>>,
    pub(crate) leases: LeaseRegistry,
    pub(crate) pty_registry: RwLock<Option<Arc<PtyRegistry>>>,
    pub(crate) service_supervisor: RwLock<Option<Arc<ServiceSupervisor>>>,
}

impl ContainerManager {
    #[must_use]
    pub(crate) fn new(
        config_store: Arc<ConfigStore>,
        event_hub: Arc<EventHub>,
        self_exe: PathBuf,
        logs_dir: PathBuf,
        module_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            config_store,
            event_hub,
            self_exe,
            logs_dir,
            module_dir,
            slots: RwLock::new(HashMap::new()),
            in_flight_provisions: StdMutex::new(HashMap::new()),
            leases: LeaseRegistry::new(),
            pty_registry: RwLock::new(None),
            service_supervisor: RwLock::new(None),
        }
    }

    /// Registers lifecycle hooks for PTY session teardown and managed container service supervision.
    pub(crate) async fn attach_hooks(
        &self,
        ptys: Arc<PtyRegistry>,
        services: Arc<ServiceSupervisor>,
    ) {
        *self.pty_registry.write().await = Some(ptys);
        *self.service_supervisor.write().await = Some(services);
    }

    pub(crate) async fn get_or_create_slot(&self, id: &str) -> Arc<ContainerSlot> {
        if let Some(existing) = self.slots.read().await.get(id) {
            return Arc::clone(existing);
        }
        let mut map = self.slots.write().await;
        Arc::clone(
            map.entry(id.to_owned())
                .or_insert_with(|| Arc::new(ContainerSlot::new())),
        )
    }

    pub(crate) async fn resolve_container(
        &self,
        requested: Option<&str>,
    ) -> DaemonResult<(String, ContainerConfig, bool)> {
        let cfg = self.config_store.snapshot().await;
        let Some((id, entry)) = cfg.get_container(requested) else {
            let name = cfg
                .resolve_container_id(requested)
                .map(str::to_owned)
                .or_else(|| requested.map(str::to_owned))
                .unwrap_or_else(|| "default".to_owned());
            return Err(DaemonError::ContainerNotFound(name));
        };
        Ok((id.to_owned(), entry.clone(), cfg.is_default_container(id)))
    }

    /// Starts all enabled `autoStart` containers whose backing images exist on disk.
    pub(crate) async fn start_auto_containers(self: &Arc<Self>) {
        let cfg = self.config_store.snapshot().await;
        for (id, entry) in &cfg.containers {
            if !entry.enabled || !entry.auto_start {
                continue;
            }
            let image_exists = tokio::fs::metadata(&entry.image_path)
                .await
                .is_ok_and(|meta| meta.is_file());
            if !image_exists {
                eprintln!(
                    "stratad: skipping auto-start for '{id}': image '{}' not found",
                    entry.image_path
                );
                continue;
            }
            if let Err(err) = self.start_container(Some(id.as_str())).await {
                eprintln!("stratad: auto-start for '{id}' failed: {err}");
            }
        }
    }

    /// Stops every tracked container cleanly during daemon shutdown.
    pub(crate) async fn stop_all(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .config_store
            .snapshot()
            .await
            .containers
            .keys()
            .cloned()
            .collect();
        for id in ids {
            let _ = self.stop_container(Some(id.as_str())).await;
        }
    }

    /// Synchronizes DNS, `host.env`, and bridge scripts for all currently mounted containers.
    pub(crate) async fn sync_running_containers(&self) {
        let cfg = self.config_store.snapshot().await;
        for entry in cfg.containers.values() {
            let mount_dir = PathBuf::from(&entry.mount_dir);
            let c = entry.clone();
            let mdir = self.module_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if mount::is_ext4_mounted(&mount_dir).unwrap_or(false) {
                    let _ = sync::sync_container_runtime_files(&mount_dir, &c, mdir.as_deref());
                }
            })
            .await;
        }
    }

    /// Re-synchronizes `/etc/resolv.conf` across all running containers with `syncAndroidDns`.
    pub(crate) async fn sync_dns_all(&self) {
        let cfg = self.config_store.snapshot().await;
        for (id, entry) in &cfg.containers {
            if !entry.sync_android_dns {
                continue;
            }
            let is_running = {
                let slots = self.slots.read().await;
                match slots.get(id) {
                    Some(slot) => slot.state.read().await.phase.is_running(),
                    None => false,
                }
            };
            if !is_running {
                continue;
            }
            let mount_dir = PathBuf::from(&entry.mount_dir);
            let c = entry.clone();
            let cid = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if mount::is_ext4_mounted(&mount_dir).unwrap_or(false)
                    && let Err(err) = sync::sync_container_dns(&mount_dir, &c)
                {
                    eprintln!("stratad: DNS sync for '{cid}' failed: {err}");
                }
            })
            .await;
        }
    }

    /// Returns status snapshots for all configured containers.
    pub(crate) async fn list_containers(&self) -> Vec<ContainerStatusSnapshot> {
        let cfg = self.config_store.snapshot().await;
        if cfg.containers.is_empty() {
            return Vec::new();
        }
        let host_state = Arc::new(
            tokio::task::spawn_blocking(snapshot::SharedHostState::collect)
                .await
                .unwrap_or_else(|_| snapshot::SharedHostState::fallback()),
        );
        let mut out = Vec::with_capacity(cfg.containers.len());
        for (id, entry) in &cfg.containers {
            let is_default = cfg.is_default_container(id);
            out.push(
                self.build_snapshot_with_host_state(id, entry, is_default, Arc::clone(&host_state))
                    .await,
            );
        }
        out
    }

    /// Returns a status snapshot for one container.
    pub(crate) async fn container_status(
        &self,
        requested: Option<&str>,
    ) -> DaemonResult<ContainerStatusSnapshot> {
        let (id, entry, is_default) = self.resolve_container(requested).await?;
        Ok(self.build_snapshot(&id, &entry, is_default).await)
    }

    /// Returns count of currently running containers for `daemon.status` and Native HUD summaries.
    pub(crate) async fn running_count(&self) -> usize {
        let slots: Vec<Arc<ContainerSlot>> = self.slots.read().await.values().cloned().collect();
        let mut count = 0;
        for slot in slots {
            if slot.state.read().await.phase.is_running() {
                count += 1;
            }
        }
        count
    }

    /// Returns `(container_id, ns_pid, cfg)` for a currently running container.
    pub(crate) async fn running_target(
        &self,
        requested: Option<&str>,
    ) -> DaemonResult<(String, u32, ContainerConfig)> {
        let (id, entry, _) = self.resolve_container(requested).await?;
        let slot = self.get_or_create_slot(&id).await;
        let live = slot.state.read().await;
        if live.phase.is_running()
            && let Some(pid) = live.ns_pid
            && namespace::pid_exists(pid)
        {
            return Ok((id, pid, entry));
        }
        Err(DaemonError::ContainerNotRunning(format!(
            "container '{id}' is not running"
        )))
    }

    /// Atomically reserves `(container_id, optional ssh_port, uid_map_start)` across concurrent jobs.
    pub(crate) fn reserve_provision(
        self: &Arc<Self>,
        container_id: &str,
        snapshot: &StrataConfig,
        requested_port: Option<u16>,
        reserve_ssh_port: bool,
        requested_uid_start: Option<u32>,
        uid_count: u32,
    ) -> DaemonResult<(u16, u32, ProvisionReservation)> {
        let mut guard = self
            .in_flight_provisions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if snapshot.containers.contains_key(container_id) || guard.contains_key(container_id) {
            return Err(DaemonError::ContainerAlreadyExists(container_id.to_owned()));
        }
        let port = if reserve_ssh_port {
            let reserved: HashSet<u16> = guard.values().filter_map(|v| v.ssh_port).collect();
            let allocated = allocate_ssh_port(snapshot, &reserved, requested_port);
            if reserved.contains(&allocated) {
                return Err(DaemonError::InvalidParams(format!(
                    "SSH port {allocated} is already reserved by an in-flight provisioning job"
                )));
            }
            Some(allocated)
        } else {
            None
        };
        let span = uid_count.max(1);
        let uid_start = match requested_uid_start {
            Some(start) => {
                let end = start.saturating_add(span);
                let clashes = guard.values().any(|v| {
                    let v_end = v.uid_range.0.saturating_add(v.uid_range.1);
                    start < v_end && v.uid_range.0 < end
                });
                if clashes {
                    return Err(DaemonError::InvalidParams(format!(
                        "uidMapStart {start} overlaps an in-flight provisioning job"
                    )));
                }
                start
            }
            None => next_uid_map_start_with_reserved(snapshot, guard.values(), span),
        };
        guard.insert(
            container_id.to_owned(),
            InFlightProvision {
                ssh_port: port,
                uid_range: (uid_start, span),
            },
        );
        drop(guard);
        Ok((
            port.unwrap_or(0),
            uid_start,
            ProvisionReservation {
                manager: Arc::clone(self),
                container_id: container_id.to_owned(),
            },
        ))
    }

    /// Evicts a deleted container's slot from memory.
    pub(crate) async fn evict_slot(&self, id: &str) {
        self.slots.write().await.remove(id);
    }

    /// Returns `true` if `id` is still running with the exact `expected_ns_pid`.
    pub(crate) async fn is_running_with_pid(&self, id: &str, expected_ns_pid: u32) -> bool {
        let slot = self.slots.read().await.get(id).cloned();
        match slot {
            Some(s) => {
                let live = s.state.read().await;
                live.phase.is_running() && live.ns_pid == Some(expected_ns_pid)
            }
            None => false,
        }
    }

    pub(crate) fn log_file_path(&self, container_id: &str) -> PathBuf {
        self.logs_dir.join(format!("{container_id}-sshd.log"))
    }
}

/// Helper alias used by `supervisor` teardown return path.
pub(crate) type StopOutcome = DaemonResult<StorageCleanupReport>;

fn next_uid_map_start_with_reserved<'a>(
    snapshot: &StrataConfig,
    in_flight: impl Iterator<Item = &'a InFlightProvision> + Clone,
    uid_count: u32,
) -> u32 {
    let mut candidate = DEFAULT_UID_MAP_START;
    loop {
        let Some(cand_end) = candidate.checked_add(uid_count) else {
            return candidate;
        };
        let cfg_overlap = snapshot.containers.values().any(|c| {
            let c_end = c.uid_map_start.saturating_add(c.uid_map_count);
            candidate < c_end && c.uid_map_start < cand_end
        });
        let inflight_overlap = in_flight.clone().any(|v| {
            let v_end = v.uid_range.0.saturating_add(v.uid_range.1);
            candidate < v_end && v.uid_range.0 < cand_end
        });
        if !cfg_overlap && !inflight_overlap {
            return candidate;
        }
        let Some(next) = candidate.checked_add(DEFAULT_UID_MAP_COUNT) else {
            return candidate;
        };
        candidate = next;
    }
}
