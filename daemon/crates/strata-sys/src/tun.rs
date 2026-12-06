//! Container `NET_NS` `/dev/tun` provisioning, interface/route configuration, and `SCM_RIGHTS` handoff.

pub mod ipc;

pub use ipc::{recv_pid_and_optional_fd, send_pid_and_optional_fd};

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use crate::error::{SysError, SysResult};
use crate::namespace::call_setns;

const TUNSETIFF: u64 = 0x4004_54CA;
const IFF_TUN: libc::c_short = 0x0001;
const IFF_NO_PI: libc::c_short = 0x1000;
const RTF_UP: libc::c_ushort = 0x0001;
const RTF_GATEWAY: libc::c_ushort = 0x0002;

/// Network parameters assigned to the container's isolated `NET_NS` TUN interface.
#[derive(Debug, Clone)]
pub struct ContainerNetConfig {
    pub ifname: String,
    pub container_ipv4: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub gateway_ipv4: Ipv4Addr,
    pub mtu: u16,
}

impl Default for ContainerNetConfig {
    fn default() -> Self {
        Self {
            ifname: "eth0".to_owned(),
            container_ipv4: Ipv4Addr::new(10, 200, 0, 2),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            gateway_ipv4: Ipv4Addr::new(10, 200, 0, 1),
            mtu: 1500,
        }
    }
}

/// Linux kernel `struct rtentry` ABI (defined explicitly because `libc` omits it on Android).
#[repr(C)]
struct RtEntry {
    rt_pad1: libc::c_ulong,
    rt_dst: libc::sockaddr,
    rt_gateway: libc::sockaddr,
    rt_genmask: libc::sockaddr,
    rt_flags: libc::c_ushort,
    rt_pad2: libc::c_short,
    rt_pad3: libc::c_ulong,
    rt_tos: libc::c_uchar,
    rt_class: libc::c_uchar,
    #[cfg(target_pointer_width = "64")]
    rt_pad4: [libc::c_short; 3],
    #[cfg(not(target_pointer_width = "64"))]
    rt_pad4: [libc::c_short; 1],
    rt_metric: libc::c_short,
    rt_dev: *mut libc::c_char,
    rt_mtu: libc::c_ulong,
    rt_window: libc::c_ulong,
    rt_irtt: libc::c_ushort,
}

struct NetNsGuard {
    orig_net: File,
}

impl Drop for NetNsGuard {
    fn drop(&mut self) {
        let _ = call_setns(&self.orig_net, libc::CLONE_NEWNET, "restore orig netns");
    }
}

/// Enters `target_ns_pid`'s `NET_NS`, opens `tun` (or `net/tun`) under `host_dev_fd` (or `/dev` if
/// `None`), binds `cfg.ifname`, brings up `lo` + `cfg.ifname` with IPv4/netmask/MTU/default route,
/// and restores the caller's `NET_NS`.
///
/// Must be called from a single-threaded host `init_user_ns` (`uid=0`) process.
pub fn open_and_configure_container_tun(
    target_ns_pid: u32,
    host_dev_fd: Option<RawFd>,
    cfg: &ContainerNetConfig,
) -> SysResult<OwnedFd> {
    if target_ns_pid <= 1 {
        return Err(SysError::InvalidArgument {
            op: "open_and_configure_container_tun",
            detail: format!("invalid target pid {target_ns_pid}"),
        });
    }
    if cfg.ifname.is_empty() || cfg.ifname.len() >= libc::IFNAMSIZ {
        return Err(SysError::InvalidArgument {
            op: "open_and_configure_container_tun",
            detail: format!("invalid interface name '{}'", cfg.ifname),
        });
    }
    let ifname_cstr = CString::new(cfg.ifname.as_str())
        .map_err(|_| SysError::InvalidCString(cfg.ifname.clone()))?;

    let orig_net = File::open("/proc/self/ns/net")
        .map_err(|e| SysError::path_io("open self netns", "/proc/self/ns/net", e))?;
    let target_path = format!("/proc/{target_ns_pid}/ns/net");
    let target_net = File::open(&target_path)
        .map_err(|e| SysError::path_io("open target netns", &target_path, e))?;

    call_setns(&target_net, libc::CLONE_NEWNET, "setns(target net)")?;
    let _guard = NetNsGuard { orig_net };

    // CRITICAL: open `/dev/tun` AFTER `setns(CLONE_NEWNET)` so `tun_chr_open` binds `tfile->net`
    // to the container's network namespace.
    let tun_fd = open_tun_chardev(host_dev_fd)?;
    configure_tun_ifname(tun_fd.as_raw_fd(), &cfg.ifname)?;

    let ioctl_sock = open_inet_ioctl_socket()?;
    let sock_fd = ioctl_sock.as_raw_fd();

    set_iface_up(sock_fd, "lo")?;
    set_iface_ipv4(sock_fd, &cfg.ifname, libc::SIOCSIFADDR, cfg.container_ipv4)?;
    set_iface_ipv4(sock_fd, &cfg.ifname, libc::SIOCSIFNETMASK, cfg.netmask)?;
    set_iface_mtu(sock_fd, &cfg.ifname, i32::from(cfg.mtu))?;
    set_iface_up(sock_fd, &cfg.ifname)?;
    add_default_gateway(sock_fd, &ifname_cstr, cfg.gateway_ipv4)?;

    Ok(tun_fd)
}

