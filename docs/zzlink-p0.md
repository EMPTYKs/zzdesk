# ZZLink P0 incremental implementation

## Phase 1 (experimental, opt-in)
Native desktop/mobile controllers share the new mixed-mode scheduler. It reuses
existing verified TCP, UDP/KCP, IPv6 and signed WebRTC legs. No new wire formats,
ports, dependencies, certificate policy, device IDs, or server config. Old
scheduler and sole-WebRTC settings remain unchanged. Forced relay, proxies and
other pre-existing eligibility restrictions take precedence.
Enable ZZLink (Experimental) next to the existing WebRTC switch (only mixed native modes) to opt in; disable to restore
the exact previous path. The option is off unless explicitly enabled.

A relay winning before a signed RTC invitation formerly canceled the RTC leg
immediately. The experiment gives the same in-flight leg its configured grace
from relay readiness, even before invitation, capped at 10 s and the original
12 s mixed absolute deadline. A native direct winner is immediate; unsupported
RTC or definitive failure releases the relay immediately. This can delay first
frame vs the old early-relay case by the configured grace. No cold NAT success
claim: a real ICE connectivity failure may still require relay. This is only
pre-session arbitration, not live transport migration.

## Further P0 work (not yet shipped)
- Measure cold/warm success, first frame (p50/p95), input continuity, relay bytes
  and actual ICE candidate pairs, using both versions across real NAT networks.
- Develop bounded independent path discovery, coordinated socket reuse and
  retry pacing, with authenticated negotiation and no arbitrary port scanning.
- Negotiate optional session migration capability through existing authenticated
  control stream. Bind new transport to the same peer, session and epoch;
  make-before-break with acknowledgements and replay protection, ordered input,
  file continuity, explicit rollback, no duplicate input. Do not substitute a
  second normal remote login for a live upgrade. Leave relay until the new path
  is confirmed. Disable migration for incompatible clients and restricted policy.
- Test network change, liveness and loss; keep active working session when a
  candidate fails. Only change display status after actual path adoption.

## References
- Tailscale connection types: https://tailscale.com/docs/reference/connection-types
- libp2p DCUtR: https://github.com/libp2p/specs/blob/master/relay/DCUtR.md
- ICE: https://www.rfc-editor.org/rfc/rfc8445.html
- Tailscale source is BSD-3-Clause; rust-libp2p source is MIT. This phase
  implements original scheduler code; no outside source copied or dependency
  imported. Any later code reuse must preserve notices and verify compatibility.

## Phase 1 verification
Windows native Rust test build completed: 8 ZZLink tests pass, including 100
paired simulated schedules through old/new schedulers and a real local TCP
stream read. In the constructed late-invitation fixture, the new scheduler
chose the direct candidate in 50/50 cases that the original scheduler canceled;
25 fast native-direct fixtures had identical time and winner, and 25 failed
RTC fixtures returned the original relay within the configured grace. These
counts reflect intentionally selected virtual-time inputs, not an observed
Internet success rate. Existing RTC arbitration (13), signed signaling (10),
and UDP proof (4) regressions all pass. Targeted Flutter static analysis found
no errors; old warnings remain. No device installation or production deployment.

## Migration architecture notes
The existing controller io_loop and server Connection each own one Stream;
the latter also owns access control, connected state, permissions, clipboard
and input lifecycle. Replacing that Stream by starting another normal login
would duplicate session state and is not safe. A later phase needs:
1. Capability exchange only after authenticated login, disabled by default.
2. Per-session authenticated upgrade invitation, unique attempt/epoch, bounded
   lifetime, validated addresses and connection identity; reserve the candidate
   before issuing any application commands.
3. Coordinate simultaneous probes through the already-authenticated relay or
   signed rendezvous. Separate the discovery and migration state machines.
4. Acknowledged cutover barrier for both directions; exactly-once input
   semantics, no repeated auth prompt and no key/nonce reuse. A failed probe
   must not change remote desktop permissions or reinitialize video capture.
5. Retain the previous path through cutover confirmation, then release it;
   use verified liveness to trigger migration back or recover within bounded
   policy. Log the actual selected path, not merely a capability flag.
6. Integration fixtures for adversarial/replayed invitations, old peers,
   forced relay, proxy, changed network, packet-loss and migration failure.
   Real cross-network tests and comparative first-frame metrics are required
   before any default-on or live server roll-out.
## Phase 2 results: independent probe adapter and isolated migration lab
The same experimental ZZLink option also enables a verified-socket native
UDP probe when the UDP/IPv6 option is enabled. It preserves the original
RDP?/RDP! messages and KCP/security handshake, but retains queued genuine peer
probes, ignores malformed traffic, paces initial requests and accepts only a
KCP SYN at the listener. Original UDP implementation remains default/off. The
socket source/peer, rendezvous ticket and original three-second deadline are
unchanged. No new port or server-side deployment is needed for this adapter.

14 ZZLink tests passed on Windows including actual same-socket KCP data
roundtrip, queued peer probe, malformed datagrams, signed probe exchange,
forgery/session mismatch and deadline. The separately signed candidate
discovery lab is compiled only for tests: it bounds authorized peer endpoints,
uses existing Ed25519 identities, rejects unknown IPs, does not scan ports,
and retains the proven UDP socket. No production signal is sent using this
new lab protocol. It still requires capability negotiation and server-side
candidate coordination before use on a real network.

The migration ledger lab passed 3 tests with a real pair of local TCP streams
and synthetic modifier/drag/file actions, a cutover barrier, duplicate
suppression, failure fallback, and exact file digest. This proves the local
adapter mechanics, not live remote desktop migration. A session has one
concrete encrypted Stream and one server Connection today; correct integration
must attach the second authenticated transport to that existing connection,
not open a normal login, keep per-direction ordering and keys isolated, and
preserve existing authorization metadata. No switch or connection label claims
a live relay-to-direct upgrade until that integration is complete.

Acceptance gates for future live path migration:
- Active actual remote modifier/drag and file transfer across both success
  and failure, no duplicate actions/stuck keys, same session and permissions,
  exact resulting file hash, and measured frame gap.
- Separate initially direct, relay-first upgraded, relay-only, and failed
  sessions in interleaved old/candidate A/B runs; wait for idle NAT before
  cold trials. Fast reconnects are not cold trials.
- Both peers support the negotiated extension and remain within policy;
  fallback is bounded and authenticated. Do not publish or enable by default
  without real multi-network and platform acceptance.