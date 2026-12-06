//! Streaming mutation task orchestration (`install`, `uninstall`, `upgrade`).

use std::path::PathBuf;
use std::sync::Arc;

use strata_protocol::EventEnvelope;
use strata_protocol::rpc::{
    TaskRunParams, TaskRunResult, ToolManagerKind, ToolsInstallParams, ToolsStateChangedPayload,
    ToolsUninstallParams, ToolsUpgradeParams, events,
};
use tokio::sync::OwnedMutexGuard;

use crate::error::{DaemonError, DaemonResult};
use crate::sideveil_seam::{EventHub, PluginEventSink};
use crate::task_runner::TaskRunOptions;
use crate::tools::ToolsManager;
use crate::tools::action_cmds::{
    build_install_command, build_uninstall_command, build_upgrade_command,
};
use crate::tools::discovery::resolve_live_tool_bins;
use crate::tools::exec::load_container_tool_env_from_mount;
use crate::tools::user_home::{resolve_tool_home, resolve_tool_user};

const TOOLS_TASK_TIMEOUT_SECS: u64 = 600;

fn task_user_for_manager(manager: Option<ToolManagerKind>, default_user: &str) -> String {
    match manager {
        Some(ToolManagerKind::Mise | ToolManagerKind::Uv) => default_user.to_owned(),
        _ => "root".to_owned(),
    }
}

pub(super) async fn install(
    tools: &ToolsManager,
    params: ToolsInstallParams,
) -> DaemonResult<TaskRunResult> {
    let (container, ns_pid, cfg) = tools
        .manager
        .running_target(params.container.as_deref())
        .await?;
    let lock_guard = tools.try_acquire_write_lock(&container).await?;
    let mount_dir = PathBuf::from(&cfg.mount_dir);
    let env = tokio::task::spawn_blocking(move || load_container_tool_env_from_mount(&mount_dir))
        .await
        .map_err(|e| DaemonError::join("tools.install env", e))?;
    let bins = resolve_live_tool_bins(tools, &container, ns_pid, &cfg, &env).await;
    let target_user = resolve_tool_user(&cfg);
    let command = build_install_command(params.manager, &params.packages, params.pin, &bins)?;
    let run_user = task_user_for_manager(Some(params.manager), target_user);

    launch_locked_task(
        tools, container, command, env, "install", &run_user, lock_guard,
    )
    .await
}

pub(super) async fn uninstall(
    tools: &ToolsManager,
    params: ToolsUninstallParams,
) -> DaemonResult<TaskRunResult> {
    let (container, ns_pid, cfg) = tools
        .manager
        .running_target(params.container.as_deref())
        .await?;
    let lock_guard = tools.try_acquire_write_lock(&container).await?;
    let mount_dir = PathBuf::from(&cfg.mount_dir);
    let env = tokio::task::spawn_blocking(move || load_container_tool_env_from_mount(&mount_dir))
        .await
        .map_err(|e| DaemonError::join("tools.uninstall env", e))?;
    let bins = resolve_live_tool_bins(tools, &container, ns_pid, &cfg, &env).await;
    let command = build_uninstall_command(params.manager, &params.packages, &bins)?;
    let run_user = task_user_for_manager(Some(params.manager), resolve_tool_user(&cfg));

    launch_locked_task(
        tools,
        container,
        command,
        env,
        "uninstall",
        &run_user,
        lock_guard,
    )
    .await
}

pub(super) async fn upgrade(
    tools: &ToolsManager,
    params: ToolsUpgradeParams,
) -> DaemonResult<TaskRunResult> {
    let (container, ns_pid, cfg) = tools
        .manager
        .running_target(params.container.as_deref())
        .await?;
    let lock_guard = tools.try_acquire_write_lock(&container).await?;
    let mount_dir = PathBuf::from(&cfg.mount_dir);
    let env = tokio::task::spawn_blocking(move || load_container_tool_env_from_mount(&mount_dir))
        .await
        .map_err(|e| DaemonError::join("tools.upgrade env", e))?;
    let bins = resolve_live_tool_bins(tools, &container, ns_pid, &cfg, &env).await;
    let target_user = resolve_tool_user(&cfg);
    let target_home = resolve_tool_home(&cfg);
    let command = build_upgrade_command(
        params.manager,
        &params.packages,
        params.bump,
        &bins,
        target_user,
        &target_home,
    )?;
    let run_user = task_user_for_manager(params.manager, target_user);

    launch_locked_task(
        tools, container, command, env, "upgrade", &run_user, lock_guard,
    )
    .await
}

pub(super) async fn launch_locked_task(
    tools: &ToolsManager,
    container: String,
    command: Vec<String>,
    env: std::collections::BTreeMap<String, String>,
    action: &'static str,
    run_user: &str,
    lock_guard: OwnedMutexGuard<()>,
) -> DaemonResult<TaskRunResult> {
    let hub = Arc::clone(&tools.event_hub);
    let cid = container.clone();
    let on_exit = Box::new(move |exit_code: i32, timed_out: bool| {
        drop(lock_guard);
        let reason = if exit_code == 0 && !timed_out {
            format!("{action}_completed")
        } else {
            format!("{action}_failed")
        };
        emit_tools_event(&hub, cid, &reason, None);
    });

    let res = tools
        .task_runner
        .run_task_with_options(
            TaskRunParams {
                container: Some(container.clone()),
                command,
                cwd: None,
                user: Some(run_user.to_owned()),
                timeout_secs: Some(TOOLS_TASK_TIMEOUT_SECS),
            },
            TaskRunOptions {
                env,
                on_exit: Some(on_exit),
            },
        )
        .await?;

    emit_tools_event(
        &tools.event_hub,
        container,
        &format!("{action}_started"),
        Some(res.task_id.clone()),
    );
    Ok(res)
}

fn emit_tools_event(hub: &EventHub, container: String, reason: &str, task_id: Option<String>) {
    let payload = serde_json::to_value(ToolsStateChangedPayload {
        container,
        reason: reason.to_owned(),
        task_id,
    })
    .ok();
    hub.emit(EventEnvelope::new(events::TOOLS_STATE_CHANGED, payload));
}
