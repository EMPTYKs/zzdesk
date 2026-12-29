# Signed RTC path quality and coordinated probe pacing — 2026-12-29

## Scope
Client-side enhancement of signed direct-only WebRTC. Existing initial TCP,
UDP/KCP, IPv6, WSS, TCP relay, legacy WebRTC, application encryption, owner
admission, fallback deadlines and previous persistent pre-admission retry are
left intact. No server wire format, port, external STUN endpoint, dependency,
installer or security-policy change. No speculative port guessing or upload
of peer identity, candidate address or port.

## Implementation
- During signed gathering, reject locally the addresses the existing signed
  signaling validator already rejects (IPv4 APIPA/link-local, IPv6 scope-less
  link-local, loopback, unspecified, multicast, broadcast and IPv4-mapped
  IPv6). Genuine LAN, VPN, CGNAT and global addresses remain candidates. Legacy
  non-namespaced WebRTC preserves its original filter.
- Keep a 64-entry, ten-minute **process-memory-only** preference of IPv4/IPv6
  family and host/server-reflexive/peer-reflexive class, keyed by the signed
  peer public key and pinned rendezvous root. Record only after signed SDP,
  DTLS and typed selected direct candidate validation. It is not an
  authorization grant or an application login proof. Older addresses/ports
  are never saved or contacted. On subsequent attempts only already-ready
  fresh valid candidates (maximum eight per batch) are stably ordered by
  class match. No wait to build a batch, no rewrite to ICE priorities, no
  valid route removed. Without a preference the original immediate
  single-candidate signaling path remains. A process restart clears it.
  Aggregate logs expose preferred class and ranked batch count, not addresses.
- Both roles derive complementary 140–160 ms check cadences from the same
  fresh signed session (previous fixed 150ms). This decorrelates periodic
  loss and preserves same-socket ICE mapping checks. At up to 10s preserve
  the absolute window and cap of 74 per-pair requests; above 10s retain the
  previous 200ms/capped profile unchanged. No extra simultaneous connection
  or route guessing. A prior success is a hint, never a guarantee.

## Evidence
- Shared punch test suite: **8 passed**. Under isolated real ICE/DTLS/SCTP
  data channels, new/new fast 184ms, new/new after 3500ms initial complete
  blackout 3620ms, new/previous 3606ms, previous/new 3595ms; actual application
  data matched. These are timings after SDP exchange in a virtual isolated
  network, not WAN or first-frame measurements.
- Constructed periodic opportunity model (150ms period, 15ms window):
  fixed cadence hits for 15 of 150 start phases; coordinated independent
  trains both hit for 150 of 150. This is a deliberately phase-locked
  scheduling fixture, not a measured real-world NAT success rate.
- Candidate preference tests: 2 passed; preserve all candidate bytes/order
  without preference, score fresh types, isolate peer/root, expiry and cap.
- Windows complete Rust serial isolated run, flutter,hwcodec,vram:
  **429 passed**, 0 failed, 7 ignored. Additionally 3 of those ignored
  strict local TLS signed fixtures passed (handover candidate, ordinary RTC
  data and old peer duration compatibility). Production 101 not changed.
- Prior persistent retry coverage (11th attempt, stop/revoke) is retained.
  Verify on actual WAN with exact same installed DLL versions before making
  any connection-rate claim.

## Regression surface
- libs/hbb_common/src/webrtc.rs: signed local candidate filter, pacing
  configuration and existing selected direct-pair stat extraction (remote
  address API returns the same verified address).
- src/rtc_signaling.rs: bounded already-ready candidate ordering and verified
  class observation; signed validation, peer proofs and wire format unchanged.
- src/rtc_candidate_quality.rs: in-memory coarse preference and tests.
- libs/hbb_common/src/webrtc_punch_tests.rs: bounded schedules, no invalid
  addresses, real isolated new/old transport comparisons.
