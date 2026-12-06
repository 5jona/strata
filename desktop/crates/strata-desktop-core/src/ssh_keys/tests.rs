use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::launcher::SshTarget;

use super::{
    canonical_pubkey_material, decode_wsl_output, list_all_ssh_pubkeys_with_wsl_roots,
    list_local_ssh_pubkeys_in, list_wsl_ssh_pubkeys_from_roots, parse_wsl_distro_list,
    upsert_local_ssh_config_in,
};

fn make_temp_ssh_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("strata-ssh-test-{tag}-{nanos}"));
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn lists_and_prioritizes_valid_local_pubkeys() {
    let dir = make_temp_ssh_dir("list");
    let _ = fs::write(
        dir.join("id_rsa.pub"),
        "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQ test@rsa\n",
    );
    let _ = fs::write(
        dir.join("id_ed25519.pub"),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKeyData123456 user@pc\n",
    );
    let _ = fs::write(dir.join("broken.pub"), "not-a-valid-key\n");

    let keys = list_local_ssh_pubkeys_in(&dir).expect("list keys");
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].filename, "id_ed25519.pub");
    assert_eq!(keys[0].algorithm, "ED25519");
    assert_eq!(keys[0].source, "本机");
    assert_eq!(keys[0].sources, vec!["本机"]);
    assert!(keys[0].recommended);
    assert_eq!(keys[1].filename, "id_rsa.pub");
    assert!(!keys[1].recommended);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deduplicates_identical_key_material_within_local_and_across_wsl() {
    let base = make_temp_ssh_dir("dedup");
    let local_ssh = base.join("local_ssh");
    let wsl_root_a = base.join("wsl_a");
    let wsl_root_b = base.join("wsl_b");
    let _ = fs::create_dir_all(&local_ssh);
    let _ = fs::create_dir_all(wsl_root_a.join("home").join("dev1").join(".ssh"));
    let _ = fs::create_dir_all(wsl_root_b.join("root").join(".ssh"));

    let shared_blob = "AAAAC3NzaC1lZDI1NTE5AAAAISharedKeyBlob1234567890";
    let _ = fs::write(
        local_ssh.join("id_ed25519.pub"),
        format!("ssh-ed25519 {shared_blob} user@host-a\n"),
    );
    let _ = fs::write(
        local_ssh.join("id_ed25519_backup.pub"),
        format!("ssh-ed25519 {shared_blob} user@backup\n"),
    );
    let _ = fs::write(
        wsl_root_a
            .join("home")
            .join("dev1")
            .join(".ssh")
            .join("id_ed25519.pub"),
        format!("ssh-ed25519 {shared_blob} dev1@wsl\n"),
    );
    let _ = fs::write(
        wsl_root_b.join("root").join(".ssh").join("id_rsa.pub"),
        "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQUniqueWslKey root@wsl\n",
    );

    let merged = list_all_ssh_pubkeys_with_wsl_roots(
        Some(&local_ssh),
        &[("DistroA", wsl_root_a), ("DistroB", wsl_root_b)],
    )
    .expect("merge keys");
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].filename, "id_ed25519.pub");
    assert_eq!(merged[0].source, "本机");
    assert_eq!(
        merged[0].sources,
        vec![
            "本机 (id_ed25519.pub)",
            "本机 (id_ed25519_backup.pub)",
            "WSL (DistroA)",
        ]
    );
    assert!(merged[0].recommended);

    assert_eq!(merged[1].filename, "id_rsa.pub");
    assert_eq!(merged[1].source, "WSL (DistroB)");
    assert_eq!(merged[1].sources, vec!["WSL (DistroB)"]);
    assert!(!merged[1].recommended);

    assert_eq!(
        canonical_pubkey_material(&format!("  ssh-ed25519   {shared_blob}   comment  ")),
        Some(format!("ssh-ed25519 {shared_blob}"))
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn decodes_utf16le_and_utf8_wsl_distro_lists_cleanly() {
    let sample = "DistroOne\r\ndocker-desktop\r\ndocker-desktop-data\r\nDistroTwo\r\nWindows Subsystem for Linux has no installed distributions.\r\n";
    let mut utf16_with_bom = vec![0xFF, 0xFE];
    for unit in sample.encode_utf16() {
        utf16_with_bom.extend_from_slice(&unit.to_le_bytes());
    }
    let decoded_bom = decode_wsl_output(&utf16_with_bom);
    assert_eq!(
        parse_wsl_distro_list(&decoded_bom),
        vec!["DistroOne", "DistroTwo"]
    );

    let decoded_no_bom = decode_wsl_output(&utf16_with_bom[2..]);
    assert_eq!(
        parse_wsl_distro_list(&decoded_no_bom),
        vec!["DistroOne", "DistroTwo"]
    );

    let decoded_utf8 = decode_wsl_output(sample.as_bytes());
    assert_eq!(
        parse_wsl_distro_list(&decoded_utf8),
        vec!["DistroOne", "DistroTwo"]
    );
}

#[test]
fn discovers_wsl_keys_from_dynamic_home_and_root_dirs() {
    let base = make_temp_ssh_dir("wsl-roots");
    let root = base.join("distro_x");
    let _ = fs::create_dir_all(root.join("home").join("alice_demo").join(".ssh"));
    let _ = fs::create_dir_all(root.join("root").join(".ssh"));
    let _ = fs::write(
        root.join("home")
            .join("alice_demo")
            .join(".ssh")
            .join("id_ed25519.pub"),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAliceWslKey123456 alice@wsl\n",
    );
    let _ = fs::write(
        root.join("root").join(".ssh").join("id_ecdsa.pub"),
        "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIRootWslKey root@wsl\n",
    );

    let keys = list_wsl_ssh_pubkeys_from_roots(&[("DistroX", root)]);
    assert_eq!(keys.len(), 2);
    assert!(keys.iter().all(|k| k.source == "WSL (DistroX)"));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn upserts_managed_ssh_config_preserving_other_hosts() {
    let dir = make_temp_ssh_dir("cfg");
    let _ = fs::write(
        dir.join("config"),
        "Host existing\n    HostName 192.0.2.15\n    User admin\n",
    );
    let target = SshTarget {
        user: "ubuntu".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: 2222,
        remote_path: Some("/workspace".to_owned()),
        alias: Some("strata-dev".to_owned()),
    };

    let first = upsert_local_ssh_config_in(&dir, &target, None).expect("insert");
    assert!(!first.updated_existing);

    let updated_target = SshTarget {
        port: 2223,
        ..target
    };
    let second = upsert_local_ssh_config_in(&dir, &updated_target, None).expect("update");
    assert!(second.updated_existing);

    let content = fs::read_to_string(dir.join("config")).expect("read config");
    assert!(content.contains("Host existing"));
    assert!(content.contains("Port 2223"));
    assert!(!content.contains("Port 2222"));
    assert_eq!(content.matches("# >>> strata:strata-dev").count(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_injection_in_ssh_config_tokens() {
    let dir = make_temp_ssh_dir("inject");
    let bad = SshTarget {
        user: "ubuntu\nProxyCommand bad".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: 2222,
        remote_path: None,
        alias: Some("strata-ok".to_owned()),
    };
    assert!(upsert_local_ssh_config_in(&dir, &bad, None).is_err());
    let _ = fs::remove_dir_all(&dir);
}
