# ZZLink virtual application stream lab

Status: test-only native Rust module. No production route/session switching
is enabled by this lab; no new listener, dependency, shared submodule change,
or production source modification is needed for the fixture.

## What the lab proves

The existing `hbb_common::tcp::FramedStream::from` constructor accepts a
custom bounded Tokio duplex `AsyncRead+AsyncWrite` adapter implementing
`TcpStreamTrait`. A single logical application `Stream::Tcp` is constructed
once on each endpoint and retains its framing codec and independently
negotiated version-1 directional encryption counters throughout the lab.
It does **not** expose a fake direct peer address: the pipe reports
`direct_peer_addr() == None`. For this fixture, fresh logical key material
and both physical keys are independently generated in-process. The real
physical lanes are two encrypted TCP socket pairs, not mock streams.

The bridge transports opaque encrypted application byte fragments underneath
the logical frame layer. Upper callers use the same repository
`Stream::send(&Message)` and `Stream::next()` regardless of route, so
fragmented actual protobuf messages, including key state and clipboard
payloads, are preserved without parsing or replaying application actions in
the bridge. Logical bytes use cumulative sequence acknowledgements, bounded
16-frame/128-KiB sender and receiver windows, 16-KiB duplex pipes, duplicate
suppression, ordered delivery and retransmission of unacknowledged fragments
with their original sequence after route activation. ACK means the entire
ordered chunk has been retained by the local virtual pipe, not disk
persistence or an application-level action confirmation.

Each physical lane retains its own cipher/framing state. A failed encrypted
send drops that lane rather than reusing its uncertain counter; logical
sequence bytes remain available for a separately coordinated fallback. Old
receive lanes stay valid while sends use the newly authorized epoch.
The test fixture authorizes receives on both peers before either starts
sending on the prepared lane. An independently validated controlled-session
permit is mandatory; a wrong, future, unavailable or unprepared lane does
not silently replace a working route. The epoch history is bounded to
eight in this lab; a production implementation must retire old epochs only
after verified drain. Owner drop wakes and shuts the bounded bridge even if
the app read was disabled by backpressure or the active path failed.

## Integration requirements — not supplied by a local loopback test

- Bind the independently negotiated logical key and physical lane
  transcript to the same authenticated, already-authorized application
  session; merge the signed/HMAC experiment in
  `migration_protocol_lab.rs` with the actual bridge. The lab supplies
  already-authorized route permits to exercise the data path. It does not
  negotiate capability, authenticate a real user, or admit remote peers.
- Add a secure controlled-endpoint registry for one-time candidate
  ownership and lifecycle. Do not open a second Connection/login. Both
  peers must confirm capability, identity, session, path, and epoch over the
  existing secure authorized channel. Before enabling, preserve explicit
  forced-relay, proxy, fixed-IP and per-session eligibility restrictions.
- Logical Stream wrapping must be negotiated before application login and
  verified against old-client compatibility; arbitrary conversion of an
  established TCP/WSS/RTC stream is unsafe because framing buffers and
  crypto counters may already be in flight. Its apparent TCP enum is a
  compatibility adapter, not a transport status: report actual route,
  liveness, security, close behavior and KCP/RTC ownership separately. Do not
  turn raw tunnels, file sessions or other modes into logical desktop
  sessions by accident.
- Add bounded transport writer queues, route retirement and heartbeat/
  timeout scheduling suitable for real WAN loss and WSS/RTC/KCP behavior.
  The lab sends bounded fragments inline over real localhost sockets;
  absolute latency scheduling and transport-specific termination need
  integration tests. Combined authenticated dual-lane commit/fallback,
  control teardown, application permissions and device tests remain
  necessary.
- Actual acceptance needs the same application session/login state,
  permission/input lifecycle, file checksums, decoder continuity and video
  first-frame behavior on real devices across NAT and network changes.
  Loopback bytes/message equality do not demonstrate Internet direct rates.

## Test cases

`zzlink::virtual_stream_lab` covers: actual Message framing on relay →
direct → failed direct → relay with withheld acknowledgements and replay
without duplicate application delivery; bounded-window backpressure and
order; rejected wrong/unavailable permits; logical owner cancellation
when active lane is absent; strict envelope bound and cross-session rejection.
The parent integration test executes the module after reviewed release
builds, with a `#[cfg(test)]` hook only.
