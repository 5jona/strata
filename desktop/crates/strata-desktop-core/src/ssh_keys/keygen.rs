//! Non-clobbering Ed25519 SSH keypair generation helpers.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::parse::{extract_valid_pubkey_line, parse_pubkey_meta};
use super::{LOCAL_SOURCE_LABEL, LocalSshPublicKey, SshKeyError, ensure_ssh_dir, resolve_ssh_dir};

/// Generates a passwordless Ed25519 keypair in `~/.ssh` without ever overwriting existing files.
pub fn generate_local_ed25519_key(comment: Option<&str>) -> Result<LocalSshPublicKey, SshKeyError> {
    let dir = resolve_ssh_dir()?;
    generate_local_ed25519_key_in(&dir, comment)
}

/// Generates a non-clobbering Ed25519 keypair inside `ssh_dir`.
pub fn generate_local_ed25519_key_in(
    ssh_dir: &Path,
    comment: Option<&str>,
) -> Result<LocalSshPublicKey, SshKeyError> {
    ensure_ssh_dir(ssh_dir)?;
    let key_path = pick_unused_key_path(ssh_dir);
    let label = sanitize_comment(comment.unwrap_or("strata-desktop"));

    let output = Command::new("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-C", &label, "-f"])
        .arg(&key_path)
        .output()
        .map_err(|e| SshKeyError::KeygenFailed(format!("failed to invoke ssh-keygen: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(SshKeyError::KeygenFailed(detail));
    }

    let pub_path = PathBuf::from(format!("{}.pub", key_path.display()));
    let raw = fs::read_to_string(&pub_path).map_err(|source| SshKeyError::Io {
        path: pub_path.display().to_string(),
        source,
    })?;
    let key_line = extract_valid_pubkey_line(&raw)
        .ok_or_else(|| SshKeyError::KeygenFailed("generated .pub file is invalid".to_owned()))?;
    let filename = pub_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("id_ed25519.pub")
        .to_owned();
    let (algorithm, parsed_comment) = parse_pubkey_meta(&key_line, &filename);
    Ok(LocalSshPublicKey {
        filename,
        path: pub_path.display().to_string(),
        algorithm,
        comment: parsed_comment,
        public_key: key_line,
        recommended: true,
        source: LOCAL_SOURCE_LABEL.to_owned(),
        sources: vec![LOCAL_SOURCE_LABEL.to_owned()],
    })
}

fn pick_unused_key_path(ssh_dir: &Path) -> PathBuf {
    let primary = ssh_dir.join("id_ed25519");
    if !primary.exists() && !ssh_dir.join("id_ed25519.pub").exists() {
        return primary;
    }
    let secondary = ssh_dir.join("id_ed25519_strata");
    if !secondary.exists() && !ssh_dir.join("id_ed25519_strata.pub").exists() {
        return secondary;
    }
    for idx in 2..=99 {
        let candidate = ssh_dir.join(format!("id_ed25519_strata_{idx}"));
        let pub_candidate = ssh_dir.join(format!("id_ed25519_strata_{idx}.pub"));
        if !candidate.exists() && !pub_candidate.exists() {
            return candidate;
        }
    }
    ssh_dir.join("id_ed25519_strata_extra")
}

fn sanitize_comment(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "strata-desktop".to_owned()
    } else {
        cleaned
    }
}
