//! Bounded first-boot provisioning for non-root `defaultUser`, `sudo`, `openssh-server`, and `ssh.socket`.

use std::collections::BTreeMap;
use std::fs;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use strata_protocol::ContainerConfig;
use strata_runtime::{EnterSpec, spec_pipe};
use strata_sys::pidfd::PidFd;
use tokio::process::Command;

use crate::manager::ContainerManager;

const FIRST_BOOT_PROVISION_SCRIPT: &str = r#"
u="$1"
want_ssh="$2"
ssh_port="$3"
listen_addr="$4"
init_mode="$5"

if [ -n "$u" ] && [ "$u" != "root" ]; then
  if ! id "$u" >/dev/null 2>&1; then
    if command -v useradd >/dev/null 2>&1; then
      useradd -m -s /bin/bash "$u" >/dev/null 2>&1 || useradd -m -s /bin/sh "$u" >/dev/null 2>&1 || true
    elif command -v adduser >/dev/null 2>&1; then
      adduser -D -s /bin/sh "$u" >/dev/null 2>&1 || true
    fi
  fi
  for g in sudo wheel adm; do
    if grep -q "^${g}:" /etc/group 2>/dev/null && command -v usermod >/dev/null 2>&1; then
      usermod -aG "$g" "$u" >/dev/null 2>&1 || true
    fi
  done
  if [ -s /root/.ssh/authorized_keys ] && [ -d "/home/${u}" ]; then
    mkdir -p "/home/${u}/.ssh"
    cp /root/.ssh/authorized_keys "/home/${u}/.ssh/authorized_keys"
    chmod 0700 "/home/${u}/.ssh"
    chmod 0600 "/home/${u}/.ssh/authorized_keys"
    chown -R "${u}:${u}" "/home/${u}/.ssh" >/dev/null 2>&1 || true
  fi
fi

need_sshd=0
[ "$want_ssh" = "1" ] && [ ! -x /usr/sbin/sshd ] && need_sshd=1
need_sudo=0
[ ! -x /usr/bin/sudo ] && [ ! -x /bin/sudo ] && need_sudo=1

if [ "$need_sshd" = "1" ] || [ "$need_sudo" = "1" ]; then
  if command -v apt-get >/dev/null 2>&1; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -o Acquire::Retries=1 -o Acquire::http::Timeout=15 >/dev/null 2>&1 || true
    pkgs=""
    [ "$need_sshd" = "1" ] && pkgs="$pkgs openssh-server"
    [ "$need_sudo" = "1" ] && pkgs="$pkgs sudo"
    apt-get install -y --no-install-recommends $pkgs >/dev/null 2>&1 || echo "strata: apt install ($pkgs) skipped/offline" >&2
  elif command -v apk >/dev/null 2>&1; then
    pkgs=""
    [ "$need_sshd" = "1" ] && pkgs="$pkgs openssh"
    [ "$need_sudo" = "1" ] && pkgs="$pkgs sudo"
    apk add --no-cache $pkgs >/dev/null 2>&1 || true
  elif command -v pacman >/dev/null 2>&1; then
    pkgs=""
    [ "$need_sshd" = "1" ] && pkgs="$pkgs openssh"
    [ "$need_sudo" = "1" ] && pkgs="$pkgs sudo"
    pacman -Sy --noconfirm --needed $pkgs >/dev/null 2>&1 || true
  elif command -v dnf >/dev/null 2>&1; then
    pkgs=""
    [ "$need_sshd" = "1" ] && pkgs="$pkgs openssh-server"
    [ "$need_sudo" = "1" ] && pkgs="$pkgs sudo"
    dnf install -y $pkgs >/dev/null 2>&1 || true
  fi
fi

if [ -n "$u" ] && [ "$u" != "root" ] && [ -d /etc/sudoers.d ]; then
  printf '%s ALL=(ALL) NOPASSWD: ALL\n' "$u" > "/etc/sudoers.d/90-strata-${u}"
  chmod 0440 "/etc/sudoers.d/90-strata-${u}"
fi

if [ "$want_ssh" = "1" ]; then
  mkdir -p /run/sshd
  chmod 0755 /run/sshd
  if command -v ssh-keygen >/dev/null 2>&1; then
    ssh-keygen -A >/dev/null 2>&1 || true
  fi
  if [ -d /etc/ssh/sshd_config.d ]; then
    {
      printf '# Managed by Strata\n'
      printf 'Port %s\n' "$ssh_port"
      [ -n "$listen_addr" ] && printf 'ListenAddress %s\n' "$listen_addr"
      printf 'PermitRootLogin prohibit-password\n'
      printf 'PubkeyAuthentication yes\n'
      printf 'PasswordAuthentication no\n'
      printf 'UseDNS no\n'
    } > /etc/ssh/sshd_config.d/90-strata.conf
    chmod 0644 /etc/ssh/sshd_config.d/90-strata.conf
  fi
  if [ "$init_mode" = "systemd" ] && command -v systemctl >/dev/null 2>&1; then
    i=0
    while [ "$i" -lt 40 ] && [ ! -S /run/systemd/private ]; do
      sleep 0.25
      i=$((i + 1))
    done
    systemctl daemon-reload >/dev/null 2>&1 || true
    systemctl enable ssh.socket >/dev/null 2>&1 || systemctl enable ssh.service >/dev/null 2>&1 || systemctl enable sshd.service >/dev/null 2>&1 || true
    systemctl restart ssh.socket >/dev/null 2>&1 || systemctl restart ssh.service >/dev/null 2>&1 || systemctl restart sshd.service >/dev/null 2>&1 || true
  elif [ -x /usr/sbin/sshd ]; then
    if [ ! -s /run/sshd.pid ] || ! kill -0 "$(cat /run/sshd.pid 2>/dev/null)" 2>/dev/null; then
      /usr/sbin/sshd >/dev/null 2>&1 || true
    fi
  fi
