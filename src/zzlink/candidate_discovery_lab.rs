//! P0 candidate discovery lab: discover server-reflexive UDP endpoints without
//! creating another socket. This is a test-only, unauthenticated STUN Binding
//! subset, NOT P2P proof, a NAT-type detector, or a production transport.
//! The caller exclusively owns the unconnected socket until gathering ends.
//! Only explicit, pre-resolved allowed endpoints can receive a request.
use hbb_common::{
    anyhow::{anyhow, bail},
    sodiumoxide::{self, randombytes},
    tokio::{
        self,
        net::UdpSocket,
        time::{Duration, Instant},
    },
    ResultType,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const TRANSACTION: usize = 12;
const HEADER: usize = 20;
const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const XOR_MAPPED: u16 = 0x0020;
const FINGERPRINT: u16 = 0x8028;
const FINGERPRINT_XOR: u32 = 0x5354_554e;
const MAX_DATAGRAM: usize = 1200;
const MAX_ENDPOINTS: usize = 4;
const MAX_RECEIVED: usize = 128;
const MAX_BUDGET: Duration = Duration::from_millis(1500);
const FIRST_RETRANSMIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pattern {
    NoObservation,
    SingleObservation,
    /// The sampled destinations gave the same mapped endpoint. This does not
    /// establish endpoint-independent mapping or the filtering policy.
    SameObservedMapping,
    /// Distinct sampled destinations returned different mappings. No NAT type
    /// or conclusion about possible direct connectivity is implied.
    DifferentObservedMapping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Observation {
    pub(super) responder: SocketAddr,
    pub(super) mapped: SocketAddr,
}

/// The unconnected socket is moved in and out, never rebound, connected or
/// cloned by the lab. Next use it for a separately authenticated peer proof.
pub(super) struct Discovery {
    pub(super) socket: UdpSocket,
    pub(super) observations: Vec<Observation>,
    pub(super) pattern: Pattern,
}

struct Query {
    server: SocketAddr,
    transaction: [u8; TRANSACTION],
    observed: Option<SocketAddr>,
}

// Conservative subset of public unicast; never use an observation as proof
// of global reachability. Private, local, documentation and special ranges
// are intentionally excluded from server-reflexive candidates.
fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a != 0
        && a < 224
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_broadcast()
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 192 && b == 0 && (c == 0 || c == 2))
        && !(a == 192 && b == 88 && c == 99)
        && !(a == 198 && (b == 18 || b == 19))
        && !(a == 198 && b == 51 && c == 100)
        && !(a == 203 && b == 0 && c == 113)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    s[0] & 0xe000 == 0x2000
        // Exclude IETF special-purpose 2001::/23, docs, deprecated 6to4,
        // and the additional documentation range 3fff::/20.
        && !(s[0] == 0x2001 && s[1] < 0x0200)
        && !(s[0] == 0x2001 && s[1] == 0x0db8)
        && s[0] != 0x2002
        && !(s[0] == 0x3fff && s[1] < 0x1000)
}

pub(super) fn public_address(addr: SocketAddr) -> bool {
    match addr {
        SocketAddr::V4(v4) => public_v4(*v4.ip()),
        SocketAddr::V6(v6) => {
            v6.flowinfo() == 0 && v6.scope_id() == 0 && public_v6(*v6.ip())
        }
    }
}

/// A loopback responder is permitted only by an explicit lab fixture flag.
/// LAN-only/private STUN is not implemented by this narrow WAN discovery
/// subset. For private deployments we keep the existing LAN path.
fn allowed_server(addr: SocketAddr, loopback_fixture: bool) -> bool {
    if addr.port() < 1024 && addr.port() != 443 {
        return false;
    }
    if public_address(addr) {
        return true;
    }
    loopback_fixture
        && addr.ip().is_loopback()
        && match addr {
            SocketAddr::V4(_) => true,
            SocketAddr::V6(v6) => v6.flowinfo() == 0 && v6.scope_id() == 0,
        }
}

