use super::*;

#[test]
fn parses_proc_filesystems_cgroups_and_kernel_config() {
    let fs_sample = "nodev\tsysfs\nnodev\ttmpfs\n\text4\nnodev\toverlay\nnodev\tcgroup2\n";
    let fss = parse_proc_filesystems(fs_sample);
    assert!(fss.contains("ext4"));
    assert!(fss.contains("overlay"));
    assert!(fss.contains("cgroup2"));
    assert!(!fss.contains("devtmpfs"));

    let cg_sample = "#subsys_name\thierarchy\tnum_cgroups\tenabled\ncpu\t0\t12\t1\npids\t0\t5\t0\nmemory\t0\t12\t1\n";
    let cgs = parse_proc_cgroups(cg_sample);
    assert!(cgs.contains("cpu"));
    assert!(cgs.contains("memory"));
    assert!(!cgs.contains("pids"));

    let kcfg_sample =
        "# CONFIG_PID_NS is not set\nCONFIG_NET_NS=y\nCONFIG_OVERLAY_FS=y\nCONFIG_ZRAM=m\n";
    let kcfg = parse_kernel_config_text(kcfg_sample);
    assert!(!kcfg.contains("CONFIG_PID_NS"));
    assert!(kcfg.contains("CONFIG_NET_NS"));
    assert!(kcfg.contains("CONFIG_OVERLAY_FS"));
    assert!(kcfg.contains("CONFIG_ZRAM"));
}

#[test]
fn detects_container_exemption_and_readiness() {
    assert_eq!(
        compute_readiness(false, false, true, true, true),
        (false, false)
    );
    assert_eq!(
        compute_readiness(true, false, true, true, true),
        (true, false)
    );
    assert_eq!(
        compute_readiness(true, true, true, true, true),
        (true, true)
    );

    let oem_mods = "oplus_secure_guard_new 45056 0 - Live 0x0000000000000000\n";
    assert!(!detect_container_exemption(None, Some(oem_mods)));
    assert!(detect_container_exemption(
        Some("ffffffff81001234 T strata_is_container_task\n"),
        Some(oem_mods)
    ));
    assert!(detect_container_exemption(
        None,
        Some("overlay 123 0 - Live 0x0\n")
    ));
}

#[test]
fn live_probe_succeeds_without_panicking() {
    let caps = probe_kernel_capabilities();
    assert!(!caps.kernel_release.is_empty());
}
