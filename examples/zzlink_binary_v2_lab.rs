//! Standalone experimental binary ZZLink transport lab. NOT wired to production.
//! Runs only on IPv4 loopback; no encryption is implemented here. A real v2
//! must be negotiated inside the existing authenticated encrypted session.
//! Compare v1-shaped fixed credit to v2-shaped adaptive credit on identical
//! paced local TCP paths with injected ACK delay, not a public-WAN benchmark.
use std::{
    collections::VecDeque,
    io::{self, IoSlice, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc::{self, TrySendError},
    thread,
    time::{Duration, Instant},
};
const V1_MAGIC: &[u8] = b"ZZLink/VirtualStream/v1\0";
const V2_MAGIC: &[u8] = b"ZZL2";
const V1_HEAD: usize = 77;
const V2_HEAD: usize = 57;
const CHUNK: usize = 8192;
const BASE_FRAMES: usize = 16;
const MAX_FRAMES: usize = 256;
const SESSION: [u8; 32] = [0x42; 32]; // fixture identifier, not a key
const EPOCH: u64 = 1;
const DATA: u8 = 1;
const ACK: u8 = 2;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Version {
    V1,
    V2,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Header {
    kind: u8,
    seq: u64,
    len: usize,
    credit: usize,
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}
impl Version {
    fn head(self) -> usize {
        match self {
            Self::V1 => V1_HEAD,
            Self::V2 => V2_HEAD,
        }
    }
    fn magic(self) -> &'static [u8] {
        match self {
            Self::V1 => V1_MAGIC,
            Self::V2 => V2_MAGIC,
        }
    }
}
fn encode(version: Version, h: Header) -> io::Result<[u8; V1_HEAD]> {
    if h.seq == 0
        || (h.kind == DATA && (h.len == 0 || h.len > CHUNK || h.credit != 0))
        || (h.kind == ACK && (h.len != 0 || !(BASE_FRAMES..=MAX_FRAMES).contains(&h.credit)))
        || !matches!(h.kind, DATA | ACK)
    {
        return Err(invalid("header fields"));
    }
    let mut b = [0; V1_HEAD];
    let mut i = 0;
    let mut put = |s: &[u8]| {
        b[i..i + s.len()].copy_from_slice(s);
        i += s.len();
    };
    put(version.magic());
    put(&SESSION);
    put(&EPOCH.to_be_bytes());
    put(&[h.kind]);
    put(&h.seq.to_be_bytes());
    if version == Version::V1 {
        put(&(h.len as u32).to_be_bytes());
    } else {
        put(&(h.len as u16).to_be_bytes());
        put(&(h.credit as u16).to_be_bytes());
    }
    debug_assert_eq!(i, version.head());
    Ok(b)
}
fn decode(version: Version, b: &[u8]) -> io::Result<Header> {
    if b.len() != version.head() || !b.starts_with(version.magic()) {
        return Err(invalid("magic/size"));
    }
    let mut p = &b[version.magic().len()..];
    fn take<'a>(p: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
        if p.len() < n {
            return Err(invalid("short header"));
        }
        let (a, b) = p.split_at(n);
        *p = b;
        Ok(a)
    }
    if take(&mut p, 32)? != SESSION
        || u64::from_be_bytes(take(&mut p, 8)?.try_into().map_err(|_| invalid("epoch"))?) != EPOCH
    {
        return Err(invalid("session/epoch"));
    }
    let kind = take(&mut p, 1)?[0];
    let seq = u64::from_be_bytes(take(&mut p, 8)?.try_into().map_err(|_| invalid("seq"))?);
    let (len, credit) = if version == Version::V1 {
        (
            u32::from_be_bytes(take(&mut p, 4)?.try_into().map_err(|_| invalid("length"))?)
                as usize,
            if kind == ACK { BASE_FRAMES } else { 0 },
        )
    } else {
        (
            u16::from_be_bytes(take(&mut p, 2)?.try_into().map_err(|_| invalid("length"))?)
                as usize,
            u16::from_be_bytes(take(&mut p, 2)?.try_into().map_err(|_| invalid("credit"))?)
                as usize,
        )
    };
    let h = Header {
        kind,
        seq,
        len,
        credit,
    };
    encode(version, h)?; // apply the same strict field ranges before allocation
    Ok(h)
}
// The candidate codec walks a borrowed immutable frame; no payload reallocation
// is required by the parser. Transport encryption may still allocate/copy.
fn decode_frame(version: Version, frame: &[u8]) -> io::Result<(Header, &[u8])> {
    if frame.len() < version.head() {
        return Err(invalid("truncated frame"));
    }
    let (head, body) = frame.split_at(version.head());
    let h = decode(version, head)?;
    if body.len() != h.len {
        return Err(invalid("payload size mismatch"));
    }
    Ok((h, body))
}
fn write_pair(w: &mut TcpStream, mut a: &[u8], mut b: &[u8]) -> io::Result<()> {
    while !a.is_empty() || !b.is_empty() {
        let n = w.write_vectored(&[IoSlice::new(a), IoSlice::new(b)])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "socket closed"));
        }
        if n < a.len() {
            a = &a[n..];
        } else {
            let rest = n - a.len();
            a = &[];
            b = &b[rest..];
        }
    }
    Ok(())
}
fn read_head(stream: &mut TcpStream, v: Version) -> io::Result<Header> {
    let mut b = [0; V1_HEAD];
    stream.read_exact(&mut b[..v.head()])?;
    decode(v, &b[..v.head()])
}

