//! Human-readable output formatters for `strata tools` subcommands.

use strata_protocol::rpc::{ToolGroupKind, ToolManagerKind, ToolsListResult, ToolsStatusResult};

use super::format_bytes;

pub(crate) fn print_tools_status(r: &ToolsStatusResult) {
    println!("container         : {}", r.container);
    println!(
        "layout            : compliant={} (schema={})",
        r.layout_compliant,
        r.layout_schema_version
            .map_or_else(|| "missing".to_owned(), |v| v.to_string())
    );
    println!("home_dir          : {}", r.home_dir);
    println!("mise_config       : {}", r.mise_config_path);
    println!(
        "mise              : {}",
        format_health(r.mise.installed, r.mise.version.as_deref())
    );
    println!(
        "uv                : {}",
        format_health(r.uv.installed, r.uv.version.as_deref())
    );
    println!(
        "apt               : {}",
        format_health(r.apt.installed, r.apt.version.as_deref())
    );
    println!(
        "host-exec         : {}",
        format_health(r.host_exec.installed, r.host_exec.version.as_deref())
    );
    println!(
        "strata-debug      : {}",
        format_health(r.strata_debug.installed, r.strata_debug.version.as_deref())
    );
    println!("installed_tools   : {}", r.installed_tool_count);
    if let Some(mgr) = &r.system_pkg_manager {
        println!("pkg_manager       : {mgr}");
    }
    println!("cache_size        : {}", format_bytes(r.cache_bytes));
    println!("installs_size     : {}", format_bytes(r.installs_bytes));
}

pub(crate) fn print_tools_list(r: &ToolsListResult) {
    if let Some(warn) = &r.outdated_warning {
        eprintln!("warning: {warn}");
    }
    if r.items.is_empty() {
        println!("(no managed tools detected in '{}')", r.container);
        return;
    }
    println!(
        "{:<8} {:<14} {:<18} {:<14} {:<12} STATE",
        "MANAGER", "GROUP", "NAME", "VERSION", "LATEST"
    );
    for item in &r.items {
        let state = if item.outdated {
            "outdated"
        } else if item.broken {
            "broken"
        } else if item.active {
            "active"
        } else {
            "installed"
        };
        println!(
            "{:<8} {:<14} {:<18} {:<14} {:<12} {}",
            manager_label(item.manager),
            group_label(item.group),
            item.name,
            item.version,
            item.latest_version.as_deref().unwrap_or("-"),
            state
        );
    }
}

fn format_health(installed: bool, version: Option<&str>) -> String {
    if !installed {
        "missing".to_owned()
    } else {
        version.unwrap_or("installed").to_owned()
    }
}

fn manager_label(m: ToolManagerKind) -> &'static str {
    match m {
        ToolManagerKind::Mise => "mise",
        ToolManagerKind::Apt => "apt",
        ToolManagerKind::Uv => "uv",
        ToolManagerKind::System => "system",
        ToolManagerKind::Apk => "apk",
        ToolManagerKind::Pacman => "pacman",
        ToolManagerKind::Dnf => "dnf",
        ToolManagerKind::Manual => "manual",
    }
}

fn group_label(g: ToolGroupKind) -> &'static str {
    match g {
        ToolGroupKind::CoreBridge => "core-bridge",
        ToolGroupKind::MiseRuntimes => "mise-runtimes",
        ToolGroupKind::CliDev => "cli-dev",
        ToolGroupKind::Diagnostics => "diagnostics",
        ToolGroupKind::PythonUv => "python-uv",
        ToolGroupKind::Shell => "shell",
        ToolGroupKind::Discovered => "discovered",
    }
}