fn open_tun_chardev(host_dev_fd: Option<RawFd>) -> SysResult<OwnedFd> {
    let flags = libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC;
    let dir_fd = host_dev_fd.unwrap_or(libc::AT_FDCWD);
    let candidates: [(&str, &str); 2] = if host_dev_fd.is_some() {
        [("tun", "/dev/tun"), ("net/tun", "/dev/net/tun")]
    } else {
        [("/dev/tun", "/dev/tun"), ("/dev/net/tun", "/dev/net/tun")]
    };
    for (rel_or_abs, display_path) in candidates {
        let c_path = CString::new(rel_or_abs)
            .map_err(|_| SysError::InvalidCString(rel_or_abs.to_owned()))?;
        // SAFETY: `c_path` is a valid NUL-terminated device node path relative to `dir_fd`.
        let fd = unsafe { libc::openat(dir_fd, c_path.as_ptr(), flags) };
        if fd >= 0 {
            // SAFETY: `fd` is a newly opened TUN character device descriptor.
            return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            continue;
        }
        return Err(SysError::path_io("open tun device", display_path, err));
    }
    Err(SysError::path_io(
        "open tun device",
        "/dev/tun",
        io::Error::from_raw_os_error(libc::ENOENT),
    ))
}

fn configure_tun_ifname(tun_fd: RawFd, ifname: &str) -> SysResult<()> {
    let mut ifr = zero_ifreq(ifname)?;
    ifr.ifr_ifru.ifru_flags = IFF_TUN | IFF_NO_PI;
    // SAFETY: `ifr` is a properly initialized `ifreq` passed to `TUNSETIFF`.
    let rc = unsafe { libc::ioctl(tun_fd, TUNSETIFF as _, &mut ifr as *mut libc::ifreq) };
    if rc < 0 {
        return Err(SysError::last_os("ioctl(TUNSETIFF)"));
    }
    Ok(())
}

fn open_inet_ioctl_socket() -> SysResult<OwnedFd> {
    // SAFETY: Creates an `AF_INET` datagram socket solely for interface configuration ioctls.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(SysError::last_os("socket(AF_INET, SOCK_DGRAM)"));
    }
    // SAFETY: `fd` is a newly created valid socket descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn set_iface_up(sock_fd: RawFd, ifname: &str) -> SysResult<()> {
    let mut ifr = zero_ifreq(ifname)?;
    // SAFETY: `ifr` is initialized with `ifname` for `SIOCGIFFLAGS`.
    if unsafe {
        libc::ioctl(
            sock_fd,
            libc::SIOCGIFFLAGS as _,
            &mut ifr as *mut libc::ifreq,
        )
    } < 0
    {
        return Err(SysError::last_os("ioctl(SIOCGIFFLAGS)"));
    }
    // SAFETY: `ifru_flags` was populated by `SIOCGIFFLAGS`.
    unsafe {
        ifr.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
    }
    // SAFETY: `ifr` holds updated flags for `SIOCSIFFLAGS`.
    if unsafe {
        libc::ioctl(
            sock_fd,
            libc::SIOCSIFFLAGS as _,
            &mut ifr as *mut libc::ifreq,
        )
    } < 0
    {
        return Err(SysError::last_os("ioctl(SIOCSIFFLAGS)"));
    }
    Ok(())
}

