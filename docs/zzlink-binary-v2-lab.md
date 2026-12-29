# ZZLink binary v2 lab — 2026-12-28

## Scope
The current migration bridge in src/zzlink/virtual_stream.rs has 8 KiB chunks, 16 outstanding frames (128 KiB) and an ordered cumulative ACK for bytes retained by its logical pipe. That creates an application-level goodput ceiling of approximately 128 KiB / RTT even if the physical route has excess capacity. Its queue send also treats both a full mpsc queue and a closed lane as failure. These are code findings, not claims about every original ZZDesk connection.

The standalone examples/zzlink_binary_v2_lab.rs is opt-in laboratory code, not connected to production or the release installer. It does not implement encryption, NAT traversal, actual WAN congestion control, or UI/codec changes. It binds only 127.0.0.1 and uses deterministic fixture bytes.

## Wire and flow control prototype
- Preserve a 32-byte logical session identifier, 64-bit epoch and sequence, kind and explicit length. V1-shaped header is 77 bytes. V2 lab header is 57 bytes (compact version magic, bounded 16-bit length and 16-bit receive-credit-in-frames field).
- Validate exact sizes, message kind, session, epoch, payload length, monotonic test sequence and receiver credit before accepting data. The parser can return a borrowed payload slice; the sender uses a stack header and vectored write. Physical encryption can still copy buffers; do not claim end-to-end zero-copy.
- The V2 experiment starts at 16 frames and probes credit while acknowledgement RTT is stable, caps with peer credit and hard 256-frame/2 MiB limit, reduces on pressure or excess RTT. This is an application window, not a replacement for TCP/RTC congestion control. Production must negotiate capability and actual receiver bounds (including pauses), enforce memory limits, and respect existing cryptography and authenticated migration.
- A full queue returns the original unsent frame as backpressure; a disconnected queue is distinct. Production must schedule retained frames without incrementing epoch, reusing crypto counters, or losing order. Do not simply enlarge the existing queues.

## Reproduce
From the repository root, compile the standalone sample with Rust:
    rustc --edition=2021 --test -O examples/zzlink_binary_v2_lab.rs -o target/tmp/zzlink-binary-v2-lab-20261228-2344/test.exe
    target/tmp/zzlink-binary-v2-lab-20261228-2344/test.exe --test-threads=1
    rustc --edition=2021 -O examples/zzlink_binary_v2_lab.rs -o target/tmp/zzlink-binary-v2-lab-20261228-2344/bench.exe
    target/tmp/zzlink-binary-v2-lab-20261228-2344/bench.exe

Five tests passed: bounded/framing/session checks and borrowed payload, receiver/hard credit cap and pressure reduction, V1 fixed-window compatibility, exact unsent frame retention vs true disconnection, and real TCP payload integrity for both variants.

Each benchmark sends 8 MiB of verified data via real localhost TCP sockets with 100 Mbps target application pacing and injected acknowledgement delay. The same payload/pacing/delay are used across all modes; OS scheduling means actual achievable throughput can be below 100 Mbps. The delay injection is NOT real WAN, packet-loss emulation, encryption throughput, or remote screen/codec latency. Payload and ACK header bytes counted exclude TCP/IP and encryption overhead.

Repeated A/B/C results (Mbps, two runs):
| ACK delay | V1 fixed | V2 compact fixed | V2 adaptive |
|---|---:|---:|---:|
| 20 ms | 49.651 / 49.706 | 49.601 / 49.738 | 60.500 / 60.256 |
| 80 ms | 12.916 / 12.919 | 12.913 / 12.917 | 49.417 / 49.490 |
| 150 ms | 6.938 / 6.937 | 6.937 / 6.938 | 37.336 / 37.372 |

V1 and V2 fixed-window tests are virtually equal. Improvement in this fixture primarily comes from adaptive credit, not the 20-byte header reduction. At 80 ms it is ~3.8x and at 150 ms ~5.4x, not expected real-world multipliers. V2 peak outstanding bytes in the tested runs: 188,416 at 20 ms; 647,168 / 655,360 at 80 ms; 1,179,648 at 150 ms, all under 2 MiB. Wire bytes for the 8 MiB payload (headers plus ACKs, before TCP/crypto) were 8,546,304 vs 8,505,344.

## Next gates before enabling production
1. Fix queue-full vs closed handling in the existing V1 bridge as an independent backward-compatible patch, with actual ordered replay/rollback, encryption-counter and bound tests. First confirm the previous Windows migration fix via real dual-end WAN test.
2. Add optional explicit V2 capability within the authenticated encrypted bootstrap. Legacy/mismatched peers must remain byte-compatible V1; no forced migration. Add bounded receiver-credit negotiation, pause/zero-credit, actual ACK sample validation, per-session/global memory budgets, pacing and stress tests across failed lane/preparation/commit. Keep the existing V1 user opt-out and server path.
3. Test real encrypted loopback, virtual WAN with bandwidth caps and 0/1/3% loss, multiple concurrent sessions and malicious lengths/ACK/replay. Compare goodput, p95 input-to-display latency, stalls, CPU, RSS, transfers and direct/migration success. Test legacy compatibility on every platform; do not deploy or publish only on a loopback benchmark.
4. A separate graphics path is worth investigating: libs/scrap/src/dxgi/mod.rs references GetFrameDirtyRects/GetFrameMoveRects in comments but this scan found no actual invocation. Prototype verified base-frame move/dirty-region reconstruction and native hardware video fallback; no unconditional local visual speculation. Such primitives already exist in RFB/RDP; differentiation is a hybrid cross-platform implementation.
