//! CLI argument parsers for `strata tools` subcommands.

use strata_protocol::rpc::{
    ToolGroupKind, ToolManagerKind, ToolsListParams, ToolsUninstallParams, ToolsUpgradeParams,
};

pub(super) fn parse_list_args(
    container: Option<String>,
    args: &[String],
) -> Result<ToolsListParams, String> {
    let mut p = ToolsListParams {
        container,
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--group" => p.group = Some(parse_group(next_val(args, &mut i, "--group")?)?),
            "--outdated" => p.check_outdated = true,
            other => return Err(format!("unknown tools list flag '{other}'")),
        }
        i += 1;
    }
    Ok(p)
}

pub(super) fn parse_uninstall_args(
    container: Option<String>,
    args: &[String],
) -> Result<ToolsUninstallParams, String> {
    let mut manager = ToolManagerKind::Mise;
    let mut packages = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--manager" | "-m" => manager = parse_manager(next_val(args, &mut i, "--manager")?)?,
            val if val.starts_with('-') => return Err(format!("unknown flag '{val}'")),
            pkg => packages.push(pkg.to_owned()),
        }
        i += 1;
    }
    if packages.is_empty() {
        return Err(
            "usage: strata tools uninstall [--manager mise|uv|apt|apk|pacman|dnf] <pkg...>"
                .to_owned(),
        );
    }
    Ok(ToolsUninstallParams {
        container,
        manager,
        packages,
    })
}

pub(super) fn parse_upgrade_args(
    container: Option<String>,
    args: &[String],
) -> Result<ToolsUpgradeParams, String> {
    let mut p = ToolsUpgradeParams {
        container,
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--manager" | "-m" => {
                p.manager = Some(parse_manager(next_val(args, &mut i, "--manager")?)?);
            }
            "--bump" => p.bump = true,
            val if val.starts_with('-') => return Err(format!("unknown flag '{val}'")),
            pkg => p.packages.push(pkg.to_owned()),
        }
        i += 1;
    }
    Ok(p)
}

fn next_val<'a>(args: &'a [String], idx: &mut usize, flag: &str) -> Result<&'a str, String> {
    let val = args
        .get(*idx + 1)
        .ok_or_else(|| format!("missing value for {flag}"))?;
    *idx += 1;
    Ok(val.as_str())
}

fn parse_manager(raw: &str) -> Result<ToolManagerKind, String> {
    match raw {
        "mise" => Ok(ToolManagerKind::Mise),
        "uv" => Ok(ToolManagerKind::Uv),
        "apt" => Ok(ToolManagerKind::Apt),
        "apk" => Ok(ToolManagerKind::Apk),
        "pacman" => Ok(ToolManagerKind::Pacman),
        "dnf" => Ok(ToolManagerKind::Dnf),
        _ => Err(format!(
            "unknown --manager '{raw}' (expected mise|uv|apt|apk|pacman|dnf)"
        )),
    }
}

fn parse_group(raw: &str) -> Result<ToolGroupKind, String> {
    match raw {
        "core-bridge" => Ok(ToolGroupKind::CoreBridge),
        "mise-runtimes" => Ok(ToolGroupKind::MiseRuntimes),
        "cli-dev" => Ok(ToolGroupKind::CliDev),
        "diagnostics" => Ok(ToolGroupKind::Diagnostics),
        "python-uv" => Ok(ToolGroupKind::PythonUv),
        _ => Err(format!("unknown --group '{raw}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uninstall_and_upgrade_flags() {
        let uninst = parse_uninstall_args(
            Some("main".to_owned()),
            &[
                "--manager".to_owned(),
                "apt".to_owned(),
                "sqlite3".to_owned(),
            ],
        )
        .expect("parse uninstall");
        assert_eq!(uninst.manager, ToolManagerKind::Apt);
        assert_eq!(uninst.packages, vec!["sqlite3"]);

        let upg = parse_upgrade_args(
            None,
            &[
                "-m".to_owned(),
                "apk".to_owned(),
                "--bump".to_owned(),
                "ripgrep".to_owned(),
            ],
        )
        .expect("parse upgrade");
        assert_eq!(upg.manager, Some(ToolManagerKind::Apk));
        assert!(upg.bump);
        assert_eq!(upg.packages, vec!["ripgrep"]);
    }
}
