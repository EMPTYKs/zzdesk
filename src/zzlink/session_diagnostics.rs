//! Local, post-login diagnostics. Never accept raw error strings, addresses,
//! peer IDs, keys or protocol authentication IDs. Independent random trace ID.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, AtomicU8, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const MAX_RECORDS: u64 = 256;
const RECORD_BYTES: usize = 1024;
const MAX_FILES: usize = 32;
const MAX_OPEN_FILES: usize = 16;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub(crate) enum Protocol {
    Unknown,
    TcpRelay,
    WssRelay,
    TcpDirect,
    TcpIpv6,
    Quic,
    WebRtc,
    Udp,
    OtherRelay,
    OtherDirect,
    Ipv6,
}
impl Protocol {
    fn from_u8(n: u8) -> Self {
        match n {
            1 => Self::TcpRelay,
            2 => Self::WssRelay,
            3 => Self::TcpDirect,
            4 => Self::TcpIpv6,
            5 => Self::Quic,
            6 => Self::WebRtc,
            7 => Self::Udp,
            8 => Self::OtherRelay,
            9 => Self::OtherDirect,
            10 => Self::Ipv6,
            _ => Self::Unknown,
        }
    }
    pub(crate) fn selected(direct: bool, label: &str) -> Self {
        match (direct, label) {
            (false, "TCP") => Self::TcpRelay,
            (false, "WebSocket" | "WSS") => Self::WssRelay,
            (false, _) => Self::OtherRelay,
            (true, "TCP") => Self::TcpDirect,
            (true, "TCP/IPv6") => Self::TcpIpv6,
            (true, "QUIC") => Self::Quic,
            (true, "WebRTC" | "WebRTC/IPv6") => Self::WebRtc,
            (true, "UDP" | "KCP") => Self::Udp,
            (true, "IPv6") => Self::Ipv6,
            (true, _) => Self::OtherDirect,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub(crate) enum Stage {
    Authorized,
    Attempt,
    OwnerReady,
    Deferred,
    Signaling,
    Transport,
    OwnerAdmission,
    CandidateAttached,
    Failed,
    SignalingFailed,
    TransportFailed,
    IdentityFailed,
    OwnerAdmissionFailed,
    NetworkChanged,
    Timeout,
    Unavailable,
    Revoked,
    ConfirmedRoute,
    RelayFallback,
    Latency,
    Closed,
    DiagnosticDetached,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Controller,
    Controlled,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
enum Source {
    #[default]
    Local,
    CmMirror,
}
fn schema_version() -> u8 {
    1
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default)]
struct Attempts {
    quic: u64,
    webrtc: u64,
    tcp: u64,
    other: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    #[serde(default = "schema_version")]
    v: u8,
    #[serde(default)]
    source: Source,
    #[serde(default)]
    attempts: Attempts,
    pub(crate) trace: [u8; 16],
    seq: u64,
    unix_ms: u64,
    elapsed_ms: u64,
    role: Role,
    protocol: Protocol,
    stage: Stage,
    round: u32,
    ms: Option<u32>,
    current_route: Protocol,
    last_failure: Option<FailureSummary>,
    last_route_change: Option<FailureSummary>,
    direct_switches: u64,
    relay_fallbacks: u64,
    producer_dropped: u64,
    overwritten: u64,
    sequence_gaps: u64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FailureSummary {
    protocol: Protocol,
    stage: Stage,
    round: u32,
}
impl Record {
    fn valid(&self) -> bool {
        self.v == schema_version()
            && self.trace != [0; 16]
            && self.seq > 0
            && self.round <= 1_000_000
            && self.ms.map_or(true, |n| n <= 120_000)
    }
}
struct Inner {
    trace: [u8; 16],
    started: Instant,
    seq: u64,
    role: Role,
    sink: Arc<dyn Fn(Record) -> bool + Send + Sync>,
    closed: bool,
    last_latency: Option<Instant>,
}
#[derive(Clone)]
pub(crate) struct Trace(Arc<Mutex<Inner>>, Arc<TraceStatus>);
struct TraceStatus {
    dropped: AtomicU64,
    current: AtomicU8,
    relay: AtomicU8,
    failure: AtomicU64,
    transition: AtomicU64,
    direct_switches: AtomicU64,
    relay_fallbacks: AtomicU64,
    quic_attempts: AtomicU64,
    webrtc_attempts: AtomicU64,
    tcp_attempts: AtomicU64,
    other_attempts: AtomicU64,
}
impl TraceStatus {
    fn new() -> Self {
        Self {
            dropped: AtomicU64::new(0),
            current: AtomicU8::new(Protocol::Unknown as u8),
            relay: AtomicU8::new(Protocol::Unknown as u8),
            failure: AtomicU64::new(0),
            transition: AtomicU64::new(0),
            direct_switches: AtomicU64::new(0),
            relay_fallbacks: AtomicU64::new(0),
            quic_attempts: AtomicU64::new(0),
            webrtc_attempts: AtomicU64::new(0),
            tcp_attempts: AtomicU64::new(0),
            other_attempts: AtomicU64::new(0),
        }
    }
    fn current(&self) -> Protocol {
        Protocol::from_u8(self.current.load(Ordering::Acquire))
    }
    fn last_failure(&self) -> Option<FailureSummary> {
        let packed = self.failure.load(Ordering::Acquire);
        if packed == 0 {
            return None;
        }
        let stage = [
            Stage::Failed,
            Stage::SignalingFailed,
            Stage::TransportFailed,
            Stage::IdentityFailed,
            Stage::OwnerAdmissionFailed,
            Stage::NetworkChanged,
            Stage::Timeout,
            Stage::Unavailable,
            Stage::Revoked,
        ]
        .into_iter()
        .find(|s| *s as u8 == packed as u8)?;
        Some(FailureSummary {
            protocol: Protocol::from_u8((packed >> 8) as u8),
            stage,
            round: (packed >> 16) as u32,
        })
    }
    fn last_route_change(&self) -> Option<FailureSummary> {
        let packed = self.transition.load(Ordering::Acquire);
        if packed == 0 {
            return None;
        }
        let stage = [Stage::ConfirmedRoute, Stage::RelayFallback]
            .into_iter()
            .find(|s| *s as u8 == packed as u8)?;
        Some(FailureSummary {
            protocol: Protocol::from_u8((packed >> 8) as u8),
            stage,
            round: (packed >> 16) as u32,
        })
    }
    fn attempts(&self) -> Attempts {
        Attempts {
            quic: self.quic_attempts.load(Ordering::Relaxed),
            webrtc: self.webrtc_attempts.load(Ordering::Relaxed),
            tcp: self.tcp_attempts.load(Ordering::Relaxed),
            other: self.other_attempts.load(Ordering::Relaxed),
        }
    }
    fn observe(&self, mut protocol: Protocol, stage: Stage, round: u32) -> Protocol {
        if stage == Stage::Attempt {
            match protocol {
                Protocol::Quic => &self.quic_attempts,
                Protocol::WebRtc => &self.webrtc_attempts,
                Protocol::TcpDirect | Protocol::TcpIpv6 => &self.tcp_attempts,
                _ => &self.other_attempts,
            }
            .fetch_add(1, Ordering::Relaxed);
        }
        if stage == Stage::Authorized {
            self.current.store(protocol as u8, Ordering::Release);
            if matches!(
                protocol,
                Protocol::TcpRelay | Protocol::WssRelay | Protocol::OtherRelay
            ) {
                self.relay.store(protocol as u8, Ordering::Release);
            }
        }
        if stage == Stage::ConfirmedRoute {
            self.current.store(protocol as u8, Ordering::Release);
            self.direct_switches.fetch_add(1, Ordering::Relaxed);
        }
        if stage == Stage::RelayFallback {
            protocol = Protocol::from_u8(self.relay.load(Ordering::Acquire));
            if protocol == Protocol::Unknown {
                protocol = Protocol::OtherRelay;
            }
            self.current.store(protocol as u8, Ordering::Release);
            self.relay_fallbacks.fetch_add(1, Ordering::Relaxed);
        }
        if matches!(stage, Stage::ConfirmedRoute | Stage::RelayFallback) {
            self.transition.store(
                ((round.min(1_000_000) as u64) << 16) | ((protocol as u64) << 8) | (stage as u64),
                Ordering::Release,
            );
        }
        if matches!(
            stage,
            Stage::Failed
                | Stage::SignalingFailed
                | Stage::TransportFailed
                | Stage::IdentityFailed
                | Stage::OwnerAdmissionFailed
                | Stage::NetworkChanged
                | Stage::Timeout
                | Stage::Unavailable
                | Stage::Revoked
        ) {
            self.failure.store(
                ((round.min(1_000_000) as u64) << 16) | ((protocol as u64) << 8) | (stage as u64),
                Ordering::Release,
            );
        }
        if matches!(stage, Stage::Latency | Stage::Closed) {
            self.current()
        } else {
            protocol
        }
    }
}
impl Trace {
    pub(crate) fn new(role: Role, sink: Arc<dyn Fn(Record) -> bool + Send + Sync>) -> Option<Self> {
        let mut trace = [0; 16];
        hbb_common::sodiumoxide::randombytes::randombytes_into(&mut trace);
        if trace == [0; 16] {
            return None;
        }
        Some(Self(
            Arc::new(Mutex::new(Inner {
                trace,
                started: Instant::now(),
                seq: 0,
                role,
                sink,
                closed: false,
                last_latency: None,
            })),
            Arc::new(TraceStatus::new()),
        ))
    }
    pub(crate) fn local(role: Role) -> Option<Self> {
        #[cfg(windows)]
        let scope = if role == Role::Controlled {
            crate::platform::windows::diagnostic_active_scope()
        } else {
            None
        };
        #[cfg(not(windows))]
        let scope = None;
        Self::new(role, Arc::new(move |row| submit_with_scope(row, scope)))
    }
    pub(crate) fn emit(&self, protocol: Protocol, stage: Stage, round: u32, ms: Option<u32>) {
        // Update the small atomic route/failure snapshot even if another diagnostic
        // producer holds the queue mutex. Retention pressure must not make a later
        // final row report an earlier route. Only close may wait for this short
        // non-I/O critical section: the application session is already ending.
        let protocol = self.1.observe(protocol, stage, round);
        let Some(mut s) = (if stage == Stage::Closed {
            self.0.lock().ok()
        } else {
            self.0.try_lock().ok()
        }) else {
            self.1.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if s.closed {
            return;
        }
        if stage == Stage::Latency {
            if s.last_latency
                .is_some_and(|x| x.elapsed() < Duration::from_secs(30))
            {
                return;
            }
            s.last_latency = Some(Instant::now());
        }
        s.seq = s.seq.saturating_add(1);
        if stage == Stage::Closed {
            s.closed = true;
        }
        let current_route = self.1.current();
        let protocol = if stage == Stage::Closed {
            current_route
        } else {
            protocol
        };
        let record = Record {
            v: schema_version(),
            source: Source::Local,
            attempts: self.1.attempts(),
            trace: s.trace,
            seq: s.seq,
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u64::MAX as u128) as u64,
            elapsed_ms: s.started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            role: s.role,
            protocol,
            stage,
            round: round.min(1_000_000),
            ms: ms.map(|n| n.min(120_000)),
            current_route,
            last_failure: self.1.last_failure(),
            last_route_change: self.1.last_route_change(),
            direct_switches: self.1.direct_switches.load(Ordering::Relaxed),
            relay_fallbacks: self.1.relay_fallbacks.load(Ordering::Relaxed),
            producer_dropped: self.1.dropped.load(Ordering::Relaxed),
            overwritten: 0,
            sequence_gaps: 0,
        };
        if !(s.sink)(record) {
            self.1.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
/// Bind CM diagnostic records to the already authorized connection's first
/// random trace, never to an arbitrary remote request or a different session.
#[derive(Default)]
pub(crate) struct CmGate {
    trace: Option<[u8; 16]>,
    last: u64,
    closed: bool,
    last_record: Option<Record>,
}
impl CmGate {
    pub(crate) fn allows(&mut self, r: &Record, authorized: bool) -> bool {
        if !authorized
            || !r.valid()
            || self.closed
            || r.role != Role::Controlled
            || r.seq <= self.last
        {
            return false;
        }
        if let Some(trace) = self.trace {
            if trace != r.trace {
                return false;
            }
        } else {
            if r.stage != Stage::Authorized || r.seq != 1 {
                return false;
            }
            self.trace = Some(r.trace);
        }
        self.last = r.seq;
        self.closed = r.stage == Stage::Closed;
        self.last_record = Some(r.clone());
        true
    }
}
impl CmGate {
    pub(crate) fn detach(&mut self) -> Option<Record> {
        if self.closed {
            return None;
        }
        let mut record = self.last_record.take()?;
        self.closed = true;
        record.seq = record.seq.saturating_add(1);
        record.stage = Stage::DiagnosticDetached;
        record.protocol = Protocol::Unknown;
        record.ms = None;
        record.unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        Some(record)
    }
}
fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
fn safe_name(s: &str) -> bool {
    s.len() == 46
        && s.starts_with("session-")
        && s.ends_with(".jsonl")
        && s.as_bytes()[8..40].iter().all(|b| b.is_ascii_hexdigit())
}
struct Writer {
    dir: PathBuf,
    files: std::collections::HashMap<[u8; 16], (File, u64, u64, u64)>,
}
impl Writer {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            files: Default::default(),
        }
    }
    fn open(&mut self, r: &Record) -> Option<(File, u64, u64, u64)> {
        if r.stage != Stage::Authorized || r.seq != 1 || self.files.len() >= MAX_OPEN_FILES {
            return None;
        }
        fs::create_dir_all(&self.dir).ok()?;
        if fs::symlink_metadata(&self.dir)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        let path = self.dir.join(format!("session-{}.jsonl", hex(&r.trace)));
        // Only a user-mode mirror may resume its own verified existing file after
        // a CM restart. Never reopen an existing file in a privileged host.
        if r.source == Source::CmMirror {
            #[cfg(windows)]
            let ordinary_user = !crate::platform::windows::is_root();
            #[cfg(not(windows))]
            let ordinary_user = false;
            if ordinary_user {
                if let Ok(meta) = fs::symlink_metadata(&path) {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if meta.file_attributes() & 0x400 != 0 {
                            return None;
                        }
                    }
                    if !meta.file_type().is_file() || meta.len() > MAX_RECORDS * RECORD_BYTES as u64
                    {
                        return None;
                    }
                    let raw = fs::read(&path).ok()?;
                    let mut rows: Vec<Record> = raw
                        .split(|b| *b == b'\n')
                        .filter_map(|l| serde_json::from_slice(l).ok())
                        .collect();
                    if rows.is_empty()
                        || rows.iter().any(|x| {
                            !x.valid()
                                || x.trace != r.trace
                                || x.role != Role::Controlled
                                || x.source != Source::CmMirror
                        })
                    {
                        return None;
                    }
                    rows.sort_by_key(|x| x.seq);
                    if rows[0].stage != Stage::Authorized || rows[0].seq != 1 {
                        return None;
                    }
                    let last = rows.last()?;
                    if matches!(last.stage, Stage::Closed | Stage::DiagnosticDetached) {
                        return None;
                    }
                    let file = OpenOptions::new().write(true).open(&path).ok()?;
                    return Some((
                        file,
                        last.seq,
                        last.overwritten.saturating_add(rows.len() as u64),
                        last.sequence_gaps,
                    ));
                }
            }
        }
        // Only remove expired, regular files bearing OUR exact generated name;
        // never traverse other directories or touch existing app logs. Fresh files
        // from this/another process are not pruned. Saturation drops telemetry only.
        let mut count = 0usize;
        let mut retired = Vec::new();
        for f in fs::read_dir(&self.dir).ok()?.flatten() {
            let name = f.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !safe_name(name) {
                continue;
            }
            let Ok(ty) = f.file_type() else {
                continue;
            };
            if !ty.is_file() {
                continue;
            }
            let Ok(meta) = f.metadata() else {
                count += 1;
                continue;
            };
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            let old = modified
                .elapsed()
                .ok()
                .is_some_and(|age| age > Duration::from_secs(7 * 86400));
            let own_open = self
                .files
                .keys()
                .any(|id| name == format!("session-{}.jsonl", hex(id)));
            if !own_open {
                let closed = meta.len() <= MAX_RECORDS * RECORD_BYTES as u64
                    && fs::read(f.path())
                        .ok()
                        .and_then(|raw| {
                            raw.split(|b| *b == b'\n')
                                .filter_map(|line| serde_json::from_slice::<Record>(line).ok())
                                .max_by_key(|r| r.seq)
                        })
                        .is_some_and(|r| {
                            r.valid()
                                && matches!(r.stage, Stage::Closed | Stage::DiagnosticDetached)
                                && name == format!("session-{}.jsonl", hex(&r.trace))
                        });
                if old || closed {
                    retired.push((modified, f.path()));
                }
            }
            count += 1;
        }
        retired.sort_by_key(|(modified, _)| *modified);
        for (_, path) in retired {
            if count < MAX_FILES {
                break;
            }
            if fs::remove_file(path).is_ok() {
                count -= 1;
            }
        }
        if count >= MAX_FILES {
            return None;
        }
        // create_new avoids overwrite/reparse of an attacker-selected leaf; only
        // normal user process writes its own platform user log directory.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .ok()
            .map(|f| (f, 0, 0, 0))
    }
    fn write(&mut self, mut r: Record) {
        if !r.valid() {
            return;
        }
        if !self.files.contains_key(&r.trace) {
            let Some(file) = self.open(&r) else {
                return;
            };
            self.files.insert(r.trace, file);
        }
        let Some((f, last, written, gaps)) = self.files.get_mut(&r.trace) else {
            return;
        };
        if r.seq <= *last {
            return;
        }
        *gaps = gaps.saturating_add(r.seq.saturating_sub(*last).saturating_sub(1));
        *last = r.seq;
        r.sequence_gaps = *gaps;
        r.overwritten = written.saturating_sub(MAX_RECORDS - 1);
        // Immutable first authorization record at slot zero; subsequent records
        // circularly overwrite slots 1..255. Latest seq contains actual current
        // route, last failure and omitted counts even during an endless session.
        let slot = if *written == 0 {
            0
        } else {
            1 + (*written - 1) % (MAX_RECORDS - 1)
        };
        let Ok(mut bytes) = serde_json::to_vec(&r) else {
            return;
        };
        if bytes.len() >= RECORD_BYTES {
            return;
        }
        bytes.resize(RECORD_BYTES - 1, b' ');
        bytes.push(b'\n');
        let result = f
            .seek(SeekFrom::Start(slot * RECORD_BYTES as u64))
            .and_then(|_| f.write_all(&bytes));
        *written = written.saturating_add(1);
        if result.is_err() || matches!(r.stage, Stage::Closed | Stage::DiagnosticDetached) {
            self.files.remove(&r.trace);
        }
    }
}
#[cfg(not(test))]
#[derive(Clone)]
struct QueuedRecord {
    record: Record,
    scope: Option<[u8; 32]>,
}
#[cfg(not(test))]
struct Pending {
    first: Option<QueuedRecord>,
    latest: QueuedRecord,
}
#[cfg(not(test))]
struct Queue {
    tx: mpsc::SyncSender<QueuedRecord>,
    latest: Arc<Mutex<std::collections::HashMap<[u8; 16], Pending>>>,
}
#[cfg(not(test))]
static QUEUE: OnceLock<Queue> = OnceLock::new();
fn submit_with_scope(r: Record, scope: Option<[u8; 32]>) -> bool {
    #[cfg(test)]
    {
        let _ = (r, scope);
        return true;
    }
    #[cfg(not(test))]
    {
        let q = QUEUE.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel(256);
            let latest = Arc::new(Mutex::new(
                std::collections::HashMap::<[u8; 16], Pending>::new(),
            ));
            let pending = latest.clone();
            let dir = hbb_common::config::Config::log_path().join("session-diagnostics");
            let _ = std::thread::Builder::new()
                .name("session-diagnostics".into())
                .spawn(move || {
                    if !dir.is_absolute() {
                        return;
                    }
                    let mut w = Writer::new(dir);
                    let mut consume = |queued: QueuedRecord| {
                        let r = queued.record;
                        if r.source == Source::Local {
                            // Also write the existing local logger, including service-owned logs.
                            // Only typed post-login records enter this sink; no raw errors or IDs.
                            if let Ok(json) = serde_json::to_string(&r) {
                                hbb_common::log::info!("ZZ_DIAG client {}", json);
                            }
                            #[cfg(windows)]
                            if let Some(scope) = queued.scope {
                                export::retain(scope, &r);
                            }
                        }
                        w.write(r);
                    };
                    while let Ok(r) = rx.recv() {
                        consume(r);
                        while let Ok(r) = rx.try_recv() {
                            consume(r);
                        }
                        if let Ok(mut p) = pending.lock() {
                            let rows = std::mem::take(&mut *p);
                            drop(p);
                            for (_, set) in rows {
                                if let Some(first) = set.first {
                                    if first.record.seq < set.latest.record.seq {
                                        consume(first);
                                    }
                                }
                                consume(set.latest);
                            }
                        }
                    }
                });
            Queue { tx, latest }
        });
        match q.tx.try_send(QueuedRecord { record: r, scope }) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(r)) => {
                let Ok(mut p) = q.latest.try_lock() else {
                    return false;
                };
                if !p.contains_key(&r.record.trace) && p.len() >= MAX_FILES {
                    return false;
                }
                let trace = r.record.trace;
                if let Some(old) = p.get_mut(&trace) {
                    if r.record.stage == Stage::Authorized && r.record.seq == 1 {
                        old.first = Some(r.clone());
                    }
                    if old.latest.record.seq < r.record.seq {
                        old.latest = r;
                    }
                } else {
                    let first = if r.record.stage == Stage::Authorized && r.record.seq == 1 {
                        Some(r.clone())
                    } else {
                        None
                    };
                    p.insert(trace, Pending { first, latest: r });
                }
                true
            }
            Err(_) => false,
        }
    }
}
#[cfg(windows)]
pub(crate) fn submit_mirror(mut record: Record) -> bool {
    record.source = Source::CmMirror;
    submit_with_scope(record, None)
}
#[cfg(windows)]
pub(crate) mod export;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generic_relay_label_is_not_claimed_to_be_tcp_or_verified_tls() {
        assert_eq!(Protocol::selected(false, "Relay"), Protocol::OtherRelay);
        assert_eq!(Protocol::selected(false, "WS"), Protocol::OtherRelay);
        assert_eq!(Protocol::selected(false, "TCP"), Protocol::TcpRelay);
        assert_eq!(Protocol::selected(false, "WebSocket"), Protocol::WssRelay);
        assert_eq!(Protocol::selected(true, "QUIC"), Protocol::Quic);
    }
    #[test]
    fn records_are_bounded_private_and_typed() {
        hbb_common::sodiumoxide::init().unwrap();
        let out = Arc::new(Mutex::new(Vec::new()));
        let capture = out.clone();
        let trace = Trace::new(
            Role::Controller,
            Arc::new(move |r| {
                capture.lock().unwrap().push(r);
                true
            }),
        )
        .unwrap();
        trace.emit(Protocol::TcpRelay, Stage::Authorized, 0, Some(100));
        for i in 0..1000 {
            trace.emit(Protocol::TcpDirect, Stage::Attempt, i, None);
        }
        trace.emit(Protocol::TcpRelay, Stage::Closed, 0, None);
        let rows = out.lock().unwrap();
        assert_eq!(rows.len(), 1002);
        assert_eq!(rows.last().unwrap().stage, Stage::Closed);
        assert!(serde_json::to_string(&rows[0]).unwrap().len() < RECORD_BYTES);
    }
    #[test]
    fn cm_gate_is_connection_local_and_requires_authorization() {
        let make = |trace, seq, stage| Record {
            v: 1,
            source: Source::Local,
            attempts: Attempts::default(),
            trace: [trace; 16],
            seq,
            unix_ms: 0,
            elapsed_ms: 0,
            role: Role::Controlled,
            protocol: Protocol::Unknown,
            stage,
            round: 0,
            ms: None,
            current_route: Protocol::Unknown,
            last_failure: None,
            last_route_change: None,
            direct_switches: 0,
            relay_fallbacks: 0,
            producer_dropped: 0,
            overwritten: 0,
            sequence_gaps: 0,
        };
        let mut g = CmGate::default();
        assert!(!g.allows(&make(1, 1, Stage::Authorized), false));
        assert!(!g.allows(&make(1, 1, Stage::Attempt), true));
        assert!(g.allows(&make(1, 1, Stage::Authorized), true));
        assert!(!g.allows(&make(2, 2, Stage::Attempt), true));
        assert!(!g.allows(&make(1, 1, Stage::Authorized), true));
        assert!(g.allows(&make(1, 2, Stage::Closed), true));
        assert!(!g.allows(&make(1, 3, Stage::Attempt), true));
    }
}
#[cfg(test)]
mod local_integration_tests {
    use super::*;
    use hbb_common::tokio;
    fn fixture_dir() -> PathBuf {
        hbb_common::sodiumoxide::init().unwrap();
        let mut id = [0; 16];
        hbb_common::sodiumoxide::randombytes::randombytes_into(&mut id);
        let path = std::env::temp_dir().join(format!("zzlink-diagnostic-fixture-{}", hex(&id)));
        fs::create_dir(&path).unwrap();
        path
    }
    fn row(id: u8, seq: u64, role: Role, stage: Stage) -> Record {
        Record {
            v: 1,
            source: Source::Local,
            attempts: Attempts::default(),
            trace: [id; 16],
            seq,
            unix_ms: 10,
            elapsed_ms: seq as u64,
            role,
            protocol: Protocol::TcpDirect,
            stage,
            round: 1,
            ms: None,
            current_route: Protocol::TcpDirect,
            last_failure: None,
            last_route_change: None,
            direct_switches: 0,
            relay_fallbacks: 0,
            producer_dropped: 0,
            overwritten: 0,
            sequence_gaps: 0,
        }
    }
    #[test]
    fn actual_user_file_writer_rotation_and_no_other_files() {
        let tmp = fixture_dir();
        let d = tmp.join("ordinary-user").join("session-diagnostics");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("unrelated.txt"), b"preserve").unwrap();
        let mut w = Writer::new(d.clone());
        for id in 1..=40 {
            w.write(row(id, 1, Role::Controller, Stage::Authorized));
            w.write(row(id, 2, Role::Controller, Stage::ConfirmedRoute));
            w.write(row(id, 3, Role::Controller, Stage::Closed));
        }
        let logs = fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| safe_name(&e.file_name().to_string_lossy()))
            .collect::<Vec<_>>();
        assert_eq!(logs.len(), MAX_FILES);
        assert_eq!(fs::read(d.join("unrelated.txt")).unwrap(), b"preserve");
        for file in logs {
            let data = fs::read(file.path()).unwrap();
            let rows = data
                .split(|b| *b == b'\n')
                .filter(|l| !l.is_empty())
                .map(|l| serde_json::from_slice::<Record>(l).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].stage, Stage::Authorized);
            assert_eq!(rows[2].stage, Stage::Closed);
            assert_eq!(data.len(), 3 * RECORD_BYTES);
        }
        assert!(!safe_name("session-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaé.jsonl"));
    }

    #[cfg(windows)]
    #[test]
    fn mirror_restart_resumes_verified_user_file_and_preserves_close() {
        if crate::platform::windows::is_root() {
            return;
        }
        let d = fixture_dir().join("mirror-restart");
        let row = |seq, stage| {
            let mut r = row(9, seq, Role::Controlled, stage);
            r.source = Source::CmMirror;
            r
        };
        {
            let mut w = Writer::new(d.clone());
            w.write(row(1, Stage::Authorized));
            w.write(row(2, Stage::ConfirmedRoute));
        }
        {
            let mut w = Writer::new(d.clone());
            w.write(row(1, Stage::Authorized));
            w.write(row(2, Stage::ConfirmedRoute));
            w.write(row(3, Stage::Closed));
        }
        let raw = fs::read(d.join(format!("session-{}.jsonl", hex(&[9; 16])))).unwrap();
        let rows: Vec<Record> = raw
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_slice(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].seq, 1);
        assert_eq!(rows[2].stage, Stage::Closed);
    }
    #[test]
    fn final_route_and_rtt_not_raw_peer_strings() {
        hbb_common::sodiumoxide::init().unwrap();
        let rows = Arc::new(Mutex::new(Vec::new()));
        let out = rows.clone();
        let t = Trace::new(
            Role::Controller,
            Arc::new(move |r| {
                out.lock().unwrap().push(r);
                true
            }),
        )
        .unwrap();
        t.emit(Protocol::TcpRelay, Stage::Authorized, 0, None);
        t.emit(Protocol::TcpDirect, Stage::ConfirmedRoute, 1, None);
        t.emit(Protocol::Unknown, Stage::Latency, 0, Some(17));
        t.emit(Protocol::Unknown, Stage::Latency, 0, Some(18));
        t.emit(Protocol::Unknown, Stage::RelayFallback, 2, None);
        t.emit(Protocol::Unknown, Stage::Closed, 0, None);
        let r = rows.lock().unwrap();
        assert_eq!(r.len(), 5);
        assert_eq!(r[2].protocol, Protocol::TcpDirect);
        assert_eq!(r[2].ms, Some(17));
        assert_eq!(r[4].protocol, Protocol::TcpRelay);
    }
    #[test]
    fn long_session_rolls_recent_attempts_and_preserves_late_route_failure_summary() {
        let tmp = fixture_dir();
        let dir = tmp.join("long-session");
        let writer = Arc::new(Mutex::new(Writer::new(dir.clone())));
        let output = writer.clone();
        let trace = Trace::new(
            Role::Controller,
            Arc::new(move |r| {
                output.lock().unwrap().write(r);
                true
            }),
        )
        .unwrap();
        trace.emit(Protocol::TcpRelay, Stage::Authorized, 0, None);
        for i in 0..1000 {
            trace.emit(Protocol::TcpDirect, Stage::Attempt, i, None);
        }
        trace.emit(Protocol::Quic, Stage::TransportFailed, 1001, None);
        trace.emit(Protocol::TcpDirect, Stage::ConfirmedRoute, 1002, None);
        trace.emit(Protocol::Unknown, Stage::RelayFallback, 1003, None);
        trace.emit(Protocol::WebRtc, Stage::SignalingFailed, 1004, None);
        for i in 0..270 {
            trace.emit(Protocol::Quic, Stage::Attempt, 1005 + i, None);
        }
        // Failure/route summaries persist even when a record is dropped by producer contention.
        {
            let _busy = trace.0.lock().unwrap();
            trace.emit(Protocol::TcpDirect, Stage::ConfirmedRoute, 1275, None);
            trace.emit(Protocol::Quic, Stage::OwnerAdmissionFailed, 1276, None);
        }
        trace.emit(Protocol::Unknown, Stage::Closed, 0, None);
        let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let data = fs::read(file).unwrap();
        assert_eq!(data.len(), MAX_RECORDS as usize * RECORD_BYTES);
        let mut rows = data
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_slice::<Record>(l).unwrap())
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| r.seq);
        assert_eq!(rows.len(), MAX_RECORDS as usize);
        assert_eq!(rows[0].stage, Stage::Authorized);
        let last = rows.last().unwrap();
        assert_eq!(last.stage, Stage::Closed);
        assert_eq!(last.current_route, Protocol::TcpDirect);
        assert_eq!(last.protocol, Protocol::TcpDirect);
        assert_eq!(
            last.last_failure.unwrap().stage,
            Stage::OwnerAdmissionFailed
        );
        assert_eq!(last.last_failure.unwrap().round, 1276);
        assert_eq!(last.last_route_change.unwrap().stage, Stage::ConfirmedRoute);
        assert_eq!(last.last_route_change.unwrap().round, 1275);
        assert_eq!(last.direct_switches, 2);
        assert_eq!(last.relay_fallbacks, 1);
        assert_eq!(last.producer_dropped, 2);
        assert_eq!(last.overwritten, last.seq - MAX_RECORDS);
        assert_eq!(last.sequence_gaps, 0);
    }
    #[test]
    fn cm_detach_is_not_remote_close() {
        let mut gate = CmGate::default();
        assert!(gate.allows(&row(9, 1, Role::Controlled, Stage::Authorized), true));
        let r = gate.detach().unwrap();
        assert_eq!(r.stage, Stage::DiagnosticDetached);
        assert_eq!(r.protocol, Protocol::Unknown);
        assert!(!gate.allows(&row(9, 2, Role::Controlled, Stage::Attempt), true));
    }
    #[tokio::test]
    async fn ipc_unknown_variant_is_inert_then_legacy_message_still_parses() {
        use hbb_common::{
            bytes::Bytes, bytes_codec::BytesCodec, futures_util::SinkExt, tokio,
            tokio_util::codec::Framed,
        };
        let (a, b) = tokio::io::duplex(4096);
        let mut input = Framed::new(a, BytesCodec::new());
        let mut output = crate::ipc::ConnectionTmpl::new(b);
        input
            .send(Bytes::from_static(
                br#"{"t":"FutureDiagnosticVariant","c":{}}"#,
            ))
            .await
            .unwrap();
        assert!(output.next().await.unwrap().is_none());
        input
            .send(Bytes::from(
                serde_json::to_vec(&crate::ipc::Data::ClickTime(42)).unwrap(),
            ))
            .await
            .unwrap();
        assert!(matches!(
            output.next().await.unwrap(),
            Some(crate::ipc::Data::ClickTime(42))
        ));
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn actual_windows_local_pipe_authenticated_cm_simulation_writes_only_bound_trace() {
        let suffix = format!("_qa_diag_{}", std::process::id());
        let mut listener = crate::ipc::new_listener(&suffix).await.unwrap();
        let tmp = fixture_dir();
        let dir = tmp.join("controlled-user").join("session-diagnostics");
        let sender = async {
            let mut c = crate::ipc::connect(1000, &suffix).await.unwrap();
            for r in [
                row(7, 1, Role::Controlled, Stage::Authorized),
                row(8, 2, Role::Controlled, Stage::Attempt),
                row(7, 2, Role::Controlled, Stage::ConfirmedRoute),
                row(7, 3, Role::Controlled, Stage::Closed),
                row(7, 4, Role::Controlled, Stage::Attempt),
            ] {
                c.send(&crate::ipc::Data::SessionDiagnostic(r))
                    .await
                    .unwrap();
            }
            c.send(&crate::ipc::Data::ClickTime(42)).await.unwrap();
        };
        let receiver = async {
            let sock = listener.next().await.unwrap().unwrap();
            let mut c = crate::ipc::Connection::new(sock);
            let (allowed, pid, _, _) = c.service_authorization_status_for_session(
                crate::platform::windows::get_current_process_session_id(),
            );
            assert!(allowed);
            assert!(
                crate::ipc::ensure_peer_executable_matches_current_by_pid_opt(pid, "_cm").is_ok()
            );
            let mut gate = CmGate::default();
            let mut writer = Writer::new(dir.clone());
            let mut n = 0;
            for _ in 0..5 {
                let Some(crate::ipc::Data::SessionDiagnostic(r)) = c.next().await.unwrap() else {
                    panic!("expected typed frame")
                };
                if gate.allows(&r, true) {
                    writer.write(r);
                    n += 1;
                }
            }
            assert_eq!(n, 3);
            assert!(matches!(
                c.next().await.unwrap(),
                Some(crate::ipc::Data::ClickTime(42))
            ));
        };
        hbb_common::tokio::time::timeout(Duration::from_secs(5), async {
            hbb_common::tokio::join!(sender, receiver);
        })
        .await
        .unwrap();
        let entries = fs::read_dir(dir).unwrap().flatten().collect::<Vec<_>>();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].file_name().to_string_lossy(),
            format!("session-{}.jsonl", hex(&[7; 16]))
        );
        assert_eq!(
            fs::read(entries[0].path())
                .unwrap()
                .split(|b| *b == b'\n')
                .filter(|l| !l.is_empty())
                .count(),
            3
        );
    }
}
