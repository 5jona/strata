#!/bin/sh
#
# Idempotent inside-container provisioning script for standard Debian/Ubuntu ARM64 under Strata.
# Configures canonical Strata layout (/opt/strata, /etc/strata, /var/cache/strata),
# installs standard Linux runtime packages (systemd, openssh-server, sudo), creates defaultUser,
# bootstraps mise and uv into /opt/strata/bin, and installs host-exec + static strata-debug.
#

set -eu

export DEBIAN_FRONTEND=noninteractive
export LANG=C.UTF-8
export LC_ALL=C.UTF-8

STAGE_DIR="/data/local/tmp/strata_container_assets"
DEBUG_PROFILE=0
DEFAULT_USER="${STRATA_DEFAULT_USER:-ubuntu}"
SSH_PORT="${STRATA_SSH_PORT:-2222}"
INIT_MODE="${STRATA_INIT_MODE:-systemd}"

while [ "$#" -gt 0 ]; do
    case "$1" in
        --debug-profile) DEBUG_PROFILE=1; shift ;;
        --user) DEFAULT_USER="${2:-ubuntu}"; shift 2 ;;
        --ssh-port) SSH_PORT="${2:-2222}"; shift 2 ;;
        --init-mode) INIT_MODE="${2:-systemd}"; shift 2 ;;
        *) STAGE_DIR="$1"; shift ;;
    esac
done

case "$DEFAULT_USER" in
    ''|*[!a-z0-9_-]*|[0-9-]*)
        echo "[!] Invalid defaultUser '${DEFAULT_USER}', falling back to ubuntu" >&2
        DEFAULT_USER="ubuntu"
        ;;
esac

case "$SSH_PORT" in
    ''|*[!0-9]*) SSH_PORT="2222" ;;
esac

CANONICAL_PATH="/opt/strata/mise/shims:/opt/strata/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
STRATA_PROFILE_START="# >>> strata-env >>>"

detect_arch() {
    case "$(uname -m 2>/dev/null || echo aarch64)" in
        aarch64|arm64) echo "arm64" ;;
        x86_64|amd64) echo "x64" ;;
        *) uname -m ;;
    esac
}

append_profile_hook() {
    target_file="$1"
    [ -f "$target_file" ] || : > "$target_file"
    if head -n 1 "$target_file" 2>/dev/null | grep -Fq "$STRATA_PROFILE_START"; then
        return 0
    fi
    tmp_hook="${target_file}.strata.tmp"
    cat > "$tmp_hook" <<'EOF'
# >>> strata-env >>>
[ -r /etc/profile.d/strata-env.sh ] && . /etc/profile.d/strata-env.sh
# <<< strata-env <<<

EOF
    awk '/^# >>> strata-env >>>$/ {s=1; next} /^# <<< strata-env <<<$/ {s=0; next} !s {print}' "$target_file" >> "$tmp_hook"
    mv -f "$tmp_hook" "$target_file"
    chmod 0644 "$target_file"
}

sync_authorized_keys_file() {
    src_keys="$1"
    dest_file="$2"
    owner_spec="$3"
    [ -f "$src_keys" ] || return 0
    touch "$dest_file"
    while IFS= read -r keyline; do
        [ -n "$keyline" ] || continue
        grep -Fqx "$keyline" "$dest_file" 2>/dev/null || printf '%s\n' "$keyline" >> "$dest_file"
    done < "$src_keys"
    chown "$owner_spec" "$dest_file"
    chmod 0600 "$dest_file"
}

echo "[*] Creating canonical Strata directory layout..."
mkdir -p \
    /opt/strata/bin /opt/strata/mise/shims /opt/strata/uv/tools \
    /etc/strata/mise /etc/profile.d /var/cache/strata/mise /var/cache/strata/uv \
    /run/strata /run/sshd /usr/sbin /usr/local/bin \
    /etc/ssh/sshd_config.d /etc/systemd/system/ssh.socket.d /etc/sudoers.d \
    /root/.ssh /root/.config /root/.local/share /root/.local/state /root/.cache

