//! SSH public key parsing, canonical material extraction, and metadata helpers.

const SUPPORTED_KEY_PREFIXES: &[&str] = &[
    "ssh-ed25519 ",
    "ecdsa-sha2-nistp256 ",
    "ecdsa-sha2-nistp384 ",
    "ecdsa-sha2-nistp521 ",
    "ssh-rsa ",
    "sk-ssh-ed25519@openssh.com ",
    "sk-ecdsa-sha2-nistp256@openssh.com ",
];

/// Extracts canonical `<algorithm> <base64>` key material, ignoring comments and extra whitespace.
pub fn canonical_pubkey_material(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let algo = parts.next()?;
    let blob = parts.next()?;
    if blob.len() < 16 {
        return None;
    }
    Some(format!("{algo} {blob}"))
}

pub(in crate::ssh_keys) fn extract_valid_pubkey_line(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if SUPPORTED_KEY_PREFIXES
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
        {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 2 && parts[1].len() >= 16 {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

pub(in crate::ssh_keys) fn parse_pubkey_meta(
    line: &str,
    fallback_comment: &str,
) -> (String, String) {
    let mut parts = line.split_whitespace();
    let algo_raw = parts.next().unwrap_or("ssh");
    let _blob = parts.next();
    let comment = parts.collect::<Vec<_>>().join(" ");
    let algo = match algo_raw {
        "ssh-ed25519" | "sk-ssh-ed25519@openssh.com" => "ED25519",
        "ssh-rsa" => "RSA",
        s if s.starts_with("ecdsa-sha2-") || s.starts_with("sk-ecdsa-") => "ECDSA",
        other => other,
    };
    let final_comment = if comment.is_empty() {
        fallback_comment.to_owned()
    } else {
        comment
    };
    (algo.to_owned(), final_comment)
}
