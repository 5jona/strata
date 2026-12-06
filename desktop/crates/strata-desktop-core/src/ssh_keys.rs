//! Local PC `~/.ssh` and Windows WSL public key discovery, Ed25519 generation, and managed `~/.ssh/config` upsert.

mod config_file;
mod keygen;
mod parse;
pub mod wsl;

pub use config_file::upsert_local_ssh_config_in;
pub use keygen::{generate_local_ed25519_key, generate_local_ed25519_key_in};
pub use parse::canonical_pubkey_material;
use parse::{extract_valid_pubkey_line, parse_pubkey_meta};
pub use wsl::{decode_wsl_output, list_wsl_ssh_pubkeys_from_roots, parse_wsl_distro_list};

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::launcher::SshTarget;

pub(super) const LOCAL_SOURCE_LABEL: &str = "本机";

/// Local or WSL SSH public key discovered for one-click container authorization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSshPublicKey {
    pub filename: String,
    pub path: String,
    pub algorithm: String,
    pub comment: String,
    pub public_key: String,
    pub recommended: bool,
    pub source: String,
    pub sources: Vec<String>,
}

/// Result returned after upserting a managed Host block in `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigUpsertResult {
    pub config_path: String,
    pub host_alias: String,
    pub updated_existing: bool,
}

#[derive(Debug, Error)]
pub enum SshKeyError {
    #[error("unable to locate user home directory for ~/.ssh")]
    HomeDirUnavailable,
    #[error("invalid SSH config value for {0}")]
    InvalidInput(&'static str),
    #[error("I/O error accessing {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("ssh-keygen failed: {0}")]
    KeygenFailed(String),
}

/// Resolves the current user's `~/.ssh` directory across Windows, macOS, and Linux.
pub fn resolve_ssh_dir() -> Result<PathBuf, SshKeyError> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or(SshKeyError::HomeDirUnavailable)?;
    Ok(home.join(".ssh"))
}

/// Lists valid public keys under `~/.ssh/*.pub` and installed WSL distros, deduplicated by key material.
pub fn list_local_ssh_pubkeys() -> Result<Vec<LocalSshPublicKey>, SshKeyError> {
    let home_dir = resolve_ssh_dir();
    let wsl_keys = wsl::discover_wsl_ssh_pubkeys();
    let local_keys = match home_dir {
        Ok(dir) => scan_ssh_dir_strict(&dir, LOCAL_SOURCE_LABEL)?,
        Err(err) if wsl_keys.is_empty() => return Err(err),
        Err(_) => Vec::new(),
    };
    let mut combined = local_keys;
    combined.extend(wsl_keys);
    Ok(deduplicate_and_sort_keys(combined))
}

/// Lists valid public keys in a specific `.ssh` directory (testable without touching user HOME).
pub fn list_local_ssh_pubkeys_in(ssh_dir: &Path) -> Result<Vec<LocalSshPublicKey>, SshKeyError> {
    let keys = scan_ssh_dir_strict(ssh_dir, LOCAL_SOURCE_LABEL)?;
    Ok(deduplicate_and_sort_keys(keys))
}

/// Combines local `.ssh` and explicit WSL root directories, deduplicating identical key material.
pub fn list_all_ssh_pubkeys_with_wsl_roots(
    local_ssh_dir: Option<&Path>,
    wsl_roots: &[(&str, PathBuf)],
) -> Result<Vec<LocalSshPublicKey>, SshKeyError> {
    let mut combined = match local_ssh_dir {
        Some(dir) => scan_ssh_dir_strict(dir, LOCAL_SOURCE_LABEL)?,
        None => Vec::new(),
    };
    combined.extend(list_wsl_ssh_pubkeys_from_roots(wsl_roots));
    Ok(deduplicate_and_sort_keys(combined))
}

pub(super) fn scan_ssh_dir_with_source(ssh_dir: &Path, source: &str) -> Vec<LocalSshPublicKey> {
    scan_ssh_dir_strict(ssh_dir, source).unwrap_or_default()
}

