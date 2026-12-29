//! ZZLink native probe adapter; opt-in and wire compatible with RDP?/RDP!.
//! Reuse the already ticket-verified connected UDP socket, accept queued
//! genuine peer probes, and keep the original absolute three-second ceiling.
//! Actual direct status still requires the existing KCP/application handshake.
use bytes::BytesMut;
use hbb_common::{
    anyhow::bail,
    log,
    sodiumoxide::randombytes,
    tokio::{
        self,
        net::UdpSocket,
        time::{Duration, Instant},
    },
    ResultType,
};
use kcp_sys::packet_def::{KcpPacket, KcpPacketHeader};
use std::sync::Arc;

const PROBE: [u8; 4] = *b"RDP?";
const ACK: [u8; 4] = *b"RDP!";
const LEN: usize = 12;

fn packet(tag: [u8; 4], nonce: u64) -> [u8; LEN] {
    let mut out = [0; LEN];
    out[..4].copy_from_slice(&tag);
    out[4..].copy_from_slice(&nonce.to_le_bytes());
    out
}
fn nonce(data: &[u8], tag: [u8; 4]) -> Option<u64> {
    if data.len() != LEN || data[..4] != tag {
        return None;
    }
    Some(u64::from_le_bytes(data[4..].try_into().ok()?))
}

/// Only hand actual initial KCP SYN frames to the listener. Other traffic
/// queued from rendezvous, stale replies and malformed data cannot nominate a path.
fn is_kcp_syn(data: &[u8]) -> bool {
    if data.len() < std::mem::size_of::<KcpPacketHeader>() {
        return false;
    }
    let packet = KcpPacket::from(BytesMut::from(data));
    let h = packet.header();
    h.is_syn()
        && !h.is_ack()
        && !h.is_fin()
        && !h.is_rst()
        && !h.is_data()
        && !h.is_ping()
        && !h.is_pong()
}

const PROBE_LIMIT: u32 = 35;
const REACTIVE_DELAY: Duration = Duration::from_millis(15);

fn base_delay_ms(sent: u32) -> u64 {
    match sent {
        0..=5 => 30,
        6..=10 => 60,
        _ => 150,
    }
}

