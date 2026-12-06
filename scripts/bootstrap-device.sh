#!/usr/bin/env bash
#
# Idempotent bootstrapper for deploying Strata + Ubuntu 24.04 ARM64 container +
# Dropbear SSH + host-exec + strata-debug + uinput/kernel diagnostics onto any
# KernelSU-rooted Android device over ADB.
#

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CACHE_DIR="${XDG_CACHE_HOME:-${HOME}/.cache}/strata-bootstrap"
REMOTE_MOD_DIR="/data/adb/modules/strata"
CONTAINER_STAGE="/data/local/tmp/strata_container_assets"
ZIP_PATH="${SCRIPT_DIR}/out/strata.zip"

UBUNTU_BASE_URL="${UBUNTU_BASE_URL:-https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release}"
UBUNTU_VERSION="${UBUNTU_VERSION:-auto}"

SERIAL="${STRATA_ADB_SERIAL:-}"
CONTAINER_ID="main"
SSH_PORT="2222"
IMAGE_SIZE="32G"
PUBKEY_PATH=""
RECREATE=0
SKIP_BUILD=0
SKIP_MODULE_INSTALL=0
NO_REBOOT_WAIT=0
ENABLE_DEBUG_MOUNTS=1
DEBUG_PROFILE=0

usage() {
    cat <<'EOF'
Usage: scripts/bootstrap-device.sh [options]

Options:
  --serial <adb-serial>   Target ADB serial (auto-detected if single device attached)
  --container <id>        Target container ID (default: main)
  --ssh-port <port>       Container Dropbear SSH port (default: 2222)
  --size <size>           Sparse ext4 rootfs image cap (default: 32G)
  --pubkey <path>         SSH public key (default: ~/.ssh/id_ed25519.pub or id_rsa.pub)
  --recreate              Force recreate /data/local/strata/containers/<id>/rootfs.img
  --skip-build            Skip scripts/build.sh and use existing out/strata.zip
  --skip-module-install   Skip module build/install (resume container setup after reboot)
  --no-reboot-wait        Exit 0 with instructions if KernelSU staged modules_update
  --enable-debug-mounts   Enable uinput char dev and kernel diagnostic mounts (default: on)
  --disable-debug-mounts  Disable automatic uinput/kernel diagnostic mount configuration
  --debug-profile         Install extra debug packages in setup-container.sh
  -h, --help              Show this help message
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --serial)
            [ "$#" -ge 2 ] || { echo "[!] Option $1 requires a value." >&2; usage >&2; exit 2; }
            SERIAL="$2"; shift 2
            ;;
        --container)
            [ "$#" -ge 2 ] || { echo "[!] Option $1 requires a value." >&2; usage >&2; exit 2; }
            CONTAINER_ID="$2"; shift 2
            ;;
        --ssh-port)
            [ "$#" -ge 2 ] || { echo "[!] Option $1 requires a value." >&2; usage >&2; exit 2; }
            SSH_PORT="$2"; shift 2
            ;;
        --size)
            [ "$#" -ge 2 ] || { echo "[!] Option $1 requires a value." >&2; usage >&2; exit 2; }
            IMAGE_SIZE="$2"; shift 2
            ;;
        --pubkey)
            [ "$#" -ge 2 ] || { echo "[!] Option $1 requires a value." >&2; usage >&2; exit 2; }
            PUBKEY_PATH="$2"; shift 2
            ;;
        --recreate) RECREATE=1; shift ;;
        --skip-build) SKIP_BUILD=1; shift ;;
        --skip-module-install) SKIP_MODULE_INSTALL=1; shift ;;
        --no-reboot-wait) NO_REBOOT_WAIT=1; shift ;;
        --enable-debug-mounts) ENABLE_DEBUG_MOUNTS=1; shift ;;
        --disable-debug-mounts) ENABLE_DEBUG_MOUNTS=0; shift ;;
        --debug-profile) DEBUG_PROFILE=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "[!] Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

