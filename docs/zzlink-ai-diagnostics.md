# ZZDesk P2 local analysis and optional AI assistance

The connection diagnostics dialog embeds a local rule-based explanation,
computed from the version-1 structured snapshot. It is not an AI model and
does not contact any network service. No device configuration is changed by
the rules. The user may explicitly open an AI prompt preview, review its
exact content, and copy it to a chosen AI tool. ZZDesk has no integrated
model-provider credentials or automatic AI upload in this iteration.

## Privacy boundary

The prompt adapter independently allowlists schema fields, known enum values,
booleans and bounded finite numeric metrics. Unsupported schema versions
become unknown; unknown keys, nested objects, arbitrary strings, IP addresses,
device identifiers, keys, passwords, screen data, raw logs and file names are
never forwarded. The prompt consists only of reviewed fixed instructions,
allowed metrics and fixed local finding codes. Clipboard copying is an
explicit second step after review, and the assistant does not contact an AI
service. Normal clipboard behavior still applies: existing remote clipboard
synchronization may forward the copied text to the connected remote device if
enabled. The user decides whether to paste the result into an AI
service and should apply their organization's data policy. No system data is
automatically exported.

## Evidence and limits

- Direct/relay selection is the observed route, not an inferred NAT type or
  direct-failure cause.
- Native allowlisted error evidence is distinguished from general suggestions.
- RTT advice requires a recent (at most 10 s) application RTT sample. The 200 ms
  threshold is a heuristic for comparing the same workload, not a quality
  guarantee. Application RTT is not screen/input latency.
- Unknown packet loss is not zero. A reported loss value should be interpreted
  using its sampling method; receive rate is not network capacity.
- Recommendations are non-disruptive checks and do not bypass security.
- The feature uses no new dependency. Android/iOS/Windows/macOS can reuse the
  same Flutter widget where the diagnostics dialog is available.
- Automated tests use synthetic snapshots, mocked clipboard callbacks and
  narrow-screen widget fixtures. They do not establish physical-device
  behavior or diagnostic accuracy on real networks.

## Verification

Targeted Dart analyzer reports no issues (four new Dart files). Seventeen
Flutter tests passed, including the real diagnostics-model snapshot adapter,
unknown schema and stale inactive values, strict export allowlist, explicit
copy/cancel, retry upon clipboard failure, and narrow dark Chinese UI and 2x system text scale. Clipboard
callbacks are mocked, so physical-device clipboard behavior and network
end-to-end operation remain to be verified. No external model is called.