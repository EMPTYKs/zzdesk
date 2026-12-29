# ZZLink P1: Connection diagnostics

Open an established remote-control or camera session's existing **Control
Actions / More** menu and select **Connection diagnostics**. Desktop and mobile
use the same session-specific model and responsive alert; no new remote canvas
controls or connection settings are introduced.

## Measurements and truth conditions

- Selected transport, direct versus relay, application encryption: read the
  existing authoritative Rust/Flutter connection_ready event after path
  selection. No inference from enabled transport switches. Moving a desktop
  tab restores only the cached actual route; fresh measurements are required.
- Application RTT: the controlled side sends the last completed TestDelay
  round-trip measurement. It is not transport-layer ping or one-way latency.
  A zero/uninitialized value is unavailable, not a fabricated zero-ms RTT.
- Receive data rate: the native session's received application bytes divided
  by elapsed time and 1024, shown as KiB/s. It is neither wire utilization nor
  maximum available bandwidth. A genuine measured zero is displayed as zero.
- Target video bitrate: remote encoder target, reported by native TestDelay;
  this is not measured network throughput.
- Packet loss: unavailable. The current native quality event carries no
  measured link packet-loss value, and dropped video frames / retransmissions
  cannot be substituted for link loss.
- Direct failure evidence: only native relay-hint / relay-hint2 indicating a
  direct interruption, or exact direct-attempt failure messages. A relay
  winner alone does not reveal whether NAT, timeout, policy, or preference was
  responsible; the report shows not_reported instead of guessing.
- Measurements expire after 10 seconds from receipt (monotonic clock).
  Reconnect, a new session, close and selected-path update invalidate samples.
  Transport establishment is not a claim of remote-user authorization.

## Redacted report schema v1

Copy the report explicitly using **Copy redacted diagnostic report**. It is a
JSON object with enumerated route/status/error values and numeric measurements
or null. Export excludes peer IDs, identifiers, IP addresses, credentials,
file names, screen data, raw logs and arbitrary error text. No diagnostics
are automatically uploaded or persisted. Normal system clipboard behavior
still applies (including any pre-existing remote clipboard synchronization).
The adjacent local assistant consumes the same structured report, and any
external AI prompt requires explicit manual user handling.

## Verification

Native-session event handler + real OverlayDialogManager + clipboard test,
model validation and expiry tests, unknown-field/privacy rejection, 320x480
large-text layout, and Windows/Android/iOS/macOS TargetPlatform light/dark
component simulations. These are Flutter tests on Windows, not physical
device network measurements. No production server, installation, user data,
existing transport configuration, or app permission changed.
