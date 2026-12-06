//! Pure-Rust IPv4, TCP, UDP, and ICMP Echo header parsing, building, and RFC 1071 checksums.

use std::net::Ipv4Addr;

pub(super) const CONTAINER_IPV4: Ipv4Addr = Ipv4Addr::new(10, 200, 0, 2);
pub(super) const GATEWAY_IPV4: Ipv4Addr = Ipv4Addr::new(10, 200, 0, 1);

pub(super) const PROTO_ICMP: u8 = 1;
pub(super) const PROTO_TCP: u8 = 6;
pub(super) const PROTO_UDP: u8 = 17;

pub(super) const ICMP_ECHO_REPLY: u8 = 0;
pub(super) const ICMP_ECHO_REQUEST: u8 = 8;

/// Zero-copy parsed IPv4 packet view.
#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedIpv4<'a> {
    pub(super) proto: u8,
    pub(super) is_fragment: bool,
    pub(super) src: Ipv4Addr,
    pub(super) dst: Ipv4Addr,
    pub(super) payload: &'a [u8],
}

/// Parsed TCP header port and flag fields.
#[derive(Debug, Clone, Copy)]
pub(super) struct TcpInfo {
    pub(super) src_port: u16,
    pub(super) dst_port: u16,
    pub(super) flags: u8,
}

impl TcpInfo {
    /// Returns `true` when `SYN` is set and both `ACK` and `RST` are clear.
    #[must_use]
    pub(super) fn is_syn_only(self) -> bool {
        (self.flags & 0x16) == 0x02
    }
}

/// Zero-copy parsed UDP datagram view.
#[derive(Debug, Clone, Copy)]
pub(super) struct UdpPacket<'a> {
    pub(super) src_port: u16,
    pub(super) dst_port: u16,
    pub(super) payload: &'a [u8],
}

/// Zero-copy parsed ICMP Echo Request/Reply view.
#[derive(Debug, Clone, Copy)]
pub(super) struct IcmpEcho<'a> {
    pub(super) icmp_type: u8,
    pub(super) id: u16,
    pub(super) seq: u16,
    pub(super) payload: &'a [u8],
}

/// Parses an IPv4 packet slice without heap allocation.
#[must_use]
pub(super) fn parse_ipv4(pkt: &[u8]) -> Option<ParsedIpv4<'_>> {
    if pkt.len() < 20 {
        return None;
    }
    let version = pkt[0] >> 4;
    let ihl = ((pkt[0] & 0x0F) as usize) * 4;
    if version != 4 || ihl < 20 || pkt.len() < ihl {
        return None;
    }
    let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    if total_len < ihl || total_len > pkt.len() {
        return None;
    }
    let frag_field = u16::from_be_bytes([pkt[6], pkt[7]]);
    let is_fragment = (frag_field & 0x3FFF) != 0;
    let src = Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]);
    let dst = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
    Some(ParsedIpv4 {
        proto: pkt[9],
        is_fragment,
        src,
        dst,
        payload: &pkt[ihl..total_len],
    })
}

/// Parses TCP ports and flags from a TCP segment slice.
#[must_use]
pub(super) fn parse_tcp_header(tcp: &[u8]) -> Option<TcpInfo> {
    if tcp.len() < 20 {
        return None;
    }
    Some(TcpInfo {
        src_port: u16::from_be_bytes([tcp[0], tcp[1]]),
        dst_port: u16::from_be_bytes([tcp[2], tcp[3]]),
        flags: tcp[13],
    })
}

/// Parses a UDP datagram from an IPv4 payload slice.
#[must_use]
pub(super) fn parse_udp(udp: &[u8]) -> Option<UdpPacket<'_>> {
    if udp.len() < 8 {
        return None;
    }
    let len = u16::from_be_bytes([udp[4], udp[5]]) as usize;
    if len < 8 || len > udp.len() {
        return None;
    }
    Some(UdpPacket {
        src_port: u16::from_be_bytes([udp[0], udp[1]]),
        dst_port: u16::from_be_bytes([udp[2], udp[3]]),
        payload: &udp[8..len],
    })
}

/// Parses an ICMP Echo Request or Reply from an IPv4 payload slice.
#[must_use]
pub(super) fn parse_icmp_echo(icmp: &[u8]) -> Option<IcmpEcho<'_>> {
    if icmp.len() < 8 {
        return None;
    }
    let icmp_type = icmp[0];
    let code = icmp[1];
    if code != 0 || (icmp_type != ICMP_ECHO_REQUEST && icmp_type != ICMP_ECHO_REPLY) {
        return None;
    }
    Some(IcmpEcho {
        icmp_type,
        id: u16::from_be_bytes([icmp[4], icmp[5]]),
        seq: u16::from_be_bytes([icmp[6], icmp[7]]),
        payload: &icmp[8..],
    })
}

/// Computes the standard RFC 1071 Internet checksum over `data`.
#[must_use]
pub(super) fn internet_checksum(data: &[u8]) -> u16 {
    finalize_checksum(sum_16bit_words(0, data))
}

/// Builds a complete IPv4 + UDP packet with valid IPv4 header and UDP pseudo-header checksums.
#[must_use]
pub(super) fn build_ipv4_udp(
    src_ip: Ipv4Addr,
    src_port: u16,
    dst_ip: Ipv4Addr,
    dst_port: u16,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let udp_len = 8_usize.checked_add(payload.len())?;
    let total_len = 20_usize.checked_add(udp_len)?;
    let total_u16 = u16::try_from(total_len).ok()?;
    let udp_u16 = u16::try_from(udp_len).ok()?;

    let mut pkt = vec![0_u8; total_len];
    write_ipv4_header(&mut pkt[..20], total_u16, PROTO_UDP, src_ip, dst_ip);
    pkt[20..22].copy_from_slice(&src_port.to_be_bytes());
    pkt[22..24].copy_from_slice(&dst_port.to_be_bytes());
    pkt[24..26].copy_from_slice(&udp_u16.to_be_bytes());
    pkt[28..].copy_from_slice(payload);

    let csum = transport_checksum(src_ip, dst_ip, PROTO_UDP, &pkt[20..]);
    let udp_csum = if csum == 0 { 0xFFFF } else { csum };
    pkt[26..28].copy_from_slice(&udp_csum.to_be_bytes());
    Some(pkt)
}

