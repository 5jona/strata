//! Layout, systemd PID 1, `USER_NS`, `devpts`, `sshd`, and `host-exec` diagnostics (`tools.doctor`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use strata_protocol::ContainerConfig;
use strata_protocol::capabilities::InitMode;
use strata_protocol::constants::{
    CONTAINER_ETC_ENVIRONMENT_PATH, CONTAINER_HOST_EXEC_SOCK, CONTAINER_LAYOUT_PATH,
    CONTAINER_LAYOUT_SCHEMA_VERSION, CONTAINER_PROFILE_ENV_PATH,
};
use strata_protocol::rpc::{
    ToolDiagnosticItem, ToolDiagnosticStatus, ToolsDoctorParams, ToolsDoctorResult,
};
use strata_sys::mount;
use strata_sys::rootfs_io::RootDir;

use crate::error::{DaemonError, DaemonResult};
use crate::tools::ToolsManager;
use crate::tools::discovery::resolve_live_tool_bins;
use crate::tools::exec::{
    load_container_tool_env_from_mount, read_root_utf8, run_container_command_bounded,
};

pub(super) async fn query_doctor(
    tools: &ToolsManager,
    params: ToolsDoctorParams,
) -> DaemonResult<ToolsDoctorResult> {
    let (container, entry, _) = tools
        .manager
        .resolve_container(params.container.as_deref())
        .await?;
    let mount_dir = PathBuf::from(&entry.mount_dir);
    let cfg_clone = entry.clone();

    let mut items =
        tokio::task::spawn_blocking(move || collect_host_diagnostics(&mount_dir, &cfg_clone))
            .await
            .map_err(|e| DaemonError::join("tools.doctor fs join", e))?;

    let mut mise_doctor_json = None;
    if let Ok((_, ns_pid, cfg)) = tools.manager.running_target(Some(&container)).await {
        let mdir = PathBuf::from(&cfg.mount_dir);
        let env = tokio::task::spawn_blocking(move || load_container_tool_env_from_mount(&mdir))
            .await
            .map_err(|e| DaemonError::join("tools.doctor env join", e))?;
        let bins = resolve_live_tool_bins(tools, &container, ns_pid, &cfg, &env).await;

        if let Ok(rt_out) = run_container_command_bounded(
            &tools.self_exe,
            &container,
            ns_pid,
            &cfg,
            vec![
                "/bin/sh".to_owned(),
                "-lc".to_owned(),
                format!(
                    "printf 'PID1=%s\\nUIDMAP=%s\\nDEV=%s\\nSOCK=%s\\nMISE=%s\\nPATH=%s\\n' \
                     \"$(ps -p 1 -o comm= 2>/dev/null || true)\" \
                     \"$(head -n1 /proc/self/uid_map 2>/dev/null || true)\" \
                     \"$(stat -f -c %T /dev/pts 2>/dev/null || true)\" \
                     \"$(test -S {CONTAINER_HOST_EXEC_SOCK} && echo ok || echo no)\" \
                     \"$(command -v mise || true)\" \
                     \"$PATH\""
                ),
            ],
            env.clone(),
            Duration::from_secs(4),
        )
        .await
        {
            collect_live_runtime_diagnostics(&rt_out.stdout, &cfg, &mut items);
        }

        if let Some(mise_bin) = bins.mise
            && let Ok(doc_out) = run_container_command_bounded(
                &tools.self_exe,
                &container,
                ns_pid,
                &cfg,
                vec![mise_bin, "doctor".to_owned(), "--json".to_owned()],
                env,
                Duration::from_secs(6),
            )
            .await
        {
            let raw_json = doc_out.stdout.trim();
            if !raw_json.is_empty() {
                if let Some(diag) = parse_mise_doctor_json(raw_json) {
                    items.push(diag);
                }
                mise_doctor_json = Some(raw_json.to_owned());
            }
        }
    }

    let ok = !items
        .iter()
        .any(|i| i.status == ToolDiagnosticStatus::Error);
    Ok(ToolsDoctorResult {
        container,
        ok,
        items,
        mise_doctor_json,
    })
}

