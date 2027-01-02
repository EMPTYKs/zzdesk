//! Windows XInput capture and optional ViGEmBus-backed virtual controllers.
//! Uses Microsoft XInput and the MIT-licensed vigem-client crate (no bundled driver/DLL).
use crate::gamepad::PadState;
use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use vigem_client::{Client, TargetId, XButtons, XGamepad, XRequestNotification, Xbox360Wired};
use winapi::{
    shared::{ntdef::HANDLE, winerror::ERROR_FILE_NOT_FOUND},
    um::{
        errhandlingapi::GetLastError,
        handleapi::CloseHandle,
        processthreadsapi::GetCurrentProcessId,
        synchapi::{CreateMutexW, OpenMutexW},
        winnt::SYNCHRONIZE,
        winuser::{GetForegroundWindow, GetWindowThreadProcessId},
        xinput::{XInputGetState, XInputSetState, XINPUT_STATE, XINPUT_VIBRATION},
    },
};

const SLOTS: usize = 4;
const BUTTONS: u16 = 0xf3ff; // Documented XInput buttons; no reserved/Guide bits.
static OWN_VIRTUAL_PADS: AtomicUsize = AtomicUsize::new(0);
const MAX_RUMBLE: Duration = Duration::from_millis(250);
const CAPTURE_LEASE: Duration = Duration::from_millis(100);

// A lifetime marker, not a lock. Presence (including AccessDenied) prevents capture
// of ZZDesk's virtual Xbox devices across the service/UI process boundary.
#[cfg(not(test))]
const TARGET_MARKER: &str = r"Global\ZZDesk.Gamepad.VirtualTargets.P0.v1";
#[cfg(test)]
const TARGET_MARKER: &str = r"Global\ZZDesk.Gamepad.VirtualTargets.P0.test.v1";

fn marker_name() -> Vec<u16> {
    TARGET_MARKER
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}
struct TargetMarker(HANDLE);
impl TargetMarker {
    fn new() -> Result<Self, String> {
        let name = marker_name();
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            Err("Cannot establish virtual gamepad isolation".to_owned())
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for TargetMarker {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn own_targets_active() -> bool {
    if OWN_VIRTUAL_PADS.load(Ordering::Acquire) != 0 {
        return true;
    }
    let name = marker_name();
    unsafe {
        let handle = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
        if handle.is_null() {
            GetLastError() != ERROR_FILE_NOT_FOUND
        } else {
            CloseHandle(handle);
            true
        }
    }
}
fn capture_allowed() -> bool {
    foreground_window_belongs_to_process() && !own_targets_active()
}

#[derive(Clone, Copy)]
struct XInputCommand {
    sequence: u64,
    low: u16,
    high: u16,
    expires: Instant,
}
#[derive(Default)]
struct XInputCapture {
    last_poll: Option<Instant>,
    present: [bool; SLOTS],
    desired: [Option<XInputCommand>; SLOTS],
    applied: [Option<u64>; SLOTS],
    sequence: u64,
}
impl XInputCapture {
    fn recent(&self, now: Instant) -> bool {
        self.last_poll.map_or(false, |then| {
            now.saturating_duration_since(then) < CAPTURE_LEASE
        })
    }
    fn stop_slot(&mut self, slot: usize) {
        self.desired[slot] = None;
    }
    fn clear(&mut self) {
        self.desired = [None; SLOTS];
        self.last_poll = None;
        self.present = [false; SLOTS];
    }
    fn pending(&self) -> bool {
        self.desired.iter().any(Option::is_some) || self.applied.iter().any(Option::is_some)
    }
}
static XINPUT_CAPTURE: OnceLock<Mutex<XInputCapture>> = OnceLock::new();
static XINPUT_WATCHDOG: OnceLock<bool> = OnceLock::new();
static XINPUT_WAKE: std::sync::Condvar = std::sync::Condvar::new();
fn xinput_capture() -> &'static Mutex<XInputCapture> {
    XINPUT_CAPTURE.get_or_init(|| Mutex::new(XInputCapture::default()))
}
fn write_xinput_rumble(slot: usize, low: u16, high: u16) -> bool {
    let mut state = XINPUT_VIBRATION {
        wLeftMotorSpeed: low,
        wRightMotorSpeed: high,
    };
    unsafe { XInputSetState(slot as u32, &mut state) == 0 }
}
fn start_xinput_watchdog() -> bool {
    *XINPUT_WATCHDOG.get_or_init(|| {
        thread::Builder::new()
            .name("zzdesk-gamepad-rumble".to_owned())
            .spawn(|| loop {
                let Ok(mut state) = xinput_capture().lock() else {
                    break;
                };
                if !state.pending() {
                    let _wait = XINPUT_WAKE.wait(state);
                    continue;
                }
                let now = Instant::now();
                if !state.recent(now) || !capture_allowed() {
                    state.clear();
                }
                for slot in 0..SLOTS {
                    if !state.present[slot]
                        || state.desired[slot].map_or(false, |cmd| now >= cmd.expires)
                    {
                        state.stop_slot(slot);
                    }
                }
                let desired = state.desired;
                let applied = state.applied;
                drop(state);
                // Only this watchdog thread writes hardware. Neither the session loop nor
                // stop/reset needs to wait for synchronous motor IO. Recheck after each IO.
                for slot in 0..SLOTS {
                    let command = desired[slot];
                    let sequence = command.map(|cmd| cmd.sequence);
                    if sequence == applied[slot] {
                        continue;
                    }
                    if let Some(command) = command {
                        let valid = |state: &XInputCapture| {
                            state.recent(Instant::now())
                                && state.present[slot]
                                && Instant::now() < command.expires
                                && state.desired[slot]
                                    .map_or(false, |cmd| cmd.sequence == command.sequence)
                                && capture_allowed()
                        };
                        let before = xinput_capture()
                            .lock()
                            .map(|state| valid(&state))
                            .unwrap_or(false);
                        let ok = before && write_xinput_rumble(slot, command.low, command.high);
                        let after = xinput_capture()
                            .lock()
                            .map(|state| valid(&state))
                            .unwrap_or(false);
                        if !ok || !after {
                            let _ = write_xinput_rumble(slot, 0, 0);
                        }
                        if let Ok(mut state) = xinput_capture().lock() {
                            state.applied[slot] = if ok && after { sequence } else { None };
                            if !ok
                                && state.desired[slot]
                                    .map_or(false, |cmd| cmd.sequence == command.sequence)
                            {
                                state.stop_slot(slot);
                            }
                        }
                    } else {
                        let _ = write_xinput_rumble(slot, 0, 0);
                        if let Ok(mut state) = xinput_capture().lock() {
                            state.applied[slot] = None;
                        }
                    }
                }
                let Ok(state) = xinput_capture().lock() else {
                    break;
                };
                let _wait = XINPUT_WAKE.wait_timeout(state, Duration::from_millis(10));
            })
            .is_ok()
    })
}
fn xinput_stop_all() {
    if let Some(capture) = XINPUT_CAPTURE.get() {
        if let Ok(mut state) = capture.lock() {
            state.clear();
            XINPUT_WAKE.notify_one();
        }
    }
}
fn xinput_set_rumble(slot: usize, low: u16, high: u16, duration_ms: u16) -> bool {
    if slot >= SLOTS {
        return false;
    }
    let Ok(mut state) = xinput_capture().lock() else {
        return false;
    };
    if low == 0 && high == 0 || duration_ms == 0 {
        state.stop_slot(slot);
        XINPUT_WAKE.notify_one();
        return true;
    }
    let now = Instant::now();
    if !capture_allowed() || !state.recent(now) || !state.present[slot] || !start_xinput_watchdog()
    {
        state.clear();
        XINPUT_WAKE.notify_one();
        return false;
    }
    state.sequence = state.sequence.wrapping_add(1);
    state.desired[slot] = Some(XInputCommand {
        sequence: state.sequence,
        low,
        high,
        expires: now + Duration::from_millis(u64::from(duration_ms)).min(MAX_RUMBLE),
    });
    XINPUT_WAKE.notify_one();
    true
}

/// The caller must separately restrict this to the selected remote session window.
/// This is only an extra fail-closed native test against foreground background leakage.
pub(crate) fn foreground_window_belongs_to_process() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid) != 0 && pid == GetCurrentProcessId()
    }
}

