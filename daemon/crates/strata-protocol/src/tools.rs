//! Pure validation and protected package checks for container tool management.

use thiserror::Error;

use crate::rpc::ToolManagerKind;

const MAX_SPEC_LEN: usize = 160;

/// Core system/transport packages protected against accidental uninstall via UI/RPC.
const PROTECTED_UNINSTALL_PACKAGES: [&str; 8] = [
    "systemd",
    "openssh-server",
    "openssh-sftp-server",
    "sudo",
    "iproute2",
    "ca-certificates",
    "libc6",
    "bash",
];

/// Validation errors for tool package specs.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ToolValidationError {
    #[error("package list must not be empty")]
    EmptyPackageList,
    #[error("invalid package spec '{0}': {1}")]
    InvalidPackageSpec(String, &'static str),
    #[error("package '{0}' is protected ({1})")]
    ForbiddenPackage(String, &'static str),
}

/// Validates a package specification for `manager`, rejecting shell metacharacters,
/// flag injection (`-...`), path traversal (`..`), and protected runtime uninstalls.
pub fn validate_package_spec(
    manager: ToolManagerKind,
    raw: &str,
    is_install: bool,
) -> Result<String, ToolValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ToolValidationError::InvalidPackageSpec(
            raw.to_owned(),
            "must not be empty",
        ));
    }
    if trimmed.len() > MAX_SPEC_LEN {
        return Err(ToolValidationError::InvalidPackageSpec(
            trimmed.to_owned(),
            "exceeds 160 characters",
        ));
    }
    if trimmed.starts_with('-') {
        return Err(ToolValidationError::InvalidPackageSpec(
            trimmed.to_owned(),
            "must not start with '-'",
        ));
    }
    if trimmed.contains("..") {
        return Err(ToolValidationError::InvalidPackageSpec(
            trimmed.to_owned(),
            "must not contain '..'",
        ));
    }
    if trimmed.bytes().any(|b| {
        b.is_ascii_whitespace()
            || b.is_ascii_control()
            || matches!(
                b,
                b';' | b'&'
                    | b'|'
                    | b'$'
                    | b'`'
                    | b'('
                    | b')'
                    | b'<'
                    | b'>'
                    | b'\\'
                    | b'\''
                    | b'"'
                    | b'*'
                    | b'?'
                    | b'{'
                    | b'}'
                    | b'~'
                    | b'#'
            )
    }) {
        return Err(ToolValidationError::InvalidPackageSpec(
            trimmed.to_owned(),
            "contains disallowed shell metacharacters or whitespace",
        ));
    }

    let valid_chars = match manager {
        ToolManagerKind::Apt
        | ToolManagerKind::Apk
        | ToolManagerKind::Pacman
        | ToolManagerKind::Dnf => trimmed.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'+' | b'.' | b'_' | b'-' | b'=' | b':')
        }),
        ToolManagerKind::Mise => trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'.' | b'_' | b'-' | b'/' | b':' | b'@' | b'+' | b'[' | b']' | b',' | b'='
                )
        }),
        ToolManagerKind::Uv => trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'.' | b'_' | b'-' | b'@' | b'[' | b']' | b',' | b'=')
        }),
        ToolManagerKind::System | ToolManagerKind::Manual => {
            return Err(ToolValidationError::InvalidPackageSpec(
                trimmed.to_owned(),
                "read-only manager does not accept install/uninstall mutations",
            ));
        }
    };
    if !valid_chars {
        return Err(ToolValidationError::InvalidPackageSpec(
            trimmed.to_owned(),
            "contains characters unsupported by target manager",
        ));
    }

    let base = normalize_package_base(trimmed);
    if !is_install && PROTECTED_UNINSTALL_PACKAGES.contains(&base.as_str()) {
        return Err(ToolValidationError::ForbiddenPackage(
            trimmed.to_owned(),
            "essential container runtime/SSH package cannot be removed",
        ));
    }

    Ok(trimmed.to_owned())
}

/// Validates a non-empty list of package specs for install/uninstall mutations.
pub fn validate_package_list(
    manager: ToolManagerKind,
    packages: &[String],
    is_install: bool,
) -> Result<Vec<String>, ToolValidationError> {
    if packages.is_empty() {
        return Err(ToolValidationError::EmptyPackageList);
    }
    packages
        .iter()
        .map(|p| validate_package_spec(manager, p, is_install))
        .collect()
}

fn normalize_package_base(spec: &str) -> String {
    let without_eq = spec.split('=').next().unwrap_or(spec);
    let without_opts = without_eq.split('[').next().unwrap_or(without_eq);
    let without_at = match without_opts.rfind('@') {
        Some(pos)
            if pos > without_opts.rfind('/').unwrap_or(0)
                && !without_opts[..pos].ends_with(':') =>
        {
            &without_opts[..pos]
        }
        _ => without_opts,
    };
    let without_backend = match without_at.split_once(':') {
        Some((prefix, rest))
            if matches!(
                prefix,
                "aqua" | "cargo" | "core" | "gem" | "go" | "http" | "npm" | "pipx" | "spm" | "ubi"
            ) || rest.contains('/') =>
        {
            rest
        }
        Some((pkg, _arch)) => pkg,
        None => without_at,
    };
    let leaf = without_backend
        .rsplit('/')
        .next()
        .unwrap_or(without_backend);
    leaf.to_ascii_lowercase()
}

#[cfg(test)]
#[path = "tools/tests.rs"]
mod tests;
