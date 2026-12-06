//! System package manager inventory and outdated-check helpers (`apt`, `apk`, `pacman`, `dnf`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use strata_protocol::ContainerConfig;
use strata_protocol::rpc::{InstalledToolItem, ToolManagerKind};

use crate::tools::ToolsManager;
use crate::tools::exec::{
    ExecOutput, run_container_command_as_user, run_container_command_bounded,
};
use crate::tools::status_parsers_sys::{parse_dpkg_query, parse_generic_sys_pkg_lines};

/// Parses explicitly requested package names from `/var/log/apt/history.log`, ignoring `, automatic)` deps.
pub(super) fn parse_apt_history_manual_pkgs(raw: &str) -> BTreeSet<String> {
    let mut pkgs = BTreeSet::new();
    for line in raw.lines() {
        let Some(rest) = line.trim_start().strip_prefix("Install:") else {
            continue;
        };
        let (mut depth, mut start) = (0usize, 0usize);
        for (idx, ch) in rest.char_indices() {
            match ch {
                '(' => depth = depth.saturating_add(1),
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    record_apt_install_entry(&rest[start..idx], &mut pkgs);
                    start = idx + 1;
                }
                _ => {}
            }
        }
        record_apt_install_entry(&rest[start..], &mut pkgs);
    }
    pkgs
}

fn record_apt_install_entry(entry: &str, out: &mut BTreeSet<String>) {
    let trimmed = entry.trim();
    if trimmed.is_empty() || trimmed.contains(", automatic)") {
        return;
    }
    let pkg = trimmed
        .split_whitespace()
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim();
    if !pkg.is_empty() {
        out.insert(pkg.to_owned());
    }
}

/// Parses available package updates (`name -> latest_version`) from native system manager output.
pub(super) fn parse_sys_outdated(raw: &str, manager: ToolManagerKind) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match manager {
            ToolManagerKind::Apt if line.contains("[upgradable from:") => {
                let mut cols = line.split_whitespace();
                if let (Some(pkg_suite), Some(latest)) = (cols.next(), cols.next())
                    && let Some((pkg, _)) = pkg_suite.split_once('/')
                {
                    map.insert(pkg.to_owned(), latest.to_owned());
                }
            }
            ToolManagerKind::Apk if line.contains("[upgradable from:") => {
                if let Some(tok) = line.split_whitespace().next()
                    && let Some(pos) = tok
                        .as_bytes()
                        .windows(2)
                        .position(|w| w[0] == b'-' && w[1].is_ascii_digit())
                {
                    map.insert(tok[..pos].to_owned(), tok[pos + 1..].to_owned());
                }
            }
            ToolManagerKind::Pacman => {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 4 && cols[2] == "->" {
                    map.insert(cols[0].to_owned(), cols[3].to_owned());
                }
            }
            ToolManagerKind::Dnf => {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 3 && cols[0].contains('.') {
                    let pkg = cols[0].rsplit_once('.').map_or(cols[0], |(n, _)| n);
                    map.insert(pkg.to_owned(), cols[1].to_owned());
                }
            }
            _ => {}
        }
    }
    map
}

pub(super) struct SysPkgQuery<'a> {
    pub(super) tools: &'a ToolsManager,
    pub(super) container: &'a str,
    pub(super) ns_pid: u32,
    pub(super) cfg: &'a ContainerConfig,
    pub(super) env: &'a BTreeMap<String, String>,
    pub(super) manager: Option<ToolManagerKind>,
    pub(super) check_outdated: bool,
}

impl SysPkgQuery<'_> {
    async fn run_sh(
        &self,
        script: &str,
        timeout_secs: u64,
    ) -> crate::error::DaemonResult<ExecOutput> {
        run_container_command_bounded(
            &self.tools.self_exe,
            self.container,
            self.ns_pid,
            self.cfg,
            vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
            self.env.clone(),
            Duration::from_secs(timeout_secs),
        )
        .await
    }

    async fn run_root_sh(
        &self,
        script: &str,
        timeout_secs: u64,
    ) -> crate::error::DaemonResult<ExecOutput> {
        run_container_command_as_user(
            &self.tools.self_exe,
            self.container,
            self.ns_pid,
            self.cfg,
            "root",
            vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
            self.env.clone(),
            Duration::from_secs(timeout_secs),
        )
        .await
    }
}

