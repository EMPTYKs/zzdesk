//! Local-only mirror over the already protected main Windows IPC.
//! Scope comes from Windows session and token SID, never from request data.
//! The SID digest remains memory only. No path or endpoint is supplied by a reader.
use super::{submit_mirror, Record, Role, Source, Stage, MAX_RECORDS};
use hbb_common::tokio;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};

pub(crate) type Scope = [u8; 32];
const MAX_SCOPES: usize = 4;
const MAX_TRACES: usize = 8;
pub(crate) const PAGE: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cursor {
    generation: [u8; 16],
    after: u64,
}
impl Default for Cursor {
    fn default() -> Self {
        Self {
            generation: [0; 16],
            after: 0,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Batch {
    cursor: Cursor,
    records: Vec<Record>,
}

struct TraceRows {
    trace: [u8; 16],
    rows: VecDeque<(u64, Record)>,
}
struct Buffer {
    generation: [u8; 16],
    next: u64,
    traces: VecDeque<TraceRows>,
}
impl Buffer {
    fn new() -> Self {
        let mut generation = [0; 16];
        hbb_common::sodiumoxide::randombytes::randombytes_into(&mut generation);
        Self {
            generation,
            next: 0,
            traces: VecDeque::new(),
        }
    }
    fn retain(&mut self, row: &Record) {
        if !row.valid() || row.role != Role::Controlled || row.source != Source::Local {
            return;
        }
        let trace = row.trace;
        if !self.traces.iter().any(|t| t.trace == trace) {
            if row.stage != Stage::Authorized || row.seq != 1 {
                return;
            }
            if self.traces.len() >= MAX_TRACES {
                // Do not evict a still-active trace to start another.
                if let Some(i) = self
                    .traces
                    .iter()
                    .position(|t| t.rows.back().is_some_and(|(_, r)| r.stage == Stage::Closed))
                {
                    self.traces.remove(i);
                } else {
                    return;
                }
            }
            self.traces.push_back(TraceRows {
                trace,
                rows: VecDeque::new(),
            });
        }
        let Some(t) = self.traces.iter_mut().find(|t| t.trace == trace) else {
            return;
        };
        if t.rows
            .back()
            .is_some_and(|(_, r)| r.seq >= row.seq || r.stage == Stage::Closed)
        {
            return;
        }
        let Some(next) = self.next.checked_add(1) else {
            return;
        };
        self.next = next;
        // Keep first authorization and latest summary; rolling storage bounds
        // memory and lets a later CM start safely on an already active trace.
        if t.rows.len() >= MAX_RECORDS as usize {
            t.rows.remove(1);
        }
        t.rows.push_back((next, row.clone()));
    }
    fn read(&self, request: &Cursor) -> Batch {
        let after = if request.generation == self.generation && request.after <= self.next {
            request.after
        } else {
            0
        };
        let mut found: Vec<_> = self
            .traces
            .iter()
            .flat_map(|t| t.rows.iter())
            .filter(|(n, _)| *n > after)
            .collect();
        found.sort_unstable_by_key(|(n, _)| *n);
        let records = found.iter().take(PAGE).map(|(_, r)| r.clone()).collect();
        let next = found
            .get(found.len().min(PAGE).saturating_sub(1))
            .map(|(n, _)| *n)
            .unwrap_or(after);
        Batch {
            cursor: Cursor {
                generation: self.generation,
                after: next,
            },
            records,
        }
    }
}
#[derive(Default)]
struct Store {
    scopes: HashMap<Scope, Buffer>,
}
impl Store {
    fn retain(&mut self, scope: Scope, row: &Record) {
        if self.scopes.len() >= MAX_SCOPES && !self.scopes.contains_key(&scope) {
            return;
        }
        if !self.scopes.contains_key(&scope) && (row.stage != Stage::Authorized || row.seq != 1) {
            return;
        }
        self.scopes
            .entry(scope)
            .or_insert_with(Buffer::new)
            .retain(row);
    }
    fn read(&self, scope: Scope, cursor: &Cursor) -> Batch {
        self.scopes
            .get(&scope)
            .map(|b| b.read(cursor))
            .unwrap_or(Batch {
                cursor: Cursor::default(),
                records: vec![],
            })
    }
}
lazy_static::lazy_static! {static ref STORE:Mutex<Store>=Mutex::new(Store::default());}
pub(super) fn retain(scope: Scope, row: &Record) {
    if let Ok(mut store) = STORE.lock() {
        store.retain(scope, row);
    }
}
/// Caller has already completed old main IPC authorization and additional OS
/// same-session/current-interactive-user checks. No access to other scopes.
pub(crate) fn read(scope: Scope, cursor: &Cursor) -> Batch {
    STORE
        .try_lock()
        .map(|s| s.read(scope, cursor))
        .unwrap_or(Batch {
            cursor: cursor.clone(),
            records: vec![],
        })
}
/// One poller per CM process. Authenticate the main IPC server for each poll
/// using the existing Windows protected pipe owner + restricted-DACL checks.
/// Old server versions ignore unknown typed requests; no existing feature changes.
pub(crate) async fn poll() {
    use crate::ipc::{self, Data};
    let mut cursor = Cursor::default();
    loop {
        let result = async {
            let mut stream = ipc::connect(800, "").await?;
            stream
                .send(&Data::SessionDiagnosticsPull(cursor.clone()))
                .await?;
            if let Some(Data::SessionDiagnosticsBatch(batch)) = stream.next_timeout(800).await? {
                if batch.records.len() > PAGE
                    || batch.records.iter().any(|r| {
                        !r.valid() || r.role != Role::Controlled || r.source != Source::Local
                    })
                {
                    return Ok::<(), hbb_common::anyhow::Error>(());
                }
                // Advance only when every record was enqueued successfully.
                // Writer sequence validation suppresses retries and resumes.
                if batch.records.into_iter().all(submit_mirror) {
                    cursor = batch.cursor;
                }
            }
            Ok(())
        }
        .await;
        let _ = result;
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::zzlink::session_diagnostics::{Protocol, Trace};
    use std::sync::{Arc, Mutex};
    fn rows() -> Vec<Record> {
        hbb_common::sodiumoxide::init().unwrap();
        let rows = Arc::new(Mutex::new(vec![]));
        let out = rows.clone();
        let trace = Trace::new(
            Role::Controlled,
            Arc::new(move |r| {
                out.lock().unwrap().push(r);
                true
            }),
        )
        .unwrap();
        trace.emit(Protocol::TcpRelay, Stage::Authorized, 0, None);
        for n in 1..=300 {
            trace.emit(Protocol::Quic, Stage::Attempt, n, None);
        }
        trace.emit(Protocol::Quic, Stage::ConfirmedRoute, 1, None);
        trace.emit(Protocol::Quic, Stage::Closed, 0, None);
        drop(trace);
        Arc::try_unwrap(rows).unwrap().into_inner().unwrap()
    }
    #[test]
    fn authorized_scope_only_immutable_first_bounded_pages_and_restarts() {
        let mut store = Store::default();
        let rows = rows();
        for row in &rows {
            store.retain([1; 32], row);
        }
        assert!(store.read([2; 32], &Cursor::default()).records.is_empty());
        let first = store.read([1; 32], &Cursor::default());
        assert_eq!(first.records.len(), PAGE);
        assert_eq!(first.records[0].stage, Stage::Authorized);
        let mut cursor = first.cursor;
        let mut count = first.records.len();
        let mut last = None;
        loop {
            let page = store.read([1; 32], &cursor);
            assert!(page.records.len() <= PAGE);
            if page.records.is_empty() {
                break;
            }
            count += page.records.len();
            last = page.records.last().cloned();
            cursor = page.cursor;
        }
        assert_eq!(count, MAX_RECORDS as usize);
        let last = last.unwrap();
        assert_eq!(last.stage, Stage::Closed);
        assert_eq!(last.current_route, Protocol::Quic);
        assert_eq!(last.attempts.quic, 300);
        assert_eq!(
            store.read([1; 32], &Cursor::default()).records[0].stage,
            Stage::Authorized
        );
        // Wrong/stale generation cannot escape scope; starts again from the scoped first row.
        let wrong = Cursor {
            generation: [2; 16],
            after: u64::MAX,
        };
        assert_eq!(
            store.read([1; 32], &wrong).records[0].stage,
            Stage::Authorized
        );
        assert!(store.read([2; 32], &wrong).records.is_empty());
    }
    #[test]
    fn untrusted_initial_and_replay_are_not_retained() {
        let mut store = Store::default();
        let rows = rows();
        store.retain([1; 32], &rows[1]);
        assert!(store.read([1; 32], &Cursor::default()).records.is_empty());
        store.retain([1; 32], &rows[0]);
        store.retain([1; 32], &rows[0]);
        assert_eq!(store.read([1; 32], &Cursor::default()).records.len(), 1);
    }
}
