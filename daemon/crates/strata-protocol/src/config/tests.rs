use super::*;

fn sample_with_main() -> StrataConfig {
    let mut cfg = StrataConfig {
        default_container: Some("main".to_owned()),
        ..StrataConfig::default()
    };
    cfg.containers
        .insert("main".to_owned(), ContainerConfig::default_for_id("main"));
    cfg
}

#[test]
fn default_config_starts_empty_and_validates() {
    let cfg = StrataConfig::default();
    assert!(cfg.validate().is_ok());
    assert!(cfg.default_container.is_none());
    assert!(cfg.containers.is_empty());
    assert!(cfg.get_container(None).is_none());
    assert_eq!(cfg.next_uid_map_start(), 200_000);
}

#[test]
fn container_default_config_uses_systemd_and_ubuntu_defaults() {
    let cfg = sample_with_main();
    assert!(cfg.validate().is_ok());
    let (id, main) = cfg.get_container(None).expect("main container must exist");
    assert_eq!(id, "main");
    assert!(cfg.is_default_container("main"));
    assert_eq!(main.init_mode, InitMode::Systemd);
    assert_eq!(main.default_user, "ubuntu");
    assert_eq!(main.uid_map_start, 200_000);
    assert_eq!(main.uid_map_count, 65_536);
    assert_eq!(main.extra_char_devs, vec!["uinput".to_owned()]);
    assert_eq!(main.effective_init_command(), vec!["/sbin/init".to_owned()]);
    assert_eq!(cfg.next_uid_map_start(), 265_536);
}

#[test]
fn effective_init_command_respects_lightweight_and_custom_init() {
    let mut cfg = sample_with_main();
    let main = cfg.containers.get_mut("main").expect("main container");
    main.init_mode = InitMode::Lightweight;
    main.ssh.enabled = false;
    main.ssh.port = 0;
    assert!(cfg.validate().is_ok());

    let lightweight_init = cfg.containers["main"].effective_init_command();
    assert_eq!(lightweight_init[0], "/bin/sh");

    let main = cfg.containers.get_mut("main").expect("main container");
    main.init_command = ["/usr/bin/env", "sleep", "infinity"]
        .map(str::to_owned)
        .to_vec();
    assert_eq!(
        main.effective_init_command(),
        vec!["/usr/bin/env", "sleep", "infinity"]
    );
}

#[test]
fn deserializes_legacy_config_without_web_or_noatime() {
    let legacy = r#"{
        "version": 1,
        "defaultContainer": "main",
        "containers": {
            "main": {
                "imagePath": "/data/local/strata/containers/main/rootfs.img",
                "mountDir": "/data/local/strata/containers/main/mnt",
                "hostname": "strata-main",
                "isolateNetwork": false
            }
        }
    }"#;
    let parsed: StrataConfig = serde_json::from_str(legacy).expect("parse legacy config");
    assert!(parsed.validate().is_ok());
    assert_eq!(parsed.default_container.as_deref(), Some("main"));
    assert_eq!(parsed.web, WebConsoleConfig::default());
    assert!(parsed.containers["main"].noatime);
    assert_eq!(parsed.containers["main"].init_mode, InitMode::Systemd);
    assert_eq!(parsed.containers["main"].default_user, "ubuntu");
    assert_eq!(parsed.containers["main"].uid_map_start, 200_000);
    assert_eq!(parsed.containers["main"].uid_map_count, 65_536);
}
