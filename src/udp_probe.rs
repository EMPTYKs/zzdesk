//! Return-routability proof for an actual direct UDP punch socket.
//! No legacy unauthenticated TestNatResponse can furnish a punch port.
use bytes::Bytes;
use hbb_common::tokio::{self, net::UdpSocket};
use hbb_common::{
    anyhow::{anyhow, bail},
    protobuf::Message as _,
    rendezvous_proto::{rendezvous_message, RendezvousMessage, TestNatRequest, TestNatResponse},
    timeout, ResultType, Stream,
};
use std::{net::SocketAddr, sync::Arc};

const TICKET_BYTES: usize = 32;
const STAGE_ISSUE: i32 = 1;
const STAGE_CHALLENGE: i32 = 2;
const STAGE_ECHO: i32 = 3;
const STAGE_QUERY: i32 = 4;
const UDP_ROUND_MS: u64 = 450;
const TCP_ROUND_MS: u64 = 1000;
const MAX_ROUNDS: usize = 3;
pub(crate) const IPV6_FAMILY: i32 = 6;

// No mapped-v4, local/link-local, multicast, unspecified or scoped addresses.
// Return-routability proof is required in addition to this global prefix.
pub(crate) fn valid_ipv6_endpoint(addr: SocketAddr) -> bool {
    matches!(addr, SocketAddr::V6(v6) if v6.port() != 0
        && v6.scope_id() == 0 && v6.ip().segments()[0] & 0xe000 == 0x2000)
}

pub(crate) fn may_have_ipv6_server(host: &str) -> bool {
    // An IPv4 literal has no AAAA counterpart. Never contact an alternate
    // hostname or guessed server IPv6 address.
    match host.parse::<SocketAddr>() {
        Ok(addr) => valid_ipv6_endpoint(addr),
        Err(_) => host.rsplit_once(':').map(|(name, port)| {
            !name.is_empty() && port.parse::<u16>().map(|p| p != 0).unwrap_or(false)
                && name.parse::<std::net::Ipv4Addr>().is_err()
                && !name.contains('/') && !name.contains(':') && !name.contains('@')
        }).unwrap_or(false),
    }
}

async fn ipv6_server(host: &str) -> ResultType<SocketAddr> {
    if !may_have_ipv6_server(host) { bail!("No configured IPv6 rendezvous endpoint"); }
    let addresses = timeout(500, tokio::net::lookup_host(host)).await??;
    addresses.filter(|a| valid_ipv6_endpoint(*a)).next()
        .ok_or_else(|| anyhow!("No global IPv6 address for configured rendezvous host"))
}


pub(crate) struct VerifiedUdp {
    pub(crate) socket: Arc<UdpSocket>,
    pub(crate) token: Bytes,
    pub(crate) port: u16,
}

pub(crate) fn valid_ticket(ticket: &[u8]) -> bool {
    ticket.len() == TICKET_BYTES && ticket.iter().any(|&b| b != 0)
}

pub(crate) fn raw_peer_addr(stream: &Stream) -> Option<SocketAddr> {
    match stream {
        Stream::Tcp(tcp) => tcp.direct_peer_addr(),
        _ => None,
    }
}

fn normalize_mapped_addr(addr: SocketAddr) -> SocketAddr {
    if let SocketAddr::V6(v6) = addr {
        if let Some(ip) = v6.ip().to_ipv4_mapped() {
            return SocketAddr::new(ip.into(), v6.port());
        }
    }
    addr
}

fn request(stage: i32, token: Bytes, challenge: Bytes, peer_id: String, family: i32) -> RendezvousMessage {
    let mut msg = RendezvousMessage::new();
    msg.set_test_nat_request(TestNatRequest {
        udp_probe_token: token,
        udp_probe_challenge: challenge,
        udp_peer_id: peer_id,
        udp_probe_stage: stage,
        udp_probe_family: family,
        ..Default::default()
    });
    msg
}

async fn tcp_roundtrip(
    stream: &mut Stream,
    message: RendezvousMessage,
) -> ResultType<TestNatResponse> {
    timeout(TCP_ROUND_MS, async {
        stream.send(&message).await?;
        let response = crate::get_next_nonkeyexchange_msg(stream, Some(TCP_ROUND_MS))
            .await
            .ok_or_else(|| anyhow!("UDP proof response missing"))?;
        match response.union {
            Some(rendezvous_message::Union::TestNatResponse(response)) => Ok(response),
            _ => bail!("UDP proof response invalid"),
        }
    })
    .await?
}

pub(crate) async fn issue_and_verify(
    stream: &mut Stream,
    peer_id: &str,
) -> ResultType<VerifiedUdp> {
    issue_and_verify_family(stream, peer_id, None).await
}

