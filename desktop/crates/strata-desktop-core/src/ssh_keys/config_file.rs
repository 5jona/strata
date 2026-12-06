//! Atomic `~/.ssh/config` managed Host block upsert helpers.

use std::fs;
use std::path::Path;

use crate::launcher::SshTarget;

use super::{SshConfigUpsertResult, SshKeyError, ensure_ssh_dir};

/// Upserts a managed Host entry in `<ssh_dir>/config` atomically.
pub fn upsert_local_ssh_config_in(
    ssh_dir: &Path,
    target: &SshTarget,
    alias_override: Option<&str>,
) -> Result<SshConfigUpsertResult, SshKeyError> {
    ensure_ssh_dir(ssh_dir)?;
    let raw_alias = alias_override
        .or(target.alias.as_deref())
        .unwrap_or("strata-container");
    let alias = validate_ssh_token(raw_alias, "alias")?;
    let host = validate_ssh_token(&target.host, "host")?;
    let user = validate_ssh_token(&target.user, "user")?;
    if target.port == 0 {
        return Err(SshKeyError::InvalidInput("port"));
    }

    let start_marker = format!("# >>> strata:{alias}");
    let end_marker = format!("# <<< strata:{alias}");
    let block = format!(
        "{start_marker}\n\
         Host {alias}\n\
         \x20   HostName {host}\n\
         \x20   Port {}\n\
         \x20   User {user}\n\
         \x20   StrictHostKeyChecking accept-new\n\
         \x20   ServerAliveInterval 30\n\
         {end_marker}",
        target.port
    );

    let config_path = ssh_dir.join("config");
    let existing = if config_path.exists() {
        fs::read_to_string(&config_path).map_err(|source| SshKeyError::Io {
            path: config_path.display().to_string(),
            source,
        })?
    } else {
        String::new()
    };

    let (next_content, updated_existing) =
        merge_managed_block(&existing, &start_marker, &end_marker, &block);
    write_atomic(&config_path, &next_content)?;

    Ok(SshConfigUpsertResult {
        config_path: config_path.display().to_string(),
        host_alias: alias,
        updated_existing,
    })
}

fn validate_ssh_token(raw: &str, field: &'static str) -> Result<String, SshKeyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '#' | '"' | '\'' | ';' | '`')
        })
    {
        return Err(SshKeyError::InvalidInput(field));
    }
    Ok(trimmed.to_owned())
}

fn merge_managed_block(
    existing: &str,
    start_marker: &str,
    end_marker: &str,
    block: &str,
) -> (String, bool) {
    let mut lines: Vec<&str> = Vec::new();
    let mut in_block = false;
    let mut replaced = false;

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed == start_marker {
            in_block = true;
            if !replaced {
                lines.push(block);
                replaced = true;
            }
            continue;
        }
        if in_block {
            if trimmed == end_marker {
                in_block = false;
            }
            continue;
        }
        lines.push(line);
    }

    if replaced {
        let mut out = lines.join("\n");
        if !out.ends_with('\n') {
            out.push('\n');
        }
        return (out, true);
    }

    let trimmed_end = existing.trim_end_matches(['\r', '\n']);
    let out = if trimmed_end.is_empty() {
        format!("{block}\n")
    } else {
        format!("{trimmed_end}\n\n{block}\n")
    };
    (out, false)
}

fn write_atomic(path: &Path, content: &str) -> Result<(), SshKeyError> {
    let tmp = path.with_extension("strata.tmp");
    fs::write(&tmp, content).map_err(|source| SshKeyError::Io {
        path: tmp.display().to_string(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path).map_err(|source| SshKeyError::Io {
        path: path.display().to_string(),
        source,
    })?;
    Ok(())
}
