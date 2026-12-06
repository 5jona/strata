//! Atomic synchronization of the static musl `strata-debug` agent binary into containers.

use std::fs;
use std::path::Path;

use strata_sys::rootfs_io::RootDir;

use crate::error::{RuntimeError, RuntimeResult};

const MODULE_DEBUG_BIN_REL: &str = "bin/strata-debug";
const CONTAINER_DEBUG_BIN_REL: &str = "usr/local/bin/strata-debug";

/// Atomically syncs `<mod_root>/bin/strata-debug` (static musl ELF) into
/// `<mount_dir>/usr/local/bin/strata-debug` (`0755`).
pub(crate) fn sync_strata_debug_binary(mod_root: &Path, root: &RootDir) -> RuntimeResult<()> {
    let src_bin = mod_root.join(MODULE_DEBUG_BIN_REL);
    if src_bin.is_file() {
        let bytes = fs::read(&src_bin).map_err(|source| RuntimeError::Io {
            op: "read module bin/strata-debug",
            source,
        })?;
        root.sync_bytes_if_changed(&bytes, Path::new(CONTAINER_DEBUG_BIN_REL), 0o755)
            .map_err(RuntimeError::from_sys)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn syncs_static_binary_with_0755_idempotently() {
        let base =
            std::env::temp_dir().join(format!("strata-debug-sync-v2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let mod_root = base.join("mod");
        let mnt = base.join("mnt");

        fs::create_dir_all(mod_root.join("bin")).expect("create mod bin");
        fs::create_dir_all(mnt.join("usr/local/bin")).expect("create container bin");

        let fake_elf = b"\x7fELF\x02\x01\x01\x00strata-debug-musl-v2";
        fs::write(mod_root.join(MODULE_DEBUG_BIN_REL), fake_elf).expect("write binary");

        let root = RootDir::open(&mnt).expect("open root");
        sync_strata_debug_binary(&mod_root, &root).expect("sync binary");

        let installed = mnt.join(CONTAINER_DEBUG_BIN_REL);
        assert!(installed.is_file());
        assert_eq!(fs::read(&installed).expect("read installed"), fake_elf);
        let mode = fs::metadata(&installed)
            .expect("stat installed")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755);

        sync_strata_debug_binary(&mod_root, &root).expect("idempotent sync");
        assert_eq!(fs::read(&installed).expect("read after resync"), fake_elf);

        let _ = fs::remove_dir_all(&base);
    }
}
