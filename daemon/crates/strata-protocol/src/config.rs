//! Multi-container configuration schema and strict validation rules.

pub mod validate;

use std::collections::BTreeMap;

pub use crate::generated::config::{
    BindMount, ContainerConfig, ContainerServiceRuntime, ContainerServiceSpec, InitMode,
    ServiceDeleteResult, ServiceLogsParams, ServiceLogsResult, ServiceRestartPolicy,
    ServiceSelectorParams, ServiceStateChangedPayload, ServiceStatus, ServiceUpsertParams,
    SideVeilBridgeConfig, SshConfig, StrataConfig, WebConsoleConfig,
};
pub use validate::{ConfigValidationError, validate_container_config, validate_container_id};

use crate::capabilities::CapProfile;
use crate::constants::{
    CONFIG_SCHEMA_VERSION, DEFAULT_CONTAINER_USER, DEFAULT_CONTAINERS_ROOT, DEFAULT_DNS_SERVERS,
    DEFAULT_EXTRA_CHAR_DEVS, DEFAULT_OOM_SCORE_ADJ, DEFAULT_SIDEVEIL_HUB_SOCK,
    DEFAULT_SSH_KEEPALIVE_SECS, DEFAULT_SSH_LISTEN_ADDR, DEFAULT_SSH_PORT, DEFAULT_UID_MAP_COUNT,
    DEFAULT_UID_MAP_START, DEFAULT_WEB_PORT, KERNEL_DIAG_MOUNT_PATHS, SIDEVEIL_PLUGIN_ID,
};

#[allow(clippy::derivable_impls)]
impl Default for InitMode {
    fn default() -> Self {
        Self::Systemd
    }
}

impl Default for WebConsoleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            lan_enabled: false,
            port: DEFAULT_WEB_PORT,
        }
    }
}

impl Default for SideVeilBridgeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hub_sock: DEFAULT_SIDEVEIL_HUB_SOCK.to_owned(),
            plugin_id: SIDEVEIL_PLUGIN_ID.to_owned(),
        }
    }
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            listen_addr: DEFAULT_SSH_LISTEN_ADDR.to_owned(),
            port: DEFAULT_SSH_PORT,
            keepalive_secs: DEFAULT_SSH_KEEPALIVE_SECS,
        }
    }
}

/// Returns the canonical opt-in read-only kernel diagnostic bind mounts.
#[must_use]
pub fn kernel_diag_mounts() -> Vec<BindMount> {
    KERNEL_DIAG_MOUNT_PATHS
        .iter()
        .map(|path| BindMount {
            host_path: (*path).to_owned(),
            container_path: (*path).to_owned(),
            read_only: true,
        })
        .collect()
}

impl Default for StrataConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_SCHEMA_VERSION,
            default_container: None,
            sideveil: SideVeilBridgeConfig::default(),
            web: WebConsoleConfig::default(),
            containers: BTreeMap::new(),
        }
    }
}

impl ContainerConfig {
    /// Constructs a neutral default configuration for the given container ID.
    #[must_use]
    pub fn default_for_id(id: &str) -> Self {
        Self {
            enabled: true,
            auto_start: true,
            image_path: format!("{DEFAULT_CONTAINERS_ROOT}/{id}/rootfs.img"),
            mount_dir: format!("{DEFAULT_CONTAINERS_ROOT}/{id}/mnt"),
            hostname: format!("strata-{id}"),
            ssh: SshConfig::default(),
            oom_score_adj: Some(DEFAULT_OOM_SCORE_ADJ),
            host_bridge: true,
            host_runtime: false,
            bind_data_local_tmp: true,
            extra_char_devs: default_extra_char_devs(),
            extra_mounts: Vec::new(),
            sync_android_dns: true,
            dns_servers: default_dns_list(),
            fsck_on_mount: true,
            noatime: true,
            init_command: Vec::new(),
            init_mode: InitMode::Systemd,
            default_user: DEFAULT_CONTAINER_USER.to_owned(),
            uid_map_start: DEFAULT_UID_MAP_START,
            uid_map_count: DEFAULT_UID_MAP_COUNT,
            services: Vec::new(),
        }
    }

    /// Resolves the effective Linux capability profile for this container.
    #[must_use]
    pub fn cap_profile(&self) -> CapProfile {
        if self.host_runtime {
            CapProfile::FullHostRuntime
        } else if self.host_bridge {
            CapProfile::HostBridge
        } else {
            CapProfile::Isolated
        }
    }

    /// Returns the init command: explicit `init_command`, `/sbin/init` for `InitMode::Systemd`,
    /// or a signal-aware lightweight idle reaper for `InitMode::Lightweight`.
    #[must_use]
    pub fn effective_init_command(&self) -> Vec<String> {
        if !self.init_command.is_empty() {
            return self.init_command.clone();
        }
        match self.init_mode {
            InitMode::Systemd => vec!["/sbin/init".to_owned()],
            InitMode::Lightweight => vec![
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "trap 'exit 0' TERM INT; while :; do sleep 3600 & wait $!; done".to_owned(),
            ],
        }
    }
}

impl StrataConfig {
    /// Resolves an optional container ID to the configured default container (or first container).
    #[must_use]
    pub fn resolve_container_id<'a>(&'a self, requested: Option<&'a str>) -> Option<&'a str> {
        match requested {
            Some(name) if !name.trim().is_empty() => Some(name.trim()),
            _ => self
                .default_container
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| self.containers.keys().next().map(String::as_str)),
        }
    }

    /// Returns `true` if `id` is currently selected as `defaultContainer`.
    #[must_use]
    pub fn is_default_container(&self, id: &str) -> bool {
        self.default_container.as_deref() == Some(id)
    }

    /// Looks up a container configuration by optional ID (defaulting to `default_container`).
    #[must_use]
    pub fn get_container<'a>(
        &'a self,
        requested: Option<&'a str>,
    ) -> Option<(&'a str, &'a ContainerConfig)> {
        let id = self.resolve_container_id(requested)?;
        self.containers
            .get_key_value(id)
            .map(|(k, v)| (k.as_str(), v))
    }

    /// Allocates the next non-overlapping `uidMapStart` slot of size `DEFAULT_UID_MAP_COUNT`.
    #[must_use]
    pub fn next_uid_map_start(&self) -> u32 {
        let mut candidate = DEFAULT_UID_MAP_START;
        loop {
            let Some(cand_end) = candidate.checked_add(DEFAULT_UID_MAP_COUNT) else {
                return candidate;
            };
            let overlaps = self.containers.values().any(|c| {
                let c_end = c.uid_map_start.saturating_add(c.uid_map_count);
                candidate < c_end && c.uid_map_start < cand_end
            });
            if !overlaps {
                return candidate;
            }
            let Some(next) = candidate.checked_add(DEFAULT_UID_MAP_COUNT) else {
                return candidate;
            };
            candidate = next;
        }
    }

    /// Validates all identifiers, paths, bounds, and cross-container conflict invariants.
    pub fn validate(&self) -> Result<(), ConfigValidationError> {
        validate::validate_strata_config(self)
    }
}

fn default_dns_list() -> Vec<String> {
    DEFAULT_DNS_SERVERS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

fn default_extra_char_devs() -> Vec<String> {
    DEFAULT_EXTRA_CHAR_DEVS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

#[cfg(test)]
#[path = "config/tests.rs"]
mod tests;
