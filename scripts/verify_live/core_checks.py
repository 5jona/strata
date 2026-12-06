"""Core Strata runtime, systemd/USER_NS isolation, teardown, and maintenance live checks."""

import json
import shlex
import time

from verify_live.debug_checks import verify_debug_tools
from verify_live.runner import DeviceRunner


def _create_smoke_container(dev: DeviceRunner, container_id: str) -> None:
    print(f"[*] Provisioning temporary smoke container '{container_id}' from catalog...")
    catalog = dev.strata_json("rpc distro.catalog")
    entries = catalog.get("entries", []) if isinstance(catalog, dict) else []
    assert entries, f"distro.catalog returned no entries: {catalog}"
    preferred = next(
        (e["id"] for e in entries if e.get("os") == "ubuntu" and "24.04" in e.get("release", "")),
        entries[0]["id"],
    )
    params = json.dumps(
        {
            "id": container_id,
            "distroId": preferred,
            "sizeMb": 4096,
            "enableSsh": True,
            "autoStart": True,
            "setDefault": True,
            "initMode": "systemd",
            "defaultUser": "ubuntu",
        }
    )
    started = dev.strata_json(f"rpc container.create {shlex.quote(params)}")
    job_id = started["jobId"]
    deadline = time.monotonic() + 300.0
    while time.monotonic() < deadline:
        st = dev.strata_json(
            f"rpc container.jobStatus {shlex.quote(json.dumps({'jobId': job_id}))}"
        )
        state = st.get("state")
        if state == "completed":
            return
        if state in {"failed", "cancelled"}:
            raise AssertionError(f"smoke container.create failed: {st}")
        time.sleep(2.0)
    raise AssertionError(f"timed out waiting for smoke container.create job {job_id}")


def verify_core(
    dev: DeviceRunner,
    *,
    non_destructive: bool = False,
    with_container: bool = False,
) -> None:
    print(f"[1/12] Checking stratad daemon ping, capabilities, and clean-slate list (mode={dev.mode})...")
    ping = dev.strata_json("daemon ping")
    assert isinstance(ping, dict) and ping.get("pong") is True, f"unexpected ping: {ping}"
    dstatus = dev.strata_json("daemon status")
    assert isinstance(dstatus, dict), f"unexpected daemon status: {dstatus}"
    caps = dev.strata_json("daemon capabilities")
    assert isinstance(caps, dict) and caps.get("kernelRelease"), f"unexpected caps: {caps}"
    listed_init = dev.strata_json("list")
    assert isinstance(listed_init, list), f"unexpected list output: {listed_init}"

    if not listed_init and not with_container:
        print(
            "[+] Clean-slate daemon check passed (0 containers configured; "
            "pass --with-container for full container lifecycle smoke checks)."
        )
        return

    created_smoke = False
    if not listed_init and with_container:
        target_id = "verify-smoke"
        _create_smoke_container(dev, target_id)
        created_smoke = True
        listed_init = dev.strata_json("list")
    else:
        target_id = dstatus.get("defaultContainer") or listed_init[0]["id"]
    assert isinstance(target_id, str) and target_id, f"unable to resolve target container: {dstatus}"

    try:
        _verify_container_lifecycle(dev, target_id, caps, non_destructive=non_destructive)
    finally:
        if created_smoke and not non_destructive:
            print(f"[cleanup] Deleting temporary smoke container '{target_id}'...")
            del_params = json.dumps({"id": target_id, "deleteImage": True, "force": True})
            del_res = dev.strata_json(f"rpc container.delete {shlex.quote(del_params)}")
            cleanup = del_res.get("cleanup", {})
            assert cleanup.get("residualMounts") == 0, f"residual mounts after delete: {del_res}"
            assert cleanup.get("residualLoops") == 0, f"residual loops after delete: {del_res}"


