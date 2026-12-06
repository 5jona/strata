//! Strict validation rules for container identifiers, paths, hostnames, and cross-container conflicts.

use std::collections::BTreeSet;

use thiserror::Error;

#[path = "validate_helpers.rs"]
mod helpers;
#[path = "validate_service.rs"]
mod service;

pub use service::validate_service_spec;

use helpers::{
    is_disallowed_mount_host_path, is_safe_char_dev_name, is_valid_hostname, is_valid_posix_user,
    normalize_abs_slashes, validate_abs_path,
};

use crate::config::{ContainerConfig, StrataConfig};
use crate::constants::CONFIG_SCHEMA_VERSION;

const MIN_UID_MAP_START: u32 = 65_536;

/// Errors returned when validating a `StrataConfig`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigValidationError {
    #[error("invalid schema version {0}")]
    InvalidSchemaVersion(u32),
    #[error(
        "invalid container id '{0}': must be 2..=32 ASCII [a-z0-9-] chars starting with letter"
    )]
    InvalidContainerId(String),
    #[error("defaultContainer '{0}' is not present in containers map")]
    MissingDefaultContainer(String),
    #[error("container '{container}' has invalid path '{path}': {reason}")]
    InvalidPath {
        container: String,
        path: String,
        reason: &'static str,
    },
    #[error("container '{container}' has invalid hostname '{hostname}'")]
    InvalidHostname { container: String, hostname: String },
    #[error("container '{container}' has invalid defaultUser '{user}'")]
    InvalidDefaultUser { container: String, user: String },
    #[error("container '{container}' has invalid uidMap ({start}..+{count}): {reason}")]
    InvalidUidMap {
        container: String,
        start: u32,
        count: u32,
        reason: &'static str,
    },
    #[error("container '{container}' has invalid oomScoreAdj {value} (expected -1000..=1000)")]
    InvalidOomScoreAdj { container: String, value: i32 },
    #[error("container '{container}' has invalid ssh port {port}")]
    InvalidSshPort { container: String, port: u16 },
    #[error("web console has invalid port {0}")]
    InvalidWebPort(u16),
    #[error("container '{container}' has invalid service '{service_id}': {reason}")]
    InvalidService {
        container: String,
        service_id: String,
        reason: &'static str,
    },
    #[error("container '{container}' has disallowed character device '{dev}'")]
    InvalidCharDev { container: String, dev: String },
    #[error("duplicate imagePath '{0}' across multiple containers")]
    DuplicateImagePath(String),
    #[error("duplicate mountDir '{0}' across multiple containers")]
    DuplicateMountDir(String),
    #[error("multiple auto-start containers share SSH bind {listen_addr}:{port}")]
    DuplicateSshPort { listen_addr: String, port: u16 },
    #[error("containers '{first}' and '{second}' have overlapping uidMap ranges")]
    OverlappingUidMap { first: String, second: String },
}

/// Validates a container identifier for safe use in cgroups, hostnames, and filenames.
pub fn validate_container_id(id: &str) -> Result<(), ConfigValidationError> {
    let bytes = id.as_bytes();
    if bytes.len() < 2 || bytes.len() > 32 {
        return Err(ConfigValidationError::InvalidContainerId(id.to_owned()));
    }
    if !bytes[0].is_ascii_lowercase() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return Err(ConfigValidationError::InvalidContainerId(id.to_owned()));
    }
    let mut prev_dash = false;
    for &b in bytes {
        let is_dash = b == b'-';
        if !(b.is_ascii_lowercase() || b.is_ascii_digit() || is_dash) {
            return Err(ConfigValidationError::InvalidContainerId(id.to_owned()));
        }
        if is_dash && prev_dash {
            return Err(ConfigValidationError::InvalidContainerId(id.to_owned()));
        }
        prev_dash = is_dash;
    }
    Ok(())
}

/// Validates a POSIX container username (`^[a-z_][a-z0-9_-]{0,31}$`).
#[must_use]
pub fn validate_default_user(user: &str) -> bool {
    is_valid_posix_user(user)
}