chmod 0755 \
    /opt/strata /opt/strata/bin /opt/strata/mise /opt/strata/mise/shims \
    /opt/strata/uv /opt/strata/uv/tools /etc/strata /etc/strata/mise /etc/profile.d \
    /var/cache/strata /var/cache/strata/mise /var/cache/strata/uv \
    /run/strata /run/sshd /usr/local/bin /root/.local /root/.local/share /root/.cache
chmod 0700 /root /root/.ssh /root/.config /root/.local/state

printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d
chmod 0755 /usr/sbin/policy-rc.d
if [ ! -s /etc/resolv.conf ]; then
    printf "nameserver 223.5.5.5\nnameserver 1.1.1.1\nnameserver 8.8.8.8\n" > /etc/resolv.conf
fi

echo "[*] Writing canonical environment profiles, mise baseline, and layout metadata..."
rm -f /etc/apt/apt.conf.d/99ruri-devbox /etc/apt/apt.conf.d/99strata /etc/apt/apt.conf.d/99strata-sandbox \
      /etc/profile.d/ruri-devbox.sh /etc/profile.d/strata.sh

mkdir -p /etc/apt/apt.conf.d
cat > /etc/apt/apt.conf.d/99strata <<'EOF'
APT::Install-Recommends "false";
APT::Install-Suggests "false";
EOF

cat > /etc/profile.d/strata-env.sh <<'EOF'
# Strata managed container environment (do not edit manually)
export LANG="C.UTF-8"
export LC_ALL="C.UTF-8"
if [ -n "${HOME:-}" ]; then
  export XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"
  export XDG_DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
  export XDG_CACHE_HOME="${XDG_CACHE_HOME:-${HOME}/.cache}"
  export XDG_STATE_HOME="${XDG_STATE_HOME:-${HOME}/.local/state}"
fi
export MISE_DATA_DIR="/opt/strata/mise"
export MISE_CACHE_DIR="/var/cache/strata/mise"
export MISE_CONFIG_DIR="/etc/strata/mise"
export MISE_GLOBAL_CONFIG_FILE="/etc/strata/mise/config.toml"
export UV_CACHE_DIR="/var/cache/strata/uv"
export UV_TOOL_DIR="/opt/strata/uv/tools"
export UV_TOOL_BIN_DIR="/opt/strata/bin"
export UV_LINK_MODE="copy"
export PIP_DISABLE_PIP_VERSION_CHECK="1"
export BASH_ENV="/etc/profile.d/strata-env.sh"
case ":${PATH:-}:" in
  *":/opt/strata/mise/shims:"*) ;;
  *) export PATH="/opt/strata/mise/shims:/opt/strata/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" ;;
esac
[ -r /etc/strata/mise/mirrors.env ] && . /etc/strata/mise/mirrors.env
[ -r /etc/strata/mise/secrets.env ] && . /etc/strata/mise/secrets.env
if [ -n "${BASH_VERSION:-}" ]; then
  case "$-" in
    *i*) [ -x /opt/strata/bin/mise ] && eval "$(/opt/strata/bin/mise activate bash)" 2>/dev/null || true ;;
  esac
fi
EOF
chmod 0644 /etc/profile.d/strata-env.sh

cat > /etc/environment <<EOF
LANG="C.UTF-8"
LC_ALL="C.UTF-8"
PATH="${CANONICAL_PATH}"
MISE_DATA_DIR="/opt/strata/mise"
MISE_CACHE_DIR="/var/cache/strata/mise"
MISE_CONFIG_DIR="/etc/strata/mise"
MISE_GLOBAL_CONFIG_FILE="/etc/strata/mise/config.toml"
UV_CACHE_DIR="/var/cache/strata/uv"
UV_TOOL_DIR="/opt/strata/uv/tools"
UV_TOOL_BIN_DIR="/opt/strata/bin"
UV_LINK_MODE="copy"
PIP_DISABLE_PIP_VERSION_CHECK="1"
BASH_ENV="/etc/profile.d/strata-env.sh"
EOF
chmod 0644 /etc/environment

append_profile_hook /etc/profile
append_profile_hook /etc/bash.bashrc
append_profile_hook /root/.bashrc

if [ ! -f /etc/strata/mise/config.toml ]; then
    cat > /etc/strata/mise/config.toml <<'EOF'
