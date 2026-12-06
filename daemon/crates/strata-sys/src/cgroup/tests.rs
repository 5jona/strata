use super::*;

#[test]
fn parses_and_deduplicates_cgroup_procs() {
    let sample = "420\n102\n\n420\ninvalid\n0\n88\n";
    assert_eq!(parse_cgroup_procs(sample), vec![88, 102, 420]);
}

#[test]
fn reads_nested_cgroup_procs_recursively_and_removes_tree() {
    let base = std::env::temp_dir().join(format!("strata-cg-test-{}", std::process::id()));
    let child = base.join("system.slice").join("ssh.service");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&child).expect("create nested cgroup mock");
    fs::write(base.join("cgroup.procs"), "101\n").expect("write root procs");
    fs::write(child.join("cgroup.procs"), "205\n101\n").expect("write child procs");

    assert_eq!(read_cgroup_procs(&base), vec![101, 205]);

    let _ = fs::remove_file(base.join("cgroup.procs"));
    let _ = fs::remove_file(child.join("cgroup.procs"));
    remove_container_cgroup(&base);
    assert!(!base.exists());
}

#[test]
fn builds_canonical_v2_cgroup_path() {
    assert_eq!(
        container_cgroup_v2_path("main"),
        PathBuf::from("/sys/fs/cgroup/strata/main")
    );
}

#[test]
fn parses_cgroup_events_populated() {
    assert_eq!(
        parse_cgroup_events_populated("populated 0\nfrozen 0\n"),
        Some(false)
    );
    assert_eq!(
        parse_cgroup_events_populated("populated 1\nfrozen 0\n"),
        Some(true)
    );
    assert_eq!(parse_cgroup_events_populated("frozen 0\n"), None);
}
