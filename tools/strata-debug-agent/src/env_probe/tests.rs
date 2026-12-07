use std::os::unix::fs::PermissionsExt;

use super::*;

#[test]
fn composes_deduplicated_path_with_system_first_and_user_dirs() {
    let tmp = std::env::temp_dir().join(format!("strata-env-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let shims = tmp.join("home/dev/.local/share/mise/shims");
    let local_bin = tmp.join("home/dev/.local/bin");
    let extra = tmp.join("opt/bin");
    let _ = fs::create_dir_all(&shims);
    let _ = fs::create_dir_all(&local_bin);
    let _ = fs::create_dir_all(&extra);

    let composed = compose_container_path(
        "/usr/bin:/custom/bin",
        &[tmp.join("home/dev")],
        std::slice::from_ref(&extra),
    );
    let parts: Vec<&str> = composed.split(':').collect();
    assert_eq!(parts[0], "/usr/local/sbin");
    assert_eq!(parts.iter().filter(|&&p| p == "/usr/bin").count(), 1);
    assert!(parts.contains(&"/custom/bin"));
    assert!(parts.contains(&shims.to_string_lossy().as_ref()));
    assert!(parts.contains(&local_bin.to_string_lossy().as_ref()));
    assert!(parts.contains(&extra.to_string_lossy().as_ref()));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn parses_os_release_and_resolves_active_container() {
    let parsed =
        parse_os_release("ID=ubuntu\nVERSION_ID=\"24.04\"\nPRETTY_NAME='Ubuntu 24.04 LTS'\n");
    assert_eq!(parsed["id"], json!("ubuntu"));
    assert_eq!(parsed["versionId"], json!("24.04"));
    assert_eq!(parsed["prettyName"], json!("Ubuntu 24.04 LTS"));

    let list = json!([
        {"id": "main", "hostname": "main-host", "isDefault": true, "phase": "stopped"},
        {"id": "lab", "hostname": "lab-host", "isDefault": false, "phase": "running"}
    ]);
    assert_eq!(
        resolve_active_container_id("lab-host", Some(&list)),
        Some("lab".to_owned())
    );
    assert_eq!(
        resolve_active_container_id("other", Some(&list)),
        Some("lab".to_owned())
    );
}

#[test]
fn discovers_managers_and_summarizes_tools() {
    let tmp = std::env::temp_dir().join(format!("strata-mgr-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let sys_dir = tmp.join("sys");
    let usr_dir = tmp.join("usr");
    let _ = fs::create_dir_all(&sys_dir);
    let _ = fs::create_dir_all(&usr_dir);

    for bin in [
        sys_dir.join("apt-get"),
        usr_dir.join("mise"),
        usr_dir.join("my-cli"),
    ] {
        let _ = fs::write(&bin, b"#!/bin/sh\n");
        let _ = fs::set_permissions(&bin, fs::Permissions::from_mode(0o755));
    }

    let path = format!("{}:{}", sys_dir.display(), usr_dir.display());
    let mgrs = discover_managers(&path);
    assert!(
        mgrs.iter()
            .any(|m| m["name"] == "apt-get" && m["scope"] == "system")
    );
    assert!(
        mgrs.iter()
            .any(|m| m["name"] == "mise" && m["scope"] == "user")
    );

    let list_json = json!({
        "items": [
            {"name": "host-exec", "manager": "system", "group": "core-bridge", "version": "1.0"},
            {"name": "sqlite3", "manager": "apt", "group": "discovered", "version": "3.45"},
            {"name": "uv", "manager": "mise", "group": "mise-runtimes", "version": "0.13.13", "installPath": "/home/u/.local/share/mise/installs/uv/0.13.13"}
        ]
    });
    let from_list = summarize_managed_tools(Some(&list_json), &[]);
    assert_eq!(from_list.len(), 2);
    assert_eq!(from_list[0]["name"], json!("uv"));
    assert_eq!(from_list[1]["name"], json!("sqlite3"));

    let fallback = summarize_managed_tools(None, &[usr_dir]);
    assert!(
        fallback
            .iter()
            .any(|t| t["name"] == "my-cli" && t["manager"] == "discovered")
    );
    let _ = fs::remove_dir_all(&tmp);
}