# Strata canonical global mise configuration (/etc/strata/mise/config.toml)
[settings]
jobs = 4
http_timeout = "60s"
fetch_remote_versions_cache = "1h"
yes = true
experimental = false
idiomatic_version_file_enable_tools = ["node", "python", "rust"]

[settings.python]
compile = false
uv_venv_auto = "create|source"

[settings.node]
compile = false

[tools]
EOF
    chmod 0644 /etc/strata/mise/config.toml
fi

cat > /etc/strata/layout.json <<EOF
{
  "cacheRoot": "/var/cache/strata",
  "etcDir": "/etc/strata",
  "etcEnvironment": "/etc/environment",
  "miseCacheDir": "/var/cache/strata/mise",
  "miseConfigDir": "/etc/strata/mise",
  "miseConfigFile": "/etc/strata/mise/config.toml",
  "miseDataDir": "/opt/strata/mise",
  "miseShimsDir": "/opt/strata/mise/shims",
  "optBinDir": "/opt/strata/bin",
  "optRoot": "/opt/strata",
  "path": "${CANONICAL_PATH}",
  "profileEnv": "/etc/profile.d/strata-env.sh",
  "schemaVersion": 2,
  "uvCacheDir": "/var/cache/strata/uv",
  "uvToolDir": "/opt/strata/uv/tools"
}
EOF
chmod 0644 /etc/strata/layout.json

. /etc/profile.d/strata-env.sh

rewrite_apt_mirror() {
    mirror_url="$1"
    for src in /etc/apt/sources.list /etc/apt/sources.list.d/ubuntu.sources /etc/apt/sources.list.d/debian.sources; do
        [ -f "$src" ] || continue
        sed -i "s|https\?://ports\.ubuntu\.com/ubuntu-ports|${mirror_url}|g" "$src"
        sed -i "s|http://mirrors\.tuna\.tsinghua\.edu\.cn/ubuntu-ports|${mirror_url}|g" "$src"
    done
}

echo "[*] Installing standard Linux packages (systemd, openssh-server, sudo)..."
[ -n "${APT_MIRROR:-}" ] && rewrite_apt_mirror "${APT_MIRROR}"
apt-get update -o Acquire::Retries=1 -o Acquire::http::Timeout=10 || true
if ! apt-cache show openssh-server >/dev/null 2>&1; then
    echo "[*] Primary APT mirror unavailable; falling back to TUNA ubuntu-ports mirror..."
    rewrite_apt_mirror "http://mirrors.tuna.tsinghua.edu.cn/ubuntu-ports"
    apt-get update -o Acquire::Retries=2 -o Acquire::http::Timeout=15
fi
apt-get install -y --no-install-recommends \
    ca-certificates curl git gzip iproute2 libatomic1 locales \
    openssh-client openssh-server openssh-sftp-server procps sqlite3 \
    sudo systemd systemd-sysv tar tzdata unzip xz-utils zstd \
    || apt-get install -y --no-install-recommends \
        ca-certificates curl git gzip iproute2 libatomic1 locales \
        openssh-client openssh-server openssh-sftp-server procps sqlite3 \
        sudo systemd tar tzdata unzip xz-utils zstd
if grep -qs "http://mirrors.tuna.tsinghua.edu.cn/ubuntu-ports" /etc/apt/sources.list /etc/apt/sources.list.d/ubuntu.sources 2>/dev/null; then
    rewrite_apt_mirror "https://mirrors.tuna.tsinghua.edu.cn/ubuntu-ports"
fi

if [ "$DEBUG_PROFILE" -eq 1 ]; then
    echo "[*] Installing optional --debug-profile packages..."
    apt-get install -y --no-install-recommends strace tcpdump gdb lsof binutils patchelf bpftrace || \
        apt-get install -y --no-install-recommends strace tcpdump gdb lsof binutils patchelf || true
fi

rm -f /usr/sbin/policy-rc.d

echo "[*] Configuring OpenSSH server and systemd socket override (port ${SSH_PORT})..."
ssh-keygen -A >/dev/null 2>&1 || true
cat > /etc/ssh/sshd_config.d/90-strata.conf <<EOF
Port ${SSH_PORT}
ListenAddress 0.0.0.0
PermitRootLogin prohibit-password
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
UseDNS no
EOF
chmod 0644 /etc/ssh/sshd_config.d/90-strata.conf

