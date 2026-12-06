//! Pure-Rust `/proc/<ns_pid>/net/tcp{,6}` listener scanner for dynamic host port forwarding.

use std::collections::BTreeSet;
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};

const TCP_LISTEN_STATE: &str = "0A";

/// Scans `/proc/<ns_pid>/net/tcp` and `/proc/<ns_pid>/net/tcp6` for non-loopback `TCP_LISTEN` ports.
#[must_use]
pub(super) fn scan_container_listening_ports(ns_pid: u32, excluded_ports: &[u16]) -> BTreeSet<u16> {
    let mut ports = BTreeSet::new();
    if let Ok(raw4) = fs::read_to_string(format!("/proc/{ns_pid}/net/tcp")) {
        ports.extend(parse_proc_net_tcp(&raw4, false, excluded_ports));
    }
    if let Ok(raw6) = fs::read_to_string(format!("/proc/{ns_pid}/net/tcp6")) {
        ports.extend(parse_proc_net_tcp(&raw6, true, excluded_ports));
    }
    ports
}

/// Parses Linux `/proc/net/tcp` or `/proc/net/tcp6` text into non-loopback listening TCP ports.
#[must_use]
pub(super) fn parse_proc_net_tcp(
    content: &str,
    is_v6: bool,
    excluded_ports: &[u16],
) -> BTreeSet<u16> {
    let mut ports = BTreeSet::new();
    for line in content.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let Some(_slot) = fields.next() else {
            continue;
        };
        let Some(local_addr) = fields.next() else {
            continue;
        };
        let Some(_rem_addr) = fields.next() else {
            continue;
        };
        let Some(state) = fields.next() else {
            continue;
        };
        if !state.eq_ignore_ascii_case(TCP_LISTEN_STATE) {
            continue;
        }
        let Some((ip_hex, port_hex)) = local_addr.split_once(':') else {
            continue;
        };
        let Ok(port) = u16::from_str_radix(port_hex, 16) else {
            continue;
        };
        if port == 0 || excluded_ports.contains(&port) {
            continue;
        }
        let is_loopback = if is_v6 {
            parse_proc_ipv6_is_loopback(ip_hex)
        } else {
            parse_proc_ipv4_is_loopback(ip_hex)
        };
        if is_loopback {
            continue;
        }
        ports.insert(port);
    }
    ports
}

fn parse_proc_ipv4_is_loopback(hex: &str) -> bool {
    if hex.len() != 8 {
        return false;
    }
    let Ok(raw) = u32::from_str_radix(hex, 16) else {
        return false;
    };
    Ipv4Addr::from(raw.to_ne_bytes()).is_loopback()
}

fn parse_proc_ipv6_is_loopback(hex: &str) -> bool {
    if hex.len() != 32 {
        return false;
    }
    let mut bytes = [0_u8; 16];
    for i in 0..4 {
        let Ok(word) = u32::from_str_radix(&hex[i * 8..(i + 1) * 8], 16) else {
            return false;
        };
        bytes[i * 4..(i + 1) * 4].copy_from_slice(&word.to_ne_bytes());
    }
    let addr = Ipv6Addr::from(bytes);
    addr.is_loopback() || addr.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_net_tcp_and_filters_loopback_and_excluded_ports() {
        let tcp4 = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000:08AE 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 101 1 00000000 100 0 0 10 0
   1: 0100007F:1538 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 102 1 00000000 100 0 0 10 0
   2: 3500007F:0035 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 103 1 00000000 100 0 0 10 0
   3: 0200C80A:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 104 1 00000000 100 0 0 10 0
   4: 00000000:1E01 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 105 1 00000000 100 0 0 10 0
   5: 0200C80A:01BB 01010101:01BB 01 00000000:00000000 00:00000000 00000000     0        0 106 1 00000000 100 0 0 10 0
";
        let ports4 = parse_proc_net_tcp(tcp4, false, &[7681]);
        assert!(ports4.contains(&2222)); // 0x08AE on 0.0.0.0
        assert!(ports4.contains(&8080)); // 0x1F90 on 10.200.0.2
        assert!(!ports4.contains(&5432)); // 127.0.0.1:5432 excluded
        assert!(!ports4.contains(&53)); // 127.0.0.53:53 excluded
        assert!(!ports4.contains(&7681)); // 0x1E01 excluded
        assert!(!ports4.contains(&443)); // st=01 ESTABLISHED excluded

        let tcp6 = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000000000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 201 1 00000000 100 0 0 10 0
   1: 00000000000000000000000001000000:1F91 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 202 1 00000000 100 0 0 10 0
   2: 0000000000000000FFFF00000100007F:2328 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 203 1 00000000 100 0 0 10 0
";
        let ports6 = parse_proc_net_tcp(tcp6, true, &[7681]);
        assert_eq!(ports6, BTreeSet::from([3000])); // only [::]:3000; ::1:8081 and ::ffff:127.0.0.1:9000 excluded
    }
}
