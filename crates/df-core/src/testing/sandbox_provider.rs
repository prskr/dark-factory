//! In-memory fake of [`SandboxProvider`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use tokio::sync::{Notify, broadcast};
use tokio_stream::wrappers::BroadcastStream;

use crate::ids::RunId;
use crate::seams::{
    PeerIdentity, ProviderError, RunSandboxSpec, SandboxEvent, SandboxProvider, SidecarLog,
    SidecarState, TaskVolumeSpec,
};

/// Recorded method invocation on [`FakeSandboxProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxCall {
    EnsureTaskVolume(TaskVolumeSpec),
    DeleteTaskVolume(TaskVolumeSpec),
    Provision(RunSandboxSpec),
    Teardown(RunId),
    ResolveIdentity(PeerIdentity),
}

#[derive(Default)]
struct SandboxState {
    calls: Vec<SandboxCall>,
    identities: HashMap<PeerIdentity, RunId>,
    ensure_volume_results: VecDeque<Result<(), ProviderError>>,
    delete_volume_results: VecDeque<Result<(), ProviderError>>,
    provision_results: VecDeque<Result<(), ProviderError>>,
    teardown_results: VecDeque<Result<(), ProviderError>>,
    teardown_gate: Option<Arc<tokio::sync::Semaphore>>,
    exists_results: VecDeque<Result<bool, ProviderError>>,
    sidecar_logs: HashMap<(RunId, String), (SidecarState, u32, Vec<String>)>,
    unreadable_sidecars: HashSet<(RunId, String)>,
}

/// In-memory fake [`SandboxProvider`] that records calls and allows scripting results and events.
#[derive(Clone)]
pub struct FakeSandboxProvider {
    state: Arc<Mutex<SandboxState>>,
    events_tx: broadcast::Sender<SandboxEvent>,
    /// Holds a permit after a call was recorded, so a waiter never misses one.
    calls_changed: Arc<Notify>,
}

impl Default for FakeSandboxProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeSandboxProvider {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(256);
        Self {
            state: Arc::new(Mutex::new(SandboxState::default())),
            events_tx,
            calls_changed: Arc::new(Notify::new()),
        }
    }

    /// Sets what [`SandboxProvider::sidecar_logs`] answers for sidecar `name` of `run_id`;
    /// without it the sidecar is not found, like one whose pod is gone.
    pub fn set_sidecar_log(
        &self,
        run_id: RunId,
        name: &str,
        state: SidecarState,
        restart_count: u32,
        lines: &[&str],
    ) {
        let lines = lines.iter().map(|line| format!("{line}\n")).collect();
        self.state
            .lock()
            .expect("lock poisoned")
            .sidecar_logs
            .insert((run_id, name.to_owned()), (state, restart_count, lines));
    }

    /// Makes [`SandboxProvider::sidecar_logs`] fail for sidecar `name` of `run_id`.
    pub fn break_sidecar_log(&self, run_id: RunId, name: &str) {
        self.state
            .lock()
            .expect("lock poisoned")
            .unreadable_sidecars
            .insert((run_id, name.to_owned()));
    }

    /// Returns all calls recorded so far in order.
    pub fn calls(&self) -> Vec<SandboxCall> {
        self.state.lock().expect("lock poisoned").calls.clone()
    }

    /// Waits until `done` holds for the calls recorded so far. It never gives up: bound the wait
    /// with a timeout.
    pub async fn wait_for_calls(&self, done: impl Fn(&[SandboxCall]) -> bool) {
        loop {
            // Registered before the check, so a call recorded in between is not missed.
            let changed = self.calls_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if done(&self.calls()) {
                return;
            }
            changed.await;
        }
    }

    fn record(&self, state: &mut SandboxState, call: SandboxCall) {
        state.calls.push(call);
        self.calls_changed.notify_waiters();
    }

    /// Registers a peer identity to resolve to `run_id`.
    pub fn bind_identity(&self, peer: PeerIdentity, run_id: RunId) {
        self.state
            .lock()
            .expect("lock poisoned")
            .identities
            .insert(peer, run_id);
    }

    /// Queues a scripted result for the next `ensure_task_volume` call.
    pub fn push_ensure_volume_result(&self, result: Result<(), ProviderError>) {
        self.state
            .lock()
            .expect("lock poisoned")
            .ensure_volume_results
            .push_back(result);
    }

    /// Queues a scripted result for the next `delete_task_volume` call.
    pub fn push_delete_volume_result(&self, result: Result<(), ProviderError>) {
        self.state
            .lock()
            .expect("lock poisoned")
            .delete_volume_results
            .push_back(result);
    }

    /// Queues a scripted result for the next `provision` call.
    pub fn push_provision_result(&self, result: Result<(), ProviderError>) {
        self.state
            .lock()
            .expect("lock poisoned")
            .provision_results
            .push_back(result);
    }

    /// Queues a scripted result for the next `teardown` call.
    pub fn push_teardown_result(&self, result: Result<(), ProviderError>) {
        self.state
            .lock()
            .expect("lock poisoned")
            .teardown_results
            .push_back(result);
    }

    /// Makes `teardown` record the call and then wait until a permit of the returned semaphore
    /// is added, like a slow provider.
    pub fn hold_teardowns(&self) -> Arc<tokio::sync::Semaphore> {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        self.state.lock().expect("lock poisoned").teardown_gate = Some(gate.clone());
        gate
    }

    /// Queues a scripted result for the next `sandbox_exists` call; without one the answer is
    /// whether a `provision` call of the run was recorded and not followed by a `teardown`.
    pub fn push_exists_result(&self, result: Result<bool, ProviderError>) {
        self.state
            .lock()
            .expect("lock poisoned")
            .exists_results
            .push_back(result);
    }

    /// Emits a [`SandboxEvent`] to all active stream subscribers.
    pub fn emit_event(&self, event: SandboxEvent) {
        self.events_tx.send(event).ok(); // no subscriber is fine
    }
}