fn read_xinput_pads() -> [Option<PadState>; SLOTS] {
    if !capture_allowed() {
        xinput_stop_all();
        return [None; SLOTS];
    }
    let pads = std::array::from_fn(|i| {
        let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
        if unsafe { XInputGetState(i as u32, &mut state) } != 0 {
            return None;
        }
        let p = state.Gamepad;
        Some(PadState {
            buttons: p.wButtons & BUTTONS,
            lt: p.bLeftTrigger,
            rt: p.bRightTrigger,
            lx: p.sThumbLX,
            ly: p.sThumbLY,
            rx: p.sThumbRX,
            ry: p.sThumbRY,
        })
    });
    // Host target/focus state can change concurrently with XInput reads.
    if !capture_allowed() {
        xinput_stop_all();
        return [None; SLOTS];
    }
    let Ok(mut capture) = xinput_capture().lock() else {
        return [None; SLOTS];
    };
    capture.last_poll = Some(Instant::now());
    for (i, pad) in pads.iter().enumerate() {
        if pad.is_none() {
            capture.stop_slot(i);
        }
        capture.present[i] = pad.is_some();
    }
    XINPUT_WAKE.notify_one();
    pads
}

// Log only changes in availability; never log actual controls or identities.
static CAPTURE_STATE: AtomicUsize = AtomicUsize::new(0);
fn observed_sample(sample: Option<[Option<PadState>; SLOTS]>) -> Option<[Option<PadState>; SLOTS]> {
    let (code, label) = match sample {
        None => (1, "pending"),
        Some(pads) if pads.iter().all(Option::is_none) => (2, "fresh empty"),
        Some(_) => (3, "fresh present"),
    };
    if CAPTURE_STATE.swap(code, Ordering::AcqRel) != code {
        hbb_common::log::info!("Gamepad capture sample: {}", label);
    }
    sample
}