#[derive(Debug)]
struct Credit {
    window: usize,
    peer: usize,
    round_acks: usize,
    round_target: usize,
    min_rtt: Duration,
    worst_rtt: Duration,
    peak: usize,
    dynamic: bool,
}
impl Credit {
    fn new(v: Version) -> Self {
        Self {
            window: BASE_FRAMES,
            peer: BASE_FRAMES,
            round_acks: 0,
            round_target: BASE_FRAMES,
            min_rtt: Duration::MAX,
            worst_rtt: Duration::ZERO,
            peak: BASE_FRAMES,
            dynamic: v == Version::V2,
        }
    }
    fn limit(&self) -> usize {
        self.window.min(self.peer)
    }
    fn acknowledge(&mut self, rtt: Duration, peer: usize, queue_pressure: bool) {
        self.peer = if self.dynamic {
            peer.clamp(BASE_FRAMES, MAX_FRAMES)
        } else {
            BASE_FRAMES
        };
        if !self.dynamic {
            return;
        }
        self.min_rtt = self.min_rtt.min(rtt);
        self.worst_rtt = self.worst_rtt.max(rtt);
        self.round_acks += 1;
        if queue_pressure || self.round_acks >= self.round_target {
            let slack = Duration::from_millis(12).max(self.min_rtt / 5);
            if queue_pressure || self.worst_rtt > self.min_rtt.saturating_add(slack) {
                self.window = (self.window * 3 / 4).max(BASE_FRAMES);
            } else {
                // Probe bounded app credit; underlying TCP/RTC retains its congestion control.
                // This is intentionally conservative above the first few probe rounds.
                self.window = (self.window + self.window / 2).clamp(BASE_FRAMES, MAX_FRAMES);
            }
            self.window = self.window.min(self.peer);
            self.peak = self.peak.max(self.window);
            self.round_target = self.window;
            self.round_acks = 0;
            self.worst_rtt = Duration::ZERO;
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
enum LaneQueue<T> {
    Queued,
    Backpressure(T),
    Closed(T),
}
fn classify<T>(r: Result<(), TrySendError<T>>) -> LaneQueue<T> {
    // Keep the exact unsent frame. A Full queue produces no wire send and
    // must not consume a sequence, discard a frame, or revoke a live lane.
    match r {
        Ok(()) => LaneQueue::Queued,
        Err(TrySendError::Full(frame)) => LaneQueue::Backpressure(frame),
        Err(TrySendError::Disconnected(frame)) => LaneQueue::Closed(frame),
    }
}

fn fixture_byte(seq: u64, index: usize) -> u8 {
    ((seq as usize)
        .wrapping_mul(131)
        .wrapping_add(index.wrapping_mul(17))) as u8
}
fn config(s: &TcpStream) -> io::Result<()> {
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_secs(8)))?;
    s.set_write_timeout(Some(Duration::from_secs(8)))?;
    Ok(())
}
#[derive(Debug)]
struct Bench {
    version: Version,
    adaptive: bool,
    rtt_ms: u64,
    elapsed: Duration,
    payload_bytes: usize,
    peak_frames: usize,
    wire_bytes: usize,
}
fn run(
    version: Version,
    adaptive: bool,
    rtt_ms: u64,
    rate_mbps: u64,
    frames: usize,
) -> io::Result<Bench> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    let client = TcpStream::connect(address)?;
    let (mut server, _) = listener.accept()?;
    config(&client)?;
    config(&server)?;
    let mut ack_write = server.try_clone()?;
    let mut ack_read = client.try_clone()?;
    let mut sending = client;
    let (ack_tx, ack_rx) = mpsc::sync_channel::<(u64, Instant)>(MAX_FRAMES + 1);
    let (receipt_tx, receipt_rx) = mpsc::sync_channel::<(Header, Instant)>(MAX_FRAMES + 1);
    let server_task = thread::spawn(move || -> io::Result<()> {
        let mut buf = [0; CHUNK];
        for s in 1..=frames as u64 {
            let h = read_head(&mut server, version)?;
            if h.kind != DATA || h.seq != s || h.len != CHUNK {
                return Err(invalid("data order/length"));
            }
            server.read_exact(&mut buf)?;
            if !buf
                .iter()
                .enumerate()
                .all(|(i, &b)| b == fixture_byte(s, i))
            {
                return Err(invalid("payload corrupt"));
            }
            ack_tx
                .send((s, Instant::now() + Duration::from_millis(rtt_ms)))
                .map_err(|_| invalid("ACK worker closed"))?;
        }
        Ok(())
    });
    let ack_task = thread::spawn(move || -> io::Result<()> {
        for (seq, due) in ack_rx {
            let wait = due.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                thread::sleep(wait);
            }
            let h = Header {
                kind: ACK,
                seq,
                len: 0,
                credit: if version == Version::V2 {
                    MAX_FRAMES
                } else {
                    BASE_FRAMES
                },
            };
            let b = encode(version, h)?;
            ack_write.write_all(&b[..version.head()])?;
        }
        Ok(())
    });
    let read_task = thread::spawn(move || -> io::Result<()> {
        for _ in 0..frames {
            let h = read_head(&mut ack_read, version)?;
            if h.kind != ACK {
                return Err(invalid("expected ack"));
            }
            receipt_tx
                .send((h, Instant::now()))
                .map_err(|_| invalid("sender closed"))?;
        }
        Ok(())
    });
    let begin = Instant::now();
    let mut next_send_at = begin;
    let pacing_interval =
        Duration::from_secs_f64(CHUNK as f64 * 8.0 / (rate_mbps as f64 * 1_000_000.0));
    let mut flow = Credit::new(version);
    flow.dynamic = version == Version::V2 && adaptive;
    let mut outstanding = VecDeque::<(u64, Instant)>::new();
    let mut data = [0; CHUNK];
    let mut sent = 0usize;
    let mut received = 0usize;
    let mut peak = 0usize;
    let mut wire_bytes = 0usize;
    let receive = |h: Header,
                   now: Instant,
                   outs: &mut VecDeque<(u64, Instant)>,
                   flow: &mut Credit,
                   received: &mut usize|
     -> io::Result<()> {
        let (seq, instant) = outs.pop_front().ok_or_else(|| invalid("unsolicited ACK"))?;
        if h.seq != seq {
            return Err(invalid("ACK sequence mismatch"));
        }
        flow.acknowledge(now.saturating_duration_since(instant), h.credit, false);
        *received += 1;
        Ok(())
    };
    while received < frames {
        while let Ok((h, now)) = receipt_rx.try_recv() {
            receive(h, now, &mut outstanding, &mut flow, &mut received)?;
        }
        if sent < frames && outstanding.len() < flow.limit() {
            // Paced payload delivery is the same for both versions. ACK delay
            // represents a controlled RTT, not a public-WAN measurement.
            let now = Instant::now();
            let wait = next_send_at.saturating_duration_since(now);
            if !wait.is_zero() {
                thread::sleep(wait);
            }
            // Do not bank an unlimited burst while waiting for credit.
            next_send_at = Instant::now() + pacing_interval;
            let seq = sent as u64 + 1;
            for (i, b) in data.iter_mut().enumerate() {
                *b = fixture_byte(seq, i);
            }
            let h = Header {
                kind: DATA,
                seq,
                len: CHUNK,
                credit: 0,
            };
            let head = encode(version, h)?;
            outstanding.push_back((seq, Instant::now()));
            if version == Version::V1 {
                // Same allocation/copy topology as current Packet::encode.
                let mut frame = Vec::with_capacity(version.head() + CHUNK);
                frame.extend_from_slice(&head[..version.head()]);
                frame.extend_from_slice(&data);
                sending.write_all(&frame)?;
            } else {
                write_pair(&mut sending, &head[..version.head()], &data)?;
            }
            sent += 1;
            wire_bytes += version.head() + CHUNK;
            peak = peak.max(outstanding.len());
        } else if received < frames {
            let (h, now) = receipt_rx
                .recv_timeout(Duration::from_secs(8))
                .map_err(|_| invalid("ACK timeout"))?;
            receive(h, now, &mut outstanding, &mut flow, &mut received)?;
        }
    }
    let elapsed = begin.elapsed();
    for t in [server_task, ack_task, read_task] {
        t.join().map_err(|_| invalid("fixture panic"))??;
    }
    wire_bytes += frames * version.head();
    Ok(Bench {
        version,
        adaptive: flow.dynamic,
        rtt_ms,
        elapsed,
        payload_bytes: frames * CHUNK,
        peak_frames: peak,
        wire_bytes,
    })
}
fn main() -> io::Result<()> {
    println!("Isolated TCP loopback: 100 Mbps application pacing; injected ACK delay; verified payload bytes. NOT WAN.");
    println!("version,adaptive,delay_ms,payload_bytes,wire_bytes,seconds,goodput_mbps,peak_inflight_bytes");
    for rtt in [20, 80, 150] {
        // 8MiB per case, equal payload, repeated with both protocol shapes.
        for (version, adaptive) in [
            (Version::V1, false),
            (Version::V2, false),
            (Version::V2, true),
        ] {
            let x = run(version, adaptive, rtt, 100, 1024)?;
            println!(
                "{:?},{},{},{},{},{:.3},{:.3},{}",
                x.version,
                x.adaptive,
                x.rtt_ms,
                x.payload_bytes,
                x.wire_bytes,
                x.elapsed.as_secs_f64(),
                x.payload_bytes as f64 * 8.0 / x.elapsed.as_secs_f64() / 1e6,
                x.peak_frames * CHUNK
            );
        }
    }
    // Make these exercised by actual executable as well as test harness.
    let (tx, rx) = mpsc::sync_channel(1);
    assert_eq!(classify(tx.try_send(1u8)), LaneQueue::Queued);
    let pending = match classify(tx.try_send(2)) {
        LaneQueue::Backpressure(frame) => frame,
        _ => return Err(invalid("expected pressure")),
    };
    assert_eq!(rx.recv().map_err(|_| invalid("queue"))?, 1);
    assert_eq!(classify(tx.try_send(pending)), LaneQueue::Queued);
    let head = encode(
        Version::V2,
        Header {
            kind: DATA,
            seq: 1,
            len: 1,
            credit: 0,
        },
    )?;
    let mut frame = head[..V2_HEAD].to_vec();
    frame.push(7);
    assert_eq!(decode_frame(Version::V2, &frame)?.1, &[7]);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_frames_bound_and_borrow_payload() {
        for v in [Version::V1, Version::V2] {
            let h = Header {
                kind: DATA,
                seq: 7,
                len: CHUNK,
                credit: 0,
            };
            let encoded = encode(v, h).unwrap();
            let mut frame = encoded[..v.head()].to_vec();
            frame.extend(vec![0xAB; CHUNK]);
            let (actual, body) = decode_frame(v, &frame).unwrap();
            assert_eq!(actual, h);
            assert_eq!(body.as_ptr(), frame[v.head()..].as_ptr());
            assert!(decode_frame(v, &frame[..frame.len() - 1]).is_err());
            frame[v.magic().len()] ^= 1;
            assert!(decode_frame(v, &frame).is_err());
            assert!(encode(
                v,
                Header {
                    len: CHUNK + 1,
                    ..h
                }
            )
            .is_err());
            assert!(encode(v, Header { seq: 0, ..h }).is_err());
            assert!(encode(
                v,
                Header {
                    kind: ACK,
                    seq: 7,
                    len: 1,
                    credit: BASE_FRAMES
                }
            )
            .is_err());
        }
        assert_eq!(V1_HEAD - V2_HEAD, 20);
    }
    #[test]
    fn v2_never_exceeds_peer_or_hard_window() {
        let mut f = Credit::new(Version::V2);
        for _ in 0..10000 {
            f.acknowledge(Duration::from_millis(80), 64, false);
            assert!(f.limit() <= 64);
        }
        assert_eq!(f.limit(), 64);
        for _ in 0..10000 {
            f.acknowledge(Duration::from_millis(80), usize::MAX, false);
        }
        assert_eq!(f.limit(), MAX_FRAMES);
        f.acknowledge(Duration::from_millis(200), MAX_FRAMES, true);
        assert_eq!(f.limit(), MAX_FRAMES * 3 / 4);
        f.acknowledge(Duration::from_millis(80), 16, true);
        assert_eq!(f.limit(), BASE_FRAMES);
    }
    #[test]
    fn stable_v1_does_not_use_new_credit() {
        let mut f = Credit::new(Version::V1);
        for _ in 0..1000 {
            f.acknowledge(Duration::from_millis(80), MAX_FRAMES, false);
        }
        assert_eq!(f.limit(), BASE_FRAMES);
    }
    #[test]
    fn full_is_pressure_not_disconnect() {
        let (tx, rx) = mpsc::sync_channel(1);
        assert_eq!(classify(tx.try_send(1)), LaneQueue::Queued);
        let pending = match classify(tx.try_send(2)) {
            LaneQueue::Backpressure(frame) => frame,
            _ => panic!("expected pressure"),
        };
        assert_eq!(rx.recv().unwrap(), 1);
        assert_eq!(classify(tx.try_send(pending)), LaneQueue::Queued);
        assert_eq!(rx.recv().unwrap(), 2);
        drop(rx);
        assert_eq!(classify(tx.try_send(3)), LaneQueue::Closed(3));
    }
    #[test]
    fn real_socket_integrity_in_both_versions() {
        for v in [Version::V1, Version::V2] {
            let x = run(v, v == Version::V2, 10, 100, 64).unwrap();
            assert_eq!(x.payload_bytes, 64 * CHUNK);
        }
    }
}
