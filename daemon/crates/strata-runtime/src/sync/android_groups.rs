//! Idempotent synchronization of Android supplementary GIDs into container `/etc/group`.

use std::collections::{BTreeSet, HashSet};
use std::io::ErrorKind;
use std::path::Path;

use strata_sys::SysError;
use strata_sys::procfs::current_supplementary_gids;
use strata_sys::rootfs_io::RootDir;

use crate::error::{RuntimeError, RuntimeResult};

const ETC_GROUP_REL: &str = "etc/group";

/// Standard Android supplementary GIDs commonly inherited by `su`/shell/daemon processes.
const CANONICAL_ANDROID_SUPPLEMENTARY_GIDS: &[u32] = &[
    1004, 1007, 1011, 1015, 1028, 1077, 1078, 1079, 2000, 3001, 3002, 3003, 3004, 3005, 3006, 3007,
    3009, 3010, 3011, 3012,
];

/// Canonical AOSP `android_filesystem_config.h` AID name mapping.
const ANDROID_AID_NAMES: &[(u32, &str)] = &[
    (1000, "system"),
    (1001, "radio"),
    (1002, "bluetooth"),
    (1003, "graphics"),
    (1004, "input"),
    (1005, "audio"),
    (1006, "camera"),
    (1007, "log"),
    (1008, "compass"),
    (1009, "mount"),
    (1010, "wifi"),
    (1011, "adb"),
    (1012, "install"),
    (1013, "media"),
    (1014, "dhcp"),
    (1015, "sdcard_rw"),
    (1016, "vpn"),
    (1017, "keystore"),
    (1018, "usb"),
    (1019, "drm"),
    (1020, "mdnsr"),
    (1021, "gps"),
    (1023, "media_rw"),
    (1024, "mtp"),
    (1026, "drmrpc"),
    (1027, "nfc"),
    (1028, "sdcard_r"),
    (1029, "clat"),
    (1030, "loop_radio"),
    (1031, "media_drm"),
    (1032, "package_info"),
    (1036, "logd"),
    (1041, "audioserver"),
    (1045, "debuggerd"),
    (1046, "mediacodec"),
    (1047, "cameraserver"),
    (1051, "dns"),
    (1052, "dns_tether"),
    (1058, "tombstoned"),
    (1066, "statsd"),
    (1067, "incidentd"),
    (1069, "lmkd"),
    (1073, "network_stack"),
    (1077, "external_storage"),
    (1078, "ext_data_rw"),
    (1079, "ext_obb_rw"),
    (2000, "shell"),
    (2001, "cache"),
    (2002, "diag"),
    (3001, "net_bt_admin"),
    (3002, "net_bt"),
    (3003, "inet"),
    (3004, "net_raw"),
    (3005, "net_admin"),
    (3006, "net_bw_stats"),
    (3007, "net_bw_acct"),
    (3009, "readproc"),
    (3010, "wakelock"),
    (3011, "uhid"),
    (3012, "readtracefs"),
    (3013, "virtualmachine"),
    (9997, "everybody"),
    (9998, "misc"),
    (9999, "nobody"),
];

/// Ensures Android supplementary GIDs are mapped in container `/etc/group` for `root` and `default_user`.
pub(crate) fn sync_android_groups(root: &RootDir, default_user: &str) -> RuntimeResult<()> {
    let rel = Path::new(ETC_GROUP_REL);
    let bytes = match root.read_file(rel) {
        Ok(bytes) => bytes,
        Err(SysError::PathIo { source, .. })
            if source.kind() == ErrorKind::NotFound
                || source.raw_os_error() == Some(libc::ELOOP) =>
        {
            return Ok(());
        }
        Err(SysError::InvalidArgument { .. }) => return Ok(()),
        Err(err) => return Err(RuntimeError::from_sys(err)),
    };

    let existing = String::from_utf8_lossy(&bytes);
    let process_gids = current_supplementary_gids();
    if let Some(updated) =
        merge_android_groups_into_etc_group(&existing, &process_gids, default_user)
    {
        root.write_atomic(rel, updated.as_bytes(), 0o644)
            .map_err(RuntimeError::from_sys)?;
    }
    Ok(())
}

/// Returns `Some(updated_content)` when missing Android GIDs were appended, or `None` if already synced.
#[must_use]
pub(crate) fn merge_android_groups_into_etc_group(
    existing: &str,
    extra_gids: &[u32],
    default_user: &str,
) -> Option<String> {
    let mut existing_names = HashSet::new();
    let mut existing_gids = HashSet::new();

    for raw_line in existing.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split(':');
        let Some(name) = fields.next() else {
            continue;
        };
        let _passwd = fields.next();
        let Some(gid_str) = fields.next() else {
            continue;
        };
        if !name.is_empty() {
            existing_names.insert(name.to_owned());
        }
        if let Ok(gid) = gid_str.trim().parse::<u32>() {
            existing_gids.insert(gid);
        }
    }

    let mut target_gids = BTreeSet::new();
    for &gid in CANONICAL_ANDROID_SUPPLEMENTARY_GIDS
        .iter()
        .chain(extra_gids.iter())
    {
        if gid != 0 {
            target_gids.insert(gid);
        }
    }

    let trimmed_user = default_user.trim();
    let members = if !trimmed_user.is_empty() && trimmed_user != "root" {
        format!("root,{trimmed_user}")
    } else {
        "root".to_owned()
    };

    let mut additions = Vec::new();
    for gid in target_gids {
        if existing_gids.contains(&gid) {
            continue;
        }
        let Some(group_name) = resolve_unique_group_name(gid, &existing_names) else {
            continue;
        };
        existing_gids.insert(gid);
        existing_names.insert(group_name.clone());
        additions.push(format!("{group_name}:x:{gid}:{members}"));
    }

    if additions.is_empty() {
        return None;
    }

    let mut out = String::from(existing);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for entry in additions {
        out.push_str(&entry);
        out.push('\n');
    }
    Some(out)
}