fn collect_live_runtime_diagnostics(
    stdout: &str,
    cfg: &ContainerConfig,
    items: &mut Vec<ToolDiagnosticItem>,
) {
    let field = |prefix: &str| -> String {
        stdout
            .lines()
            .find_map(|l| l.strip_prefix(prefix))
            .unwrap_or("")
            .trim()
            .to_owned()
    };

    let pid1 = field("PID1=");
    if cfg.init_mode == InitMode::Systemd {
        let is_systemd = pid1.contains("systemd") || pid1 == "init";
        items.push(ToolDiagnosticItem {
            id: "systemd-pid1".to_owned(),
            category: "runtime".to_owned(),
            status: if is_systemd {
                ToolDiagnosticStatus::Ok
            } else {
                ToolDiagnosticStatus::Warn
            },
            summary: format!(
                "Container PID 1: {}",
                if pid1.is_empty() { "unknown" } else { &pid1 }
            ),
            remediation: (!is_systemd).then(|| {
                "Verify /sbin/init exists and kernel PID_NS/USER_NS are enabled".to_owned()
            }),
        });
    }

    if !cfg.host_runtime {
        let uidmap = field("UIDMAP=");
        let userns_ok = !uidmap.is_empty() && !uidmap.ends_with(" 0 4294967295");
        items.push(ToolDiagnosticItem {
            id: "userns-mapping".to_owned(),
            category: "isolation".to_owned(),
            status: if userns_ok {
                ToolDiagnosticStatus::Ok
            } else {
                ToolDiagnosticStatus::Error
            },
            summary: format!(
                "USER_NS uid_map: {}",
                if uidmap.is_empty() {
                    "unavailable"
                } else {
                    &uidmap
                }
            ),
            remediation: (!userns_ok)
                .then(|| "Enable CONFIG_USER_NS and idmapped mounts on the kernel".to_owned()),
        });
    }

    let devpts = field("DEV=");
    items.push(ToolDiagnosticItem {
        id: "devpts-newinstance".to_owned(),
        category: "runtime".to_owned(),
        status: if devpts == "devpts" {
            ToolDiagnosticStatus::Ok
        } else {
            ToolDiagnosticStatus::Warn
        },
        summary: format!(
            "/dev/pts filesystem: {}",
            if devpts.is_empty() {
                "unknown"
            } else {
                &devpts
            }
        ),
        remediation: (devpts != "devpts")
            .then(|| "Restart container to mount container-owned devpts newinstance".to_owned()),
    });

    if cfg.host_bridge {
        let sock_ok = field("SOCK=") == "ok";
        items.push(ToolDiagnosticItem {
            id: "host-exec-socket".to_owned(),
            category: "bridge".to_owned(),
            status: if sock_ok {
                ToolDiagnosticStatus::Ok
            } else {
                ToolDiagnosticStatus::Warn
            },
            summary: if sock_ok {
                format!("host-exec bridge socket ready at {CONTAINER_HOST_EXEC_SOCK}")
            } else {
                format!("host-exec socket missing at {CONTAINER_HOST_EXEC_SOCK}")
            },
            remediation: (!sock_ok).then(|| {
                "Restart container with hostBridge=true to attach bridge socket".to_owned()
            }),
        });
    }

    let mise_line = field("MISE=");
    let path_line = field("PATH=");
    let has_mise = !mise_line.is_empty();
    let has_shims = path_line.contains("/.local/share/mise/shims")
        || path_line.contains("/opt/strata/mise/shims");
    let path_ok = !path_line.is_empty() && (!has_mise || has_shims);
    items.push(ToolDiagnosticItem {
        id: "login-shell-env".to_owned(),
        category: "environment".to_owned(),
        status: if path_ok {
            ToolDiagnosticStatus::Ok
        } else {
            ToolDiagnosticStatus::Warn
        },
        summary: if has_mise && has_shims {
            format!("Login shell exposes mise ({mise_line}) and shims on PATH")
        } else if !has_mise && !path_line.is_empty() {
            "Login shell PATH initialized (mise not installed)".to_owned()
        } else {
            format!("Login shell PATH/mise incomplete: PATH={path_line}")
        },
        remediation: (has_mise && !has_shims).then(|| {
            "Restart container or source /etc/profile.d/strata-env.sh so mise shims are on PATH"
                .to_owned()
        }),
    });
}