validate_args() {
    if [[ ! "${CONTAINER_ID}" =~ ^[a-z][a-z0-9-]{0,30}[a-z0-9]$ ]] || [[ "${CONTAINER_ID}" == *--* ]]; then
        echo "[!] Invalid --container '${CONTAINER_ID}': expected 2-32 lowercase [a-z0-9-], starting with [a-z], ending with [a-z0-9], no '--'." >&2
        exit 2
    fi
    if [[ ! "${SSH_PORT}" =~ ^[0-9]+$ ]] || [ "${SSH_PORT}" -lt 1 ] || [ "${SSH_PORT}" -gt 65535 ]; then
        echo "[!] Invalid --ssh-port '${SSH_PORT}': expected integer 1..65535." >&2
        exit 2
    fi
}

validate_args
CONTAINER_DIR="/data/local/strata/containers/${CONTAINER_ID}"
IMAGE_PATH="${CONTAINER_DIR}/rootfs.img"
MOUNT_DIR="${CONTAINER_DIR}/mnt"

adb_cmd() { adb -s "${SERIAL}" "$@"; }
adb_su() { adb -s "${SERIAL}" shell "su -c $(printf '%q' "$1")"; }

# shellcheck source=scripts/lib/bootstrap-rootfs.sh
source "${SCRIPT_DIR}/scripts/lib/bootstrap-rootfs.sh"

resolve_serial() {
    [ -n "${SERIAL}" ] && return 0
    local serials count
    serials="$(adb devices | awk 'NR>1 && $2=="device" {print $1}')"
    count="$(printf '%s\n' "${serials}" | sed '/^$/d' | wc -l | tr -d ' ')"
    if [ "${count}" -eq 1 ]; then
        SERIAL="${serials}"
    elif [ "${count}" -eq 0 ]; then
        echo "[!] No online ADB device found. Connect a device or pass --serial <serial>." >&2
        exit 1
    else
        echo "[!] Multiple ADB devices detected. Specify one with --serial <serial>:" >&2
        printf '%s\n' "${serials}" | sed 's/^/    /' >&2
        exit 1
    fi
}

resolve_pubkey() {
    if [ -n "${PUBKEY_PATH}" ]; then
        [ -f "${PUBKEY_PATH}" ] || { echo "[!] SSH public key not found: ${PUBKEY_PATH}" >&2; exit 1; }
        return 0
    fi
    for cand in "${HOME}/.ssh/id_ed25519.pub" "${HOME}/.ssh/id_rsa.pub"; do
        if [ -f "${cand}" ]; then
            PUBKEY_PATH="${cand}"
            return 0
        fi
    done
}

check_device_root() {
    local state id_out
    state="$(adb_cmd get-state 2>/dev/null | tr -d '\r\n' || true)"
    [ "${state}" = "device" ] || { echo "[!] ADB device '${SERIAL}' offline (state='${state:-unknown}')." >&2; exit 1; }
    id_out="$(adb_su "id" 2>/dev/null | tr -d '\r' || true)"
    case "${id_out}" in
        *uid=0*) ;;
        *) echo "[!] Root shell (su -c id) unavailable on '${SERIAL}': ${id_out:-no output}" >&2; exit 1 ;;
    esac
}