#[async_trait]
impl SandboxProvider for FakeSandboxProvider {
    async fn ensure_task_volume(&self, task: &TaskVolumeSpec) -> Result<(), ProviderError> {
        let mut state = self.state.lock().expect("lock poisoned");
        self.record(&mut state, SandboxCall::EnsureTaskVolume(task.clone()));
        state.ensure_volume_results.pop_front().unwrap_or(Ok(()))
    }

    async fn delete_task_volume(&self, task: &TaskVolumeSpec) -> Result<(), ProviderError> {
        let mut state = self.state.lock().expect("lock poisoned");
        self.record(&mut state, SandboxCall::DeleteTaskVolume(task.clone()));
        state.delete_volume_results.pop_front().unwrap_or(Ok(()))
    }

    async fn provision(&self, spec: &RunSandboxSpec) -> Result<(), ProviderError> {
        let mut state = self.state.lock().expect("lock poisoned");
        self.record(&mut state, SandboxCall::Provision(spec.clone()));
        state.provision_results.pop_front().unwrap_or(Ok(()))
    }

    async fn teardown(&self, run_id: RunId) -> Result<(), ProviderError> {
        let gate = {
            let mut state = self.state.lock().expect("lock poisoned");
            self.record(&mut state, SandboxCall::Teardown(run_id));
            state.teardown_gate.clone()
        };
        if let Some(gate) = gate {
            // The semaphore is never closed.
            if let Ok(permit) = gate.acquire().await {
                permit.forget();
            }
        }
        let mut state = self.state.lock().expect("lock poisoned");
        state.teardown_results.pop_front().unwrap_or(Ok(()))
    }

    async fn sandbox_exists(&self, run_id: RunId) -> Result<bool, ProviderError> {
        let mut state = self.state.lock().expect("lock poisoned");
        if let Some(result) = state.exists_results.pop_front() {
            return result;
        }
        let last = state.calls.iter().rev().find_map(|call| match call {
            SandboxCall::Provision(spec) if spec.run_id == run_id => Some(true),
            SandboxCall::Teardown(id) if *id == run_id => Some(false),
            _ => None,
        });
        Ok(last.unwrap_or(false))
    }

    async fn sidecar_logs(&self, run_id: RunId, name: &str) -> Result<SidecarLog, ProviderError> {
        let state = self.state.lock().expect("lock poisoned");
        if state
            .unreadable_sidecars
            .contains(&(run_id, name.to_owned()))
        {
            return Err(ProviderError::Backend("pods/log failed".to_owned()));
        }
        let (state, restart_count, lines) = state
            .sidecar_logs
            .get(&(run_id, name.to_owned()))
            .ok_or_else(|| ProviderError::NotFound(format!("sidecar {name} of run {run_id}")))?;
        Ok(SidecarLog {
            state: state.clone(),
            restart_count: *restart_count,
            lines: futures::stream::iter(lines.clone().into_iter().map(Ok)).boxed(),
        })
    }

    async fn resolve_identity(&self, peer: &PeerIdentity) -> Option<RunId> {
        let mut state = self.state.lock().expect("lock poisoned");
        self.record(&mut state, SandboxCall::ResolveIdentity(peer.clone()));
        state.identities.get(peer).copied()
    }

    fn events(&self) -> BoxStream<'static, SandboxEvent> {
        let rx = self.events_tx.subscribe();
        BroadcastStream::new(rx)
            .filter_map(|item| async move { item.ok() })
            .boxed()
    }
}