fn collect_host_diagnostics(mount_dir: &Path, cfg: &ContainerConfig) -> Vec<ToolDiagnosticItem> {
    let mut items = Vec::new();
    if !mount::is_ext4_mounted(mount_dir).unwrap_or(false) {
        items.push(ToolDiagnosticItem {
            id: "container-mounted".to_owned(),
            category: "runtime".to_owned(),
            status: ToolDiagnosticStatus::Error,
            summary: "Container rootfs is not mounted".to_owned(),
            remediation: Some("Start the container before running tools diagnostics".to_owned()),
        });
        return items;
    }

    let Ok(root) = RootDir::open(mount_dir) else {
        items.push(ToolDiagnosticItem {
            id: "rootfs-open".to_owned(),
            category: "layout".to_owned(),
            status: ToolDiagnosticStatus::Error,
            summary: "Failed to open container mount directory safely".to_owned(),
            remediation: None,
        });
        return items;
    };

    let layout_ver = read_root_utf8(&root, CONTAINER_LAYOUT_PATH.trim_start_matches('/'))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("schemaVersion")?.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let has_env = root
        .open_file_ro_nofollow(Path::new(
            CONTAINER_PROFILE_ENV_PATH.trim_start_matches('/'),
        ))
        .is_ok()
        && root
            .open_file_ro_nofollow(Path::new(
                CONTAINER_ETC_ENVIRONMENT_PATH.trim_start_matches('/'),
            ))
            .is_ok();
    items.push(ToolDiagnosticItem {
        id: "canonical-layout".to_owned(),
        category: "layout".to_owned(),
        status: if has_env && layout_ver == Some(CONTAINER_LAYOUT_SCHEMA_VERSION) {
            ToolDiagnosticStatus::Ok
        } else {
            ToolDiagnosticStatus::Warn
        },
        summary: if has_env && layout_ver == Some(CONTAINER_LAYOUT_SCHEMA_VERSION) {
            format!("Standard XDG layout schema v{CONTAINER_LAYOUT_SCHEMA_VERSION} verified")
        } else {
            "Container layout metadata or /etc/strata profiles need refresh".to_owned()
        },
        remediation: (!(has_env && layout_ver == Some(CONTAINER_LAYOUT_SCHEMA_VERSION)))
            .then(|| "Run `strata dns` or restart container to refresh layout".to_owned()),
    });

    if cfg.ssh.enabled {
        let has_sshd = root
            .open_file_ro_nofollow(Path::new("usr/sbin/sshd"))
            .is_ok();
        let has_port_conf = root
            .open_file_ro_nofollow(Path::new("etc/ssh/sshd_config.d/90-strata.conf"))
            .is_ok();
        items.push(ToolDiagnosticItem {
            id: "openssh-server".to_owned(),
            category: "ssh".to_owned(),
            status: if has_sshd && has_port_conf {
                ToolDiagnosticStatus::Ok
            } else {
                ToolDiagnosticStatus::Warn
            },
            summary: if has_sshd && has_port_conf {
                format!("OpenSSH server configured for port {}", cfg.ssh.port)
            } else {
                "OpenSSH server binary or 90-strata.conf is missing".to_owned()
            },
            remediation: (!(has_sshd && has_port_conf)).then(|| {
                "Install openssh-server and run `strata dns` to sync port config".to_owned()
            }),
        });
    }

    items
}

pub(super) fn parse_mise_doctor_json(raw: &str) -> Option<ToolDiagnosticItem> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let errors = val
        .get("errors")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let warnings = val
        .get("warnings")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let status = if errors > 0 {
        ToolDiagnosticStatus::Error
    } else if warnings > 0 {
        ToolDiagnosticStatus::Warn
    } else {
        ToolDiagnosticStatus::Ok
    };
    let version = val
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    Some(ToolDiagnosticItem {
        id: "mise-doctor".to_owned(),
        category: "mise".to_owned(),
        status,
        summary: format!("mise {version}: {errors} error(s), {warnings} warning(s)"),
        remediation: (errors > 0)
            .then(|| "Check miseDoctorJson or run `mise doctor` inside container".to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mise_doctor_json_reads_errors_even_on_nonzero_exit() {
        let raw = r#"{"version":"2025.4.0","errors":["shim missing"],"warnings":["age"]}"#;
        let item = parse_mise_doctor_json(raw).expect("parse doctor");
        assert_eq!(item.status, ToolDiagnosticStatus::Error);
        assert!(item.summary.contains("1 error(s), 1 warning(s)"));
    }
}