// None means no fresh authorized sample. Some(EMPTY) means the backend
// actually observed disconnected devices; callers must distinguish these.
pub(crate) fn read_pads() -> Option<[Option<PadState>; SLOTS]> {
    if !capture_allowed() {
        stop_all_rumble();
        return observed_sample(None);
    }
    #[cfg(feature = "gamepad-sdl3-experimental")]
    if let Some(sample) = sdl_capture::read() {
        return observed_sample(sample);
    }
    let pads = read_xinput_pads();
    observed_sample(capture_allowed().then_some(pads))
}
/// Duration is bounded independently of the session's async loop. A nonzero
/// effect is accepted only for a pad seen in the current foreground lease.
pub(crate) fn set_rumble(slot: usize, low: u16, high: u16, duration_ms: u16) -> bool {
    #[cfg(feature = "gamepad-sdl3-experimental")]
    if let Some(result) = sdl_capture::rumble(slot, low, high, duration_ms) {
        return result;
    }
    xinput_set_rumble(slot, low, high, duration_ms)
}
// A confirmed physical disconnect is not a focus/authorization loss. Stop
// motors without discarding the active capture lease or reopening SDL.
pub(crate) fn mute_rumble_for_hotplug() {
    #[cfg(feature = "gamepad-sdl3-experimental")]
    sdl_capture::mute();
    if let Some(capture) = XINPUT_CAPTURE.get() {
        if let Ok(mut state) = capture.lock() {
            state.desired = [None; SLOTS];
            XINPUT_WAKE.notify_one();
        }
    }
}
pub(crate) fn stop_all_rumble() {
    #[cfg(feature = "gamepad-sdl3-experimental")]
    sdl_capture::stop();
    xinput_stop_all();
}
/// Protocol support; an individual target can still lack notification support.
pub(crate) fn rumble_supported() -> bool {
    true
}

fn report(p: PadState) -> XGamepad {
    XGamepad {
        buttons: XButtons::from(p.buttons & BUTTONS),
        left_trigger: p.lt,
        right_trigger: p.rt,
        thumb_lx: p.lx,
        thumb_ly: p.ly,
        thumb_rx: p.rx,
        thumb_ry: p.ry,
    }
}

// Four targets aggregate across all sessions in this host process. Keep the permit
// alive until the device connection is actually closed, even when plugging fails.
struct Permit {
    _marker: TargetMarker,
}
impl Permit {
    fn acquire() -> Result<Self, String> {
        let mut count = OWN_VIRTUAL_PADS.load(Ordering::Acquire);
        loop {
            if count >= SLOTS {
                return Err("No virtual gamepad slot available".to_owned());
            }
            match OWN_VIRTUAL_PADS.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return match TargetMarker::new() {
                        Ok(marker) => Ok(Self { _marker: marker }),
                        Err(error) => {
                            OWN_VIRTUAL_PADS.fetch_sub(1, Ordering::AcqRel);
                            Err(error)
                        }
                    }
                }
                Err(actual) => count = actual,
            }
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        OWN_VIRTUAL_PADS.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Slot {
    // Each slot owns a separate driver handle, not an Arc shared with other targets.
    // Closing it is a second line of cleanup if explicit unplug encounters an error.
    target: Xbox360Wired<Client>,
    notification: Option<Pin<Box<XRequestNotification>>>,
    motors: (u16, u16),
    _permit: Permit,
}
impl Slot {
    fn open() -> Result<Self, String> {
        let permit = Permit::acquire()?;
        let client = Client::connect().map_err(|e| format!("ViGEmBus is unavailable: {e}"))?;
        let target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
        let mut slot = Self {
            target,
            notification: None,
            motors: (0, 0),
            _permit: permit,
        };
        slot.target
            .plugin()
            .map_err(|e| format!("Cannot create virtual Xbox controller: {e}"))?;
        slot.target
            .wait_ready()
            .map_err(|e| format!("Virtual controller not ready: {e}"))?;
        slot.target
            .update(&XGamepad::default())
            .map_err(|e| format!("Cannot initialise virtual controller: {e}"))?;
        // Nonblocking notification API: exactly one request at a time, pinned
        // in place until cancelled. Missing notification support doesn't block input.
        if let Ok(request) = slot.target.request_notification() {
            let mut request = Box::pin(request);
            request.as_mut().request();
            slot.notification = Some(request);
        }
        Ok(slot)
    }
    fn poll_rumble(&mut self) -> (u16, u16) {
        if let Some(request) = self.notification.as_mut() {
            match request.as_mut().poll(false) {
                Ok(Some(n)) => {
                    self.motors = (
                        u16::from(n.large_motor) * 257,
                        u16::from(n.small_motor) * 257,
                    );
                    request.as_mut().request();
                }
                Ok(None) => {}
                Err(_) => {
                    self.notification.take();
                    self.motors = (0, 0);
                }
            }
        }
        self.motors
    }
    fn neutral_and_unplug(&mut self) -> Result<(), String> {
        // Cancel OVERLAPPED requests before the target serial can be reused.
        self.notification.take();
        self.motors = (0, 0);
        if !self.target.is_attached() {
            return Ok(());
        }
        let neutral = self.target.update(&XGamepad::default());
        let unplug = self.target.unplug();
        // A successful detach is authoritative: a failed neutral write to
        // a disappearing target must not permanently disable the session.
        // If detach cannot be confirmed, preserve the fail-closed error.
        if neutral.is_err() && unplug.is_ok() {
            hbb_common::log::info!("Gamepad target detached after neutral write failed");
        }
        cleanup_result(neutral, unplug)
            .map_err(|e| format!("Virtual controller cleanup: {e}"))
    }
}
fn cleanup_result<E>(_: Result<(), E>, unplug: Result<(), E>) -> Result<(), E> {
    unplug
}
impl Drop for Slot {
    fn drop(&mut self) {
        let _ = self.neutral_and_unplug();
    }
}

pub(crate) struct HostBackend {
    slots: [Option<Slot>; SLOTS],
}
impl HostBackend {
    /// No installation, no dynamic SDK DLL, no device created until the first authorised report.
    pub(crate) fn open() -> Result<Self, String> {
        let _probe = Client::connect().map_err(|e| format!("ViGEmBus is unavailable: {e}"))?;
        Ok(Self {
            slots: std::array::from_fn(|_| None),
        })
    }
    /// Device creation can block. It sends only neutral state, and the worker
    /// must recheck the session permission and report deadline before calling set.
    pub(crate) fn prepare(&mut self, slot: usize) -> Result<(), String> {
        let Some(current) = self.slots.get_mut(slot) else {
            return Err("Invalid gamepad slot".to_owned());
        };
        if current.is_none() {
            *current = Some(Slot::open()?);
        }
        Ok(())
    }
    /// Synchronous driver IO; call from the host's dedicated bounded worker.
    pub(crate) fn set(&mut self, slot: usize, state: Option<PadState>) -> Result<(), String> {
        let Some(current) = self.slots.get_mut(slot) else {
            return Err("Invalid gamepad slot".to_owned());
        };
        if let Some(state) = state {
            let Some(ready) = current.as_mut() else {
                return Err("Virtual gamepad was not prepared".to_owned());
            };
            let result = ready.target.update(&report(state));
            if let Err(e) = result {
                // Drop the slot, send neutral and attempt unplug before reporting failure.
                current.take();
                return Err(format!("Virtual controller update failed: {e}"));
            }
        } else if let Some(mut previous) = current.take() {
            previous.neutral_and_unplug()?;
        }
        Ok(())
    }
}
impl HostBackend {
    /// Latest motor state from each prepared target (not a growing queue).
    /// Caller is responsible for session authorization and transport rate limiting.
    pub(crate) fn poll_rumble(&mut self) -> [Option<(u16, u16)>; SLOTS] {
        std::array::from_fn(|slot| self.slots[slot].as_mut().map(Slot::poll_rumble))
    }
}
impl Drop for HostBackend {
    fn drop(&mut self) {
        for slot in &mut self.slots {
            slot.take();
        }
    }
}

// SDL's own Windows HIDAPI/joystick mappings support additional physical controllers.
// Keep all SDL handles on a dedicated gamepad-only SDL main thread. No SDL video,
// SDL window, event queue, or raw HID parsing is used. This is a build-time opt-in.
#[cfg(feature = "gamepad-sdl3-experimental")]
mod sdl_capture {
    use super::*;
    use sdl3_sys::{
        gamepad::*, hints::*, init::*, joystick::*, main::SDL_SetMainReady, stdinc::SDL_free,
    };
    use std::{
        ffi::CStr,
        sync::{Arc, Condvar},
    };