// Decorrelate the two ends' probe trains with the fresh attempt nonce rather
// than repeatedly knocking at the same phase of a periodic loss/busy window.
// No address/port prediction and no new randomness or wire fields.
fn next_delay(sent: u32, seed: u64) -> Duration {
    let base = base_delay_ms(sent);
    let spread = if sent <= 10 { base / 5 } else { base * 2 / 5 };
    let mut mix = seed.wrapping_add(u64::from(sent).wrapping_mul(0x9e3779b97f4a7c15));
    // SplitMix64 finalizer disperses neighboring sequence values; it is
    // scheduling jitter only, never used for authentication or nonces.
    mix = (mix ^ (mix >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    mix = (mix ^ (mix >> 27)).wrapping_mul(0x94d049bb133111eb);
    mix ^= mix >> 31;
    Duration::from_millis(base - spread + mix % (spread * 2 + 1))
}

fn reactive_probe_at(next: Instant, now: Instant, sent: u32, reacted: &mut bool) -> Instant {
    // Seeing a peer challenge is evidence that its path just opened. Use one
    // earlier local check, not another unbounded burst prompted by packets.
    if !*reacted && sent < PROBE_LIMIT && next > now + REACTIVE_DELAY {
        *reacted = true;
        now + REACTIVE_DELAY
    } else {
        next
    }
}

pub(crate) async fn run(socket: Arc<UdpSocket>, listen: bool) -> ResultType<Option<BytesMut>> {
    // No unconnected socket / guessed destinations. The original ticket and
    // secure peer identity checks happen outside this adapter, unchanged.
    let expected_peer = socket.peer_addr()?;
    let tid = u64::from_le_bytes(
        randombytes::randombytes(8)
            .try_into()
            .map_err(|_| hbb_common::anyhow::anyhow!("ZZLink nonce"))?,
    );
    let outbound = packet(PROBE, tid);
    let start = Instant::now();
    let deadline = start + crate::common::UDP_PUNCH_MAX_TIME;
    let mut next = start;
    let mut sent = 0u32;
    let mut received = 0u32;
    let mut reacted = false;
    let mut buf = [0u8; 1500];
    loop {
        // Deadline takes precedence even under a busy socket. Do not blindly
        // purge the receive queue: an early peer probe may be the only packet
        // crossing a just-opened NAT mapping.
        tokio::select! {
            biased;
            _ = tokio::time::sleep_until(deadline) => {
                bail!("ZZLink UDP probe deadline; sent={sent}, peer_probes={received}");
            }
            _ = tokio::time::sleep_until(next), if sent < PROBE_LIMIT => {
                let _ = tokio::time::timeout_at(deadline, socket.send(&outbound)).await;
                sent += 1;
                next = Instant::now() + next_delay(sent, tid);
            }
            result = socket.recv_from(&mut buf) => match result {
                Ok((n, source)) => {
                    // A datagram already queued before UDP connect can be from
                    // the rendezvous server. Only the verified peer may win.
                    if source != expected_peer { continue; }
                    let data = &buf[..n];
                    if nonce(data, ACK) == Some(tid) {
                        if !listen {
                            log::debug!("ZZLink native UDP echo verified in {}ms", start.elapsed().as_millis());
                            return Ok(None);
                        }
                    } else if let Some(peer) = nonce(data, PROBE) {
                        // One bounded-size reply to the exact connected peer.
                        // Prevent a packet flood from generating unbounded echoes.
                        received += 1;
                        if received <= 128 {
                            let _ = tokio::time::timeout_at(deadline, socket.send(&packet(ACK, peer))).await;
                            next = reactive_probe_at(next, Instant::now(), sent, &mut reacted);
                        }
                    } else if listen && is_kcp_syn(data) {
                        log::debug!("ZZLink native KCP SYN retained after {}ms", start.elapsed().as_millis());
                        return Ok(Some(BytesMut::from(data)));
                    }
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    async fn sockets() -> (Arc<UdpSocket>, Arc<UdpSocket>) {
        let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        a.connect(b.local_addr().unwrap()).await.unwrap();
        b.connect(a.local_addr().unwrap()).await.unwrap();
        (a, b)
    }

    #[test]
    fn phase_dispersion_is_bounded_and_does_not_add_destinations() {
        let mut schedules = std::collections::HashSet::new();
        let mut hit_count = 0;
        // Deliberately adversarial periodic service window. The fixed late
        // 150ms cadence is phase-locked; independent nonces spread checks.
        for seed in 0..512u64 {
            let mut t = 0u64;
            let mut hits = false;
            let mut trace = Vec::new();
            for sent in 1..=PROBE_LIMIT {
                let delay = next_delay(sent, seed).as_millis() as u64;
                let base = base_delay_ms(sent);
                let spread = if sent <= 10 { base / 5 } else { base * 2 / 5 };
                assert!((base - spread..=base + spread).contains(&delay));
                t += delay;
                if t >= 3000 { break; }
                trace.push(t);
                if t > 600 && (t % 150) >= 55 && (t % 150) <= 80 {
                    hits = true;
                }
            }
            hit_count += usize::from(hits);
            schedules.insert(trace);
        }
        let mut old_t = 0;
        let mut old_hits = 0;
        for sent in 1..=PROBE_LIMIT {
            old_t += base_delay_ms(sent);
            if old_t >= 3000 { break; }
            if old_t > 600 && (55..=80).contains(&(old_t % 150)) {
                old_hits += 1;
            }
        }
        println!("synthetic periodic window: old hits={old_hits}; dispersed attempts={hit_count}/512; distinct traces={}", schedules.len());
        assert_eq!(old_hits, 0);
        assert!(hit_count > 450);
        assert!(schedules.len() > 500);
    }

    #[test]
    fn reactive_probe_advances_once_without_exceeding_budget() {
        let now = Instant::now();
        let next = now + Duration::from_millis(150);
        let mut used = false;
        assert_eq!(reactive_probe_at(next, now, 12, &mut used), now + REACTIVE_DELAY);
        assert!(used);
        assert_eq!(reactive_probe_at(next, now, 13, &mut used), next);
        assert_eq!(reactive_probe_at(next, now, PROBE_LIMIT, &mut false), next);
    }
    #[tokio::test]
    async fn queued_legacy_probe_is_not_discarded() {
        let (a, b) = sockets().await;
        let request = packet(PROBE, 42);
        a.send(&request).await.unwrap();
        let listener = run(b, true);
        tokio::pin!(listener);
        let mut buf = [0; 64];
        let receive = async {
            loop {
                let n = a.recv(&mut buf).await.unwrap();
                if nonce(&buf[..n], ACK) == Some(42) {
                    break;
                }
            }
        };
        tokio::select! {
            result = &mut listener => panic!("listener retired unexpectedly: {:?}", result),
            result = tokio::time::timeout(Duration::from_millis(500),receive) => assert!(result.is_ok()),
        }
    }

    #[tokio::test]
    async fn real_kcp_roundtrip_on_same_sockets() {
        let (a, b) = sockets().await;
        let controller = async {
            run(a.clone(), false).await.unwrap();
            let (_guard, mut s) = crate::kcp_stream::KcpStream::connect(a, Duration::from_secs(3))
                .await
                .unwrap();
            s.send_bytes(Bytes::from_static(b"zzlink-payload"))
                .await
                .unwrap();
            assert_eq!(
                &s.next_timeout(2000).await.unwrap().unwrap()[..],
                b"zzlink-reply"
            );
        };
        let controlled = async {
            let p = run(b.clone(), true).await.unwrap();
            let (_guard, mut s) =
                crate::kcp_stream::KcpStream::accept(b, Duration::from_secs(3), p)
                    .await
                    .unwrap();
            assert_eq!(
                &s.next_timeout(2000).await.unwrap().unwrap()[..],
                b"zzlink-payload"
            );
            s.send_bytes(Bytes::from_static(b"zzlink-reply"))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(controller, controlled);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn malformed_datagrams_cannot_win() {
        let (a, b) = sockets().await;
        a.send(b"garbage").await.unwrap();
        a.send(&packet(ACK, 1)).await.unwrap();
        let start = Instant::now();
        let candidate = run(b, false);
        // Nothing answers this socket's unpredictable fresh challenge.
        assert!(candidate.await.is_err());
        assert!(start.elapsed() >= crate::common::UDP_PUNCH_MAX_TIME);
    }

    #[tokio::test]
    async fn queued_foreign_syn_is_not_nominated() {
        let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let foreign = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut stale = KcpPacket::new(0);
        stale.mut_header().set_syn(true).set_src_session_id(17);
        foreign
            .send_to(&stale.inner(), b.local_addr().unwrap())
            .await
            .unwrap();
        // Some kernels retain pre-connect datagrams. If retained, the source
        // must still be checked; kernels that discard them also pass safely.
        tokio::time::sleep(Duration::from_millis(15)).await;
        a.connect(b.local_addr().unwrap()).await.unwrap();
        b.connect(a.local_addr().unwrap()).await.unwrap();
        a.send(&packet(PROBE, 42)).await.unwrap();
        let listener = run(b, true);
        tokio::pin!(listener);
        let mut data = [0; 64];
        let receive = async {
            loop {
                let n = a.recv(&mut data).await.unwrap();
                if nonce(&data[..n], ACK) == Some(42) {
                    break;
                }
            }
        };
        tokio::select! {
            result = &mut listener => panic!("foreign SYN nominated: {:?}", result),
            result = tokio::time::timeout(Duration::from_millis(500), receive) => assert!(result.is_ok()),
        }
        let mut valid = KcpPacket::new(0);
        valid.mut_header().set_syn(true).set_src_session_id(18);
        let valid = valid.inner();
        a.send(&valid).await.unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), &mut listener)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            valid
        );
    }
}