/// Validates a complete `StrataConfig`, checking every container and cross-container uniqueness.
pub fn validate_strata_config(cfg: &StrataConfig) -> Result<(), ConfigValidationError> {
    if cfg.version != CONFIG_SCHEMA_VERSION {
        return Err(ConfigValidationError::InvalidSchemaVersion(cfg.version));
    }
    if cfg.web.enabled && cfg.web.port == 0 {
        return Err(ConfigValidationError::InvalidWebPort(cfg.web.port));
    }
    if let Some(default_id) = cfg.default_container.as_deref() {
        validate_container_id(default_id)?;
        if !cfg.containers.contains_key(default_id) {
            return Err(ConfigValidationError::MissingDefaultContainer(
                default_id.to_owned(),
            ));
        }
    }

    let mut seen_images = BTreeSet::new();
    let mut seen_mounts = BTreeSet::new();
    let mut seen_ssh_binds = BTreeSet::new();
    let mut uid_ranges: Vec<(u32, u32, &str)> = Vec::with_capacity(cfg.containers.len());

    for (id, entry) in &cfg.containers {
        validate_container_id(id)?;
        validate_container_config(id, entry)?;

        if !seen_images.insert(entry.image_path.as_str()) {
            return Err(ConfigValidationError::DuplicateImagePath(
                entry.image_path.clone(),
            ));
        }
        if !seen_mounts.insert(entry.mount_dir.as_str()) {
            return Err(ConfigValidationError::DuplicateMountDir(
                entry.mount_dir.clone(),
            ));
        }
        if entry.enabled && entry.auto_start && entry.ssh.enabled {
            let bind = (entry.ssh.listen_addr.as_str(), entry.ssh.port);
            if !seen_ssh_binds.insert(bind) {
                return Err(ConfigValidationError::DuplicateSshPort {
                    listen_addr: entry.ssh.listen_addr.clone(),
                    port: entry.ssh.port,
                });
            }
        }
        let end = entry.uid_map_start.saturating_add(entry.uid_map_count);
        uid_ranges.push((entry.uid_map_start, end, id.as_str()));
    }

    uid_ranges.sort_unstable_by_key(|&(start, end, _)| (start, end));
    for pair in uid_ranges.windows(2) {
        let (_, prev_end, prev_id) = pair[0];
        let (cur_start, _, cur_id) = pair[1];
        if prev_end > cur_start {
            return Err(ConfigValidationError::OverlappingUidMap {
                first: prev_id.to_owned(),
                second: cur_id.to_owned(),
            });
        }
    }
    Ok(())
}

/// Validates a single container's paths, hostname, user, UID map, OOM score, SSH port, char devices, mounts, and services.
pub fn validate_container_config(
    id: &str,
    cfg: &ContainerConfig,
) -> Result<(), ConfigValidationError> {
    validate_abs_path(id, &cfg.image_path)?;
    validate_abs_path(id, &cfg.mount_dir)?;
    if !is_valid_hostname(&cfg.hostname) {
        return Err(ConfigValidationError::InvalidHostname {
            container: id.to_owned(),
            hostname: cfg.hostname.clone(),
        });
    }
    if !is_valid_posix_user(&cfg.default_user) {
        return Err(ConfigValidationError::InvalidDefaultUser {
            container: id.to_owned(),
            user: cfg.default_user.clone(),
        });
    }
    validate_uid_map(id, cfg.uid_map_start, cfg.uid_map_count)?;
    if let Some(adj) = cfg.oom_score_adj
        && !(-1000..=1000).contains(&adj)
    {
        return Err(ConfigValidationError::InvalidOomScoreAdj {
            container: id.to_owned(),
            value: adj,
        });
    }
    if cfg.ssh.enabled && cfg.ssh.port == 0 {
        return Err(ConfigValidationError::InvalidSshPort {
            container: id.to_owned(),
            port: cfg.ssh.port,
        });
    }
    for dev in &cfg.extra_char_devs {
        if !is_safe_char_dev_name(dev) {
            return Err(ConfigValidationError::InvalidCharDev {
                container: id.to_owned(),
                dev: dev.clone(),
            });
        }
    }
    for bm in &cfg.extra_mounts {
        validate_abs_path(id, &bm.host_path)?;
        validate_abs_path(id, &bm.container_path)?;
        if is_disallowed_mount_host_path(bm) {
            return Err(ConfigValidationError::InvalidPath {
                container: id.to_owned(),
                path: bm.host_path.clone(),
                reason: "disallowed sensitive host mount path (/dev, /proc, /sys, /data/adb)",
            });
        }
        if normalize_abs_slashes(&bm.container_path) == "/" {
            return Err(ConfigValidationError::InvalidPath {
                container: id.to_owned(),
                path: bm.container_path.clone(),
                reason: "container mount target must not be '/'",
            });
        }
    }
    let mut seen_services = BTreeSet::new();
    for svc in &cfg.services {
        validate_service_spec(id, svc)?;
        if !seen_services.insert(svc.id.as_str()) {
            return Err(ConfigValidationError::InvalidService {
                container: id.to_owned(),
                service_id: svc.id.clone(),
                reason: "duplicate service id",
            });
        }
    }
    Ok(())
}

fn validate_uid_map(id: &str, start: u32, count: u32) -> Result<(), ConfigValidationError> {
    if count == 0 {
        return Err(ConfigValidationError::InvalidUidMap {
            container: id.to_owned(),
            start,
            count,
            reason: "uidMapCount must be greater than 0",
        });
    }
    if start < MIN_UID_MAP_START {
        return Err(ConfigValidationError::InvalidUidMap {
            container: id.to_owned(),
            start,
            count,
            reason: "uidMapStart must be >= 65536 to stay isolated from host UIDs",
        });
    }
    if start.checked_add(count).is_none() {
        return Err(ConfigValidationError::InvalidUidMap {
            container: id.to_owned(),
            start,
            count,
            reason: "uidMapStart + uidMapCount overflows u32",
        });
    }
    Ok(())
}
