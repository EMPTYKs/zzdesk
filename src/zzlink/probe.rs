//! ZZLink P0 phase 2 lab: independently verify a candidate path on a single
//! bound UDP socket using existing signed device identities. Not wired into
//! production signaling until both peers negotiate an authenticated capability.
//! No guessed port scanning, no new cryptography, no relay/session mutation.
use hbb_common::{
    anyhow::{anyhow, bail},
    sodiumoxide::{crypto::sign, randombytes},
    tokio::{
        self,
        net::UdpSocket,
        time::{Duration, Instant},
    },
    ResultType,
};
use std::net::{IpAddr, SocketAddr};

const DOMAIN: &[u8; 16] = b"ZZLink/Probe/v1\0";
const SESSION: usize = 32;
const CHALLENGE: usize = 32;
const HEADER: usize = DOMAIN.len() + SESSION + 2 + CHALLENGE;
const PACKET: usize = HEADER + sign::SIGNATUREBYTES;
const MAX_CANDIDATES: usize = 4;
const MAX_PACKETS: u32 = 256;
const MAX_TIME: Duration = Duration::from_secs(3);
const PACE: Duration = Duration::from_millis(100);
const SETTLE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Controller = 1,
    Controlled = 2,
}
impl Role {
    fn other(self) -> Self {
        match self {
            Self::Controller => Self::Controlled,
            Self::Controlled => Self::Controller,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Request = 1,
    Response = 2,
}

fn encode(
    session: &[u8; SESSION],
    role: Role,
    kind: Kind,
    challenge: &[u8; CHALLENGE],
    key: &sign::SecretKey,
) -> [u8; PACKET] {
    let mut out = [0u8; PACKET];
    out[..DOMAIN.len()].copy_from_slice(DOMAIN);
    out[DOMAIN.len()..DOMAIN.len() + SESSION].copy_from_slice(session);
    out[DOMAIN.len() + SESSION] = role as u8;
    out[DOMAIN.len() + SESSION + 1] = kind as u8;
    out[HEADER - CHALLENGE..HEADER].copy_from_slice(challenge);
    let sig = sign::sign_detached(&out[..HEADER], key);
    out[HEADER..].copy_from_slice(&sig.to_bytes());
    out
}

fn decode(
    packet: &[u8],
    session: &[u8; SESSION],
    remote_role: Role,
    remote_key: &sign::PublicKey,
) -> Option<(Kind, [u8; CHALLENGE])> {
    if packet.len() != PACKET
        || &packet[..DOMAIN.len()] != DOMAIN
        || &packet[DOMAIN.len()..DOMAIN.len() + SESSION] != session
        || packet[DOMAIN.len() + SESSION] != remote_role as u8
    {
        return None;
    }
    let kind = match packet[DOMAIN.len() + SESSION + 1] {
        1 => Kind::Request,
        2 => Kind::Response,
        _ => return None,
    };
    let sig = sign::Signature::from_bytes(&packet[HEADER..]).ok()?;
    if !sign::verify_detached(&sig, &packet[..HEADER], remote_key) {
        return None;
    }
    Some((kind, packet[HEADER - CHALLENGE..HEADER].try_into().ok()?))
}

fn valid_candidate(address: SocketAddr, allow_loopback: bool) -> bool {
    if address.port() < 1024 || address.ip().is_unspecified() || address.ip().is_multicast() {
        return false;
    }
    if address.ip().is_loopback() {
        return allow_loopback;
    }
    match address {
        SocketAddr::V4(a) => {
            !a.ip().is_link_local() && !a.ip().is_broadcast() && a.ip().octets()[0] != 0
        }
        SocketAddr::V6(a) => {
            a.scope_id() == 0
                && a.ip().to_ipv4().is_none()
                && a.ip().segments()[0] & 0xffc0 != 0xfe80
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct VerifiedPath {
    address: SocketAddr,
    local: SocketAddr,
    elapsed: Duration,
}

/// Input addresses must come from authenticated peer signaling; changing
/// source port on the same approved IP is permitted only after validating
/// the peer's signature. No arbitrary IP destinations. On a successful
/// challenge response the caller retains the original socket for transport.
/// The bounded settle window lets the opposite side finish its own probe.
async fn probe(
    socket: &UdpSocket,
    candidates: &[SocketAddr],
    session: [u8; SESSION],
    role: Role,
    key: &sign::SecretKey,
    remote_key: &sign::PublicKey,
    budget: Duration,
    allow_loopback: bool,
) -> ResultType<VerifiedPath> {
    if candidates.is_empty()
        || candidates.len() > MAX_CANDIDATES
        || session.iter().all(|v| *v == 0)
        || budget.is_zero()
        || candidates
            .iter()
            .any(|a| !valid_candidate(*a, allow_loopback))
    {
        bail!("ZZLink invalid candidate set");
    }
    let local = socket.local_addr()?;
    let candidates: Vec<SocketAddr> = candidates
        .iter()
        .copied()
        .filter(|a| a.is_ipv4() == local.is_ipv4())
        .collect();
    if candidates.is_empty() {
        bail!("ZZLink no compatible socket family");
    }
    let authorized_ips: Vec<IpAddr> = candidates.iter().map(|a| a.ip()).collect();
    let challenge: [u8; CHALLENGE] = randombytes::randombytes(CHALLENGE)
        .try_into()
        .map_err(|_| anyhow!("ZZLink random challenge"))?;
    let request = encode(&session, role, Kind::Request, &challenge, key);
    let start = Instant::now();
    let deadline = start + budget.min(MAX_TIME);
    let mut tick = tokio::time::interval(PACE);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut buf = [0u8; PACKET + 1];
    let mut verified: Option<VerifiedPath> = None;
    let mut finish = deadline;
    let mut received = 0;
    let mut destinations = candidates;
    loop {
        tokio::select! {
            biased;
            _ = tokio::time::sleep_until(finish) => {
                return verified.ok_or_else(|| anyhow!("ZZLink candidate deadline"));
            }
            _ = tick.tick() => {
                for addr in &destinations {
                    // A write failure is not a verified path; continue bounded
                    // probing because NAT/ICMP errors are possible mid-punch.
                    let _ = tokio::time::timeout_at(finish, socket.send_to(&request, addr)).await;
                }
            }
            packet = socket.recv_from(&mut buf) => match packet {
                Ok((len, source)) => {
                    received += 1;
                    if received > MAX_PACKETS { bail!("ZZLink candidate packet budget"); }
                    if !authorized_ips.contains(&source.ip()) || !valid_candidate(source, allow_loopback) { continue; }
                    let Some((kind, nonce)) = decode(&buf[..len], &session, role.other(), remote_key) else { continue; };
                    match kind {
                        Kind::Request => {
                            let response = encode(&session, role, Kind::Response, &nonce, key);
                            // Response is the same size as the signed request.
                            let _ = tokio::time::timeout_at(finish, socket.send_to(&response, source)).await;
                            // A signed peer-reflexive source can join the bounded
                            // set; never send to unverified guessed ports.
                            if !destinations.contains(&source) && destinations.len() < MAX_CANDIDATES {
                                destinations.push(source);
                            }
                        }
                        Kind::Response if nonce == challenge && verified.is_none() => {
                            verified = Some(VerifiedPath { address: source, local, elapsed: start.elapsed() });
                            finish = deadline.min(Instant::now() + SETTLE);
                        }
                        _ => {},
                    }
                }
                Err(_) => {
                    // Prevent a persistent socket error from spinning.
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forged_replayed_and_wrong_role_packets_are_rejected() {
        let (pk, sk) = sign::gen_keypair();
        let (other_pk, _) = sign::gen_keypair();
        let session = [1; SESSION];
        let challenge = [2; CHALLENGE];
        let mut packet = encode(&session, Role::Controller, Kind::Request, &challenge, &sk);
        assert!(decode(&packet, &session, Role::Controller, &pk).is_some());
        assert!(decode(&packet, &[3; SESSION], Role::Controller, &pk).is_none());
        assert!(decode(&packet, &session, Role::Controlled, &pk).is_none());
        assert!(decode(&packet, &session, Role::Controller, &other_pk).is_none());
        packet[HEADER - 1] ^= 1;
        assert!(decode(&packet, &session, Role::Controller, &pk).is_none());
    }

    #[tokio::test]
    async fn actual_two_udp_sockets_verify_then_keep_same_socket() {
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (apk, ask) = sign::gen_keypair();
        let (bpk, bsk) = sign::gen_keypair();
        let (aa, ba) = (a.local_addr().unwrap(), b.local_addr().unwrap());
        let session = [4; SESSION];
        let cand_a = [ba];
        let cand_b = [aa];
        let (one, two) = tokio::join!(
            probe(
                &a,
                &cand_a,
                session,
                Role::Controller,
                &ask,
                &bpk,
                Duration::from_secs(2),
                true
            ),
            probe(
                &b,
                &cand_b,
                session,
                Role::Controlled,
                &bsk,
                &apk,
                Duration::from_secs(2),
                true
            )
        );
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!((one.address, one.local), (ba, aa));
        assert_eq!((two.address, two.local), (aa, ba));
        a.send_to(b"payload", one.address).await.unwrap();
        let mut buf = [0u8; PACKET + 1];
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let (n, source) = b.recv_from(&mut buf).await.unwrap();
                if &buf[..n] == b"payload" {
                    assert_eq!(source, aa);
                    break;
                }
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn missing_peer_fails_within_budget() {
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (_, ask) = sign::gen_keypair();
        let (bpk, _) = sign::gen_keypair();
        let start = Instant::now();
        assert!(probe(
            &a,
            &[b.local_addr().unwrap()],
            [5; SESSION],
            Role::Controller,
            &ask,
            &bpk,
            Duration::from_millis(125),
            true
        )
        .await
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
