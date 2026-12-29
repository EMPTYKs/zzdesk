# Mobile file transfer task center

On Android/iOS, open a device's existing File Transfer session and select
**Transfer tasks** from the file manager's more menu. The list shows actual
transfer jobs, not file-delete operations. The original local/remote panes,
selection, import/export, existing progress panel and conflict dialogs remain.

- Actual backend progress, direction, byte count, speed and estimated time
  (only with a positive finite speed and known total); unknown progress is
  not reported as completed.
- Existing Rust per-peer pending transfer metadata restores as a manually
  resumable job after closing/reopening a file-transfer session. This uses
  the original AddJob / ResumeJob bridge and existing digest/offset behavior.
  The existing automatic reconnect behavior remains for a live job, except
  a previously requested cancellation is not auto-replayed by the new UI.
- A failed single file submitted in the current session can be explicitly
  retried at its original destination through a fresh transfer ID and the
  original collision checks. Navigation does not change the saved destination.
  No automatic overwrite or speculative restart; retry cannot bypass the
  existing transfer permissions or name validation.
- An explicit cancel in the task center warns that incomplete downloads may
  be removed by the existing backend. Cancellation is shown as requested
  (not finished) unless an actual completion/error is received.
- There is no independent live pause API in the current native backend, so
  no misleading Pause button is present; Cancel is not reinterpreted as Pause.
  Persisted pending jobs can be resumed; nested folder retry is not offered
  because empty-directory recreation depends on the original pane state.
- Completed/error history is retained during the current session without
  interfering with the original status panel dismissal. No additional app
  database, secret logging, external service, or dependency is introduced.
  Pending metadata now checkpoints in the existing Rust store on Android/iOS
  file-transfer sessions. The first accepted new job in an empty saved queue checkpoints immediately,
  then changed transfer metadata approximately every five seconds while the
  event loop runs. A final cancellation clearing the queue checkpoints promptly.
  No periodic path logging or additional file database. Before overwriting saved
  metadata, every previous valid AddJob restoration must have arrived; a
  mismatched/concurrent saved value prevents the write. An abrupt OS kill may
  still lose the most recent progress/checkpoint; cold startup requires the user
  to Resume, not automatic replay. No background iOS transfer claim. Completed
  history and failed-file retry handles remain session-local.

Validation: 8 mobile-specific model/widget tests and 24 existing
file-manager regression tests passed together on local Flutter. Tests use a
mock native bridge to assert actual method, job ID, direction, source and target
arguments. Dart targeted analysis found no compilation errors (old file manager
lint warnings remain). These are not physical-phone or live-network transfers.
## Existing-flow preservation

The existing source lines replaced in the Flutter files are narrowly scoped:

- The more-menu workspace branch is now an else-if after a new transfer task
  entry; all previous menu branches, import/export and selection actions remain.
- The bottom panel tests a filtered list instead of the raw job table; dismissing
  a transfer hides only its panel and retains the actual job for progress and
  history. Previously clearing the entire table also lost other active jobs.
  Non-transfer status cleanup still dismisses non-transfer rows. The existing
  native cancel command is unchanged.
- The three model replacements extend the existing transfer entry point with
  an optional waitForDispatch parameter (default false), capture the same
  sessionSendFiles future rather than discard it, and extend the JobController
  constructor with a mobile-default feature flag. Existing call sites retain
  the default behavior. Desktop's previous loadLastJob body is retained.
- The native io_loop additions leave desktop and non-file sessions on the
  exact previous save flow. A mobile-only early guard preserves old saved jobs
  if close occurs before asynchronous restoration is complete. Existing
  sessionCancelJob, digest, overwrite, packet and resume protocol are unchanged.
- The new checkpoint module contains three pure Rust tests for all-restored
  gating, exact direction/offset matching, interval/change detection, concurrent
  metadata guard, malformed snapshots and duplicates. Integration test results
  should be recorded with the full P0/P1/P2 regression run.