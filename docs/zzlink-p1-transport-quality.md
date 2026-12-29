# ZZLink P1 — transport quality and QUIC feasibility

## Scope and rollback

- The existing video QoS controller already estimates per-viewer **queue delay** from TestDelay replies over the session. It is not a packet-loss counter, an independently measured path RTT, or a measurement of WAN capacity. A sufficiently low baseline is learned from fresh replies. Existing bitrate and FPS adaptation, codecs and defaults stay unchanged.
- New **Responsive weak-network mode (Experimental)** is a preference on the **controlled host**. Its key is allow-zzlink-responsive-qos (default empty/false; only Y enables it). It uses the same host Config and setting plumbing as adaptive bitrate, not controller-local preferences. No protocol extension, peer upgrade, new service, port or server deployment is needed.
- Windows/macOS show it next to Adaptive bitrate in General settings. Android controlled mode shows it next to Adaptive bitrate in Security settings. Web/iOS controller-only operation does not present this host feature. Enable adaptive bitrate and a variable bitrate encoder; the additional mode takes effect on the next host video connection. As with the existing ABR configuration, the QoS controller is shared by active viewers. To return to the original algorithm, turn off the preference and end/re-establish the incoming video sessions. Existing user FPS limits/quality selection remain.
- The feature can cut bitrate once per severe congestion episode with a **2-second** minimum cooldown instead of waiting for the full existing 3 seconds. This is only triggered by two fresh same-viewer severe excess-delay replies (>=600 ms and growing by >=100 ms), or a probe still outstanding >=3 seconds with at least two stall ticks. We use the existing reduction factor, floor, encoder capability check and previous-cut evidence gate. A late reply that was already braked does not count as fresh growth; stable high path RTT, isolated jitter, and spikes split across viewers do not qualify. No acceleration before two seconds and no repeat acceleration without a subsequent good sample. The original periodic controller still runs.
- This is deliberately not a new congestion-control protocol. It may trade transient visual detail for lower queueing under heavy congestion, only when enabled. It does not promise to smooth every network, raise user-selected FPS, or improve hardware codecs.

## Host QoS verification

Offline Windows native Rust build, all 34 QoS tests passed (11 new +23 existing). The new tests exercise the real controller's exact methods, 160 paired weak-link model runs (8 scenarios x 20 seeds), clean city-relay and ABR-disabled trace equality (20 paired runs, 5 scenarios x 4 seeds). Tests cover one-second earlier cut, flat/rising RTT discrimination, isolated jitter, independent viewers, unsupported/disabled ABR, bitrate floor, once-per-episode, timeout/late reply, bounded FPS/ratio, and no-ABR behavior.

The below figures are **synthetic FIFO model results**, not observed live networks. Traffic/encoder parameters are deterministic, paired by seed. Average of each seed's p95 queue/frame age; mean delivered FPS:

| Model scenario | Queue p95 ms old → new | Frame age p95 ms old → new | Delivered FPS old → new |
|---|---:|---:|---:|
| home Wi-Fi 30 | 216.8 → 216.8 | 819.0 → 819.0 | 29.05 → 29.05 |
| home Wi-Fi 60 | 217.4 → 217.4 | 826.0 → 826.0 | 58.07 → 58.07 |
| home Wi-Fi fixed-rate 30 | 205.3 → 205.3 | 817.5 → 817.5 | 29.11 → 29.11 |
| office Wi-Fi | 2.4 → 2.4 | 520.5 → 520.5 | 2.00 → 2.00 |
| intercontinental | 5.9 → 5.9 | 10.0 → 10.0 | 30.00 → 30.00 |
| bandwidth halved, CBR | 1585.9 → 1507.0 | 545.5 → 546.0 | 28.39 → 28.46 |
| bandwidth halved, fixed rate | 577.9 → 549.4 | 498.0 → 469.0 | 29.12 → 29.15 |
| mobile bufferbloat | 266.4 → 266.1 | 289.5 → 289.0 | 29.85 → 29.85 |

This suggests about 5% lower model queue p95 in the two halved-capacity cases, a small CBR frame-age regression (~0.5 ms), and little/no change elsewhere. Keep experimental/default-off until same-device A/B WAN testing with motion/office content, packet capture, input latency, and hardware codecs confirms benefit. Never report this as real measured packet loss.

## Bulk data vs control

The existing native transports are encrypted, ordered session Streams. TCP/WSS and current KCP/WebRTC data-channel implementation deliver app frames according to their existing ordering contract; introducing arbitrary write reordering or dropping file/keyboard frames could corrupt the session or break permissions. File transfer jobs usually use separate authenticated sessions; bulk traffic may still compete at the physical uplink. The QoS algorithm does not measure global link capacity. P1 now adds a **host-only, opt-in** pacing path to both the native file-read timer and CM file-block forwarding for a separate authorized file-transfer session, leaving remote desktop/control loops alone:

