//! Container `/etc/passwd` + `/etc/group` identity resolution and clean command `execve`.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use strata_protocol::constants::{
    CANONICAL_CONTAINER_ENV, CONTAINER_PROFILE_ENV_PATH, user_container_env,
};

use crate::error::{RuntimeError, RuntimeResult};

/// Resolved `/etc/passwd` + `/etc/group` identity for a container user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerUserIdentity {
    pub(crate) user: String,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
    pub(crate) home: String,
    pub(crate) shell: String,
    pub(crate) supp_gids: Vec<u32>,
}

pub(crate) fn exec_container_command(
    command: &[String],
    term: Option<&str>,
    workdir: Option<&str>,
    extra_env: Option<&BTreeMap<String, String>>,
    identity: &ContainerUserIdentity,
) -> RuntimeResult<Infallible> {
    let Some((program, args)) = command.split_first() else {
        return Err(RuntimeError::InvalidArgument(
            "command must not be empty".to_owned(),
        ));
    };

    let target_dir = workdir.unwrap_or(&identity.home);
    if std::env::set_current_dir(target_dir).is_err()
        && std::env::set_current_dir(&identity.home).is_err()
    {
        let _ = std::env::set_current_dir("/");
    }

    let mut cmd = Command::new(program);
    cmd.args(args).env_clear();
    for (key, val) in CANONICAL_CONTAINER_ENV {
        cmd.env(key, val);
    }
    for (key, val) in user_container_env(&identity.user, &identity.home) {
        cmd.env(key, val);
    }
    let default_shell = if Path::new(&identity.shell).is_file() {
        identity.shell.as_str()
    } else if Path::new("/bin/bash").is_file() {
        "/bin/bash"
    } else {
        "/bin/sh"
    };
    cmd.env("SHELL", default_shell)
        .env("BASH_ENV", CONTAINER_PROFILE_ENV_PATH)
        .env("TERM", term.unwrap_or("xterm-256color"));
    if let Some(vars) = extra_env {
        for (k, v) in vars {
            cmd.env(k, v);
        }
    }

    let err = cmd.exec();
    Err(RuntimeError::Io {
        op: "execve container command",
        source: err,
    })
}

/// Resolves a container username against `/etc/passwd` and `/etc/group`, falling back to `root`.
pub(crate) fn resolve_container_user(requested: Option<&str>) -> ContainerUserIdentity {
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let group = fs::read_to_string("/etc/group").unwrap_or_default();
    resolve_user_from_tables(requested, &passwd, &group)
}

pub(crate) fn resolve_user_from_tables(
    requested: Option<&str>,
    passwd_raw: &str,
    group_raw: &str,
) -> ContainerUserIdentity {
    let target = requested
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("root");

    let parsed = parse_passwd_entry(target, passwd_raw).or_else(|| {
        if target != "root" {
            parse_passwd_entry("root", passwd_raw)
        } else {
            None
        }
    });

    if let Some((user, uid, gid, home, shell)) = parsed {
        let supp_gids = parse_supplementary_gids(&user, gid, group_raw);
        ContainerUserIdentity {
            user,
            uid,
            gid,
            home,
            shell,
            supp_gids,
        }
    } else {
        ContainerUserIdentity {
            user: "root".to_owned(),
            uid: 0,
            gid: 0,
            home: "/root".to_owned(),
            shell: "/bin/sh".to_owned(),
            supp_gids: Vec::new(),
        }
    }
}

fn parse_passwd_entry(
    target: &str,
    passwd_raw: &str,
) -> Option<(String, u32, u32, String, String)> {
    for line in passwd_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.split(':');
        let name = fields.next()?;
        if name != target {
            continue;
        }
        let _pw = fields.next()?;
        let uid = fields.next()?.parse::<u32>().ok()?;
        let gid = fields.next()?.parse::<u32>().ok()?;
        let _gecos = fields.next()?;
        let home = fields.next().filter(|s| !s.is_empty()).unwrap_or("/");
        let shell = fields.next().filter(|s| !s.is_empty()).unwrap_or("/bin/sh");
        return Some((name.to_owned(), uid, gid, home.to_owned(), shell.to_owned()));
    }
    None
}

fn parse_supplementary_gids(user: &str, primary_gid: u32, group_raw: &str) -> Vec<u32> {
    let mut gids = Vec::new();
    for line in group_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        let Ok(gid) = parts[2].trim().parse::<u32>() else {
            continue;
        };
        if gid == primary_gid {
            continue;
        }
        if parts[3].split(',').any(|m| m.trim() == user) && !gids.contains(&gid) {
            gids.push(gid);
        }
    }
    gids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_container_users_and_falls_back_to_root() {
        let passwd = "\
root:x:0:0:root:/root:/bin/bash
ubuntu:x:1000:1000:Ubuntu:/home/ubuntu:/bin/zsh
";
        let group = "\
root:x:0:
sudo:x:27:ubuntu
ubuntu:x:1000:
adm:x:4:ubuntu,syslog
";
        let u = resolve_user_from_tables(Some("ubuntu"), passwd, group);
        assert_eq!(u.user, "ubuntu");
        assert_eq!(u.uid, 1000);
        assert_eq!(u.gid, 1000);
        assert_eq!(u.home, "/home/ubuntu");
        assert_eq!(u.shell, "/bin/zsh");
        assert_eq!(u.supp_gids, vec![27, 4]);

        let fallback = resolve_user_from_tables(Some("missing"), passwd, group);
        assert_eq!(fallback.user, "root");
        assert_eq!(fallback.uid, 0);
        assert_eq!(fallback.home, "/root");
    }
}