    type Pads = [Option<PadState>; SLOTS];
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Status {
        Idle,
        Ready,
        Failed,
    }
    #[derive(Clone, Copy)]
    struct RumbleCommand {
        id: u32,
        low: u16,
        high: u16,
        expires: Instant,
    }
    struct State {
        status: Status,
        seen: Option<Instant>,
        lease_until: Option<Instant>,
        epoch: u64,
        pads: Pads,
        ids: [u32; SLOTS],
        pending: [Option<RumbleCommand>; SLOTS],
    }
    impl Default for State {
        fn default() -> Self {
            Self {
                status: Status::Idle,
                seen: None,
                lease_until: None,
                epoch: 0,
                pads: [None; SLOTS],
                ids: [0; SLOTS],
                pending: [None; SLOTS],
            }
        }
    }
    impl State {
        fn clear(&mut self) {
            if self.lease_until.is_some() {
                self.epoch = self.epoch.wrapping_add(1);
            }
            self.lease_until = None;
            self.seen = None;
            self.pads = [None; SLOTS];
            self.ids = [0; SLOTS];
            self.pending = [None; SLOTS];
        }
        fn live(&self, now: Instant) -> bool {
            self.lease_until.map_or(false, |t| now < t)
        }
        fn recent(&self, now: Instant) -> bool {
            self.seen
                .map_or(false, |t| now.saturating_duration_since(t) < CAPTURE_LEASE)
        }
        fn sample(&self, now: Instant) -> Option<Pads> {
            self.recent(now).then_some(self.pads)
        }
        fn mute(&mut self, now: Instant) {
            self.pending = std::array::from_fn(|i| {
                (self.ids[i] != 0).then_some(RumbleCommand {
                    id: self.ids[i],
                    low: 0,
                    high: 0,
                    expires: now + MAX_RUMBLE,
                })
            });
        }
        fn clear_if_epoch(&mut self, epoch: u64) {
            if self.epoch == epoch { self.clear(); }
        }
    }
    #[derive(Default)]
    struct Shared {
        state: Mutex<State>,
        wake: Condvar,
    }
    static CAPTURE: OnceLock<Option<Arc<Shared>>> = OnceLock::new();
    fn capture() -> Option<&'static Arc<Shared>> {
        CAPTURE
            .get_or_init(|| {
                let shared = Arc::new(Shared::default());
                let worker = shared.clone();
                thread::Builder::new()
                    .name("zzdesk-sdl-gamepad".to_owned())
                    .spawn(move || run(worker))
                    .ok()?;
                Some(shared)
            })
            .as_ref()
    }
    // Outer None means backend failure (allow the original XInput fallback).
    // Inner None means no fresh sample yet, never a device removal.
    // Some(Some(EMPTY)) is a fresh, actual empty SDL enumeration.
    pub(super) fn read() -> Option<Option<Pads>> {
        let shared = capture()?;
        let Ok(mut state) = shared.state.lock() else {
            return Some(None);
        };
        if state.status == Status::Failed {
            return None;
        }
        let now = Instant::now();
        if !state.live(now) {
            state.clear();
        }
        state.lease_until = Some(now + CAPTURE_LEASE);
        let sample = state.sample(now);
        shared.wake.notify_one();
        Some(sample)
    }
    pub(super) fn mute() {
        if let Some(Some(shared)) = CAPTURE.get() {
            if let Ok(mut state) = shared.state.lock() {
                state.mute(Instant::now());
                shared.wake.notify_one();
            }
        }
    }
    pub(super) fn stop() {
        if let Some(Some(shared)) = CAPTURE.get() {
            if let Ok(mut state) = shared.state.lock() {
                state.clear();
                shared.wake.notify_one();
            }
        }
    }
    pub(super) fn rumble(slot: usize, low: u16, high: u16, duration_ms: u16) -> Option<bool> {
        // Do not start the backend because of unsolicited feedback.
        let Some(Some(shared)) = CAPTURE.get() else {
            return Some(false);
        };
        let Ok(mut state) = shared.state.lock() else {
            return Some(false);
        };
        if state.status == Status::Failed {
            return None;
        }
        let now = Instant::now();
        if slot >= SLOTS
            || !state.live(now)
            || !state.recent(now)
            || !capture_allowed()
            || state.ids[slot] == 0
        {
            return Some(false);
        }
        state.pending[slot] = Some(RumbleCommand {
            id: state.ids[slot],
            low,
            high,
            expires: now + Duration::from_millis(u64::from(duration_ms)).min(MAX_RUMBLE),
        });
        shared.wake.notify_one();
        Some(true)
    }

