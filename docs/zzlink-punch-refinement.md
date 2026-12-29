
# ZZLink cold-start punch refinement — 2026-12-29

## Scope and design

This increment preserves existing TCP, UDP/KCP, IPv6, WebRTC, WSS, relay
fallback and session migration. It changes neither wire format nor TLS,
identity, admission, default server, existing timeout settings or installer
behavior. No new dependency, arbitrary port guessing, external STUN endpoints
or service deployment.

1. **Signed ICE dual-ended persistence**. In the pinned webrtc-rs code the
   controlling agent previously used seven binding requests and 200 ms
   checks, while the answerer used 74. Its candidate pairs could be retired
   long before the signed 10-second negotiation deadline. For a signed,
   namespaced ZZDesk session both roles use a plan tied to the negotiated
   timeout: 150 ms cadence for up to 10 seconds, 200 ms for longer attempts,
   count ceil(window/interval)+2 capped at the previous answerer limit of 74.
   Normal 10-second signed negotiation uses 69. The absolute caller deadline
   and mixed-route grace still govern. Legacy non-namespaced offer/answer
   behavior is unchanged. Long configured waits do not guarantee each pair
   is probed for the full duration because of the existing cap. There is no
   claim of fixing every NAT type or a transfer-throughput increase.
2. **ZZLink native UDP phase dispersion** (existing opt-in switch and
   existing ticket-proven connected socket only). Preserve the initial
   30/60/150 ms staged mean intervals, jitter within ±20% early and ±40%
   late using the per-attempt fresh random nonce and a SplitMix64 finalizer
   for scheduling only. A received peer challenge may bring forward just
   one pending local check to 15 ms, only if it would otherwise be later.
   Hard maximum 35 outbound probes, 128 echoes and the original three-second
   deadline. Same packet tags, same verified destination, same KCP and
   subsequent application authentication. No guessed ports or addresses.
3. The previous owner-handshake fix is included in the working tree:
   after the encrypted bridge has negotiated, transient signaling listener
   readiness is no longer an extra authorization gate. All owner, policy,
   cryptographic and identity checks remain required. Actual cutover and
   receipt of route confirmation remains the only source of the UI route
   update; a failed attempt keeps the working relay. No additional login.

## Evidence

- Pinned webrtc-rs virtual router, actual ICE/DTLS/SCTP and data payload, no
  external network or real user device: three repeat baseline checks with
  3500 ms initial complete packet blackout never established before the
  fixture's nine-second ceiling; updated both sides exchanged the exact
  payload at 3596, 3595 and 3636 ms. New controller with legacy answerer
  succeeded at 3606/3620 ms. No initial loss: signed path 169/175/162 ms
  (after SDP exchange); no proof of complete remote desktop first-frame time.
  2500 ms blackout + deterministic 10% subsequent packet loss: 3737 ms.
  4500 ms blackout + deterministic 20% loss timed out; prolonged complete
  block also timed out. This is an intentionally isolated impairment
  fixture, not a carrier NAT/Internet success-rate benchmark.
- Constructed 150 ms periodic service-window model deliberately phase-locks
  old cadence: 0/512 old vs 489/512 updated schedules enter the window,
  with 512 different traces. This measures a synthetic timing property,
  not actual UDP direct rate. Actual localhost same-socket KCP exchange,
  malformed packets, queued foreign SYN and legacy probes passed.
- Shared transport tests: 5 passed, 0 failed.
- Full Windows Rust features flutter,hwcodec,vram, isolated profile,
  sequential: 425 passed, 0 failed, 7 ignored. An initial parallel run
  failed a saved-password fixture (passed sequentially without changing
  login code); a transient high-loss assertion was replaced with an
  expressly documented stress result rather than treating timeout as
  success.
- Separately ran three ignored real local signed RTC/TLS test fixtures:
  authenticated handover candidate, ordinary signed RTC data, old target
  negotiated 10-second limit all passed. The test server and certificates
  were isolated; 101 was not changed.

## Real deployment acceptance

Compare exact same package/DLL SHA on both home and company machines, preserve
configured device IDs/pins and settings. Keep original installer workflow;
locked old DLL can remain even if old installer reports success, so verify
both installed hashes. Record cold first connection, later relay-to-direct
cutover, confirmed UI route, abort/rollback/liveness and first-frame P50/P95.
Use actual WAN Wi-Fi/hotspot sessions and report sample counts. Neither a
synthetic local test nor passing code review proves the new WAN rate.
No proprietary competitor implementation or exclusivity claim.

References: RFC 8445 https://www.rfc-editor.org/rfc/rfc8445.html ; pinned
webrtc-rs e4e17990 agent_config.rs, agent_internal.rs, setting_engine.