fn resolve_unique_group_name(gid: u32, existing_names: &HashSet<String>) -> Option<String> {
    let preferred = match lookup_aid_name(gid) {
        Some(name) => format!("aid_{name}"),
        None => format!("aid_{gid}"),
    };
    if !existing_names.contains(&preferred) {
        return Some(preferred);
    }
    let fallback = format!("aid_{gid}");
    if !existing_names.contains(&fallback) {
        return Some(fallback);
    }
    None
}

fn lookup_aid_name(gid: u32) -> Option<&'static str> {
    ANDROID_AID_NAMES
        .iter()
        .find_map(|&(id, name)| (id == gid).then_some(name))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn merges_missing_android_gids_and_is_idempotent() {
        let base = "root:x:0:\ninput:x:995:\nubuntu:x:1000:\n";
        let updated = merge_android_groups_into_etc_group(base, &[0, 3003, 9001], "ubuntu")
            .expect("should add missing gids");

        assert!(updated.starts_with(base));
        assert!(updated.contains("aid_input:x:1004:root,ubuntu\n"));
        assert!(updated.contains("aid_log:x:1007:root,ubuntu\n"));
        assert!(updated.contains("aid_inet:x:3003:root,ubuntu\n"));
        assert!(updated.contains("aid_readtracefs:x:3012:root,ubuntu\n"));
        assert!(updated.contains("aid_9001:x:9001:root,ubuntu\n"));
        assert!(!updated.contains(":0:root"));

        assert!(merge_android_groups_into_etc_group(&updated, &[3003, 9001], "ubuntu").is_none());
    }

    #[test]
    fn preserves_existing_entries_and_avoids_duplicate_gids_and_names() {
        let base = "root:x:0:\ncustom_inet:x:3003:\naid_log:x:5555:";
        let updated = merge_android_groups_into_etc_group(base, &[5555, 8123], "root")
            .expect("should merge remaining gids");

        assert!(updated.contains("custom_inet:x:3003:\n"));
        assert_eq!(updated.matches(":3003:").count(), 1);
        assert!(updated.contains("aid_log:x:5555:\n"));
        assert_eq!(updated.matches("aid_log:").count(), 1);
        assert!(updated.contains("aid_1007:x:1007:root\n"));
        assert!(updated.contains("aid_8123:x:8123:root\n"));
    }

    #[test]
    fn syncs_etc_group_atomically_and_skips_missing_or_symlink() {
        let base =
            std::env::temp_dir().join(format!("strata-android-groups-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let mnt = base.join("mnt");
        let outside = base.join("outside-group");
        fs::create_dir_all(mnt.join("etc")).expect("create etc");
        fs::write(&outside, "root:x:0:\n").expect("write outside");

        let root = RootDir::open(&mnt).expect("open root");
        // Missing etc/group is skipped cleanly.
        sync_android_groups(&root, "ubuntu").expect("skip missing");
        assert!(!mnt.join("etc/group").exists());

        // Symlink etc/group is never followed or overwritten.
        symlink(&outside, mnt.join("etc/group")).expect("symlink etc/group");
        sync_android_groups(&root, "ubuntu").expect("skip symlink");
        assert_eq!(fs::read_to_string(&outside).expect("read"), "root:x:0:\n");
        fs::remove_file(mnt.join("etc/group")).expect("remove symlink");

        // Regular etc/group is updated atomically with 0644 permissions.
        fs::write(mnt.join("etc/group"), "root:x:0:\nubuntu:x:1000:\n").expect("seed group");
        sync_android_groups(&root, "ubuntu").expect("sync regular");
        let synced = fs::read_to_string(mnt.join("etc/group")).expect("read synced");
        assert!(synced.contains("ubuntu:x:1000:\n"));
        assert!(synced.contains("aid_input:x:1004:root,ubuntu\n"));
        assert!(synced.contains("aid_inet:x:3003:root,ubuntu\n"));
        let mode = fs::metadata(mnt.join("etc/group"))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o644);

        // Second sync is idempotent.
        sync_android_groups(&root, "ubuntu").expect("second sync");
        assert_eq!(
            fs::read_to_string(mnt.join("etc/group")).expect("read again"),
            synced
        );

        let _ = fs::remove_dir_all(&base);
    }
}