pub(crate) async fn issue_and_verify_ipv6(
    stream: &mut Stream, peer_id: &str, host: &str,
) -> ResultType<VerifiedUdp> {
    let server = ipv6_server(host).await?;
    issue_and_verify_family(stream, peer_id, Some(server)).await
}

async fn issue_and_verify_family(
    stream: &mut Stream, peer_id: &str, ipv6: Option<SocketAddr>,
) -> ResultType<VerifiedUdp> {
    if raw_peer_addr(stream).is_none() {
        bail!("UDP proof requires raw direct TCP");
    }
    let family = if ipv6.is_some() { IPV6_FAMILY } else { 0 };
    let response = tcp_roundtrip(
        stream,
        request(STAGE_ISSUE, Bytes::new(), Bytes::new(), peer_id.to_owned(), family),
    )
    .await?;
    if !valid_ticket(&response.udp_probe_token) || !response.udp_probe_challenge.is_empty()
        || response.udp_probe_family != family {
        bail!("UDP proof unavailable on this rendezvous server");
    }
    verify_ticket_family(stream, response.udp_probe_token, ipv6).await
}

/// Both the controller and controlled peer query over the very TCP socket that
/// will subsequently carry PunchHoleRequest or PunchHoleSent. Do not use a
/// registration socket or another UDP port after this step.
pub(crate) async fn verify_ticket(stream: &mut Stream, token: Bytes) -> ResultType<VerifiedUdp> {
    verify_ticket_family(stream, token, None).await
}

pub(crate) async fn verify_ticket_ipv6(
    stream: &mut Stream, token: Bytes, host: &str,
) -> ResultType<VerifiedUdp> {
    let server = ipv6_server(host).await?;
    verify_ticket_family(stream, token, Some(server)).await
}

