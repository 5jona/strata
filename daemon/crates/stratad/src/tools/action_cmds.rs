//! Positional, injection-safe command builders for `install`, `uninstall`, and `upgrade`.

use strata_protocol::rpc::ToolManagerKind;
use strata_protocol::tools::validate_package_list;

use crate::error::{DaemonError, DaemonResult};
pub(super) use crate::tools::action_cmds_mut::{build_uninstall_command, build_upgrade_command};
use crate::tools::discovery::LiveToolBins;

pub(super) fn build_install_command(
    manager: ToolManagerKind,
    packages: &[String],
    pin: bool,
    bins: &LiveToolBins,
) -> DaemonResult<Vec<String>> {
    let mise_bin = bins.mise.as_deref().unwrap_or("mise");
    let uv_bin = bins.uv.as_deref().unwrap_or("uv");
    match manager {
        ToolManagerKind::Mise => {
            let specs = validate_package_list(manager, packages, true)
                .map_err(|e| DaemonError::InvalidParams(e.to_string()))?;
            let mut cmd = vec![mise_bin.to_owned()];
            if pin {
                cmd.push("use".to_owned());
                cmd.push("-g".to_owned());
            } else {
                cmd.push("install".to_owned());
            }
            cmd.push("--yes".to_owned());
            cmd.extend(specs);
            Ok(cmd)
        }
        ToolManagerKind::Uv => {
            let specs = validate_package_list(manager, packages, true)
                .map_err(|e| DaemonError::InvalidParams(e.to_string()))?;
            let mut cmd = vec![
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "set -eu; uv_bin=$1; shift; for p in \"$@\"; do \"$uv_bin\" tool install \"$p\"; done".to_owned(),
                "strata-uv-install".to_owned(),
                uv_bin.to_owned(),
            ];
            cmd.extend(specs);
            Ok(cmd)
        }
        ToolManagerKind::Apt => sys_install_cmd(
            manager,
            packages,
            "set -eu; export DEBIAN_FRONTEND=noninteractive; apt-get update && apt-get install -y --no-install-recommends -- \"$@\"",
            "strata-apt-install",
        ),
        ToolManagerKind::Apk => sys_install_cmd(
            manager,
            packages,
            "set -eu; apk add --no-cache -- \"$@\"",
            "strata-apk-install",
        ),
        ToolManagerKind::Pacman => sys_install_cmd(
            manager,
            packages,
            "set -eu; pacman -Sy --noconfirm --needed -- \"$@\"",
            "strata-pacman-install",
        ),
        ToolManagerKind::Dnf => sys_install_cmd(
            manager,
            packages,
            "set -eu; dnf install -y -- \"$@\"",
            "strata-dnf-install",
        ),
        ToolManagerKind::System | ToolManagerKind::Manual => Err(DaemonError::InvalidParams(
            "system/manual binaries cannot be installed via tools.install".to_owned(),
        )),
    }
}

fn sys_install_cmd(
    manager: ToolManagerKind,
    packages: &[String],
    script: &str,
    argv0: &str,
) -> DaemonResult<Vec<String>> {
    let specs = validate_package_list(manager, packages, true)
        .map_err(|e| DaemonError::InvalidParams(e.to_string()))?;
    let mut cmd = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        script.to_owned(),
        argv0.to_owned(),
    ];
    cmd.extend(specs);
    Ok(cmd)
}