/// Builds a complete IPv4 + ICMP Echo packet with valid IPv4 and ICMP checksums.
#[must_use]
pub(super) fn build_ipv4_icmp_echo(
    src_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    icmp_type: u8,
    id: u16,
    seq: u16,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let total_len = 20_usize.checked_add(8)?.checked_add(payload.len())?;
    let total_u16 = u16::try_from(total_len).ok()?;

    let mut pkt = vec![0_u8; total_len];
    write_ipv4_header(&mut pkt[..20], total_u16, PROTO_ICMP, src_ip, dst_ip);
    pkt[20] = icmp_type;
    pkt[21] = 0;
    pkt[24..26].copy_from_slice(&id.to_be_bytes());
    pkt[26..28].copy_from_slice(&seq.to_be_bytes());
    pkt[28..].copy_from_slice(payload);

    let csum = internet_checksum(&pkt[20..]);
    pkt[22..24].copy_from_slice(&csum.to_be_bytes());
    Some(pkt)
}

fn write_ipv4_header(hdr: &mut [u8], total_len: u16, proto: u8, src: Ipv4Addr, dst: Ipv4Addr) {
    hdr[0] = 0x45;
    hdr[1] = 0;
    hdr[2..4].copy_from_slice(&total_len.to_be_bytes());
    hdr[4..6].copy_from_slice(&[0, 0]);
    hdr[6..8].copy_from_slice(&0x4000_u16.to_be_bytes());
    hdr[8] = 64;
    hdr[9] = proto;
    hdr[10..12].copy_from_slice(&[0, 0]);
    hdr[12..16].copy_from_slice(&src.octets());
    hdr[16..20].copy_from_slice(&dst.octets());
    let csum = internet_checksum(&hdr[..20]);
    hdr[10..12].copy_from_slice(&csum.to_be_bytes());
}

fn transport_checksum(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, segment: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    sum = sum_16bit_words(sum, &src.octets());
    sum = sum_16bit_words(sum, &dst.octets());
    sum += u32::from(proto);
    sum += segment.len() as u32;
    sum = sum_16bit_words(sum, segment);
    finalize_checksum(sum)
}

fn sum_16bit_words(mut sum: u32, data: &[u8]) -> u32 {
    let mut i = 0;
    while i + 1 < data.len() {
        sum += u32::from(u16::from_be_bytes([data[i], data[i + 1]]));
        i += 2;
    }
    if i < data.len() {
        sum += u32::from(data[i]) << 8;
    }
    sum
}

fn finalize_checksum(mut sum: u32) -> u16 {
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_udp_with_valid_checksums() {
        let pkt = build_ipv4_udp(
            GATEWAY_IPV4,
            53,
            CONTAINER_IPV4,
            54321,
            b"\x12\x34\x01\x00hello",
        )
        .expect("build udp");
        let ip = parse_ipv4(&pkt).expect("parse ipv4");
        assert_eq!(ip.proto, PROTO_UDP);
        assert!(!ip.is_fragment);
        assert_eq!(ip.src, GATEWAY_IPV4);
        assert_eq!(ip.dst, CONTAINER_IPV4);
        assert_eq!(internet_checksum(&pkt[..20]), 0);
        assert_eq!(transport_checksum(ip.src, ip.dst, PROTO_UDP, ip.payload), 0);
        let udp = parse_udp(ip.payload).expect("parse udp");
        assert_eq!(udp.src_port, 53);
        assert_eq!(udp.dst_port, 54321);
        assert_eq!(udp.payload, b"\x12\x34\x01\x00hello");
    }

    #[test]
    fn builds_and_parses_icmp_echo_and_tcp_syn() {
        let icmp_pkt = build_ipv4_icmp_echo(
            GATEWAY_IPV4,
            CONTAINER_IPV4,
            ICMP_ECHO_REPLY,
            0x1234,
            7,
            b"ping-data",
        )
        .expect("build icmp");
        let ip = parse_ipv4(&icmp_pkt).expect("parse ipv4");
        assert_eq!(ip.proto, PROTO_ICMP);
        assert_eq!(internet_checksum(&icmp_pkt[..20]), 0);
        assert_eq!(internet_checksum(ip.payload), 0);
        let echo = parse_icmp_echo(ip.payload).expect("parse echo");
        assert_eq!(echo.icmp_type, ICMP_ECHO_REPLY);
        assert_eq!(echo.id, 0x1234);
        assert_eq!(echo.seq, 7);
        assert_eq!(echo.payload, b"ping-data");

        let mut tcp_hdr = [0_u8; 20];
        tcp_hdr[0..2].copy_from_slice(&40000_u16.to_be_bytes());
        tcp_hdr[2..4].copy_from_slice(&443_u16.to_be_bytes());
        tcp_hdr[13] = 0x02; // SYN
        let info = parse_tcp_header(&tcp_hdr).expect("parse tcp");
        assert!(info.is_syn_only());
        assert_eq!((info.src_port, info.dst_port), (40000, 443));
        tcp_hdr[13] = 0x12; // SYN-ACK
        assert!(!parse_tcp_header(&tcp_hdr).expect("synack").is_syn_only());
    }
}