fn set_iface_ipv4(sock_fd: RawFd, ifname: &str, req: libc::c_ulong, ip: Ipv4Addr) -> SysResult<()> {
    let mut ifr = zero_ifreq(ifname)?;
    ifr.ifr_ifru.ifru_addr = sockaddr_in_to_sockaddr(ip);
    // SAFETY: `ifr` has `ifname` and `ifru_addr` populated as `sockaddr_in`.
    let rc = unsafe { libc::ioctl(sock_fd, req as _, &mut ifr as *mut libc::ifreq) };
    if rc < 0 {
        return Err(SysError::last_os("ioctl(SIOCSIFADDR/NETMASK)"));
    }
    Ok(())
}

fn set_iface_mtu(sock_fd: RawFd, ifname: &str, mtu: i32) -> SysResult<()> {
    let mut ifr = zero_ifreq(ifname)?;
    ifr.ifr_ifru.ifru_mtu = mtu;
    // SAFETY: `ifr` has `ifname` and `ifru_mtu` populated for `SIOCSIFMTU`.
    let rc = unsafe { libc::ioctl(sock_fd, libc::SIOCSIFMTU as _, &mut ifr as *mut libc::ifreq) };
    if rc < 0 {
        return Err(SysError::last_os("ioctl(SIOCSIFMTU)"));
    }
    Ok(())
}

fn add_default_gateway(sock_fd: RawFd, ifname_cstr: &CString, gateway: Ipv4Addr) -> SysResult<()> {
    // SAFETY: `RtEntry` is a plain C struct safe to zero-initialize.
    let mut rt: RtEntry = unsafe { std::mem::zeroed() };
    rt.rt_dst = sockaddr_in_to_sockaddr(Ipv4Addr::UNSPECIFIED);
    rt.rt_genmask = sockaddr_in_to_sockaddr(Ipv4Addr::UNSPECIFIED);
    rt.rt_gateway = sockaddr_in_to_sockaddr(gateway);
    rt.rt_flags = RTF_UP | RTF_GATEWAY;
    rt.rt_dev = ifname_cstr.as_ptr().cast_mut();

    // SAFETY: `rt` and `ifname_cstr` remain valid across `SIOCADDRT`.
    let rc = unsafe { libc::ioctl(sock_fd, libc::SIOCADDRT as _, &mut rt as *mut RtEntry) };
    if rc < 0 {
        return Err(SysError::last_os("ioctl(SIOCADDRT)"));
    }
    Ok(())
}

fn zero_ifreq(ifname: &str) -> SysResult<libc::ifreq> {
    let bytes = ifname.as_bytes();
    if bytes.is_empty() || bytes.len() >= libc::IFNAMSIZ {
        return Err(SysError::InvalidArgument {
            op: "ifreq",
            detail: format!("invalid interface name '{ifname}'"),
        });
    }
    // SAFETY: `libc::ifreq` is a plain C struct safe to zero-initialize.
    let mut ifr: libc::ifreq = unsafe { std::mem::zeroed() };
    for (idx, &b) in bytes.iter().enumerate() {
        ifr.ifr_name[idx] = b as libc::c_char;
    }
    Ok(ifr)
}

fn sockaddr_in_to_sockaddr(ip: Ipv4Addr) -> libc::sockaddr {
    // SAFETY: `sockaddr_in` and `sockaddr` are both 16-byte C structs safe to zero-initialize.
    let mut sin: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sin.sin_family = libc::AF_INET as libc::sa_family_t;
    sin.sin_addr = libc::in_addr {
        s_addr: u32::from(ip).to_be(),
    };
    // SAFETY: `sockaddr_in` has the exact size/alignment of `sockaddr` on Linux/Android.
    unsafe { std::mem::transmute_copy(&sin) }
}
