# Persistent WebRTC relay upgrade — 2026-12-29

## Runtime behavior
The existing opt-in ZZLink migration requires an authenticated, encrypted, ordinary
relay owner and negotiated support on both endpoints. Direct initial TCP, UDP/KCP,
IPv6 and WebRTC routes remain unchanged. No new server protocol, port, dependency,
timeout setting or installer behavior is introduced.

While the owner is eligible, repeat WebRTC candidate negotiation **before owner
admission**, one fresh signed candidate at a time, until one is authenticated.
Keep the live relay throughout. Retry delays after failures are 2, 5, 10, 20,
30, 60 seconds, then 60 seconds indefinitely, plus per-owner 0–5 seconds of
stagger from the fourth attempt. The existing per-attempt 10-second negotiated
deadline stays unchanged; delays are in addition to actual attempt duration.
The delay and in-flight candidate negotiation are cancelable within approximately
one second of local policy revocation; dropping the owner aborts its task.
An explicitly unsupported authenticated capability, invalid configured WSS route,
absent pinned identity, or explicit proxy ends this owner's attempts.
A generic signed rejection or an ICE timeout is not proof of permanent NAT failure.

Do not automatically repeat a partially admitted/attached candidate: after
authentication the existing single-admission, coordinated prepare/commit/rollback
protocol owns the switch. If that stage fails or a previously committed direct
route later falls back, the current v1 protocol retains the relay and does not
blindly recycle reservations or epochs. Re-upgrade after those events would be a
separate negotiated state-machine change. A peer that did not negotiate the bridge
cannot be upgraded in this session. No claim of guaranteed direct across networks.

## Regression evidence
- Owner control: 6 passed, including attempt 11 succeeding after 10 simulated
  failures and 407 seconds of virtual time, unchanged third-attempt delay,
  cancellation during delay/in-flight negotiation and explicit unsupported stop.
- Full Windows Rust features flutter,hwcodec,vram (isolated serial run):
  427 passed, 0 failed, 7 ignored.
- 3 of the ignored fixtures separately passed against a local strict-TLS server:
  signed RTC handover candidate with actual application payload, ordinary signed
  RTC data, and legacy target negotiation. No production server modified.
- This is not proof of a new real Internet direct-connection rate; verify both
  installed client binaries and confirmed route on home/company WAN.

## Regression surface
- src/zzlink/owner_control.rs: persistent rate-limited pre-admission loop and
  stop conditions; existing host admission, proof and cutover left unchanged.
- src/rtc_signaling.rs: typed explicit unavailability for optional handover
  only, without changing signal messages, TLS or authentication.
- src/client/io_loop.rs: updated scheduling log only.