fi
"#;

/// Checks on a mounted rootfs whether first-boot inside-container user/SSH/sudo setup is needed.
#[must_use]
pub(crate) fn needs_first_boot_setup(mount_dir: &Path, cfg: &ContainerConfig) -> bool {
    if cfg.host_runtime {
        return false;
    }
    if cfg.default_user != "root" {
        let passwd = fs::read_to_string(mount_dir.join("etc/passwd")).unwrap_or_default();
        let has_user = passwd
            .lines()
            .any(|line| line.split(':').next() == Some(cfg.default_user.as_str()));
        let has_sudoers = mount_dir
            .join(format!("etc/sudoers.d/90-strata-{}", cfg.default_user))
            .is_file();
        if !has_user || !has_sudoers {
            return true;
        }
    }
    if cfg.ssh.enabled && !mount_dir.join("usr/sbin/sshd").is_file() {
        return true;
    }
    !mount_dir.join("usr/bin/sudo").is_file() && !mount_dir.join("bin/sudo").is_file()
}

/// Boots the newly created container transiently (if needed), runs first-boot standard Linux
/// user/`sudo`/`openssh-server` provisioning, and leaves it running only if `auto_start` is true.
pub(crate) async fn run_first_boot_setup(
    manager: &std::sync::Arc<ContainerManager>,
    container_id: &str,
    cfg: &ContainerConfig,
    keep_running: bool,
) {
    if cfg.host_runtime {
        return;
    }
    if let Err(err) = manager.start_container(Some(container_id)).await {
        eprintln!("stratad: post-provision start for '{container_id}' failed: {err}");
        return;
    }
    match manager.running_target(Some(container_id)).await {
        Ok((_, ns_pid, live_cfg)) => {
            if let Err(err) = run_provisioning_exec(
                &manager.self_exe,
                container_id,
                ns_pid,
                &live_cfg,
                cfg.ssh.enabled,
                cfg.ssh.port,
            )
            .await
            {
                eprintln!("stratad: post-provision setup for '{container_id}' failed: {err}");
            }
        }
        Err(err) => {
            eprintln!("stratad: post-provision target '{container_id}' unavailable: {err}");
        }
    }
    if !keep_running {
        let _ = manager.stop_container(Some(container_id)).await;
    }
}

async fn run_provisioning_exec(
    self_exe: &Path,
    container_id: &str,
    ns_pid: u32,
    cfg: &ContainerConfig,
    ssh_enabled: bool,
    ssh_port: u16,
) -> Result<(), String> {
    let init_mode_str = match cfg.init_mode {
        strata_protocol::capabilities::InitMode::Systemd => "systemd",
        strata_protocol::capabilities::InitMode::Lightweight => "lightweight",
    };
    let spec = EnterSpec {
        container_id: container_id.to_owned(),
        ns_pid,
        cap_profile: cfg.cap_profile(),
        init_mode: cfg.init_mode,
        in_user_ns: !cfg.host_runtime,
        user: Some("root".to_owned()),
        command: vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            FIRST_BOOT_PROVISION_SCRIPT.to_owned(),
            "strata-first-boot".to_owned(),
            cfg.default_user.clone(),
            if ssh_enabled { "1" } else { "0" }.to_owned(),
            ssh_port.to_string(),
            cfg.ssh.listen_addr.clone(),
            init_mode_str.to_owned(),
        ],
        workdir: Some("/".to_owned()),
        term: Some("dumb".to_owned()),
        env: BTreeMap::new(),
        pty_ctty: false,
        new_session: false,
        pty_cols: None,
        pty_rows: None,
    };

    let spec_fd = spec_pipe::create_spec_pipe(&spec).map_err(|e| e.to_string())?;
    let (err_read, err_write) = spec_pipe::create_exec_error_pipe().map_err(|e| e.to_string())?;
    let spec_raw = spec_fd.as_raw_fd();
    let err_raw = err_write.as_raw_fd();

    let mut cmd = Command::new(self_exe);
    cmd.arg("__exec")
        .arg("--spec-fd")
        .arg(spec_raw.to_string())
        .arg("--err-fd")
        .arg(err_raw.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: Clears `FD_CLOEXEC` only for this child's pipe fds via async-signal-safe `fcntl`.
    unsafe {
        cmd.pre_exec(move || spec_pipe::clear_cloexec_pre_exec(&[spec_raw, err_raw]));
    }
    let mut child = cmd.spawn().map_err(|e| format!("spawn provision: {e}"))?;
    drop(spec_fd);
    drop(err_write);

    match tokio::task::spawn_blocking(move || spec_pipe::read_exec_error(err_read)).await {
        Ok(Ok(None)) => {}
        Ok(Ok(Some(msg))) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(msg);
        }
        Ok(Err(e)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(e.to_string());
        }
        Err(e) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(e.to_string());
        }
    }

    let pid = child.id().unwrap_or(0);
    let pidfd = (pid > 0).then(|| PidFd::open(pid).ok()).flatten();
    match tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await {
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stderr = stderr.trim();
            if !output.status.success() {
                return Err(format!(
                    "exited with {}: {}",
                    output.status,
                    if stderr.is_empty() {
                        "no stderr"
                    } else {
                        stderr
                    }
                ));
            }
            if !stderr.is_empty() {
                eprintln!("stratad: post-provision '{container_id}': {stderr}");
            }
            Ok(())
        }
        Ok(Err(e)) => Err(format!("wait provision: {e}")),
        Err(_) => {
            if let Some(pfd) = pidfd {
                let _ = pfd.send_signal(libc::SIGKILL);
            }
            Err("timed out after 120s".to_owned())
        }
    }
}