- Only when this preference was enabled on connection start, host ABR is enabled, and at least one active video viewer has confirmed severe excess queue delay (>=600 ms, two fresh bad replies or two outstanding-probe stall ticks). A healthy reply clears the confirmation; removing the active video display/viewer also releases pacing.
- File pacing is 0–500 ms per payload (roughly one extra 500 ms delay for a full 128 KiB read, proportionally smaller for compressed CM blocks). Native reads use the conservative maximum block size before advancing at most one unit of work. The normal/default/off path has no per-block QoS lock acquisition or added wait. This bounds pacing, is not a measurement of residual bandwidth and not a global aggregate rate cap across multiple file sessions.
- No changed file bytes, chunk order, digest, resume, cancellation protocol, CM consumed-slot ACK, or remote/clipboard data flow. The extra wait is confined to the file connection and may add at most 500 ms before its next application loop receive; it does not await in the remote keyboard/mouse stream or hold the QoS mutex. Upload direction is not changed.
- Three additional tests passed: gating and recovery, same-viewer confirmation/no active display, and actual two independent localhost TCP connections with the measured QoS delay followed by exact 128 KiB byte match, while a control request proceeds. This verifies local isolation and file integrity, not WAN bandwidth or live keyboard latency. Reconnect both the incoming video and file sessions to switch off immediately.

A separate actual high-priority transport stream across a shared connection needs peer capability exchange and same-session authorization. A setting alone is not a priority mechanism.

## Independent localhost QUIC research

The small, separate workspace under examples/zzlink-quic-lab is not linked into the application. It uses the cached Quinn 0.11.9, quinn-proto 0.11.15, quinn-udp 0.5.14 and pinned supporting crates, all already represented in the product's dependency lock. The lab has its own lockfile, never replaces the product Cargo.lock, and reuses the existing target directory. Quinn's API crate advertises Rust 1.74.1, but the cached quinn-proto 0.11.15 requires Rust 1.85. This blocks simply enabling production QUIC on the existing Rust 1.75 toolchain. The lab was built with existing stable Rust 1.101.0, offline.

Run on a modern installed toolchain (e.g. existing stable), from the client root:

    cargo run --offline --locked --manifest-path examples/zzlink-quic-lab/Cargo.toml --target-dir target

Only ephemeral loopback UDP sockets, in-memory generated test certificates and synthetic bytes. Certificate verification is active with explicit trusted ephemeral test certificate. Actual test assertions:
1. A high-priority reliable control stream exchanged data while a low-priority bulk stream was blocked by per-stream flow control, using the same QUIC connection.
2. After reading the bulk stream, all 1,048,576 synthetic bytes were intact.
3. The existing QUIC connection exchanged control after switching to another localhost UDP port (path validation).
4. Wrong trust root failed handshake at both endpoints.

The strengthened lab explicitly waits for the bulk write to remain pending for 20 ms before opening the control stream. A locked offline build and 20/20 repeated runs passed all four assertions. Representative loopback control roundtrip 0.74-0.77 ms and same-connection rebind roundtrip 0.81-1.03 ms from the final run and the last repeat; these are not distributions or WAN measurements.

This is proof of the library-level feasibility of multiplexed reliable streams and port rebinding only. The lab does not demonstrate a production remote desktop connection, P2P across NAT, WAN latency, switching between TCP relay and QUIC, datagram video, peer-ID authentication, or a physical phone or Mac build. No production QUIC switch, status label or new advertised feature.

For a possible future QUIC transport: isolate it behind signed peer capability negotiation with a single existing authenticated device/session identity. Require trusted cert/key binding, no 0-RTT input/file replay, bounded receive buffers and stream counts, and a real handshake before displaying QUIC. A dedicated ordered control stream and a reliable file stream can reduce application-level head-of-line blocking, while group bandwidth is still subject to shared congestion and connection flow control. QUIC datagrams are optional, still congestion-controlled and can be lost; video using them would need fragmentation, sequence handling, keyframe recovery and measured deadline-aware policy. Native TCP/WSS/UDP/WebRTC paths must remain independent fallbacks. Session migration must preserve input, permissions, clipboard and file state, not start a second login. NAT traversal, relay routing, authentication, four-platform compilation, and performance/compatibility A/B precede any production opt-in.

Primary references:
- RFC 9000, stream/connection flow control, connection ID and validated path migration: https://www.rfc-editor.org/rfc/rfc9000.html
- RFC 9002, QUIC congestion control: https://www.rfc-editor.org/rfc/rfc9002.html
- RFC 9221, optional unreliable datagrams: https://www.rfc-editor.org/rfc/rfc9221.html
- Quinn (MIT OR Apache-2.0), source: https://github.com/quinn-rs/quinn/tree/quinn-0.11.9
- rcgen 0.13.2 source documentation: https://github.com/rustls/rcgen/tree/v0.13.2

The experiment uses original short test code and existing crate APIs, not copied implementation source. Production protocol and dependencies unchanged.