install_module_zip() {
    if [ "${SKIP_BUILD}" -eq 0 ] || [ ! -f "${ZIP_PATH}" ]; then
        echo "[*] Building Strata module archive..."
        bash "${SCRIPT_DIR}/scripts/build.sh"
    fi
    [ -f "${ZIP_PATH}" ] || { echo "[!] Module archive missing: ${ZIP_PATH}" >&2; exit 1; }

    echo "[*] Pushing ${ZIP_PATH} to device..."
    adb_cmd push "${ZIP_PATH}" /data/local/tmp/strata.zip >/dev/null

    if [ "$(adb_su '[ -x /data/adb/ksu/bin/ksud ] && echo YES || echo NO' | tr -d '\r')" = "YES" ]; then
        echo "[*] Installing module via KernelSU (ksud module install)..."
        adb_su "/data/adb/ksu/bin/ksud module install /data/local/tmp/strata.zip && /system/bin/rm -f /data/local/tmp/strata.zip"
    else
        echo "[*] ksud not found; extracting module directly to ${REMOTE_MOD_DIR}..."
        adb_su "
            set -e
            if [ -x /data/adb/ksu/bin/busybox ]; then UNZIP_BIN='/data/adb/ksu/bin/busybox unzip'
            elif [ -x /system/bin/unzip ]; then UNZIP_BIN='/system/bin/unzip'
            else echo 'unzip binary not found on device' >&2; exit 1; fi
            /system/bin/mkdir -p ${REMOTE_MOD_DIR} /data/adb/strata/run/logs ${MOUNT_DIR}
            \$UNZIP_BIN -qo /data/local/tmp/strata.zip -d ${REMOTE_MOD_DIR}
            /system/bin/rm -f /data/local/tmp/strata.zip
            /system/bin/chown 0:0 /data/adb/strata /data/adb/strata/run /data/adb/strata/run/logs
            /system/bin/chmod 0700 /data/adb/strata /data/adb/strata/run /data/adb/strata/run/logs
            /system/bin/chmod 0755 /data/local/strata /data/local/strata/containers ${CONTAINER_DIR} ${MOUNT_DIR} \
                ${REMOTE_MOD_DIR}/service.sh ${REMOTE_MOD_DIR}/post-fs-data.sh ${REMOTE_MOD_DIR}/customize.sh \
                ${REMOTE_MOD_DIR}/uninstall.sh ${REMOTE_MOD_DIR}/bin/stratad ${REMOTE_MOD_DIR}/bin/strata \
                ${REMOTE_MOD_DIR}/bin/strata-debug \
                ${REMOTE_MOD_DIR}/container/host-exec ${REMOTE_MOD_DIR}/container/setup-container.sh \
                ${REMOTE_MOD_DIR}/scripts/sync-sideveil-plugin.sh
            /system/bin/chmod 0644 ${REMOTE_MOD_DIR}/module.prop ${REMOTE_MOD_DIR}/config.json
            /system/bin/rm -rf ${REMOTE_MOD_DIR}/container/strata-debug
            if [ ! -f /data/adb/strata/config.json ]; then
                /system/bin/cp ${REMOTE_MOD_DIR}/config.json /data/adb/strata/config.json
                /system/bin/chown 0:0 /data/adb/strata/config.json
                /system/bin/chmod 0600 /data/adb/strata/config.json
            fi
            [ -d /data/adb/ksu/bin ] && /system/bin/ln -sf ${REMOTE_MOD_DIR}/bin/strata /data/adb/ksu/bin/strata || true
            [ -x ${REMOTE_MOD_DIR}/scripts/sync-sideveil-plugin.sh ] && /system/bin/sh ${REMOTE_MOD_DIR}/scripts/sync-sideveil-plugin.sh ${REMOTE_MOD_DIR} || true
        "
    fi

    if [ "$(adb_su "[ -x ${REMOTE_MOD_DIR}/bin/stratad ] && echo YES || echo NO" | tr -d '\r')" != "YES" ]; then
        echo ""
        echo "[!] Stage 1 complete: KernelSU staged Strata under /data/adb/modules_update/strata."
        echo "[!] Reboot the device to activate ${REMOTE_MOD_DIR}, then run Stage 2:"
        echo "    adb -s ${SERIAL} reboot"
        echo "    bash scripts/bootstrap-device.sh --serial ${SERIAL} --container ${CONTAINER_ID} --ssh-port ${SSH_PORT} --skip-module-install --size ${IMAGE_SIZE}${PUBKEY_PATH:+ --pubkey ${PUBKEY_PATH}}"
        [ "${NO_REBOOT_WAIT}" -eq 1 ] && exit 0
        exit 2
    fi
}