fn allowed_mapping(addr: SocketAddr) -> bool {
    // As in the signed probe lab, do not nominate privileged ports. The mock
    // responders return synthetic public mapped addresses even for loopback.
    addr.port() >= 1024 && public_address(addr)
}

fn request(transaction: &[u8; TRANSACTION]) -> [u8; HEADER] {
    let mut msg = [0u8; HEADER];
    msg[..2].copy_from_slice(&BINDING_REQUEST.to_be_bytes());
    msg[4..8].copy_from_slice(&COOKIE);
    msg[8..].copy_from_slice(transaction);
    msg
}

fn be16(data: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(..2)?.try_into().ok()?))
}

fn be32(data: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(..4)?.try_into().ok()?))
}

// RFC 8489 section 14.7 fingerprint CRC-32 is only a corruption/demux check,
// not integrity authentication. No credentials or shared secrets in this lab.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn decode_xor_mapped(value: &[u8], transaction: &[u8; TRANSACTION]) -> Option<SocketAddr> {
    // Alignment byte is ignored by RFC 8489, while family/length are strict.
    let family = *value.get(1)?;
    let port = be16(value.get(2..4)?)? ^ u16::from_be_bytes([COOKIE[0], COOKIE[1]]);
    let ip = match (family, value.len()) {
        (1, 8) => {
            let mut octets: [u8; 4] = value.get(4..8)?.try_into().ok()?;
            for (octet, mask) in octets.iter_mut().zip(COOKIE) {
                *octet ^= mask;
            }
            IpAddr::V4(Ipv4Addr::from(octets))
        }
        (2, 20) => {
            let mut octets: [u8; 16] = value.get(4..20)?.try_into().ok()?;
            for (octet, mask) in octets.iter_mut().zip(COOKIE.into_iter().chain(*transaction)) {
                *octet ^= mask;
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    let addr = SocketAddr::new(ip, port);
    allowed_mapping(addr).then_some(addr)
}

/// Only successful Binding responses with exactly the solicited 96-bit
/// transaction ID and current magic cookie, one XOR-MAPPED-ADDRESS, coherent
/// padded lengths, and no unsupported comprehension-required attributes.
/// Fingerprint, if present, must be valid and last; optional other attributes
/// cannot cause any redirects. Unauthenticated legacy MAPPED-ADDRESS alone,
/// unknown mandatory attributes, or a claimed message-integrity attribute
/// are not interpreted by this unauthenticated subset.
fn parse_response(data: &[u8], transaction: &[u8; TRANSACTION]) -> Option<SocketAddr> {
    if data.len() < HEADER
        || data.len() > MAX_DATAGRAM
        || be16(data)? != BINDING_SUCCESS
        || data[4..8] != COOKIE
        || data[8..HEADER] != *transaction
    {
        return None;
    }
    let body_len = be16(&data[2..4])? as usize;
    if body_len % 4 != 0 || HEADER + body_len != data.len() {
        return None;
    }
    let mut offset = HEADER;
    let mut mapped = None;
    while offset < data.len() {
        let attr = be16(data.get(offset..offset + 2)?)?;
        let len = be16(data.get(offset + 2..offset + 4)?)? as usize;
        let end = offset + 4 + len;
        let padded_end = offset + 4 + (len + 3) / 4 * 4;
        if padded_end > data.len() {
            return None;
        }
        let value = data.get(offset + 4..end)?;
        match attr {
            XOR_MAPPED => {
                if mapped.is_some() {
                    return None;
                }
                mapped = Some(decode_xor_mapped(value, transaction)?);
            }
            FINGERPRINT => {
                if len != 4
                    || padded_end != data.len()
                    || be32(value)? != crc32(&data[..offset]) ^ FINGERPRINT_XOR
                {
                    return None;
                }
            }
            // Never follow ALTERNATE-SERVER or any other optional address.
            optional if optional >= 0x8000 => {}
            _ => return None,
        }
        offset = padded_end;
    }
    mapped
}

fn classify(observations: &[Observation]) -> Pattern {
    match observations {
        [] => Pattern::NoObservation,
        [_] => Pattern::SingleObservation,
        [first, rest @ ..] if rest.iter().all(|x| x.mapped == first.mapped) => {
            Pattern::SameObservedMapping
        }
        _ => Pattern::DifferentObservedMapping,
    }
}

/// Gather on ONE already-bound socket on the selected interface. No DNS,
/// discovery server discovery, port guessing, alternate-server redirects,
/// or unrelated address sends. Require exclusive use of this moved-in socket
/// so STUN replies cannot steal app traffic. Timeout/invalid replies simply
/// yield fewer observations; the caller still owns the socket afterward.
/// A successful mapping is not authenticated peer reachability. The caller
/// must apply signed candidate negotiation and challenge-response proof on
/// the very same socket, then only a verified transport/session may win.
pub(super) async fn gather(
    socket: UdpSocket,
    allowed_endpoints: &[SocketAddr],
    budget: Duration,
    loopback_fixture: bool,
) -> ResultType<Discovery> {
    let start = Instant::now();
    let deadline = start + budget.min(MAX_BUDGET);
    let local = socket.local_addr()?;
    if socket.peer_addr().is_ok()
        || local.port() == 0
        || local.ip().is_unspecified()
        || budget.is_zero()
        || allowed_endpoints.is_empty()
        || allowed_endpoints.len() > MAX_ENDPOINTS
        || allowed_endpoints
            .iter()
            .any(|addr| !allowed_server(*addr, loopback_fixture) || addr.is_ipv4() != local.is_ipv4())
    {
        bail!("ZZLink STUN invalid socket/allowed endpoints");
    }
    sodiumoxide::init().map_err(|_| anyhow!("ZZLink crypto initialization"))?;
    let mut queries: Vec<Query> = Vec::new();
    for server in allowed_endpoints {
        if queries.iter().any(|q| q.server == *server) {
            continue;
        }
        let tx: [u8; TRANSACTION] = randombytes::randombytes(TRANSACTION)
            .try_into()
            .map_err(|_| anyhow!("ZZLink STUN transaction"))?;
        // Never reuse a transaction between destinations, even in the
        // cryptographically negligible chance of a collision.
        if queries.iter().any(|q| q.transaction == tx) {
            bail!("ZZLink STUN duplicate random transaction");
        }
        queries.push(Query {
            server: *server,
            transaction: tx,
            observed: None,
        });
    }

    let mut received = 0;
    let mut next_send = Some(start);
    let mut round = 0;
    // One extra byte means truncated oversize datagrams cannot accidentally
    // parse as a complete valid 1200-byte frame.
    let mut buf = [0u8; MAX_DATAGRAM + 1];
    while queries.iter().any(|q| q.observed.is_none()) {
        tokio::select! {
            biased;
            _ = tokio::time::sleep_until(deadline) => break,
            _ = tokio::time::sleep_until(next_send.unwrap_or(deadline)), if next_send.is_some() => {
                for query in queries.iter().filter(|q| q.observed.is_none()) {
                    // Retransmission uses the same transaction and exact
                    // destination. No more than 2 requests per endpoint.
                    let _ = tokio::time::timeout_at(
                        deadline,
                        socket.send_to(&request(&query.transaction), query.server),
                    ).await;
                }
                round += 1;
                next_send = (round == 1).then_some(start + FIRST_RETRANSMIT);
            }
            result = socket.recv_from(&mut buf) => {
                match result {
                    Ok((n, source)) => {
                        received += 1;
                        if received > MAX_RECEIVED {
                            // Fail closed under a packet flood; preserve only
                            // observations already accepted within the budget.
                            break;
                        }
                        if let Some(query) = queries.iter_mut().find(|q| {
                            q.server == source && q.observed.is_none() && round > 0
                        }) {
                            if let Some(addr) = parse_response(&buf[..n], &query.transaction) {
                                if addr.is_ipv4() == local.is_ipv4() {
                                    query.observed = Some(addr);
                                }
                            }
                        }
                    }
                    Err(_) => {
                        // On Windows ICMP or oversize UDP can surface as IO
                        // errors; do not spin or extend the absolute budget.
                        tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(5))).await;
                    }
                }
            }
        }
    }
    let observations: Vec<Observation> = queries
        .into_iter()
        .filter_map(|q| q.observed.map(|mapped| Observation { responder: q.server, mapped }))
        .collect();
    let pattern = classify(&observations);
    Ok(Discovery { socket, observations, pattern })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attribute(kind: u16, value: &[u8], output: &mut Vec<u8>) {
        output.extend_from_slice(&kind.to_be_bytes());
        output.extend_from_slice(&(value.len() as u16).to_be_bytes());
        output.extend_from_slice(value);
        output.resize((output.len() + 3) / 4 * 4, 0);
    }

    fn set_length(msg: &mut [u8]) {
        let len = (msg.len() - HEADER) as u16;
        msg[2..4].copy_from_slice(&len.to_be_bytes());
    }

    fn response(tx: &[u8; TRANSACTION], mapped: SocketAddr, fp: bool) -> Vec<u8> {
        let mut output = request(tx).to_vec();
        output[..2].copy_from_slice(&BINDING_SUCCESS.to_be_bytes());
        let mut value = vec![0, if mapped.is_ipv4() { 1 } else { 2 }];
        let port = mapped.port() ^ u16::from_be_bytes([COOKIE[0], COOKIE[1]]);
        value.extend_from_slice(&port.to_be_bytes());
        match mapped.ip() {
            IpAddr::V4(addr) => value.extend(addr.octets().into_iter().zip(COOKIE).map(|(a, b)| a ^ b)),
            IpAddr::V6(addr) => value.extend(addr.octets().into_iter().zip(COOKIE.into_iter().chain(*tx)).map(|(a, b)| a ^ b)),
        }
        attribute(XOR_MAPPED, &value, &mut output);
        // An irrelevant optional padded attribute exercises padded parsing.
        attribute(0x8022, b"lab", &mut output);
        if fp {
            let offset = output.len();
            attribute(FINGERPRINT, &[0; 4], &mut output);
            set_length(&mut output);
            let value = crc32(&output[..offset]) ^ FINGERPRINT_XOR;
            output[offset + 4..offset + 8].copy_from_slice(&value.to_be_bytes());
        } else {
            set_length(&mut output);
        }
        output
    }

    fn mapping(port: u16) -> SocketAddr {
        // Synthetic observation only. The test never sends to this address.
        SocketAddr::new(Ipv4Addr::new(8, 8, 4, 4).into(), port)
    }

    #[test]
    fn fixed_wire_vector_and_crc32() {
        // Independent known field values: port 50000 (0xc350) XOR 0x2112 =
        // 0xe242, 8.8.4.4 XOR cookie = 29 1a a0 46.
        let data = [
            0x01, 0x01, 0, 12, 0x21, 0x12, 0xa4, 0x42,
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
            0, 0x20, 0, 8, 0, 1, 0xe2, 0x42, 0x29, 0x1a, 0xa0, 0x46,
        ];
        let tx = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        assert_eq!(parse_response(&data, &tx), Some(mapping(50000)));
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let ipv6: SocketAddr = "[2606:4700:4700::1111]:50000".parse().unwrap();
        assert_eq!(parse_response(&response(&tx, ipv6, true), &tx), Some(ipv6));
    }

    #[test]
    fn malformed_truncated_duplicate_or_unknown_mandatory_attributes_fail_closed() {
        let tx = [9; TRANSACTION];
        let clean = response(&tx, mapping(50000), true);
        assert_eq!(parse_response(&clean, &tx), Some(mapping(50000)));
        assert_eq!(parse_response(&clean, &[8; TRANSACTION]), None);
        for offset in [0, 3, 4, 15, 24, clean.len() - 1] {
            let mut broken = clean.clone();
            broken[offset] ^= 1;
            assert_eq!(parse_response(&broken, &tx), None, "offset {offset}");
        }
        for prefix in 0..clean.len() {
            assert_eq!(parse_response(&clean[..prefix], &tx), None);
        }
        let mut extra = response(&tx, mapping(50000), false);
        let duplicate = extra[HEADER..HEADER + 12].to_vec();
        extra.extend_from_slice(&duplicate);
        set_length(&mut extra);
        assert_eq!(parse_response(&extra, &tx), None);

        let mut unknown = response(&tx, mapping(50000), false);
        attribute(0x000f, &[0], &mut unknown);
        set_length(&mut unknown);
        assert_eq!(parse_response(&unknown, &tx), None);
        let mut after_fp = clean;
        attribute(0x8022, b"after", &mut after_fp);
        set_length(&mut after_fp);
        assert_eq!(parse_response(&after_fp, &tx), None);
    }

    #[test]
    fn unsafe_mapped_addresses_and_privileged_ports_are_rejected() {
        let tx = [5; TRANSACTION];
        for addr in [
            "127.0.0.1:40000", "0.0.0.0:40000", "169.254.169.254:40000",
            "224.0.0.1:40000", "255.255.255.255:40000", "240.0.0.1:40000",
            "10.0.0.1:40000", "172.16.0.1:40000", "192.168.1.1:40000",
            "100.64.0.1:40000", "192.0.2.1:40000", "192.88.99.1:40000",
            "198.18.0.1:40000", "198.51.100.1:40000", "203.0.113.1:40000",
            "8.8.8.8:0", "8.8.8.8:80", "[::]:40000", "[::1]:40000",
            "[::ffff:8.8.8.8]:40000", "[fe80::1]:40000", "[fc00::1]:40000",
            "[ff00::1]:40000", "[2001:db8::1]:40000",
        ] {
            let addr: SocketAddr = addr.parse().unwrap();
            assert_eq!(parse_response(&response(&tx, addr, true), &tx), None, "{addr}");
        }
        assert!(!allowed_server("127.0.0.1:3478".parse().unwrap(), false));
        assert!(allowed_server("127.0.0.1:3478".parse().unwrap(), true));
        assert!(!allowed_server("169.254.169.254:3478".parse().unwrap(), true));
    }

    async fn mock_response(socket: &UdpSocket, mapped: SocketAddr) -> (SocketAddr, [u8; TRANSACTION]) {
        let mut data = [0; MAX_DATAGRAM];
        let (n, client) = socket.recv_from(&mut data).await.unwrap();
        assert_eq!(n, HEADER);
        let tx: [u8; TRANSACTION] = data[8..HEADER].try_into().unwrap();
        assert_eq!(&data[..n], &request(&tx));
        socket.send_to(&response(&tx, mapped, true), client).await.unwrap();
        (client, tx)
    }

    #[tokio::test]
    async fn two_mock_stun_mappings_and_socket_reuse() {
        for (second_port, expected) in [
            (50000, Pattern::SameObservedMapping),
            (50001, Pattern::DifferentObservedMapping),
        ] {
            let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let local = client.local_addr().unwrap();
            let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let endpoints = [a.local_addr().unwrap(), b.local_addr().unwrap()];
            let (result, (seen_a, tx_a), (seen_b, tx_b)) = tokio::time::timeout(
                Duration::from_secs(3),
                async {
                    tokio::join!(
                        gather(client, &endpoints, MAX_BUDGET, true),
                        mock_response(&a, mapping(50000)),
                        mock_response(&b, mapping(second_port))
                    )
                },
            ).await.unwrap();
            let result = result.unwrap();
            assert_eq!(result.pattern, expected);
            assert_eq!(result.observations.len(), 2);
            assert_eq!(result.observations[0].mapped, mapping(50000));
            assert_eq!(result.observations[1].mapped, mapping(second_port));
            assert_eq!(seen_a, local);
            assert_eq!(seen_b, local);
            assert_ne!(tx_a, tx_b);
            assert_eq!(result.socket.local_addr().unwrap(), local);
            assert!(result.socket.peer_addr().is_err());

            // Demonstrate that the next proof can use the ORIGINAL bound socket.
            // This marker is only a local fixture, not an authenticated path.
            result.socket.send_to(b"next-peer-proof", endpoints[0]).await.unwrap();
            let mut marker = [0; 64];
            let (n, from) = tokio::time::timeout(Duration::from_secs(1), a.recv_from(&mut marker)).await.unwrap().unwrap();
            assert_eq!(&marker[..n], b"next-peer-proof");
            assert_eq!(from, local);
        }
    }

    #[tokio::test]
    async fn wrong_source_wrong_transaction_and_unsafe_mapping_are_ignored() {
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let allowed = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let rogue = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let destination = [allowed.local_addr().unwrap()];
        let spoof = async {
            let mut data = [0; HEADER];
            let (_, peer) = allowed.recv_from(&mut data).await.unwrap();
            let tx: [u8; TRANSACTION] = data[8..].try_into().unwrap();
            let mut wrong = tx;
            wrong[0] ^= 1;
            rogue.send_to(&response(&tx, mapping(51000), true), peer).await.unwrap();
            allowed.send_to(&response(&wrong, mapping(51001), true), peer).await.unwrap();
            allowed.send_to(&response(&tx, "127.0.0.1:50000".parse().unwrap(), true), peer).await.unwrap();
        };
        let start = Instant::now();
        let (result, _) = tokio::join!(
            gather(client, &destination, Duration::from_millis(225), true),
            spoof,
        );
        let result = result.unwrap();
        assert_eq!(result.pattern, Pattern::NoObservation);
        assert!(result.observations.is_empty());
        assert!(start.elapsed() >= Duration::from_millis(200));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn valid_response_after_forgery_wins_without_contacting_rogue() {
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let allowed = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let rogue = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let destination = [allowed.local_addr().unwrap()];
        let replies = async {
            let mut data = [0; HEADER];
            let (_, peer) = allowed.recv_from(&mut data).await.unwrap();
            let tx: [u8; TRANSACTION] = data[8..].try_into().unwrap();
            let mut wrong = tx;
            wrong[0] ^= 1;
            rogue.send_to(&response(&tx, mapping(51000), true), peer).await.unwrap();
            allowed.send_to(&response(&wrong, mapping(51001), true), peer).await.unwrap();
            allowed.send_to(&response(&tx, mapping(52000), true), peer).await.unwrap();
        };
        let (result, _) = tokio::join!(gather(client, &destination, MAX_BUDGET, true), replies);
        let result = result.unwrap();
        assert_eq!(result.pattern, Pattern::SingleObservation);
        assert_eq!(result.observations[0].mapped, mapping(52000));
        let mut buf = [0; HEADER];
        assert!(tokio::time::timeout(Duration::from_millis(50), rogue.recv_from(&mut buf)).await.is_err());
    }

    #[tokio::test]
    async fn timeout_is_bounded_and_valid_duplicate_destinations_are_deduplicated() {
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let endpoint = silent.local_addr().unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = client.local_addr().unwrap();
        let start = Instant::now();
        let result = gather(client, &[endpoint, endpoint], Duration::from_secs(5), true).await.unwrap();
        assert_eq!(result.pattern, Pattern::NoObservation);
        assert!(start.elapsed() >= MAX_BUDGET);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(result.socket.local_addr().unwrap(), local);

        let mut buf = [0; HEADER];
        let (n, from) = silent.try_recv_from(&mut buf).unwrap();
        assert_eq!((n, from), (HEADER, local));
        let first = buf;
        let (n, from) = silent.try_recv_from(&mut buf).unwrap();
        assert_eq!((n, from), (HEADER, local));
        assert_eq!(first, buf, "one transaction per destination");
        assert!(silent.try_recv_from(&mut buf).is_err(), "max two requests total");
    }

    #[tokio::test]
    async fn invalid_socket_and_allowlist_fail_before_sending() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let endpoint = server.local_addr().unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert!(gather(client, &[endpoint], MAX_BUDGET, false).await.is_err());
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert!(gather(client, &[endpoint; MAX_ENDPOINTS + 1], MAX_BUDGET, true).await.is_err());
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.connect(endpoint).await.unwrap();
        assert!(gather(client, &[endpoint], MAX_BUDGET, true).await.is_err());
        let mut buf = [0; HEADER];
        assert!(server.try_recv_from(&mut buf).is_err());
    }
}
