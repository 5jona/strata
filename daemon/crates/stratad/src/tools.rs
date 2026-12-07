//! Passive container toolchain discovery (`mise`, `uv`, system package managers) and maintenance.

mod action_cmds_mut;
mod actions;
mod classify;
mod discovery;
mod exec;
mod list;
mod list_sys;
mod status;
mod status_parsers;
mod status_parsers_sys;
mod user_home;
mod versions;
mod versions_parse;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use strata_protocol::rpc::{
    TaskRunResult, ToolsListParams, ToolsListResult, ToolsStatusParams, ToolsStatusResult,
    ToolsUninstallParams, ToolsUpgradeParams, ToolsUseParams, ToolsVersionsParams,
    ToolsVersionsResult,
};
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::error::{DaemonError, DaemonResult};
use crate::manager::ContainerManager;
use crate::sideveil_seam::EventHub;
use crate::task_runner::TaskRunner;

/// Coordinates read-only tool diagnostics and streaming toolchain mutations per container.
#[derive(Debug)]
pub(crate) struct ToolsManager {
    pub(super) manager: Arc<ContainerManager>,
    pub(super) task_runner: Arc<TaskRunner>,
    pub(super) event_hub: Arc<EventHub>,
    pub(super) self_exe: PathBuf,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl ToolsManager {
    #[must_use]
    pub(crate) fn new(
        manager: Arc<ContainerManager>,
        task_runner: Arc<TaskRunner>,
        event_hub: Arc<EventHub>,
        self_exe: PathBuf,
    ) -> Self {
        Self {
            manager,
            task_runner,
            event_hub,
            self_exe,
            locks: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) async fn status(
        &self,
        params: ToolsStatusParams,
    ) -> DaemonResult<ToolsStatusResult> {
        status::query_status(self, params).await
    }

    pub(crate) async fn list(&self, params: ToolsListParams) -> DaemonResult<ToolsListResult> {
        list::query_list(self, params).await
    }

    pub(crate) async fn versions(
        &self,
        params: ToolsVersionsParams,
    ) -> DaemonResult<ToolsVersionsResult> {
        versions::query_versions(self, params).await
    }

    pub(crate) async fn use_tool(&self, params: ToolsUseParams) -> DaemonResult<TaskRunResult> {
        versions::use_version(self, params).await
    }

    pub(crate) async fn uninstall(
        &self,
        params: ToolsUninstallParams,
    ) -> DaemonResult<TaskRunResult> {
        actions::uninstall(self, params).await
    }

    pub(crate) async fn upgrade(&self, params: ToolsUpgradeParams) -> DaemonResult<TaskRunResult> {
        actions::upgrade(self, params).await
    }

    pub(super) async fn try_acquire_write_lock(
        &self,
        container_id: &str,
    ) -> DaemonResult<OwnedMutexGuard<()>> {
        let mutex = {
            let mut map = self.locks.lock().await;
            Arc::clone(
                map.entry(container_id.to_owned())
                    .or_insert_with(|| Arc::new(Mutex::new(()))),
            )
        };
        mutex.try_lock_owned().map_err(|_| {
            DaemonError::InvalidState(format!(
                "another tools operation is already running for container '{container_id}'"
            ))
        })
    }
}