    struct Device {
        id: SDL_JoystickID,
        handle: *mut SDL_Gamepad,
        rumbling: bool,
        until: Option<Instant>,
    }
    impl Device {
        fn stop(&mut self) {
            if self.rumbling {
                unsafe {
                    SDL_RumbleGamepad(self.handle, 0, 0, 0);
                }
            }
            self.rumbling = false;
            self.until = None;
        }
        fn set_rumble(&mut self, command: RumbleCommand, now: Instant) {
            if command.id != self.id.0 {
                return;
            }
            let duration = command
                .expires
                .saturating_duration_since(now)
                .min(MAX_RUMBLE)
                .as_millis() as u32;
            if duration == 0 || (command.low == 0 && command.high == 0) {
                self.stop();
                return;
            }
            self.rumbling =
                unsafe { SDL_RumbleGamepad(self.handle, command.low, command.high, duration) };
            self.until = self
                .rumbling
                .then_some(now + Duration::from_millis(u64::from(duration)));
        }
        fn read(&self) -> Option<PadState> {
            if !unsafe { SDL_GamepadConnected(self.handle) } {
                return None;
            }
            let axis = |axis| unsafe { SDL_GetGamepadAxis(self.handle, axis) };
            let button = |button| unsafe { SDL_GetGamepadButton(self.handle, button) };
            let buttons = [
                (SDL_GAMEPAD_BUTTON_DPAD_UP, 0x0001),
                (SDL_GAMEPAD_BUTTON_DPAD_DOWN, 0x0002),
                (SDL_GAMEPAD_BUTTON_DPAD_LEFT, 0x0004),
                (SDL_GAMEPAD_BUTTON_DPAD_RIGHT, 0x0008),
                (SDL_GAMEPAD_BUTTON_START, 0x0010),
                (SDL_GAMEPAD_BUTTON_BACK, 0x0020),
                (SDL_GAMEPAD_BUTTON_LEFT_STICK, 0x0040),
                (SDL_GAMEPAD_BUTTON_RIGHT_STICK, 0x0080),
                (SDL_GAMEPAD_BUTTON_LEFT_SHOULDER, 0x0100),
                (SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER, 0x0200),
                (SDL_GAMEPAD_BUTTON_SOUTH, 0x1000),
                (SDL_GAMEPAD_BUTTON_EAST, 0x2000),
                (SDL_GAMEPAD_BUTTON_WEST, 0x4000),
                (SDL_GAMEPAD_BUTTON_NORTH, 0x8000),
            ]
            .iter()
            .fold(0u16, |bits, &(key, mask)| {
                bits | if button(key) { mask } else { 0 }
            });
            Some(PadState {
                buttons,
                lt: trigger(axis(SDL_GAMEPAD_AXIS_LEFT_TRIGGER)),
                rt: trigger(axis(SDL_GAMEPAD_AXIS_RIGHT_TRIGGER)),
                lx: axis(SDL_GAMEPAD_AXIS_LEFTX),
                ly: flip_axis(axis(SDL_GAMEPAD_AXIS_LEFTY)),
                rx: axis(SDL_GAMEPAD_AXIS_RIGHTX),
                ry: flip_axis(axis(SDL_GAMEPAD_AXIS_RIGHTY)),
            })
        }
    }
    impl Drop for Device {
        fn drop(&mut self) {
            self.stop();
            unsafe {
                SDL_CloseGamepad(self.handle);
            }
        }
    }
    // SDL signs Y down, XInput signs Y up; preserve zero and both i16 extrema.
    fn flip_axis(value: i16) -> i16 {
        if value == i16::MIN {
            i16::MAX
        } else if value == i16::MAX {
            i16::MIN
        } else {
            -value
        }
    }
    fn trigger(value: i16) -> u8 {
        ((i32::from(value.max(0)) * 255 + 16383) / 32767) as u8
    }
    fn eligible(id: SDL_JoystickID) -> bool {
        if unsafe { SDL_IsJoystickVirtual(id) } {
            return false;
        }
        // Never treat arbitrary raw HID events as axes/buttons. Only SDL's mapped
        // standardized Gamepad API for these known profiles is accepted.
        let kind = unsafe { SDL_GetRealGamepadTypeForID(id) };
        [
            SDL_GAMEPAD_TYPE_STANDARD,
            SDL_GAMEPAD_TYPE_XBOX360,
            SDL_GAMEPAD_TYPE_XBOXONE,
            SDL_GAMEPAD_TYPE_PS4,
            SDL_GAMEPAD_TYPE_PS5,
            SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO,
            SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR,
        ]
        .contains(&kind)
    }
    // A failed enumeration is unknown, not a confirmed absence.
    fn enumerate() -> Option<Vec<SDL_JoystickID>> {
        let mut count = 0;
        let ids = unsafe { SDL_GetGamepads(&mut count) };
        if ids.is_null() {
            return None;
        }
        if !(0..=256).contains(&count) {
            unsafe { SDL_free(ids.cast()); }
            return None;
        }
        let mut result = Vec::new();
        let mut paths = std::collections::HashSet::new();
        // SDL owns this allocation. Bound iteration even if malicious hardware
        // advertises unusually many interfaces. Do not conflate matching VID/PIDs.
        if (0..=256).contains(&count) {
            for &id in unsafe { std::slice::from_raw_parts(ids, count as usize) } {
                if id.0 == 0 || result.contains(&id) || !eligible(id) {
                    continue;
                }
                let path = unsafe { SDL_GetGamepadPathForID(id) };
                if !path.is_null() {
                    let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
                    if !bytes.is_empty() && !paths.insert(bytes.to_vec()) {
                        continue;
                    }
                }
                result.push(id);
            }
        }
        unsafe {
            SDL_free(ids.cast());
        }
        Some(result)
    }
    fn vacant_slot(vacant: [bool; SLOTS], reuse_at: &[Option<Instant>; SLOTS], now: Instant) -> Option<usize> {
        // Wait for the lowest vacant slot rather than jumping the returning
        // controller into a new player number during the short release gap.
        let i = vacant.iter().position(|&empty| empty)?;
        reuse_at[i].map_or(true, |until| now >= until).then_some(i)
    }
    fn refresh(devices: &mut [Option<Device>; SLOTS], reuse_at: &mut [Option<Instant>; SLOTS]) -> bool {
        unsafe {
            SDL_UpdateGamepads();
        }
        let Some(ids) = enumerate() else { return false; };
        let now = Instant::now();
        for (i, slot) in devices.iter_mut().enumerate() {
            if slot.as_ref().map_or(false, |d| {
                !ids.contains(&d.id) || !unsafe { SDL_GamepadConnected(d.handle) }
            }) {
                slot.take();
                reuse_at[i] = Some(now + CAPTURE_LEASE);
            }
        }
        // Leave a vacant sample on disconnect before reusing its numbered slot.
        for id in ids {
            if devices.iter().flatten().any(|d| d.id == id) {
                continue;
            }
            let Some(i) = vacant_slot(std::array::from_fn(|i| devices[i].is_none()), reuse_at, now)
            else {
                break;
            };
            let handle = unsafe { SDL_OpenGamepad(id) };
            if !handle.is_null() {
                devices[i] = Some(Device {
                    id,
                    handle,
                    rumbling: false,
                    until: None,
                });
            }
        }
        true
    }
    struct Sdl;
    impl Sdl {
        fn init() -> Option<Self> {
            unsafe {
                SDL_SetMainReady();
                // SDL's gamepad-only static instance has no SDL video thread, and
                // SDL_SetMainReady marks our dedicated thread as its main thread.
                if !SDL_IsMainThread() {
                    return None;
                }
                if !SDL_SetHintWithPriority(
                    SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS,
                    b"0\0".as_ptr().cast(),
                    SDL_HINT_OVERRIDE,
                ) {
                    return None;
                }
                // Do not switch Bluetooth PlayStation devices to enhanced report
                // mode: SDL documents a power-cycle requirement and DirectInput
                // compatibility regression. BT rumble may be unavailable.
                if !SDL_SetHintWithPriority(
                    SDL_HINT_JOYSTICK_ENHANCED_REPORTS,
                    b"0\0".as_ptr().cast(),
                    SDL_HINT_OVERRIDE,
                ) {
                    return None;
                }
                if !SDL_Init(SDL_INIT_GAMEPAD) {
                    return None;
                }
                SDL_SetGamepadEventsEnabled(false);
                SDL_SetJoystickEventsEnabled(false);
                Some(Self)
            }
        }
    }
    impl Drop for Sdl {
        fn drop(&mut self) {
            unsafe {
                SDL_QuitSubSystem(SDL_INIT_GAMEPAD);
            }
        }
    }
    fn run(shared: Arc<Shared>) {
        let mut sdl: Option<Sdl> = None;
        let mut devices: [Option<Device>; SLOTS] = std::array::from_fn(|_| None);
        let mut epoch = 0;
        let mut reuse_at = [None; SLOTS];
        loop {
            let Ok(mut state) = shared.state.lock() else {
                break;
            };
            if !state.live(Instant::now()) || !capture_allowed() {
                state.clear();
                state.status = Status::Idle;
                drop(state);
                for device in &mut devices {
                    device.take();
                }
                sdl.take();
                let Ok(state) = shared.state.lock() else {
                    break;
                };
                if state.lease_until.is_none() {
                    let _wait = shared.wake.wait(state);
                }
                continue;
            }
            let now = Instant::now();
            let this_epoch = state.epoch;
            let commands = std::mem::take(&mut state.pending);
            drop(state);
            if epoch != this_epoch {
                for device in &mut devices {
                    device.take();
                }
                epoch = this_epoch;
                reuse_at = [None; SLOTS];
            }
            if sdl.is_none() {
                sdl = Sdl::init();
                if sdl.is_none() {
                    if let Ok(mut state) = shared.state.lock() {
                        state.clear();
                        state.status = Status::Failed;
                    }
                    break;
                }
            }
            if !refresh(&mut devices, &mut reuse_at) {
                // USB/Bluetooth enumeration can temporarily fail during a
                // topology change. Invalidate the last sample, never replay
                // held controls, and re-enumerate on the normal worker tick.
                for device in devices.iter_mut().flatten() { device.stop(); }
                let Ok(mut state) = shared.state.lock() else { break; };
                if state.epoch == epoch {
                    state.seen = None;
                    state.pads = [None; SLOTS];
                    state.ids = [0; SLOTS];
                    state.pending = [None; SLOTS];
                }
                let _wait = shared.wake.wait_timeout(state, Duration::from_millis(8));
                continue;
            }
            let now = Instant::now().max(now);
            let Ok(mut state) = shared.state.lock() else {
                break;
            };
            if state.epoch != epoch || !state.live(now) || !capture_allowed() {
                // Never clear a newer foreground request from a stale worker.
                state.clear_if_epoch(epoch);
                drop(state);
                for device in devices.iter_mut().flatten() {
                    device.stop();
                }
                continue;
            }
            drop(state);
            for (i, device) in devices.iter_mut().enumerate() {
                let Some(device) = device else {
                    continue;
                };
                if device.until.map_or(false, |until| now >= until) {
                    device.stop();
                }
                if let Some(command) = commands[i] {
                    device.set_rumble(command, now);
                }
            }
            let pads = std::array::from_fn(|i| devices[i].as_ref().and_then(Device::read));
            let Ok(mut state) = shared.state.lock() else {
                break;
            };
            if state.epoch != epoch || !state.live(Instant::now()) || !capture_allowed() {
                state.clear_if_epoch(epoch);
                drop(state);
                for device in devices.iter_mut().flatten() {
                    device.stop();
                }
                continue;
            }
            state.pads = pads;
            state.ids = std::array::from_fn(|i| {
                if pads[i].is_some() {
                    devices[i].as_ref().map_or(0, |d| d.id.0)
                } else {
                    0
                }
            });
            state.seen = Some(Instant::now());
            state.status = Status::Ready;
            let _wait = shared.wake.wait_timeout(state, Duration::from_millis(8));
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn resume_pending_is_distinct_from_a_confirmed_physical_unplug() {
            let now = Instant::now();
            let mut s = State::default();
            assert!(s.sample(now).is_none());
            s.lease_until = Some(now + CAPTURE_LEASE);
            s.seen = Some(now);
            assert_eq!(s.sample(now), Some([None; SLOTS]));
            s.pads[0] = Some(PadState::default());
            assert!(s.sample(now).unwrap()[0].is_some());
            s.clear();
            assert!(s.sample(now).is_none());
            s.lease_until = Some(now + CAPTURE_LEASE);
            assert!(s.sample(now).is_none());
            s.seen = Some(now);
            assert_eq!(s.sample(now), Some([None; SLOTS]));
        }

        #[test]
        fn stale_sdl_worker_cannot_cancel_new_foreground_epoch() {
            let now = Instant::now();
            let mut state = State::default();
            state.lease_until = Some(now + CAPTURE_LEASE);
            let previous = state.epoch;
            state.clear();
            state.lease_until = Some(now + CAPTURE_LEASE);
            assert_ne!(previous, state.epoch);
            state.clear_if_epoch(previous);
            assert!(state.live(now));
            assert!(state.sample(now).is_none());
            let current = state.epoch;
            state.clear_if_epoch(current);
            assert!(!state.live(now));
        }

        #[test]
        fn hotplug_mute_preserves_capture_lease_and_reenumeration() {
            let now = Instant::now();
            let mut state = State::default();
            state.lease_until = Some(now + CAPTURE_LEASE);
            state.seen = Some(now);
            state.ids[0] = 33;
            state.pending[0] = Some(RumbleCommand {
                id: 33, low: 100, high: 200, expires: now + MAX_RUMBLE,
            });
            let epoch = state.epoch;
            state.mute(now);
            assert!(state.live(now));
            assert_eq!(state.epoch, epoch);
            assert_eq!(state.sample(now), Some([None; SLOTS]));
            let stop = state.pending[0].unwrap();
            assert_eq!((stop.id, stop.low, stop.high), (33, 0, 0));
            state.ids[0] = 42;
            state.pads[0] = Some(PadState::default());
            state.seen = Some(now);
            assert!(state.sample(now).unwrap()[0].is_some());
            state.clear();
            assert!(!state.live(now));
            assert!(state.pending.iter().all(Option::is_none));
        }
        #[test]
        fn reconnect_waits_for_original_vacant_slot_without_displacing_other_players() {
            let now = Instant::now();
            let mut reuse = [None; SLOTS];
            reuse[0] = Some(now + CAPTURE_LEASE);
            assert_eq!(vacant_slot([true, false, true, true], &reuse, now), None);
            assert_eq!(vacant_slot([true, false, true, true], &reuse, now + CAPTURE_LEASE), Some(0));
            assert_eq!(vacant_slot([false, false, true, true], &reuse, now), Some(2));
            assert_eq!(vacant_slot([false; SLOTS], &reuse, now), None);
        }
        #[test]
        fn normalized_sdl_axes_and_triggers() {
            assert_eq!(
                (
                    flip_axis(i16::MIN),
                    flip_axis(-1),
                    flip_axis(0),
                    flip_axis(1),
                    flip_axis(i16::MAX)
                ),
                (i16::MAX, 1, 0, -1, i16::MIN)
            );
            assert_eq!(
                (
                    trigger(i16::MIN),
                    trigger(0),
                    trigger(16384),
                    trigger(i16::MAX)
                ),
                (0, 0, 128, 255)
            );
        }
        #[test]
        fn lease_clear_drops_stale_identity_and_feedback() {
            let mut state = State::default();
            state.lease_until = Some(Instant::now() + CAPTURE_LEASE);
            state.ids[0] = 33;
            state.pending[0] = Some(RumbleCommand {
                id: 33,
                low: 500,
                high: 100,
                expires: Instant::now() + MAX_RUMBLE,
            });
            state.clear();
            assert_eq!(state.epoch, 1);
            assert_eq!(state.ids, [0; SLOTS]);
            assert!(state.pending.iter().all(Option::is_none));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detach_success_recovers_from_neutral_failure_but_uncertain_detach_fails_closed() {
        assert_eq!(cleanup_result::<&str>(Err("neutral"), Ok(())), Ok(()));
        assert_eq!(cleanup_result(Ok(()), Err("detach")), Err("detach"));
        assert_eq!(cleanup_result(Err("neutral"), Err("detach")), Err("detach"));
        assert_eq!(cleanup_result::<&str>(Ok(()), Ok(())), Ok(()));
    }
    #[test]
    fn reports_preserve_axis_extremes_and_mask_reserved_buttons() {
        let r = report(PadState {
            buttons: 0xffff,
            lt: 255,
            rt: 1,
            lx: i16::MIN,
            ly: i16::MAX,
            rx: -3,
            ry: 4,
        });
        assert_eq!(r.buttons.raw, BUTTONS);
        assert_eq!((r.left_trigger, r.right_trigger), (255, 1));
        assert_eq!(
            (r.thumb_lx, r.thumb_ly, r.thumb_rx, r.thumb_ry),
            (i16::MIN, i16::MAX, -3, 4)
        );
    }
    #[test]
    fn unprepared_or_out_of_range_state_cannot_reach_driver() {
        // Construct an empty backend directly rather than probing a system driver.
        let mut backend = HostBackend {
            slots: std::array::from_fn(|_| None),
        };
        assert!(backend.set(0, Some(PadState::default())).is_err());
        assert!(backend.set(SLOTS, Some(PadState::default())).is_err());
        assert!(backend.prepare(SLOTS).is_err());
        assert!(backend.set(0, None).is_ok());
    }

    #[test]
    fn xinput_clear_revokes_pending_motor_commands_without_touching_driver() {
        let now = Instant::now();
        let mut capture = XInputCapture::default();
        capture.last_poll = Some(now);
        capture.present[2] = true;
        capture.desired[2] = Some(XInputCommand {
            sequence: 9,
            low: 60,
            high: 80,
            expires: now + MAX_RUMBLE,
        });
        capture.applied[2] = Some(9);
        assert!(capture.recent(now));
        capture.clear();
        assert!(!capture.recent(now));
        assert!(capture.desired.iter().all(Option::is_none));
        // Applied flag is preserved until watchdog issues the physical zero.
        assert_eq!(capture.applied[2], Some(9));
    }
    #[test]
    fn no_virtual_target_means_no_rumble_report() {
        let mut backend = HostBackend {
            slots: std::array::from_fn(|_| None),
        };
        assert_eq!(backend.poll_rumble(), [None; SLOTS]);
    }
    #[test]
    fn global_permits_are_bounded_and_returned() {
        let permits: Vec<_> = (0..SLOTS).map(|_| Permit::acquire().unwrap()).collect();
        assert!(Permit::acquire().is_err());
        assert!(read_pads().is_none()); // deliberately no XInput/physical interaction
        drop(permits);
        assert!(Permit::acquire().is_ok());
    }
}
