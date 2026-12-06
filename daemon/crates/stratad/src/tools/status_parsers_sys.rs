//! System package (`dpkg`/`apk`/`pacman`/`rpm`) and manual CLI output parsers + unit tests.

use std::collections::{BTreeMap, BTreeSet};

use strata_protocol::rpc::{InstalledToolItem, ToolGroupKind, ToolInstallSource, ToolManagerKind};

use crate::tools::classify::is_core_system_package;
use crate::tools::discovery::classify_source;

pub(super) fn parse_dpkg_query(raw: &str) -> Vec<InstalledToolItem> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != 3 || !parts[1].split_whitespace().any(|w| w == "installed") {
            continue;
        }
        let name = parts[0].trim();
        let version = parts[2].trim();
        let group = if is_core_system_package(name) {
            ToolGroupKind::CoreBridge
        } else {
            ToolGroupKind::Discovered
        };
        out.push(InstalledToolItem {
            id: format!("apt:{name}"),
            name: name.to_owned(),
            manager: ToolManagerKind::Apt,
            group,
            version: version.to_owned(),
            requested_version: None,
            latest_version: None,
            outdated: false,
            backend: Some("apt".to_owned()),
            install_path: None,
            source_path: None,
            source: Some(ToolInstallSource::System),
            active: true,
            installed: true,
            broken: false,
        });
    }
    out
}

pub(super) fn parse_generic_sys_pkg_lines(
    raw: &str,
    manager: ToolManagerKind,
    backend_tag: &str,
) -> Vec<InstalledToolItem> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (name, version) = if let Some((n, v)) = trimmed.split_once('\t') {
            (n.trim(), v.trim())
        } else if let Some((n, v)) = trimmed.split_once(' ') {
            (n.trim(), v.trim())
        } else {
            continue;
        };
        if name.is_empty() || version.is_empty() {
            continue;
        }
        let group = if is_core_system_package(name) {
            ToolGroupKind::CoreBridge
        } else {
            ToolGroupKind::Discovered
        };
        out.push(InstalledToolItem {
            id: format!("{backend_tag}:{name}"),
            name: name.to_owned(),
            manager,
            group,
            version: version.to_owned(),
            requested_version: None,
            latest_version: None,
            outdated: false,
            backend: Some(backend_tag.to_owned()),
            install_path: None,
            source_path: None,
            source: Some(ToolInstallSource::System),
            active: true,
            installed: true,
            broken: false,
        });
    }
    out
}

/// Extracts a clean version token from a `--version` line (e.g. `"2026.12.3 linux-arm64"` -> `"2026.12.3"`).
pub(super) fn normalize_probed_version(raw: Option<&str>) -> String {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "installed".to_owned();
    };
    for tok in trimmed.split_whitespace() {
        let stripped = tok.strip_prefix(['v', 'V']).unwrap_or(tok);
        if stripped.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return stripped.to_owned();
        }
    }
    trimmed
        .split_whitespace()
        .next()
        .unwrap_or("installed")
        .to_owned()
}

fn is_managed_tool_target(resolved_path: &str) -> bool {
    resolved_path.contains("/mise/shims/")
        || resolved_path.contains("/mise/installs/")
        || resolved_path.contains("/uv/tools/")
        || resolved_path.contains("/uv/python/")
        || resolved_path.contains("/opt/strata/mise/")
}

