# ZZLink sustained background ICE probing (1.0.2)

## Scope
Only an already authorized encrypted relay owner with ZZLink migration enabled
is eligible. Normal initial TCP/UDP/IPv6/WebRTC/WSS routes, timeout settings,
safety checks, transport selection and relay fallback are unchanged.

## Strategy
- Existing 10-second background candidate attempts and bounded retry backoff
  remain the default. Only consecutive deadlines after signed SDP, completed
  local gathering, sent and received candidates, and at least three seconds
  of bilateral exchange qualify for escalation.
- After two qualifying deadlines, request a single signed 25-second background
  negotiation. Both updated endpoints select role-specific 275/290 ms pacing
  and at most 96 checks per pair, instead of stopping at about 14.8 seconds
  (74 checks at 200 ms). This does not add guessed endpoints or use TURN.
- Reset the streak on other errors or after an extended attempt; restore
  ordinary probes. Existing retries and cancellation follow owner policy.
  Explicit unsupported handover remains terminal. No post-admission retry
  or unauthenticated upgrade is introduced.
- Only a verified direct ICE pair, DTLS and original application identity
  handshake may enter existing authenticated owner admission/cutover.
- Normal 25-second direct requests do not select the sustained profile.
  Old peers may negotiate the duration but retain the previous check
  cadence; update both endpoints for the full benefit. Existing server
  understands signed durations; no server protocol or deployment change.

## Verification
Evaluate actual ICE/DTLS/SCTP payload delivery using the isolated virtual router
with 18-second blackout, deterministic 10% loss, easy path, permanent block,
and mixed endpoint profiles. Verify the retry schedule and cancellation through
native tests and the signed 25-second handover on isolated TLS rendezvous.
This does not establish a public-network success rate or overcome every NAT.
