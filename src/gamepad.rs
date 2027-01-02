//! Session-scoped gamepad forwarding; no USB passthrough or new network transport.
//! The wire format is original to ZZDesk and deliberately fixed-size, bounded and versioned.
use std::time::{Duration, Instant};

pub(crate) const HOST_OPTION: &str = "allow-gamepad-forwarding";
pub(crate) const PAD_COUNT: usize = 4;
const WIRE_SIZE: usize = 10 + PAD_COUNT * 12;
const BUTTONS: u16 = 0xf3ff; // standard documented XInput buttons; no Guide/reserved bits
const LEASE: Duration = Duration::from_millis(500);
const KEEPALIVE: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PadState {
    pub(crate) buttons: u16,
    pub(crate) lt: u8,
    pub(crate) rt: u8,
    pub(crate) lx: i16,
    pub(crate) ly: i16,
    pub(crate) rx: i16,
    pub(crate) ry: i16,
}
pub(crate) type Pads = [Option<PadState>; PAD_COUNT];
const EMPTY: Pads = [None; PAD_COUNT];
fn neutralized(pads: Pads) -> Pads {
    pads.map(|pad| pad.map(|_| PadState::default()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frame {
    seq: u64,
    pads: Pads,
    reset: bool,
}

impl Frame {
    fn encode(self) -> Vec<u8> {
        let mut data = vec![0; WIRE_SIZE];
        data[0] = 1;
        data[1..9].copy_from_slice(&self.seq.to_le_bytes());
        if self.reset {
            data[9] = 0x80;
            return data;
        }
        for (i, p) in self.pads.iter().enumerate() {
            if let Some(p) = p {
                data[9] |= 1 << i;
                let j = 10 + 12 * i;
                data[j..j + 2].copy_from_slice(&(p.buttons & BUTTONS).to_le_bytes());
                data[j + 2] = p.lt;
                data[j + 3] = p.rt;
                for (k, axis) in [p.lx, p.ly, p.rx, p.ry].iter().enumerate() {
                    data[j + 4 + 2 * k..j + 6 + 2 * k].copy_from_slice(&axis.to_le_bytes());
                }
            }
        }
        data
    }
    fn decode(data: &[u8]) -> Option<Self> {
        if data.len() != WIRE_SIZE
            || data[0] != 1
            || data[9] & !0x8f != 0
            || (data[9] & 0x80 != 0 && data[9] & 0x0f != 0)
        {
            return None;
        }
        let seq = u64::from_le_bytes(data[1..9].try_into().ok()?);
        if seq == 0 {
            return None;
        }
        let mut pads = EMPTY;
        for i in 0..PAD_COUNT {
            let j = 10 + 12 * i;
            if data[9] & (1 << i) == 0 {
                if data[j..j + 12].iter().any(|b| *b != 0) {
                    return None;
                }
                continue;
            }
            let pair = |offset: usize| [data[j + offset], data[j + offset + 1]];
            let buttons = u16::from_le_bytes(pair(0));
            if buttons & !BUTTONS != 0 {
                return None;
            }
            pads[i] = Some(PadState {
                buttons,
                lt: data[j + 2],
                rt: data[j + 3],
                lx: i16::from_le_bytes(pair(4)),
                ly: i16::from_le_bytes(pair(6)),
                rx: i16::from_le_bytes(pair(8)),
                ry: i16::from_le_bytes(pair(10)),
            });
        }
        Some(Self {
            seq,
            pads,
            reset: data[9] & 0x80 != 0,
        })
    }
}

#[allow(dead_code)]
pub(crate) fn valid_wire(data: &[u8]) -> bool {
    Frame::decode(data).is_some()
}

// Preserve a previously observed slot through a short fresh-sample gap.
// Each missing slot becomes neutral immediately, without pausing another
// physical pad. No observation at all still requires the session reset path.
const PRESENCE_DEBOUNCE: Duration = Duration::from_millis(300);
#[derive(Default)]
struct PadPresenceFilter {
    confirmed: [bool; PAD_COUNT],
    missing_since: [Option<Instant>; PAD_COUNT],
}
impl PadPresenceFilter {
    fn observe(&mut self, sample: Option<Pads>, now: Instant) -> Option<Pads> {
        let Some(mut pads) = sample else {
            self.missing_since = [None; PAD_COUNT];
            return None;
        };
        for (i, pad) in pads.iter_mut().enumerate() {
            if pad.is_some() {
                self.confirmed[i] = true;
                self.missing_since[i] = None;
            } else if self.confirmed[i] {
                let since = *self.missing_since[i].get_or_insert(now);
                if now.saturating_duration_since(since) < PRESENCE_DEBOUNCE {
                    // Never replay the last buttons/axes. The other slots
                    // continue using only the current fresh sample.
                    *pad = Some(PadState::default());
                } else {
                    self.confirmed[i] = false;
                    self.missing_since[i] = None;
                }
            }
        }
        Some(pads)
    }
}

/// State sender. Activation and every route boundary begin with an ordered reset.
/// No background gamepad input is sent until a local foreground lease exists.
#[derive(Default)]
pub(crate) struct Controller {
    seq: u64,
    active: bool,
    last: Pads,
    sent: Option<Instant>,
    focus_generation: Option<u64>,
    needs_snapshot: bool,
    presence: PadPresenceFilter,
}
impl Controller {
    pub(crate) fn fresh_pads(&mut self, sample: Option<Pads>, now: Instant) -> Option<Pads> {
        self.presence.observe(sample, now)
    }

    fn frame(&mut self, pads: Pads, reset: bool, now: Instant) -> Vec<u8> {
        self.seq = self.seq.checked_add(1).expect("gamepad sequence exhausted");
        self.last = pads;
        self.needs_snapshot = reset;
        self.sent = Some(now);
        Frame {
            seq: self.seq,
            pads,
            reset,
        }
        .encode()
    }
    pub(crate) fn reset(&mut self, now: Instant) -> Option<Vec<u8>> {
        if !self.active {
            return None;
        }
        self.active = false;
        Some(self.frame(EMPTY, true, now))
    }
    /// Detect even a blur/reacquire or window switch between two native samples.
    pub(crate) fn poll_focus(
        &mut self,
        generation: Option<u64>,
        pads: Pads,
        now: Instant,
    ) -> Option<Vec<u8>> {
        if self.focus_generation != generation {
            hbb_common::log::info!(
                "Gamepad authorized foreground sample: {}",
                if generation.is_some() { "ready" } else { "released or pending" }
            );
            self.focus_generation = generation;
            if let Some(reset) = self.reset(now) {
                return Some(reset);
            }
        }
        self.poll(generation.is_some(), pads, now)
    }
    /// The first active tick sends reset; the next tick sends physical state.
    /// Full state avoids cumulative axis drift and repairs lost state on reconnect.
    pub(crate) fn poll(&mut self, enabled: bool, mut pads: Pads, now: Instant) -> Option<Vec<u8>> {
        if !enabled {
            return self.reset(now);
        }
        for p in pads.iter_mut().flatten() {
            p.buttons &= BUTTONS;
        }
        if !self.active {
            self.active = true;
            return Some(self.frame(EMPTY, true, now));
        }
        if self.needs_snapshot
            || pads != self.last
            || (pads != EMPTY
                && self
                    .sent
                    .map_or(true, |t| now.saturating_duration_since(t) >= KEEPALIVE))
        {
            return Some(self.frame(pads, false, now));
        }
        None
    }
}

/// Host state gate: strictly increasing sequence, explicit reset for rearm after
/// a timeout, and a bounded lease. This keeps a delayed held button from
/// resurrecting after a timeout without an intervening reset.
#[derive(Default)]
struct Gate {
    last_seq: u64,
    armed: bool,
    state: Pads,
    last: Option<Instant>,
}
impl Gate {
    fn accept(&mut self, f: Frame, now: Instant) -> Option<Pads> {
        self.expire(now);
        if f.seq <= self.last_seq {
            return None;
        }
        self.last_seq = f.seq;
        if f.reset {
            self.armed = true;
        }
        if !self.armed {
            return None;
        }
        self.last = Some(now);
        self.state = f.pads;
        Some(f.pads)
    }
    fn expire(&mut self, now: Instant) -> bool {
        if self.state != EMPTY
            && self
                .last
                .map_or(true, |t| now.saturating_duration_since(t) >= LEASE)
        {
            self.armed = false;
            self.state = EMPTY;
            self.last = None;
            return true;
        }
        false
    }
}

// Local-only, per-window focus and state. These are written exclusively by
// authenticated local Flutter session glue, never by remote network messages.
struct Focus {
    owner: Option<(u128, u128, Instant)>,
    generation: u64,
    platform_snapshot: Option<(u64, Instant, Pads)>,
}
static FOCUS: std::sync::Mutex<Focus> = std::sync::Mutex::new(Focus {
    owner: None, generation: 0, platform_snapshot: None,
});
static GAMING: std::sync::Mutex<std::collections::BTreeSet<(u128,u128)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

pub(crate) fn controller_supported() -> bool {
    cfg!(any(windows,target_os="macos",target_os="android",target_os="ios"))
}
pub(crate) fn publish_focus(id:u128, window_id:u128, active:bool) {
    if id==0 || window_id==0 { return; }
    if let Ok(mut focus)=FOCUS.lock() {
        if active {
            if !focus.owner.map_or(false, |(owner,window,at)| owner==id && window==window_id && at.elapsed()<LEASE) {
                focus.generation=focus.generation.wrapping_add(1);
                focus.platform_snapshot=None;
            }
            focus.owner=Some((id,window_id,Instant::now()));
        } else if focus.owner.map(|(owner,window,_)|(owner,window))==Some((id,window_id)) {
            focus.owner=None;
            focus.generation=focus.generation.wrapping_add(1);
            focus.platform_snapshot=None;
        }
    }
}
pub(crate) fn focus_generation(id:u128)->Option<u64> {
    let focus=FOCUS.lock().ok()?;
    let (owner,_,at)=focus.owner?;
    (owner==id && at.elapsed()<LEASE).then_some(focus.generation)
}
pub(crate) fn clear_focus(id:u128) {
    if let Ok(mut focus)=FOCUS.lock() {
        if focus.owner.map(|(owner,_,_)|owner)==Some(id) {
            focus.owner=None;focus.platform_snapshot=None;
            focus.generation=focus.generation.wrapping_add(1);
        }
    }
}
fn decode_snapshot(hex:&str)->Option<Pads> {
    if hex.len()!=98 || !hex.is_ascii() { return None; }
    let mut data=[0u8;WIRE_SIZE];data[0]=1;data[1]=1;
    for (i,v) in data[9..].iter_mut().enumerate() {
        *v=u8::from_str_radix(&hex[2*i..2*i+2],16).ok()?;
    }
    let frame=Frame::decode(&data)?;
    (!frame.reset).then_some(frame.pads)
}
pub(crate) fn publish_platform_state(id:u128,window_id:u128,state_hex:&str) {
    if !cfg!(any(target_os="macos",target_os="android",target_os="ios")) &&
        !cfg!(test) { return; }
    let Some(pads)=decode_snapshot(state_hex) else {return;};
    if let Ok(mut focus)=FOCUS.lock() {
        if focus.owner.map_or(false, |(owner,window,at)|owner==id&&window==window_id&&at.elapsed()<LEASE) {
            focus.platform_snapshot=Some((focus.generation,Instant::now(),pads));
        }
    }
}
pub(crate) fn platform_pads(id:u128,generation:u64)->Option<Pads> {
    let focus=FOCUS.lock().ok()?;
    let (owner,_,focus_at)=focus.owner?;
    let (sample_generation,at,pads)=focus.platform_snapshot?;
    (owner==id && focus.generation==generation && sample_generation==generation &&
        at.elapsed()<Duration::from_millis(250) && focus_at.elapsed()<LEASE).then_some(pads)
}
pub(crate) fn publish_gaming_mode(id:u128,window:u128,enabled:bool) {
    if id==0||window==0{return;}
    if let Ok(mut requests)=GAMING.lock(){
        if enabled { if requests.len()<16 || requests.contains(&(id,window)) { requests.insert((id,window)); } }
        else { requests.remove(&(id,window)); }
    }
}
pub(crate) fn gaming_mode_requested(id:u128)->bool {
    GAMING.lock().map_or(false,|requests|requests.iter().any(|(owner,_)|*owner==id))
}
pub(crate) fn clear_gaming_session(id:u128) {
    if let Ok(mut requests)=GAMING.lock(){ requests.retain(|(owner,_)|*owner!=id); }
}

/// Versionless fixed feedback wire (negotiated as a feature bit). Motor values
/// are normalized u16; feedback never identifies a physical device.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(crate) struct Rumble { pub(crate) seq:u64,pub(crate) slot:u8,pub(crate) low:u16,pub(crate) high:u16 }
impl Rumble {
    pub(crate) fn encode(self)->Vec<u8> {
        let mut wire=vec![0;13];wire[..8].copy_from_slice(&self.seq.to_le_bytes());
        wire[8]=self.slot;wire[9..11].copy_from_slice(&self.low.to_le_bytes());
        wire[11..13].copy_from_slice(&self.high.to_le_bytes());wire
    }
    pub(crate) fn decode(wire:&[u8])->Option<Self>{
        if wire.len()!=13||wire[8]>=PAD_COUNT as u8{return None;}
        let seq=u64::from_le_bytes(wire[..8].try_into().ok()?);if seq==0{return None;}
        Some(Self{seq,slot:wire[8],low:u16::from_le_bytes(wire[9..11].try_into().ok()?),
            high:u16::from_le_bytes(wire[11..13].try_into().ok()?)})
    }
}
#[derive(Default)]
pub(crate) struct RumbleGate { last_seq:u64, window:Option<Instant>, count:u8 }
impl RumbleGate {
    pub(crate) fn accept(&mut self,wire:&[u8],now:Instant)->Option<Rumble>{
        let frame=Rumble::decode(wire)?;
        if frame.seq<=self.last_seq{return None;}
        self.last_seq=frame.seq;
        if self.window.map_or(true, |at|now.saturating_duration_since(at)>=Duration::from_secs(1)){
            self.window=Some(now);self.count=0;
        }
        if self.count>=100{return None;}
        self.count+=1;Some(frame)
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::gamepad_windows::HostBackend;
    use std::collections::VecDeque;
    use std::sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
        Arc, Condvar, Mutex,
    };
    use std::thread;
    static HOST_IN_USE: AtomicBool = AtomicBool::new(false);

    pub(crate) fn host_enabled() -> bool {
        hbb_common::config::Config::get_option(HOST_OPTION) == "Y"
    }

    struct Owner;
    impl Drop for Owner {
        fn drop(&mut self) {
            HOST_IN_USE.store(false, Ordering::Release);
        }
    }
    // A reset is a release boundary, not ordinary queued input. Keep at most
    // 32 reports and discard obsolete states before the worker sees a reset.
    const INPUT_CAPACITY: usize = 32;
    #[derive(Default)]
    struct InputQueue {
        frames: VecDeque<(Frame, Instant)>,
        barrier: u64,
        reset_required: bool,
    }
    enum InputEvent { Report(Frame, Instant), ResetRequired, Idle }
    impl InputQueue {
        fn push(&mut self, frame: Frame, at: Instant) -> bool {
            if frame.reset {
                self.barrier = frame.seq;
                self.frames.clear();
                self.frames.push_back((frame, at));
                return false;
            }
            if self.reset_required { return false; }
            if self.frames.len() >= INPUT_CAPACITY {
                self.frames.clear();
                self.barrier = frame.seq;
                self.reset_required = true;
                return true;
            }
            self.frames.push_back((frame, at));
            false
        }
        fn pop(&mut self) -> InputEvent {
            if self.reset_required {
                self.reset_required = false;
                return InputEvent::ResetRequired;
            }
            match self.frames.pop_front() {
                Some((frame, at)) => InputEvent::Report(frame, at),
                None => InputEvent::Idle,
            }
        }
        fn current(&self, seq: u64) -> bool {
            !self.reset_required && seq >= self.barrier
        }
    }
    #[derive(Default)]
    struct InputMailbox {
        queue: Mutex<InputQueue>,
        wake: Condvar,
    }
    impl InputMailbox {
        fn recv(&self) -> Result<InputEvent, String> {
            let mut q = self.queue.lock().map_err(|_| "gamepad queue unavailable")?;
            if q.frames.is_empty() && !q.reset_required {
                q = self.wake.wait_timeout(q, Duration::from_millis(20))
                    .map_err(|_| "gamepad queue unavailable")?.0;
            }
            Ok(q.pop())
        }
        fn current(&self, seq: u64) -> bool {
            self.queue.lock().map_or(false, |q| q.current(seq))
        }
    }
    pub(crate) struct HostSession {
        inbox: Arc<InputMailbox>,
        stop: Arc<AtomicBool>,
        window: Instant,
        count: u16,
        last_seq: u64,
        feedback: Arc<AtomicU8>,
        rumble_supported: bool,
        rumble_enabled: Arc<AtomicBool>,
        rumble_pending: Arc<Mutex<[Option<(u16,u16)>;PAD_COUNT]>>,
    }
    impl HostSession {
        /// Only one authenticated remote session may own all four XInput slots.
        /// A worker owns the native handles and watchdog independently from the
        /// stream loop, including when file/video writes block the latter.
        pub(crate) fn open() -> Result<Self, String> {
            if HOST_IN_USE
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err("gamepad host already in use".into());
            }
            let owner = Owner;
            let inbox = Arc::new(InputMailbox::default());
            let worker_inbox = inbox.clone();
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let feedback = Arc::new(AtomicU8::new(0));
            let worker_feedback = feedback.clone();
            let rumble_enabled=Arc::new(AtomicBool::new(false));
            let worker_rumble_enabled=rumble_enabled.clone();
            let rumble_pending=Arc::new(Mutex::new([None;PAD_COUNT]));
            let worker_rumble_pending=rumble_pending.clone();
            thread::Builder::new()
                .name("zzdesk-gamepad-host".into())
                .spawn(move || {
                    let _owner = owner;
                    let mut backend = match HostBackend::open() {
                        Ok(b) => b,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    };
                    if ready_tx.send(Ok(crate::gamepad_windows::rumble_supported())).is_err() {
                        return;
                    }
                    let mut gate = Gate::default();
                    let mut applied = EMPTY;
                    let mut last_permission_check = Instant::now();
                    let mut rumble=[(0u16,0u16);PAD_COUNT];
                    let mut last_rumble=[(0u16,0u16);PAD_COUNT];
                    let mut last_rumble_refresh=Instant::now();
                    let mut apply =
                        |backend:&mut HostBackend, pads: Pads, preserve_devices: bool, at: Instant, seq: u64| -> Result<bool, String> {
                            let pads = if preserve_devices {
                                neutralized(applied)
                            } else {
                                pads
                            };
                            // Driver device creation may block on Windows PnP. It creates a
                            // neutral target only; never apply a held state if authorization
                            // was revoked or that report expired while waiting.
                            for (i, p) in pads.iter().enumerate() {
                                if applied[i] == *p {
                                    continue;
                                }
                                if p.is_some() && !preserve_devices {
                                    if worker_stop.load(Ordering::Acquire) || !host_enabled() {
                                        return Err("gamepad authorization ended".into());
                                    }
                                    if at.elapsed() >= LEASE || !worker_inbox.current(seq) {
                                        return Ok(false);
                                    }
                                    backend.prepare(i)?;
                                    if worker_stop.load(Ordering::Acquire) || !host_enabled() {
                                        return Err("gamepad authorization ended".into());
                                    }
                                    // Never replay a stale/superseded held input. A neutral
                                    // reset is recoverable; a driver error/revocation is not.
                                    if at.elapsed() >= LEASE || !worker_inbox.current(seq) {
                                        return Ok(false);
                                    }
                                }
                                backend.set(i, *p)?;
                                applied[i] = *p;
                            }
                            Ok(true)
                        };
                    loop {
                        if worker_stop.load(Ordering::Acquire) {
                            break;
                        }
                        let now = Instant::now();
                        if now.saturating_duration_since(last_permission_check) >= KEEPALIVE {
                            if !host_enabled() {
                                break;
                            }
                            last_permission_check = now;
                        }
                        if gate.expire(now) {
                            if apply(&mut backend, EMPTY, true, Instant::now(), 0).is_err() {
                                break;
                            }
                            worker_feedback.store(1, Ordering::Release);
                        }
                        match worker_inbox.recv() {
                            Ok(InputEvent::ResetRequired) => {
                                gate.armed = false;
                                gate.state = EMPTY;
                                gate.last = None;
                                if let Err(err) = apply(&mut backend, EMPTY, true, Instant::now(), 0) {
                                    hbb_common::log::warn!("Gamepad neutral reset failed: {}", err);
                                    break;
                                }
                                rumble = [(0, 0); PAD_COUNT];
                                if let Ok(mut pending) = worker_rumble_pending.lock() {
                                    *pending = [Some((0, 0)); PAD_COUNT];
                                }
                                worker_feedback.store(1, Ordering::Release);
                            }
                            Ok(InputEvent::Report(frame, at)) => {
                                let now = Instant::now();
                                if worker_stop.load(Ordering::Acquire) {
                                    break;
                                }
                                if !worker_inbox.current(frame.seq) {
                                    continue;
                                }
                                if now.saturating_duration_since(at) >= LEASE {
                                    gate.armed = false;
                                    gate.state = EMPTY;
                                    if apply(&mut backend, EMPTY, true, Instant::now(), 0).is_err() {
                                        break;
                                    }
                                    worker_feedback.store(1, Ordering::Release);
                                    continue;
                                }
                                // Clear native state even if expiry occurred while recv waited.
                                if gate.expire(now) {
                                    if apply(&mut backend, EMPTY, true, Instant::now(), 0).is_err() {
                                        break;
                                    }
                                    worker_feedback.store(1, Ordering::Release);
                                }
                                if let Some(pads) = gate.accept(frame, now) {
                                    match apply(&mut backend, pads, frame.reset, at, frame.seq) {
                                        Ok(true) => {}
                                        Ok(false) => {
                                            gate.armed = false;
                                            gate.state = EMPTY;
                                            gate.last = None;
                                            if let Err(err) = apply(&mut backend, EMPTY, true, Instant::now(), 0) {
                                                hbb_common::log::warn!("Gamepad neutral reset failed: {}", err);
                                                break;
                                            }
                                            rumble = [(0, 0); PAD_COUNT];
                                            if let Ok(mut pending) = worker_rumble_pending.lock() {
                                                *pending = [Some((0, 0)); PAD_COUNT];
                                            }
                                            worker_feedback.store(1, Ordering::Release);
                                            continue;
                                        }
                                        Err(err) => {
                                            hbb_common::log::warn!("Gamepad backend stopped: {}", err);
                                            break;
                                        }
                                    }
                                    if frame.reset {
                                        rumble=[(0,0);PAD_COUNT];
                                        let _=backend.poll_rumble();
                                        worker_feedback.store(0, Ordering::Release);
                                    }
                                }
                            }
                            Ok(InputEvent::Idle) => {}
                            Err(err) => {
                                hbb_common::log::warn!("Gamepad input queue stopped: {}", err);
                                break;
                            }
                        }
                        let enabled=worker_rumble_enabled.load(Ordering::Acquire);
                        if enabled {
                            for (slot,changed) in backend.poll_rumble().iter().enumerate() {
                                if let Some(motors)=changed{rumble[slot]=*motors;}
                            }
                        }
                        let refresh=last_rumble_refresh.elapsed()>=KEEPALIVE;
                        if let Ok(mut pending)=worker_rumble_pending.lock(){
                            for slot in 0..PAD_COUNT {
                                let next=if enabled&&gate.armed&&gate.state[slot].is_some(){rumble[slot]}else{rumble[slot]=(0,0);(0,0)};
                                if next!=last_rumble[slot]||(refresh&&next!=(0,0)){
                                    pending[slot]=Some(next);last_rumble[slot]=next;
                                }
                            }
                        }
                        if refresh {last_rumble_refresh=Instant::now();}
                    }
                    let _ = apply(&mut backend,EMPTY, false, Instant::now(), 0); // backend Drop is second line of defense
                    worker_feedback.store(2, Ordering::Release);
                    worker_stop.store(true, Ordering::Release);
                })
                .map_err(|e| e.to_string())?;
            match ready_rx.recv_timeout(Duration::from_secs(2)) {
                Ok(Ok(rumble_supported)) => Ok(Self {
                    inbox,
                    stop,
                    window: Instant::now(),
                    count: 0,
                    last_seq: 0,
                    feedback,
                    rumble_supported,rumble_enabled,rumble_pending,
                }),
                Ok(Err(e)) => Err(e),
                Err(e) => {
                    stop.store(true, Ordering::Release);
                    Err(e.to_string())
                }
            }
        }
        /// Host-to-controller feedback: 1 requests a reset, 2 disables forwarding.
        pub(crate) fn rumble_supported(&self)->bool { self.rumble_supported }
        pub(crate) fn enable_rumble(&self,enabled:bool){
            self.rumble_enabled.store(enabled&&self.rumble_supported,Ordering::Release);
            if !enabled {if let Ok(mut pending)=self.rumble_pending.lock(){*pending=[None;PAD_COUNT];}}
        }
        pub(crate) fn take_rumble(&self)->[Option<(u16,u16)>;PAD_COUNT]{
            self.rumble_pending.lock().map_or([None;PAD_COUNT],|mut pending|std::mem::take(&mut *pending))
        }
        pub(crate) fn take_feedback(&self) -> u8 {
            self.feedback.swap(0, Ordering::AcqRel)
        }
        /// Reject malformed, replayed or excessive input; the latter terminates only
        /// forwarding (does not disrupt the authenticated desktop connection).
        pub(crate) fn submit(&mut self, data: &[u8]) -> bool {
            if self.stop.load(Ordering::Acquire) {
                return false;
            }
            let Some(f) = Frame::decode(data) else {
                return false;
            };
            if f.seq <= self.last_seq {
                return true;
            }
            let now = Instant::now();
            if now.saturating_duration_since(self.window) >= Duration::from_secs(1) {
                self.window = now;
                self.count = 0;
            }
            self.count += 1;
            if self.count > 250 {
                return false;
            }
            self.last_seq = f.seq;
            let Ok(mut q) = self.inbox.queue.lock() else {
                return false;
            };
            if q.push(f, now) {
                hbb_common::log::debug!("Gamepad queue saturated; requesting neutral reset");
            }
            drop(q);
            self.inbox.wake.notify_one();
            true
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn focus_release_discards_older_queued_input_and_preserves_new_reset() {
            let mut q = InputQueue::default();
            let now = Instant::now();
            let frame = |seq, reset| Frame { seq, pads: EMPTY, reset };
            for seq in 1..=32 { assert!(!q.push(frame(seq, false), now)); }
            assert!(!q.push(frame(33, true), now));
            assert!(!q.current(32));
            assert!(!q.push(frame(65, false), now));
            assert!(matches!(q.pop(), InputEvent::Report(f, _) if f.seq == 33 && f.reset));
            assert!(matches!(q.pop(), InputEvent::Report(f, _) if f.seq == 65));
            assert!(matches!(q.pop(), InputEvent::Idle));
            for seq in 66..=97 { assert!(!q.push(frame(seq, false), now)); }
            assert!(q.push(frame(98, false), now));
            assert!(!q.current(97));
            assert!(!q.push(frame(99, false), now));
            assert!(!q.push(frame(100, true), now));
            assert!(matches!(q.pop(), InputEvent::ResetRequired));
            assert!(matches!(q.pop(), InputEvent::Report(f, _) if f.seq == 100 && f.reset));
            assert!(matches!(q.pop(), InputEvent::Idle));
        }

        #[test]
        fn repeated_release_and_overflow_never_replay_pre_reset_state() {
            let now = Instant::now();
            let mut q = InputQueue::default();
            let mut gate = Gate::default();
            let mut seq = 0u64;
            for _ in 0..1000 {
                for _ in 0..=INPUT_CAPACITY {
                    seq += 1;
                    q.push(Frame { seq, pads: [Some(PadState { buttons: 0x1000, ..Default::default() }), None, None, None], reset: false }, now);
                }
                assert!(matches!(q.pop(), InputEvent::ResetRequired));
                gate.armed = false;
                gate.state = EMPTY;
                assert!(matches!(q.pop(), InputEvent::Idle));
                seq += 1;
                q.push(Frame { seq, pads: EMPTY, reset: true }, now);
                let InputEvent::Report(reset, _) = q.pop() else { panic!("missing release"); };
                assert_eq!(gate.accept(reset, now), Some(EMPTY));
                assert!(q.current(seq));
                assert!(!q.current(seq - 1));
            }
        }

        #[test]
        fn host_submit_bounds_replay_and_queue_without_driver() {
            let inbox = Arc::new(InputMailbox::default());
            let stop = Arc::new(AtomicBool::new(false));
            let feedback = Arc::new(AtomicU8::new(0));
            let mut session = HostSession {
                inbox: inbox.clone(),
                stop: stop.clone(),
                window: Instant::now(),
                count: 0,
                last_seq: 0,
                feedback: feedback.clone(),
                rumble_supported:false,
                rumble_enabled:Arc::new(AtomicBool::new(false)),
                rumble_pending:Arc::new(Mutex::new([None;PAD_COUNT])),
            };
            let reset = |seq| {
                Frame {
                    seq,
                    pads: EMPTY,
                    reset: true,
                }
                .encode()
            };
            assert!(!session.submit(&[1, 2, 3]));
            assert!(session.submit(&reset(1)));
            assert!(session.submit(&reset(1))); // duplicate is ignored
            assert!(matches!(inbox.queue.lock().unwrap().pop(), InputEvent::Report(f, _) if f.seq == 1));
            assert!(matches!(inbox.queue.lock().unwrap().pop(), InputEvent::Idle));
            for seq in 2..=250 {
                assert!(session.submit(&reset(seq)));
                assert!(matches!(inbox.queue.lock().unwrap().pop(), InputEvent::Report(f, _) if f.seq == seq));
            }
            assert!(!session.submit(&reset(251)));
            session.window = Instant::now() - Duration::from_secs(1);
            let state = |seq| Frame { seq, pads: EMPTY, reset: false }.encode();
            for seq in 252..284 {
                assert!(session.submit(&state(seq)));
            }
            assert!(session.submit(&state(284))); // ordinary backlog must not disable the session
            assert!(matches!(inbox.queue.lock().unwrap().pop(), InputEvent::ResetRequired));
            assert!(matches!(inbox.queue.lock().unwrap().pop(), InputEvent::Idle));
            assert!(session.submit(&reset(285)));
            assert!(matches!(inbox.queue.lock().unwrap().pop(), InputEvent::Report(f, _) if f.seq == 285 && f.reset));
            feedback.store(1, Ordering::Release);
            assert_eq!(session.take_feedback(), 1);
            assert_eq!(session.take_feedback(), 0);
            drop(session);
            assert!(stop.load(Ordering::Acquire));
        }
    }

    impl Drop for HostSession {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            self.inbox.wake.notify_one();
        }
    }
}
#[cfg(windows)]
pub(crate) use native::{host_enabled, HostSession};

#[cfg(test)]
mod tests {
    use super::*;
    fn active() -> Pads {
        [
            Some(PadState {
                buttons: 0x1000,
                lt: 255,
                rt: 1,
                lx: -32768,
                ly: 32767,
                rx: -1,
                ry: 42,
            }),
            None,
            None,
            Some(PadState::default()),
        ]
    }
    #[test]
    fn rumble_rejects_invalid_slot_replay_and_rate() {
        let now=Instant::now();let mut gate=RumbleGate::default();
        let frame=|seq|Rumble{seq,slot:0,low:65535,high:1}.encode();
        assert!(gate.accept(&frame(1),now).is_some());assert!(gate.accept(&frame(1),now).is_none());
        let mut bad=frame(2);bad[8]=4;assert!(gate.accept(&bad,now).is_none());
        for seq in 2..=100{assert!(gate.accept(&frame(seq),now).is_some());}
        assert!(gate.accept(&frame(101),now).is_none());
        assert!(gate.accept(&frame(102),now+Duration::from_secs(1)).is_some());
    }
    #[test]
    fn platform_snapshot_requires_explicit_active_owner_and_strict_format() {
        let id=501u128;let window=502u128;
        let mut bytes=vec![0u8;49];bytes[0]=1;bytes[2]=0x10;
        let hex:String=bytes.iter().map(|b|format!("{:02x}",b)).collect();
        assert_eq!(decode_snapshot(&hex).unwrap()[0].unwrap().buttons,0x1000);
        assert!(decode_snapshot("ff").is_none());
        publish_focus(id,window,true);
        let gen=focus_generation(id).unwrap();
        publish_platform_state(id,window+1,&hex);assert!(platform_pads(id,gen).is_none());
        publish_platform_state(id,window,&hex);assert!(platform_pads(id,gen).is_some());
        publish_focus(id,window,false);assert!(platform_pads(id,gen).is_none());
    }
    #[test]
    fn pause_and_transient_empty_never_publish_false_unplug() {
        let start = Instant::now();
        let mut filter = PadPresenceFilter::default();
        assert_eq!(filter.observe(Some(active()), start), Some(active()));
        assert!(filter.observe(None, start + Duration::from_millis(10)).is_none());
        let neutral = neutralized(active());
        assert_eq!(filter.observe(Some(EMPTY), start + Duration::from_secs(10)), Some(neutral));
        assert_eq!(filter.observe(Some(EMPTY), start + Duration::from_millis(10299)), Some(neutral));
        assert_eq!(filter.observe(Some(active()), start + Duration::from_millis(10300)), Some(active()));
        // A real unplug remains absent for a full confirmed interval.
        assert_eq!(filter.observe(Some(EMPTY), start + Duration::from_secs(11)), Some(neutral));
        assert_eq!(filter.observe(Some(EMPTY), start + Duration::from_millis(11300)), Some(EMPTY));
    }

    #[test]
    fn focus_gaps_reset_absence_timer_and_keep_other_pad_live() {
        let now = Instant::now();
        let mut filter = PadPresenceFilter::default();
        let mut original = active();
        original[3] = Some(PadState { buttons: 0x2000, ..Default::default() });
        let mut partial = original;
        partial[3] = None;
        let mut expected = partial;
        expected[3] = Some(PadState::default());
        assert_eq!(filter.observe(Some(original), now), Some(original));
        assert_eq!(filter.observe(Some(partial), now + Duration::from_millis(10)), Some(expected));
        assert!(filter.observe(None, now + Duration::from_millis(310)).is_none());
        assert_eq!(filter.observe(Some(partial), now + Duration::from_secs(3)), Some(expected));
        assert_eq!(filter.observe(Some(partial), now + Duration::from_millis(3299)), Some(expected));
        assert_eq!(filter.observe(Some(partial), now + Duration::from_millis(3300)), Some(partial));
        assert_eq!(filter.observe(Some(original), now + Duration::from_millis(3301)), Some(original));
    }

    #[test]
    fn two_pads_removal_timers_are_independent() {
        let now = Instant::now();
        let mut filter = PadPresenceFilter::default();
        let first = Some(PadState { buttons: 0x1000, ..Default::default() });
        let second = Some(PadState { buttons: 0x2000, ..Default::default() });
        let both = [first, second, None, None];
        let neutral = Some(PadState::default());
        assert_eq!(filter.observe(Some(both), now), Some(both));
        assert_eq!(filter.observe(Some([first,None,None,None]), now+Duration::from_millis(10)),Some([first,neutral,None,None]));
        assert_eq!(filter.observe(Some([None,None,None,None]), now+Duration::from_millis(100)),Some([neutral,neutral,None,None]));
        assert_eq!(filter.observe(Some(EMPTY), now+Duration::from_millis(310)),Some([neutral,None,None,None]));
        assert_eq!(filter.observe(Some([first,None,None,None]), now+Duration::from_millis(320)),Some([first,None,None,None]));
        assert_eq!(filter.observe(Some(both), now+Duration::from_millis(321)),Some(both));
    }

    #[test]
    fn codec_strict_roundtrip() {
        let f = Frame {
            seq: 1,
            pads: active(),
            reset: false,
        };
        let bytes = f.encode();
        assert_eq!(bytes.len(), 58);
        assert_eq!(Frame::decode(&bytes), Some(f));
        for len in 0..bytes.len() {
            assert_eq!(Frame::decode(&bytes[..len]), None);
        }
        for (i, v) in [(0, 2), (9, 0x80), (11, 0x08), (22, 1)] {
            let mut bad = bytes.clone();
            bad[i] = v;
            assert_eq!(Frame::decode(&bad), None);
        }
        assert_eq!(
            Frame::decode(
                &Frame {
                    seq: 0,
                    pads: EMPTY,
                    reset: true,
                }
                .encode()
            ),
            None
        );
    }
    #[test]
    fn activation_focus_unplug_keepalive_and_route_reset() {
        let t = Instant::now();
        let mut c = Controller::default();
        assert!(c.poll(false, active(), t).is_none());
        assert_eq!(
            Frame::decode(&c.poll(true, active(), t).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
        let sent = Frame::decode(&c.poll(true, active(), t).unwrap()).unwrap();
        assert_eq!(sent.pads, active());
        assert!(!sent.reset);
        assert!(c
            .poll(true, active(), t + Duration::from_millis(99))
            .is_none());
        assert!(c.poll(true, active(), t + KEEPALIVE).is_some());
        let unplug = Frame::decode(&c.poll(true, EMPTY, t + KEEPALIVE).unwrap()).unwrap();
        assert_eq!(unplug.pads, EMPTY);
        assert!(!unplug.reset);
        assert!(c.poll(true, active(), t + KEEPALIVE).is_some());
        assert_eq!(
            Frame::decode(&c.poll(false, active(), t + KEEPALIVE).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
        assert!(c.poll(false, active(), t + KEEPALIVE).is_none());
        assert_eq!(
            Frame::decode(&c.poll(true, active(), t + KEEPALIVE).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
        assert_eq!(
            Frame::decode(&c.reset(t + KEEPALIVE).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
    }
    #[test]
    fn focus_pause_preserves_virtual_slots_and_sends_fresh_empty_snapshot_on_reactivation() {
        let t = Instant::now();
        let mut c = Controller::default();
        let first = Frame::decode(&c.poll(true, active(), t).unwrap()).unwrap();
        assert!(first.reset);
        assert_eq!(
            Frame::decode(&c.poll(true, active(), t).unwrap())
                .unwrap()
                .pads,
            active()
        );
        let pause = Frame::decode(&c.poll(false, active(), t).unwrap()).unwrap();
        assert!(pause.reset);
        assert_eq!(
            neutralized(active()),
            [
                Some(PadState::default()),
                None,
                None,
                Some(PadState::default())
            ]
        );
        // Physical device was removed during focus pause; send a real empty snapshot,
        // not just a rearm reset, so stale virtual devices detach.
        assert!(
            Frame::decode(&c.poll(true, EMPTY, t).unwrap())
                .unwrap()
                .reset
        );
        let absent = Frame::decode(&c.poll(true, EMPTY, t).unwrap()).unwrap();
        assert!(!absent.reset);
        assert_eq!(absent.pads, EMPTY);
    }
    #[test]
    fn focus_generation_requires_reset_even_between_samples() {
        let t = Instant::now();
        let mut c = Controller::default();
        assert_eq!(
            Frame::decode(&c.poll_focus(Some(1), active(), t).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
        assert_eq!(
            Frame::decode(&c.poll_focus(Some(1), active(), t).unwrap())
                .unwrap()
                .pads,
            active()
        );
        // Native never sampled focus=false, but the UI lease generation changed.
        assert_eq!(
            Frame::decode(&c.poll_focus(Some(3), active(), t).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
        assert_eq!(
            Frame::decode(&c.poll_focus(Some(3), active(), t).unwrap())
                .unwrap()
                .pads,
            EMPTY
        );
        assert_eq!(
            Frame::decode(&c.poll_focus(Some(3), active(), t).unwrap())
                .unwrap()
                .pads,
            active()
        );
    }
    #[cfg(windows)]
    #[test]
    fn owner_generation_and_stale_window_clear() {
        publish_focus(1001, 11, true);
        let first = focus_generation(1001).unwrap();
        publish_focus(1001, 11, true);
        assert_eq!(focus_generation(1001), Some(first));
        publish_focus(1001, 12, true);
        let second = focus_generation(1001).unwrap();
        assert_ne!(first, second);
        publish_focus(1001, 11, false);
        assert_eq!(focus_generation(1001), Some(second));
        publish_focus(1001, 12, false);
        assert!(focus_generation(1001).is_none());
    }
    #[test]
    fn replay_timeout_and_explicit_rearm() {
        let t = Instant::now();
        let mut g = Gate::default();
        assert_eq!(
            g.accept(
                Frame {
                    seq: 1,
                    pads: active(),
                    reset: false,
                },
                t
            ),
            None
        );
        assert_eq!(
            g.accept(
                Frame {
                    seq: 2,
                    pads: EMPTY,
                    reset: true,
                },
                t
            ),
            Some(EMPTY)
        );
        assert_eq!(
            g.accept(
                Frame {
                    seq: 3,
                    pads: active(),
                    reset: false,
                },
                t
            ),
            Some(active())
        );
        assert_eq!(
            g.accept(
                Frame {
                    seq: 2,
                    pads: EMPTY,
                    reset: true,
                },
                t
            ),
            None
        );
        assert!(!g.expire(t + LEASE - Duration::from_millis(1)));
        assert!(g.expire(t + LEASE));
        assert_eq!(g.state, EMPTY);
        assert_eq!(
            g.accept(
                Frame {
                    seq: 4,
                    pads: active(),
                    reset: false,
                },
                t + LEASE
            ),
            None
        );
        assert_eq!(
            g.accept(
                Frame {
                    seq: 5,
                    pads: EMPTY,
                    reset: true,
                },
                t + LEASE
            ),
            Some(EMPTY)
        );
        assert_eq!(
            g.accept(
                Frame {
                    seq: 6,
                    pads: active(),
                    reset: false,
                },
                t + LEASE
            ),
            Some(active())
        );
    }
}