pub(super) fn parse_manual_bins(
    raw: &str,
    already_seen: &BTreeSet<String>,
    probed_bins: &BTreeMap<String, (String, Option<String>)>,
) -> Vec<InstalledToolItem> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for line in raw.lines() {
        let mut parts = line.trim().splitn(3, '|');
        let (Some(name), Some(path)) = (parts.next(), parts.next()) else {
            continue;
        };
        let resolved_target = parts.next().unwrap_or(path);
        if name.is_empty()
            || name.starts_with('.')
            || already_seen.contains(name)
            || is_managed_tool_target(resolved_target)
            || !seen.insert(name.to_owned())
        {
            continue;
        }
        let version = probed_bins
            .get(name)
            .and_then(|(_, ver)| ver.as_deref())
            .map_or_else(
                || "installed".to_owned(),
                |ver| normalize_probed_version(Some(ver)),
            );
        out.push(InstalledToolItem {
            id: format!("manual:{name}"),
            name: name.to_owned(),
            manager: ToolManagerKind::Manual,
            group: ToolGroupKind::Discovered,
            version,
            requested_version: None,
            latest_version: None,
            outdated: false,
            backend: Some("manual".to_owned()),
            install_path: Some(path.to_owned()),
            source_path: None,
            source: Some(classify_source(path)),
            active: true,
            installed: true,
            broken: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::status_parsers::{
        parse_mise_ls_json, parse_mise_outdated_json, parse_uv_python_list_json, parse_uv_tool_list,
    };

    #[test]
    fn parsers_handle_mise_uv_dpkg_and_manual_formats() {
        let mise_json = r#"{
            "python": [{"version": "3.12.9", "requested_version": "3.12", "installed": true, "active": true, "install_path": "/root/.local/share/mise/installs/python/3.12.9", "source": {"path": "/root/.config/mise/config.toml"}}],
            "ripgrep": [{"version": "14.1.1", "installed": true, "active": true, "install_path": "/opt/strata/mise/installs/ripgrep/14.1.1", "backend": "aqua:BurntSushi/ripgrep"}]
        }"#;
        let items = parse_mise_ls_json(mise_json, ToolInstallSource::UserInstalled);
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| {
            i.name == "python"
                && i.group == ToolGroupKind::MiseRuntimes
                && i.source == Some(ToolInstallSource::UserInstalled)
        }));
        assert!(items.iter().any(|i| {
            i.name == "ripgrep"
                && i.group == ToolGroupKind::CliDev
                && i.source == Some(ToolInstallSource::StrataManaged)
        }));

        let outdated = parse_mise_outdated_json(
            r#"{"python": {"bump": "3.12.10"}, "node": {"latest": "22.14.0"}}"#,
        );
        assert_eq!(outdated.get("python").map(String::as_str), Some("3.12.10"));
        assert_eq!(outdated.get("node").map(String::as_str), Some("22.14.0"));

        let uv = parse_uv_tool_list(
            "ruff v0.11.2 (/root/.local/share/uv/tools/ruff)\n- ruff\nhttpie v3.2.4\n",
            ToolInstallSource::UserInstalled,
        );
        assert_eq!(uv.len(), 2);
        assert_eq!(uv[0].version, "0.11.2");
        assert_eq!(
            uv[0].install_path.as_deref(),
            Some("/root/.local/share/uv/tools/ruff")
        );

        let uv_py = parse_uv_python_list_json(
            r#"[{"version":"3.12.9","path":"/root/.local/share/uv/python/cpython-3.12.9/bin/python3","symlink":null,"implementation":"cpython"},{"version":"3.12.3","path":"/usr/bin/python3.12","symlink":null,"implementation":"cpython"},{"version":"3.12.3","path":"/usr/bin/python3","symlink":"python3.12","implementation":"cpython"},{"version":"3.13.0","path":null,"implementation":"cpython"}]"#,
        );
        assert_eq!(uv_py.len(), 1);
        assert_eq!(uv_py[0].version, "3.12.9");

        let dpkg =
            parse_dpkg_query("git\tinstall ok installed\t1:2.47.2-0.1\nmissing\tdeinstall\t1.0\n");
        assert_eq!(dpkg.len(), 1);
        assert_eq!(dpkg[0].name, "git");

        let probed = BTreeMap::from([(
            "demo-runtime".to_owned(),
            (
                "/home/user/.local/bin/demo-runtime".to_owned(),
                Some("2025.1.2 linux-arm64 (2025-01-02)".to_owned()),
            ),
        )]);
        let manual = parse_manual_bins(
            "custom-cli|/home/user/.local/bin/custom-cli|/home/user/.local/bin/custom-cli\n\
             demo-runtime|/home/user/.local/bin/demo-runtime|/home/user/.local/bin/demo-runtime\n\
             shimmed-tool|/home/user/.local/bin/shimmed-tool|/home/user/.local/share/mise/shims/shimmed-tool\n\
             uv-shimmed|/home/user/.local/bin/uv-shimmed|/home/user/.local/share/uv/tools/uv-shimmed/bin/uv-shimmed\n\
             .hidden|/home/user/.local/bin/.hidden|/home/user/.local/bin/.hidden\n\
             git|/usr/local/bin/git|/usr/local/bin/git\n",
            &BTreeSet::from(["git".to_owned()]),
            &probed,
        );
        assert_eq!(manual.len(), 2);
        assert_eq!(manual[0].name, "custom-cli");
        assert_eq!(manual[0].version, "installed");
        assert_eq!(manual[0].manager, ToolManagerKind::Manual);
        assert_eq!(manual[1].name, "demo-runtime");
        assert_eq!(manual[1].version, "2025.1.2");

        assert_eq!(
            normalize_probed_version(Some("2025.1.2 linux-arm64 (2025-01-02)")),
            "2025.1.2"
        );
        assert_eq!(
            normalize_probed_version(Some("uv 0.5.0 (abc 2025-01-02)")),
            "0.5.0"
        );
        assert_eq!(normalize_probed_version(Some("tool v2025.1.2")), "2025.1.2");
        assert_eq!(
            normalize_probed_version(Some("custom-build")),
            "custom-build"
        );
        assert_eq!(normalize_probed_version(Some("   ")), "installed");
        assert_eq!(normalize_probed_version(None), "installed");
    }
}