fn scan_ssh_dir_strict(
    ssh_dir: &Path,
    source: &str,
) -> Result<Vec<LocalSshPublicKey>, SshKeyError> {
    if !ssh_dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(ssh_dir).map_err(|source_err| SshKeyError::Io {
        path: ssh_dir.display().to_string(),
        source: source_err,
    })?;

    let mut keys = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("pub") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(key_line) = extract_valid_pubkey_line(&raw) else {
            continue;
        };
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown.pub")
            .to_owned();
        let (algorithm, comment) = parse_pubkey_meta(&key_line, &filename);
        keys.push(LocalSshPublicKey {
            filename,
            path: path.display().to_string(),
            algorithm,
            comment,
            public_key: key_line,
            recommended: false,
            source: source.to_owned(),
            sources: vec![source.to_owned()],
        });
    }
    Ok(keys)
}

fn deduplicate_and_sort_keys(mut keys: Vec<LocalSshPublicKey>) -> Vec<LocalSshPublicKey> {
    keys.sort_by(|a, b| {
        source_priority(&a.source)
            .cmp(&source_priority(&b.source))
            .then_with(|| pubkey_priority(&a.filename).cmp(&pubkey_priority(&b.filename)))
            .then_with(|| a.filename.cmp(&b.filename))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.path.cmp(&b.path))
    });

    let mut groups: Vec<Vec<LocalSshPublicKey>> = Vec::new();
    let mut index_by_material: HashMap<String, usize> = HashMap::new();

    for item in keys {
        let key =
            canonical_pubkey_material(&item.public_key).unwrap_or_else(|| item.public_key.clone());
        if let Some(&idx) = index_by_material.get(&key) {
            groups[idx].push(item);
        } else {
            index_by_material.insert(key, groups.len());
            groups.push(vec![item]);
        }
    }

    let mut result: Vec<LocalSshPublicKey> = groups
        .into_iter()
        .map(|mut group| {
            let mut source_counts: HashMap<String, usize> = HashMap::new();
            for entry in &group {
                *source_counts.entry(entry.source.clone()).or_insert(0) += 1;
            }
            let mut merged_sources = Vec::new();
            let mut seen_labels = HashSet::new();
            for entry in &group {
                let label = if source_counts.get(&entry.source).copied().unwrap_or(0) > 1 {
                    format!("{} ({})", entry.source, entry.filename)
                } else {
                    entry.source.clone()
                };
                if seen_labels.insert(label.clone()) {
                    merged_sources.push(label);
                }
            }
            let mut primary = group.remove(0);
            primary.recommended = false;
            primary.sources = merged_sources;
            primary
        })
        .collect();

    if let Some(first) = result.first_mut() {
        first.recommended = true;
    }
    result
}

/// Upserts a managed Host entry in `~/.ssh/config`, preserving all unrelated entries.
pub fn upsert_local_ssh_config(
    target: &SshTarget,
    alias_override: Option<&str>,
) -> Result<SshConfigUpsertResult, SshKeyError> {
    let dir = resolve_ssh_dir()?;
    upsert_local_ssh_config_in(&dir, target, alias_override)
}

pub(super) fn ensure_ssh_dir(ssh_dir: &Path) -> Result<(), SshKeyError> {
    if !ssh_dir.exists() {
        fs::create_dir_all(ssh_dir).map_err(|source| SshKeyError::Io {
            path: ssh_dir.display().to_string(),
            source,
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(ssh_dir, fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

fn source_priority(source: &str) -> u8 {
    if source == LOCAL_SOURCE_LABEL { 0 } else { 1 }
}

fn pubkey_priority(filename: &str) -> u8 {
    match filename {
        "id_ed25519.pub" => 0,
        "id_ed25519_strata.pub" => 1,
        "id_ecdsa.pub" => 2,
        "id_rsa.pub" => 3,
        _ => 10,
    }
}

#[cfg(test)]
mod tests;
