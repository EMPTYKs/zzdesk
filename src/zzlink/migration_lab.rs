//! P0 isolated handover lab. The frame ledger is transport-agnostic.
//! Integration requires negotiated, independently authenticated paths;
//! this test module never accepts real remote control input or sends a login.
use hbb_common::anyhow::{anyhow, bail};
use hbb_common::ResultType;
use std::collections::BTreeMap;

const MAX_PENDING: usize = 128;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    Relay,
    Direct,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Frame {
    seq: u64,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Barrier {
    session: [u8; 32],
    epoch: u64,
    next_send: u64,
}

struct Ledger {
    session: [u8; 32],
    epoch: u64,
    active: Route,
    previous: Option<Route>,
    candidate: Option<(Route, u64)>,
    next_send: u64,
    send_ack: u64,
    next_recv: u64,
    pending: BTreeMap<u64, Vec<u8>>,
    reorder: BTreeMap<u64, Vec<u8>>,
}
impl Ledger {
    fn new(session: [u8; 32]) -> Self {
        Self {
            session,
            epoch: 0,
            active: Route::Relay,
            previous: None,
            candidate: None,
            next_send: 0,
            send_ack: 0,
            next_recv: 0,
            pending: BTreeMap::new(),
            reorder: BTreeMap::new(),
        }
    }

    fn queue(&mut self, bytes: Vec<u8>) -> ResultType<Frame> {
        if self.pending.len() >= MAX_PENDING
            || bytes.len() > MAX_BYTES
            || self.pending.values().map(Vec::len).sum::<usize>() > MAX_BYTES - bytes.len()
        {
            bail!("ZZLink outgoing window full");
        }
        let seq = self.next_send;
        self.next_send = seq
            .checked_add(1)
            .ok_or_else(|| anyhow!("ZZLink sequence overflow"))?;
        self.pending.insert(seq, bytes.clone());
        Ok(Frame { seq, bytes })
    }

    /// The caller must receive cumulative ACKs on an authenticated path.
    fn ack(&mut self, next_expected: u64) -> ResultType<()> {
        if next_expected > self.next_send {
            bail!("ZZLink impossible ACK");
        }
        if next_expected <= self.send_ack {
            return Ok(());
        }
        self.pending.retain(|seq, _| *seq >= next_expected);
        self.send_ack = next_expected;
        Ok(())
    }

    /// Frames must have been authenticated by the independently secured
    /// physical transport, and belong to this session. Out-of-order entries
    /// are bounded, duplicate sequence numbers never deliver a second command.
    fn receive(
        &mut self,
        session: [u8; 32],
        route: Route,
        frame: Frame,
    ) -> ResultType<Vec<Vec<u8>>> {
        if session != self.session || (route != self.active && Some(route) != self.previous) {
            bail!("ZZLink wrong session or uncommitted route");
        }
        if frame.seq < self.next_recv {
            return Ok(vec![]);
        }
        if frame.seq - self.next_recv >= MAX_PENDING as u64
            || frame.bytes.len() > MAX_BYTES
            || self.reorder.values().map(Vec::len).sum::<usize>() > MAX_BYTES - frame.bytes.len()
        {
            bail!("ZZLink receive window full");
        }
        if let Some(existing) = self.reorder.get(&frame.seq) {
            if existing != &frame.bytes {
                bail!("ZZLink conflicting duplicate");
            }
        } else {
            self.reorder.insert(frame.seq, frame.bytes);
        }
        let mut delivered = Vec::new();
        while let Some(bytes) = self.reorder.remove(&self.next_recv) {
            self.next_recv = self
                .next_recv
                .checked_add(1)
                .ok_or_else(|| anyhow!("ZZLink sequence overflow"))?;
            delivered.push(bytes);
        }
        Ok(delivered)
    }

    /// Candidate authentication and policy must be established before this
    /// call. Do not stop the relay or alter the application session.
    fn prepare(&mut self, session: [u8; 32], candidate: Route, epoch: u64) -> ResultType<Barrier> {
        if session != self.session
            || candidate == self.active
            || self.candidate.is_some()
            || self.epoch.checked_add(1) != Some(epoch)
        {
            bail!("ZZLink invalid candidate");
        }
        self.candidate = Some((candidate, epoch));
        Ok(Barrier {
            session,
            epoch,
            next_send: self.next_send,
        })
    }

    /// Commit only when both barriers have been exchanged and all pre-barrier
    /// frames were acknowledged/delivered. The caller is responsible for the
    /// authenticated, mutual commit handshake; this is its local safety gate.
    fn commit(&mut self, own: Barrier, peer: Barrier) -> ResultType<()> {
        let Some((route, epoch)) = self.candidate else {
            bail!("ZZLink no candidate");
        };
        if own.session != self.session
            || peer.session != self.session
            || own.epoch != epoch
            || peer.epoch != epoch
            || own.next_send != self.send_ack
            || self.next_send != self.send_ack
            || peer.next_send != self.next_recv
        {
            bail!("ZZLink cutover not drained");
        }
        self.previous = Some(self.active);
        self.active = route;
        self.epoch = epoch;
        self.candidate = None;
        Ok(())
    }

    fn abort_candidate(&mut self) {
        self.candidate = None;
    }

    /// The original authenticated route remains reserved in the lab. If the
    /// new route fails, preserve sequence state and replay only unacked frames.
    fn fallback(&mut self) -> ResultType<Vec<Frame>> {
        let Some(old) = self.previous.take() else {
            bail!("ZZLink no fallback");
        };
        self.active = old;
        self.candidate = None;
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| anyhow!("ZZLink epoch overflow"))?;
        Ok(self
            .pending
            .iter()
            .map(|(seq, bytes)| Frame {
                seq: *seq,
                bytes: bytes.clone(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::{
        sha2::{Digest, Sha256},
        tokio::{
            self,
            io::{AsyncReadExt, AsyncWriteExt},
            net::{TcpListener, TcpStream},
            time::{Duration, Instant},
        },
    };

    async fn connected() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, server) = tokio::join!(TcpStream::connect(addr), listener.accept());
        (client.unwrap(), server.unwrap().0)
    }

    async fn write_frame(stream: &mut TcpStream, f: &Frame) {
        stream.write_u64(f.seq).await.unwrap();
        stream.write_u32(f.bytes.len() as u32).await.unwrap();
        stream.write_all(&f.bytes).await.unwrap();
    }

    async fn read_frame(stream: &mut TcpStream) -> Frame {
        let seq = stream.read_u64().await.unwrap();
        let len = stream.read_u32().await.unwrap() as usize;
        assert!(len <= MAX_BYTES);
        let mut bytes = vec![0; len];
        stream.read_exact(&mut bytes).await.unwrap();
        Frame { seq, bytes }
    }

    #[test]
    fn failed_candidate_does_not_change_active_route_or_sequence() {
        let session = [1; 32];
        let mut a = Ledger::new(session);
        let mut b = Ledger::new(session);
        let f = a.queue(b"modifier-down".to_vec()).unwrap();
        assert_eq!(b.receive(session, Route::Relay, f).unwrap().len(), 1);
        let own = a.prepare(session, Route::Direct, 1).unwrap();
        let peer = b.prepare(session, Route::Direct, 1).unwrap();
        assert!(a.commit(own, peer).is_err()); // old stream not yet acked.
        assert!(a.prepare([2; 32], Route::Direct, 1).is_err());
        a.abort_candidate();
        b.abort_candidate();
        a.ack(b.next_recv).unwrap();
        let f = a.queue(b"modifier-up".to_vec()).unwrap();
        assert_eq!(
            b.receive(session, Route::Relay, f).unwrap()[0],
            b"modifier-up"
        );
        assert_eq!(a.active, Route::Relay);
    }

    #[tokio::test]
    async fn real_loopback_cutover_and_fallback_preserve_order_and_payload() {
        let session = [3; 32];
        let mut a = Ledger::new(session);
        let mut b = Ledger::new(session);
        let (mut r1, mut r2) = connected().await;
        let (mut d1, mut d2) = connected().await;
        let mut delivered: Vec<Vec<u8>> = Vec::new();

        // Held modifier and file chunks cross the successful cutover.
        for payload in [b"modifier-down".as_slice(), b"file:a", b"drag:1"] {
            let frame = a.queue(payload.to_vec()).unwrap();
            write_frame(&mut r1, &frame).await;
            delivered.extend(
                b.receive(session, Route::Relay, read_frame(&mut r2).await)
                    .unwrap(),
            );
            a.ack(b.next_recv).unwrap();
        }
        let own = a.prepare(session, Route::Direct, 1).unwrap();
        let peer = b.prepare(session, Route::Direct, 1).unwrap();
        a.commit(own, peer).unwrap();
        b.commit(peer, own).unwrap();
        assert_eq!(a.active, Route::Direct);
        let start = Instant::now();
        let direct = a.queue(b"file:b".to_vec()).unwrap();
        write_frame(&mut d1, &direct).await;
        delivered.extend(
            b.receive(session, Route::Direct, read_frame(&mut d2).await)
                .unwrap(),
        );
        assert!(start.elapsed() < Duration::from_secs(1)); // local transport only.
                                                           // ACK uncertainty: retain the same sequence, replay on the old lane.
        let not_delivered = a.queue(b"modifier-up".to_vec()).unwrap();
        let tail = a.queue(b"file:c".to_vec()).unwrap();
        drop(d1);
        drop(d2);
        let replay = a.fallback().unwrap();
        b.fallback().unwrap();
        assert_eq!(replay.len(), 3);
        assert_eq!(replay[1], not_delivered);
        assert_eq!(replay[2], tail);
        for frame in replay {
            write_frame(&mut r1, &frame).await;
            delivered.extend(
                b.receive(session, Route::Relay, read_frame(&mut r2).await)
                    .unwrap(),
            );
        }
        a.ack(b.next_recv).unwrap();
        assert!(a.pending.is_empty());
        let expected = [
            b"modifier-down".as_slice(),
            b"file:a",
            b"drag:1",
            b"file:b",
            b"modifier-up",
            b"file:c",
        ];
        assert_eq!(
            delivered.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            expected
        );
        let file: Vec<u8> = delivered
            .iter()
            .filter_map(|d| d.strip_prefix(b"file:"))
            .flatten()
            .copied()
            .collect();
        assert_eq!(Sha256::digest(&file), Sha256::digest(b"abc"));
        assert_eq!(a.active, Route::Relay);
    }

    #[test]
    fn wrong_session_future_sequence_and_impossible_ack_rejected() {
        let session = [7; 32];
        let mut a = Ledger::new(session);
        assert!(a
            .receive(
                [8; 32],
                Route::Relay,
                Frame {
                    seq: 0,
                    bytes: vec![1]
                }
            )
            .is_err());
        assert!(a
            .receive(
                session,
                Route::Direct,
                Frame {
                    seq: 0,
                    bytes: vec![1]
                }
            )
            .is_err());
        assert!(a
            .receive(
                session,
                Route::Relay,
                Frame {
                    seq: 1024,
                    bytes: vec![1]
                }
            )
            .is_err());
        assert!(a.ack(1).is_err());
    }
}
