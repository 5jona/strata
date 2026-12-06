//! Pure validation, protected package checks, and secret redaction for container tool management.

use thiserror::Error;

use crate::rpc::ToolManagerKind;

const MAX_SPEC_LEN: usize = 160;
const MAX_URL_LEN: usize = 256;
const MAX_SECRET_LEN: usize = 256;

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

/// Validation errors for tool package specs, mirror URLs, and credentials.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ToolValidationError {
    #[error("package list must not be empty")]
    EmptyPackageList,
    #[error("invalid package spec '{0}': {1}")]
    InvalidPackageSpec(String, &'static str),
    #[error("package '{0}' is protected ({1})")]
    ForbiddenPackage(String, &'static str),
    #[error("invalid URL '{0}': {1}")]
    InvalidUrl(String, &'static str),
    #[error("invalid secret token: {0}")]
    InvalidSecret(&'static str),
    #[error("invalid release age '{0}': expected duration like 24h, 7d, or 0s")]
    InvalidReleaseAge(String),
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

/// Validates an HTTP/HTTPS mirror or proxy URL without whitespace or control characters.
pub fn validate_http_url(raw: &str) -> Result<String, ToolValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_LEN {
        return Err(ToolValidationError::InvalidUrl(
            raw.to_owned(),
            "must be 1..=256 characters",
        ));
    }
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err(ToolValidationError::InvalidUrl(
            trimmed.to_owned(),
            "must start with https:// or http://",
        ));
    }
    if trimmed.bytes().any(|b| {
        b.is_ascii_whitespace()
            || b.is_ascii_control()
            || matches!(b, b'\'' | b'"' | b'$' | b'`' | b';' | b'\\')
    }) {
        return Err(ToolValidationError::InvalidUrl(
            trimmed.to_owned(),
            "contains disallowed characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a proxy / no_proxy list string.
pub fn validate_proxy_list(raw: &str) -> Result<String, ToolValidationError> {
    let trimmed = raw.trim();
    if trimmed.len() > MAX_URL_LEN {
        return Err(ToolValidationError::InvalidUrl(
            trimmed.to_owned(),
            "exceeds 256 characters",
        ));
    }
    if !trimmed.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b',' | b':' | b'-' | b'_' | b'/' | b'*')
    }) {
        return Err(ToolValidationError::InvalidUrl(
            trimmed.to_owned(),
            "invalid characters in no_proxy list",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a GitHub/registry token secret string.
pub fn validate_token_secret(raw: &str) -> Result<String, ToolValidationError> {
    let trimmed = raw.trim();
    if trimmed.len() > MAX_SECRET_LEN {
        return Err(ToolValidationError::InvalidSecret("exceeds 256 characters"));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_graphic() && !matches!(b, b'\'' | b'"' | b'\\' | b'$' | b'`'))
    {
        return Err(ToolValidationError::InvalidSecret(
            "must contain only printable ASCII characters without quotes or escapes",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a `minimum_release_age` duration string (`0s`, `24h`, `7d`, `1mo`, `1y`).
pub fn validate_release_age(raw: &str) -> Result<String, ToolValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 16
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(ToolValidationError::InvalidReleaseAge(raw.to_owned()));
    }
    Ok(trimmed.to_owned())
}

/// Masks a secret token for safe API/UI display (never exposing full credentials).
#[must_use]
pub fn redact_secret(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_owned();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}...{tail}")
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