cat > /etc/systemd/system/ssh.socket.d/override.conf <<EOF
[Socket]
ListenStream=
ListenStream=${SSH_PORT}
EOF
chmod 0644 /etc/systemd/system/ssh.socket.d/override.conf

if [ "$INIT_MODE" = "systemd" ] && command -v systemctl >/dev/null 2>&1; then
    systemctl enable ssh.socket >/dev/null 2>&1 || systemctl enable ssh.service >/dev/null 2>&1 || true
fi

echo "[*] Configuring sudo and default user (${DEFAULT_USER})..."
groupadd -f sudo >/dev/null 2>&1 || true
cat > /etc/sudoers.d/90-strata <<'EOF'
%sudo ALL=(ALL:ALL) NOPASSWD: ALL
EOF
chmod 0440 /etc/sudoers.d/90-strata

if [ "$DEFAULT_USER" != "root" ]; then
    if ! id "$DEFAULT_USER" >/dev/null 2>&1; then
        useradd -m -s /bin/bash -G sudo "$DEFAULT_USER"
    else
        usermod -aG sudo "$DEFAULT_USER" >/dev/null 2>&1 || true
    fi
    USER_HOME="$(getent passwd "$DEFAULT_USER" | cut -d: -f6)"
    [ -n "$USER_HOME" ] || USER_HOME="/home/${DEFAULT_USER}"
    mkdir -p "${USER_HOME}/.ssh" "${USER_HOME}/.config" "${USER_HOME}/.local/share" "${USER_HOME}/.local/state" "${USER_HOME}/.cache"
    chown -R "${DEFAULT_USER}:${DEFAULT_USER}" "${USER_HOME}/.ssh" "${USER_HOME}/.config" "${USER_HOME}/.local" "${USER_HOME}/.cache"
    chmod 0700 "${USER_HOME}/.ssh" "${USER_HOME}/.config" "${USER_HOME}/.local/state"
    append_profile_hook "${USER_HOME}/.bashrc"
    chown "${DEFAULT_USER}:${DEFAULT_USER}" "${USER_HOME}/.bashrc"
fi

echo "[*] Installing host-exec, static strata-debug, and Android host wrappers..."
if [ -f "${STAGE_DIR}/host-exec" ]; then
    cp "${STAGE_DIR}/host-exec" /usr/local/bin/host-exec
    chmod 0755 /usr/local/bin/host-exec
fi

if [ -f "${STAGE_DIR}/strata-debug" ]; then
    cp "${STAGE_DIR}/strata-debug" /usr/local/bin/strata-debug
    chmod 0755 /usr/local/bin/strata-debug
fi

if [ -f "${STAGE_DIR}/authorized_keys" ]; then
    sync_authorized_keys_file "${STAGE_DIR}/authorized_keys" /root/.ssh/authorized_keys "0:0"
    if [ "$DEFAULT_USER" != "root" ]; then
        USER_HOME="$(getent passwd "$DEFAULT_USER" | cut -d: -f6)"
        [ -n "$USER_HOME" ] || USER_HOME="/home/${DEFAULT_USER}"
        sync_authorized_keys_file "${STAGE_DIR}/authorized_keys" "${USER_HOME}/.ssh/authorized_keys" "${DEFAULT_USER}:${DEFAULT_USER}"
    fi
fi

for tool in getprop setprop dumpsys logcat am pm cmd wm settings input service screencap uiautomator getevent toybox resetprop ksud strata; do
    printf '#!/bin/sh\nexec /usr/local/bin/host-exec "%s" "$@"\n' "$tool" > "/usr/local/bin/${tool}"
    chmod 0755 "/usr/local/bin/${tool}"
done
printf '#!/bin/sh\nexec /usr/local/bin/host-exec /system/bin/sh "$@"\n' > /usr/local/bin/android-sh
chmod 0755 /usr/local/bin/android-sh

apt-get clean
rm -rf /var/lib/apt/lists/*
echo "[+] Container provisioning completed."
