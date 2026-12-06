use super::*;

#[test]
fn parses_proc_mounts_and_orders_deepest_first() {
    let sample = "\
/dev/block/loop9 /data/local/strata/containers/main/mnt ext4 rw,relatime 0 0\n\
tmpfs /data/local/strata/containers/main/mnt/dev tmpfs rw 0 0\n\
tmpfs /data/local/strata/containers/main/mnt/dev/shm tmpfs rw 0 0\n\
/dev/block/loop2 /apex/other ext4 ro 0 0\n";
    let mounts = parse_proc_mounts(sample);
    assert_eq!(mounts.len(), 4);

    let tree = select_mount_tree(&mounts, Path::new("/data/local/strata/containers/main/mnt"));
    assert_eq!(
        tree,
        vec![
            PathBuf::from("/data/local/strata/containers/main/mnt/dev/shm"),
            PathBuf::from("/data/local/strata/containers/main/mnt/dev"),
            PathBuf::from("/data/local/strata/containers/main/mnt"),
        ]
    );
}

#[test]
fn parses_mountinfo_ext4_targets() {
    let sample = "\
35 28 7:9 / /data/local/strata/containers/dev/mnt rw,relatime shared:1 - ext4 /dev/block/loop9 rw\n\
36 35 0:30 / /data/local/strata/containers/dev/mnt/dev rw - tmpfs tmpfs rw\n\
37 28 7:2 / /apex/other ro - ext4 /dev/block/loop2 ro\n";
    let targets = parse_mountinfo_ext4_targets(sample);
    assert!(targets.contains("/data/local/strata/containers/dev/mnt"));
    assert!(targets.contains("/apex/other"));
    assert!(!targets.contains("/data/local/strata/containers/dev/mnt/dev"));
}