def _verify_container_lifecycle(
    dev: DeviceRunner,
    target_id: str,
    caps: dict,
    *,
    non_destructive: bool,
) -> None:
    if non_destructive:
        print("[2/12] Skipping IMAGE_BUSY stop test (--non-destructive).")
        started = dev.strata_json(f"-c {shlex.quote(target_id)} status")
        if not isinstance(started, dict) or started.get("phase") != "running":
            started = dev.strata_json(f"-c {shlex.quote(target_id)} start")
    else:
        print("[2/12] Testing concurrent-mount IMAGE_BUSY protection...")
        dev.strata_json(f"-c {shlex.quote(target_id)} stop")
        status_stopped = dev.strata_json(f"-c {shlex.quote(target_id)} status")
        assert isinstance(status_stopped, dict)
        image_path = status_stopped["imagePath"]
        busy_dir = "/data/local/tmp/strata_busy_probe"
        try:
            dev.su(
                f"/system/bin/mkdir -p {busy_dir} && "
                f"L=$(/system/bin/losetup -f --show {shlex.quote(image_path)}) && "
                f"/system/bin/mount -t ext4 -o ro \"$L\" {busy_dir}"
            )
            busy_res = dev.su(f"/data/adb/ksu/bin/strata -c {shlex.quote(target_id)} start", check=False)
            assert busy_res.returncode != 0, "strata start should have rejected busy image"
            assert "-32020" in busy_res.stderr or "already mounted" in busy_res.stderr, (
                f"expected IMAGE_BUSY (-32020), got: {busy_res.stderr}"
            )
        finally:
            dev.su(
                f"/system/bin/umount {busy_dir} 2>/dev/null || true; "
                f"/system/bin/rmdir {busy_dir} 2>/dev/null || true; "
                f"for l in $(/system/bin/losetup -a | awk -F: '/rootfs\\.img/ {{print $1}}'); do "
                f"/system/bin/losetup -d \"$l\" 2>/dev/null || true; done",
                check=False,
            )

        print(f"[3/12] Starting container '{target_id}' and verifying status/list...")
        started = dev.strata_json(f"-c {shlex.quote(target_id)} start")

    assert isinstance(started, dict)
    assert started["phase"] == "running", f"expected running, got {started}"
    assert started["mounted"] is True
    assert started["nsPid"] and started["nsPid"] > 1
    assert started["loopDevices"], "expected active loop device"
    assert started["cgroupPath"] == f"/sys/fs/cgroup/strata/{target_id}"
    listed = dev.strata_json("list")
    assert any(item["id"] == target_id and item["phase"] == "running" for item in listed)

    print("[4/12] Verifying systemd PID 1, USER_NS mapping, OpenSSH sshd, and sudo...")
    c_flag = f"-c {shlex.quote(target_id)}"
    if started.get("initMode") == "systemd" and caps.get("pidNs") and caps.get("userNs"):
        pid1_comm = dev.su(f"/data/adb/ksu/bin/strata {c_flag} exec ps -p 1 -o comm=").stdout.strip()
        assert "systemd" in pid1_comm or pid1_comm == "init", f"unexpected PID 1: {pid1_comm}"
    if not started.get("hostRuntime") and caps.get("userNs"):
        uid_map = dev.su(f"/data/adb/ksu/bin/strata {c_flag} exec head -n1 /proc/self/uid_map").stdout.strip()
        assert str(started.get("uidMapStart", 200000)) in uid_map, f"unexpected uid_map: {uid_map}"

    dropbear_check = dev.su("ps -ef | grep '[ /]dropbear' || true").stdout.strip()
    assert not dropbear_check, f"unexpected legacy dropbear running: {dropbear_check}"
    if started.get("sshEnabled"):
        sshd_ps = dev.su(
            f"/data/adb/ksu/bin/strata {c_flag} exec /bin/sh -c 'pgrep -x sshd || true'"
        ).stdout.strip()
        assert sshd_ps, "openssh-server sshd is not running inside container"

    default_user = started.get("defaultUser", "ubuntu")
    if default_user != "root":
        sudo_uid = dev.su(
            f"/data/adb/ksu/bin/strata {c_flag} -u {shlex.quote(default_user)} exec sudo -n id -u"
        ).stdout.strip()
        assert sudo_uid == "0", f"sudo -n id -u returned {sudo_uid!r}"

    print("[5/12] Verifying exec, minimal /dev, /dev/pts, DNS, host.env, and no 99strata-sandbox...")
    hn = dev.su(f"/data/adb/ksu/bin/strata {c_flag} exec uname -n").stdout.strip()
    assert hn == started["hostname"], f"hostname mismatch: {hn} != {started['hostname']}"
    env_check = dev.su(
        f"/data/adb/ksu/bin/strata {c_flag} exec /bin/sh -c "
        "'test ! -e /dev/block && test ! -e /etc/apt/apt.conf.d/99strata-sandbox && "
        "stat -c \"%a\" /dev/shm && test -s /etc/resolv.conf && test -s /run/strata/host.env'"
    ).stdout.strip()
    assert env_check == "1777", f"unexpected /dev/shm mode or runtime files: {env_check}"

    print("[6/12] Verifying headless streaming task runner (task.run + events.subscribe)...")
    task_out = dev.su(
        f"/data/adb/ksu/bin/strata {c_flag} task run /bin/sh -c \"echo strata-stream-ok\""
    ).stdout.strip()
    assert task_out == "strata-stream-ok", f"unexpected streaming task output: {task_out}"

    print("[7/12] Verifying in-container host-exec socket bridge and strata-debug...")
    verify_debug_tools(dev, target_id)

    if non_destructive:
        print("[8-10/12] Skipping destructive stop/debug/fsck/compact/backup (--non-destructive).")
        return

    print("[8/12] Verifying dual-signal zero-residual stop under active background load...")
    dev.su(
        f"/data/adb/ksu/bin/strata {c_flag} exec /bin/sh -c 'nohup sleep 300 >/dev/null 2>&1 </dev/null &'"
    )
    sleep_check = dev.su("ps -ef | grep 'sleep 300' | grep -v grep || true").stdout.strip()
    assert sleep_check, "background sleep 300 did not spawn"
    cleanup = dev.strata_json(f"{c_flag} stop")
    assert cleanup["residualMounts"] == 0, f"residual mounts: {cleanup}"
    assert cleanup["residualLoops"] == 0, f"residual loops: {cleanup}"
    sleep_after = dev.su("ps -ef | grep 'sleep 300' | grep -v grep || true").stdout.strip()
    assert not sleep_after, f"background process survived teardown: {sleep_after}"
    cg_exists = dev.su(
        f"test -d /sys/fs/cgroup/strata/{shlex.quote(target_id)} && echo yes || echo no"
    ).stdout.strip()
    assert cg_exists == "no", "container cgroup directory was not removed"

    print("[9/12] Verifying explicit debug mode (/dev/block visible) and zero-residual exit...")
    dbg = dev.su(f"/data/adb/ksu/bin/strata {c_flag} debug /bin/sh -c 'ls /dev/block | head -n 3'").stdout.strip()
    assert dbg, "expected /dev/block entries in debug mode"
    post_dbg = dev.strata_json(f"{c_flag} status")
    assert post_dbg["mounted"] is False and not post_dbg["loopDevices"], (
        f"debug lease leaked mount/loop: {post_dbg}"
    )

    print("[10/12] Verifying fsck, compact, start, dns, restart, and atomic backup...")
    fsck = dev.strata_json(f"{c_flag} fsck")
    assert fsck["exitCode"] in (0, 1), f"fsck failed: {fsck}"
    compact = dev.strata_json(f"{c_flag} compact")
    assert compact["afterBytes"] <= compact["beforeBytes"] + 65536
    dev.strata_json(f"{c_flag} start")
    dev.strata_json(f"{c_flag} dns")
    restarted = dev.strata_json(f"{c_flag} restart")
    assert restarted["phase"] == "running"

    backup_path = "/data/local/tmp/strata_verify_backup.img.gz"
    try:
        backup = dev.strata_json(f"{c_flag} backup {backup_path}")
        assert backup["bytesWritten"] > 1024 and backup["restarted"] is True
        magic = dev.su(f"/system/bin/od -An -tx1 -N2 {backup_path}").stdout.strip()
        assert magic == "1f 8b", f"invalid gzip header: {magic}"
    finally:
        dev.su(f"/system/bin/rm -f {backup_path}", check=False)

    final_status = dev.strata_json(f"{c_flag} status")
    assert final_status["phase"] == "running" and final_status["mounted"] is True