async fn verify_ticket_family(
    stream: &mut Stream, token: Bytes, ipv6: Option<SocketAddr>,
) -> ResultType<VerifiedUdp> {
    if !valid_ticket(&token) {
        bail!("UDP proof ticket invalid");
    }
    let tcp_server = normalize_mapped_addr(
        raw_peer_addr(stream).ok_or_else(|| anyhow!("UDP proof requires raw direct TCP"))?,
    );
    let family = if ipv6.is_some() { IPV6_FAMILY } else { 0 };
    let server = ipv6.unwrap_or(tcp_server);
    if family == IPV6_FAMILY && !valid_ipv6_endpoint(server) {
        bail!("Invalid IPv6 proof rendezvous endpoint");
    }
    // Use the TCP connection's concrete local interface/IP, not a wildcard socket
    // that another route or VPN might send from a different source. A failed bind
    // simply disables this UDP attempt, keeping the ordinary TCP/relay alternatives.
    let mut local = if family == IPV6_FAMILY {
        // UDP connect performs route/source selection without sending any
        // bytes. Bind the proof socket to this concrete interface address;
        // that same bound socket is kept for challenge, peer punch and KCP.
        let route = UdpSocket::bind("[::]:0").await?;
        route.connect(server).await?;
        let addr = route.local_addr()?;
        if !valid_ipv6_endpoint(addr) { bail!("IPv6 route has no global source"); }
        addr
    } else { normalize_mapped_addr(stream.local_addr()) };
    if local.ip().is_unspecified() || local.is_ipv4() != server.is_ipv4() {
        bail!("UDP proof local TCP address unavailable");
    }
    local.set_port(0);
    let socket = Arc::new(UdpSocket::bind(local).await?);
    let padded = request(
        STAGE_CHALLENGE,
        token.clone(),
        Bytes::from(vec![0; TICKET_BYTES]),
        String::new(),
        family,
    )
    .write_to_bytes()?;
    let mut challenge = None;
    for _ in 0..MAX_ROUNDS {
        let attempt: ResultType<Bytes> = match timeout(UDP_ROUND_MS, async {
            socket.send_to(&padded, server).await?;
            let mut buf = [0u8; 512];
            loop {
                let (n, source) = socket.recv_from(&mut buf).await?;
                if source != server {
                    continue;
                }
                if let Ok(msg) = RendezvousMessage::parse_from_bytes(&buf[..n]) {
                    if let Some(rendezvous_message::Union::TestNatResponse(response)) = msg.union {
                        if response.udp_probe_token == token && response.udp_probe_family == family
                            && valid_ticket(&response.udp_probe_challenge)
                        {
                            return Ok(response.udp_probe_challenge);
                        }
                    }
                }
            }
        })
        .await
        {
            Ok(result) => result,
            Err(_) => continue,
        };
        if let Ok(value) = attempt {
            challenge = Some(value);
            break;
        }
    }
    let challenge = challenge.ok_or_else(|| anyhow!("UDP proof challenge unavailable"))?;
    let echo = request(STAGE_ECHO, token.clone(), challenge, String::new(), family).write_to_bytes()?;
    for round in 0..MAX_ROUNDS {
        timeout(UDP_ROUND_MS, socket.send_to(&echo, server)).await??;
        // TCP can beat the UDP echo at the server; query is permitted to report
        // port zero with the same ticket, in which case retry a bounded number.
        let response = tcp_roundtrip(
            stream,
            request(STAGE_QUERY, token.clone(), Bytes::new(), String::new(), family),
        )
        .await?;
        if response.udp_probe_token != token || !response.udp_probe_challenge.is_empty()
            || response.udp_probe_family != family {
            bail!("UDP proof query ticket mismatch");
        }
        if let Ok(port) = u16::try_from(response.port) {
            if port != 0 {
                return Ok(VerifiedUdp {
                    socket,
                    token,
                    port,
                });
            }
        }
        if response.port != 0 {
            bail!("UDP proof port invalid");
        }
        if round + 1 < MAX_ROUNDS {
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
        }
    }
    bail!("UDP proof mapping not confirmed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::tcp::FramedStream;

    async fn read_tcp(stream: &mut Stream) -> TestNatRequest {
        crate::get_next_nonkeyexchange_msg(stream, Some(2000))
            .await
            .expect("TCP request")
            .test_nat_request()
            .clone()
    }
    async fn read_udp(socket: &UdpSocket) -> (TestNatRequest, SocketAddr) {
        let mut bytes = [0u8; 512];
        let (n, source) = timeout(2000, socket.recv_from(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        let request = RendezvousMessage::parse_from_bytes(&bytes[..n]).unwrap();
        (request.test_nat_request().clone(), source)
    }
    fn response(token: Bytes, challenge: Bytes, port: i32) -> RendezvousMessage {
        let mut msg = RendezvousMessage::new();
        msg.set_test_nat_response(TestNatResponse {
            udp_probe_token: token,
            udp_probe_challenge: challenge,
            port,
            ..Default::default()
        });
        msg
    }
    async fn connected_pair() -> (Stream, Stream, SocketAddr) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        connected_pair_from_listener(listener).await
    }
    async fn connected_pair_from_listener(listener:tokio::net::TcpListener) -> (Stream, Stream, SocketAddr) {
        let address = listener.local_addr().unwrap();
        let client = tokio::net::TcpStream::connect(address).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        let caddr = client.local_addr().unwrap();
        let saddr = server.local_addr().unwrap();
        (
            Stream::Tcp(FramedStream::from(client, caddr)),
            Stream::Tcp(FramedStream::from(server, saddr)),
            address,
        )
    }
    /// Test fixture only. TCP and UDP have independent Windows excluded-port
    /// ranges. Reserve both sockets on the same loopback address before any
    /// protocol assertions, retrying a bounded number of random UDP ports if
    /// the corresponding TCP port is unavailable.
    fn bind_same_loopback_tcp_udp()->std::io::Result<(std::net::TcpListener,std::net::UdpSocket)> {
        let mut last=None;
        for _ in 0..32 {
            let udp=std::net::UdpSocket::bind("127.0.0.1:0")?;
            let address=udp.local_addr()?;
            match std::net::TcpListener::bind(address) {
                Ok(tcp)=>{
                    tcp.set_nonblocking(true)?;
                    udp.set_nonblocking(true)?;
                    return Ok((tcp,udp));
                }
                Err(e)=>last=Some(e),
            }
        }
        Err(last.unwrap_or_else(||std::io::Error::new(std::io::ErrorKind::AddrNotAvailable,"no same-port TCP/UDP fixture")))
    }
    #[test]
    fn ipv6_proof_family_global_and_configured_host_only() {
        for addr in ["[::1]:31116", "[::]:31116", "[fe80::1]:31116", "[ff02::1]:31116",
            "[::ffff:192.0.2.1]:31116", "[fd00::1]:31116", "[2001:db8::1]:0",
            "[2001:db8::1%2]:31116", "192.0.2.1:31116"] {
            assert!(!valid_ipv6_endpoint(addr.parse().unwrap()), "{addr}");
        }
        assert!(valid_ipv6_endpoint("[2001:db8::1]:31116".parse().unwrap()));
        assert!(!may_have_ipv6_server("101.132.158.66:31116"));
        assert!(!may_have_ipv6_server("[fe80::1]:31116"));
        assert!(!may_have_ipv6_server("https://rendezvous.example:31116"));
        assert!(!may_have_ipv6_server("other@rendezvous.example:31116"));
        assert!(may_have_ipv6_server("rendezvous.example:31116"));
        assert!(may_have_ipv6_server("[2001:db8::1]:31116"));
    }

    #[tokio::test]
    async fn ipv6_ticket_is_not_downgraded_to_legacy_family() {
        let (mut control, mut tcp_server, _) = connected_pair().await;
        let server_task = tokio::spawn(async move {
            let issue = read_tcp(&mut tcp_server).await;
            assert_eq!(issue.udp_probe_family, IPV6_FAMILY);
            // Old server accepts unknown protobuf field but never confirms
            // family6. Client must stop before any IPv6 datagram.
            tcp_server.send(&response(Bytes::from(vec![1; 32]), Bytes::new(), 0)).await.unwrap();
        });
        let result = issue_and_verify_family(&mut control, "controlled-b",
            Some("[2001:db8::1]:31116".parse().unwrap())).await;
        assert!(result.is_err());
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn udp_proof_uses_same_socket_and_retries_pending_tcp_confirmation() {
        let (listener, udp)=bind_same_loopback_tcp_udp().expect("same-port TCP/UDP fixture");
        let (mut client, mut tcp_server, address) = connected_pair_from_listener(tokio::net::TcpListener::from_std(listener).unwrap()).await;
        let udp_server = UdpSocket::from_std(udp).unwrap();
        let spoof = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let token = Bytes::from(vec![7; 32]);
        let challenge = Bytes::from(vec![9; 32]);
        let srv_token = token.clone();
        let srv_challenge = challenge.clone();
        let server_task = tokio::spawn(async move {
            let init = read_tcp(&mut tcp_server).await;
            assert_eq!(init.udp_probe_stage, STAGE_ISSUE);
            assert_eq!(init.udp_peer_id, "controlled-b");
            tcp_server
                .send(&response(srv_token.clone(), Bytes::new(), 0))
                .await
                .unwrap();
            let (request, source) = read_udp(&udp_server).await;
            assert_eq!(request.udp_probe_stage, STAGE_CHALLENGE);
            assert_eq!(request.udp_probe_token, srv_token);
            assert_eq!(request.udp_probe_challenge, vec![0; 32]);
            // Discard a valid-looking response from the wrong source and one with a wrong token.
            spoof
                .send_to(
                    &response(srv_token.clone(), Bytes::from(vec![4; 32]), 0)
                        .write_to_bytes()
                        .unwrap(),
                    source,
                )
                .await
                .unwrap();
            udp_server
                .send_to(
                    &response(Bytes::from(vec![3; 32]), Bytes::from(vec![4; 32]), 0)
                        .write_to_bytes()
                        .unwrap(),
                    source,
                )
                .await
                .unwrap();
            udp_server
                .send_to(
                    &response(srv_token.clone(), srv_challenge.clone(), 0)
                        .write_to_bytes()
                        .unwrap(),
                    source,
                )
                .await
                .unwrap();
            for pending in [true, false] {
                let (echo, echoed_socket) = read_udp(&udp_server).await;
                assert_eq!(echoed_socket, source);
                assert_eq!(echo.udp_probe_stage, STAGE_ECHO);
                assert_eq!(echo.udp_probe_token, srv_token);
                assert_eq!(echo.udp_probe_challenge, srv_challenge);
                let query = read_tcp(&mut tcp_server).await;
                assert_eq!(query.udp_probe_stage, STAGE_QUERY);
                assert_eq!(query.udp_probe_token, srv_token);
                let port = if pending { 0 } else { i32::from(source.port()) };
                tcp_server
                    .send(&response(srv_token.clone(), Bytes::new(), port))
                    .await
                    .unwrap();
            }
            source.port()
        });
        let proof = issue_and_verify(&mut client, "controlled-b").await.unwrap();
        let port = server_task.await.unwrap();
        assert_eq!(proof.token, token);
        assert_eq!(proof.port, port);
        assert_eq!(proof.socket.local_addr().unwrap().port(), port);
    }
    #[tokio::test]
    async fn legacy_nat_response_cannot_authorize_a_punch_port() {
        let (mut client, mut server, _) = connected_pair().await;
        let server_task = tokio::spawn(async move {
            let _ = read_tcp(&mut server).await;
            server
                .send(&response(Bytes::new(), Bytes::new(), 40001))
                .await
                .unwrap();
        });
        assert!(issue_and_verify(&mut client, "controlled-b").await.is_err());
        server_task.await.unwrap();
    }
}