pub(super) async fn collect_system_packages(
    ctx: &SysPkgQuery<'_>,
    items: &mut Vec<InstalledToolItem>,
) -> Option<String> {
    let outdated_script = match ctx.manager {
        Some(ToolManagerKind::Apt) => {
            if let Ok(hist) = ctx
                .run_sh(
                    "cat /var/log/apt/history.log.1 /var/log/apt/history.log 2>/dev/null || true",
                    5,
                )
                .await
            {
                let pkgs = parse_apt_history_manual_pkgs(&hist.stdout);
                if !pkgs.is_empty() {
                    let mut cmd = vec![
                        "dpkg-query".to_owned(),
                        "-W".to_owned(),
                        "-f=${Package}\\t${Status}\\t${Version}\\n".to_owned(),
                        "--".to_owned(),
                    ];
                    cmd.extend(pkgs);
                    if let Ok(out) = run_container_command_bounded(
                        &ctx.tools.self_exe,
                        ctx.container,
                        ctx.ns_pid,
                        ctx.cfg,
                        cmd,
                        ctx.env.clone(),
                        Duration::from_secs(6),
                    )
                    .await
                    {
                        items.extend(parse_dpkg_query(&out.stdout));
                    }
                }
            }
            "DEBIAN_FRONTEND=noninteractive apt-get update -qq && apt list --upgradable 2>/dev/null"
        }
        Some(ToolManagerKind::Apk) => {
            if let Ok(out) = ctx
                .run_sh(
                    "awk 'NF{print $1}' /etc/apk/world 2>/dev/null | xargs -r apk info -v 2>/dev/null | sed -E 's/-([0-9][^ ]*)$/\\t\\1/' || true",
                    6,
                )
                .await
            {
                items.extend(parse_generic_sys_pkg_lines(
                    &out.stdout,
                    ToolManagerKind::Apk,
                    "apk",
                ));
            }
            "apk update >/dev/null && apk list -u 2>/dev/null"
        }
        Some(ToolManagerKind::Pacman) => {
            if let Ok(out) = ctx.run_sh("pacman -Qet 2>/dev/null || true", 6).await {
                items.extend(parse_generic_sys_pkg_lines(
                    &out.stdout,
                    ToolManagerKind::Pacman,
                    "pacman",
                ));
            }
            "pacman -Sy >/dev/null && pacman -Qu 2>/dev/null || true"
        }
        Some(ToolManagerKind::Dnf) => {
            if let Ok(out) = ctx
                .run_sh(
                    "dnf repoquery --userinstalled --qf '%{name}\\t%{version}\\n' 2>/dev/null || true",
                    6,
                )
                .await
            {
                items.extend(parse_generic_sys_pkg_lines(
                    &out.stdout,
                    ToolManagerKind::Dnf,
                    "dnf",
                ));
            }
            "dnf check-update -q 2>/dev/null; rc=$?; [ $rc -eq 0 ] || [ $rc -eq 100 ]"
        }
        _ => return None,
    };

    let (Some(manager), true) = (ctx.manager, ctx.check_outdated) else {
        return None;
    };
    match ctx.run_root_sh(outdated_script, 20).await {
        Ok(out) if out.status == 0 => {
            let map = parse_sys_outdated(&out.stdout, manager);
            for item in items.iter_mut() {
                if item.manager == manager
                    && let Some(latest) = map.get(&item.name)
                {
                    item.latest_version = Some(latest.clone());
                    item.outdated = latest != &item.version;
                }
            }
            None
        }
        Ok(out) => Some(format!(
            "system package outdated check failed (status {}): {}",
            out.status,
            out.stderr.lines().next().unwrap_or("unknown error")
        )),
        Err(e) => Some(format!("system package outdated check failed: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apt_history_and_system_outdated_outputs() {
        let hist = "Start-Date: 2026-12-06\nInstall: libdep:arm64 (1.0, automatic), demo-tool:arm64 (2.3.4), second-pkg (1.0)\n";
        let pkgs = parse_apt_history_manual_pkgs(hist);
        assert_eq!(
            pkgs,
            BTreeSet::from(["demo-tool".to_owned(), "second-pkg".to_owned()])
        );

        let apt_up = parse_sys_outdated(
            "Listing...\ndemo-tool/noble-updates 2.4.0 arm64 [upgradable from: 2.3.4]\n",
            ToolManagerKind::Apt,
        );
        assert_eq!(apt_up.get("demo-tool").map(String::as_str), Some("2.4.0"));

        let pac_up = parse_sys_outdated("demo-tool 1.0-1 -> 1.1-1\n", ToolManagerKind::Pacman);
        assert_eq!(pac_up.get("demo-tool").map(String::as_str), Some("1.1-1"));

        let dnf_up = parse_sys_outdated(
            "demo-tool.aarch64  2.0-1.fc41  updates\n",
            ToolManagerKind::Dnf,
        );
        assert_eq!(
            dnf_up.get("demo-tool").map(String::as_str),
            Some("2.0-1.fc41")
        );
    }
}