ensure_container_registered() {
    if adb_su "${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} config show >/dev/null 2>&1"; then
        return 0
    fi
    echo "[*] Registering container '${CONTAINER_ID}' (SSH port ${SSH_PORT}) in /data/adb/strata/config.json..."
    local tmp_cfg
    tmp_cfg="$(mktemp)"
    adb_su "/system/bin/cat /data/adb/strata/config.json 2>/dev/null || printf '{}\n'" > "${tmp_cfg}"
    python3 - "${tmp_cfg}" "${CONTAINER_ID}" "${IMAGE_PATH}" "${MOUNT_DIR}" "${SSH_PORT}" <<'PY'
import json
import sys

cfg_path, cid, img_path, mnt_dir, port_str = sys.argv[1:6]
with open(cfg_path, "r", encoding="utf-8") as f:
    raw = f.read().strip()
cfg = json.loads(raw) if raw else {}
if not isinstance(cfg, dict):
    cfg = {}
cfg.setdefault("version", 1)
if not cfg.get("defaultContainer"):
    cfg["defaultContainer"] = cid
containers = cfg.setdefault("containers", {})
if cid not in containers:
    containers[cid] = {
        "enabled": True,
        "autoStart": True,
        "imagePath": img_path,
        "mountDir": mnt_dir,
        "hostname": cid,
        "ssh": {
            "enabled": True,
            "listenAddr": "127.0.0.1",
            "port": int(port_str),
        },
    }
with open(cfg_path, "w", encoding="utf-8") as f:
    json.dump(cfg, f, indent=4)
    f.write("\n")
PY
    adb_cmd push "${tmp_cfg}" /data/local/tmp/strata_config.json.new >/dev/null
    rm -f "${tmp_cfg}"
    adb_su "set -e; /system/bin/chown 0:0 /data/local/tmp/strata_config.json.new; /system/bin/chmod 0600 /data/local/tmp/strata_config.json.new; /system/bin/mv -f /data/local/tmp/strata_config.json.new /data/adb/strata/config.json"
    adb_su "${REMOTE_MOD_DIR}/bin/strata config reload >/dev/null"
}

start_daemon_and_configure() {
    echo "[*] Starting stratad via ${REMOTE_MOD_DIR}/service.sh --now..."
    adb_su "nohup /system/bin/sh ${REMOTE_MOD_DIR}/service.sh --now >/dev/null 2>&1 </dev/null &"
    sleep 1.2
    local ready=0
    for _ in $(seq 1 30); do
        if adb_su "${REMOTE_MOD_DIR}/bin/strata daemon ping >/dev/null 2>&1"; then
            ready=1; break
        fi
        sleep 0.5
    done
    if [ "${ready}" -ne 1 ]; then
        echo "[!] Timed out waiting for stratad socket readiness." >&2
        adb_su "/system/bin/cat /data/adb/strata/run/logs/stratad.log 2>/dev/null || true" >&2
        exit 1
    fi
    ensure_container_registered
    adb_su "${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} config set-port ${SSH_PORT}"
    if [ "${ENABLE_DEBUG_MOUNTS}" -eq 1 ]; then
        echo "[*] Enabling uinput char device and kernel diagnostic read-only mounts..."
        adb_su "${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} config set-char-devs uinput"
        adb_su "${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} config set-kernel-diag on"
    fi
    echo "[*] Restarting Strata container '${CONTAINER_ID}' to apply configuration..."
    adb_su "${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} stop >/dev/null 2>&1 || true; ${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} start"
    adb_su "${REMOTE_MOD_DIR}/bin/strata -c ${CONTAINER_ID} status"
}

resolve_serial
resolve_pubkey
echo "[*] Target device  : ${SERIAL}"
echo "[*] Container ID   : ${CONTAINER_ID}"
echo "[*] SSH port       : ${SSH_PORT}"
echo "[*] Image cap      : ${IMAGE_SIZE}"
echo "[*] SSH pubkey     : ${PUBKEY_PATH:-none (warning: SSH login requires authorized_keys)}"
echo "[*] Debug mounts   : ${ENABLE_DEBUG_MOUNTS}"

check_device_root
if [ "${SKIP_MODULE_INSTALL}" -eq 0 ]; then
    install_module_zip
elif [ "$(adb_su "[ -x ${REMOTE_MOD_DIR}/bin/stratad ] && echo YES || echo NO" | tr -d '\r')" != "YES" ]; then
    echo "[!] ${REMOTE_MOD_DIR}/bin/stratad not found. Install the module and reboot first." >&2
    exit 1
fi

prepare_rootfs_image
provision_rootfs_via_chroot
start_daemon_and_configure

echo ""
echo "[+] Strata device bootstrap completed!"
echo "    USB SSH forward : adb -s ${SERIAL} forward tcp:${SSH_PORT} tcp:${SSH_PORT} && ssh -p ${SSH_PORT} root@127.0.0.1"
echo "    Live verify     : python3 scripts/verify-live.py --adb ${SERIAL}"
