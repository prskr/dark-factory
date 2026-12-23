//! In-memory [`BuildProvider`] that records calls and lets a test script results, log output and
//! the end of a pod.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

use crate::ids::ImageBuildId;
use crate::seams::{
    BuildContainer, BuildPodEvent, BuildPodOutcome, BuildPodSpec, BuildProvider, ProviderError,
};

/// A call on [`FakeBuildProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildCall {
    Create(BuildPodSpec),
    Delete(ImageBuildId),
}

#[derive(Default)]
struct BuildState {
    calls: Vec<BuildCall>,
    pods: BTreeSet<ImageBuildId>,
    create_results: VecDeque<Result<(), ProviderError>>,
    logs: HashMap<(ImageBuildId, BuildContainer), Vec<String>>,
    push_credentials: Option<Result<Option<Vec<u8>>, ProviderError>>,
}

/// In-memory fake [`BuildProvider`].
#[derive(Clone)]
pub struct FakeBuildProvider {
    state: Arc<Mutex<BuildState>>,
    events_tx: broadcast::Sender<BuildPodEvent>,
}

impl Default for FakeBuildProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBuildProvider {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(64);
        Self {
            state: Arc::default(),
            events_tx,
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut BuildState) -> R) -> R {
        f(&mut self.state.lock().expect("lock poisoned"))
    }

    /// The calls so far, in order.
    pub fn calls(&self) -> Vec<BuildCall> {
        self.with(|state| state.calls.clone())
    }

    /// The pods that exist now.
    pub fn existing_pods(&self) -> Vec<ImageBuildId> {
        self.with(|state| state.pods.iter().copied().collect())
    }

    /// Makes a pod exist without a call, as one another replica created.
    pub fn add_pod(&self, build: ImageBuildId) {
        self.with(|state| state.pods.insert(build));
    }

    /// Queues the result of the next `create`.
    pub fn push_create_result(&self, result: Result<(), ProviderError>) {
        self.with(|state| state.create_results.push_back(result));
    }

    /// Sets the output `container` of `build` gives, one chunk per entry.
    pub fn set_logs(&self, build: ImageBuildId, container: BuildContainer, chunks: &[&str]) {
        self.with(|state| {
            state.logs.insert(
                (build, container),
                chunks.iter().map(|c| (*c).to_owned()).collect(),
            );
        });
    }

    /// Sets what `push_credentials` returns; unset means `Ok(None)` (no push Secret).
    pub fn set_push_credentials(&self, result: Result<Option<Vec<u8>>, ProviderError>) {
        self.with(|state| state.push_credentials = Some(result));
    }

    /// Reports the end of the pod of `build`.
    pub fn end_pod(&self, build: ImageBuildId, outcome: BuildPodOutcome) {
        // No subscriber means nobody watches yet.
        self.events_tx
            .send(BuildPodEvent {
                build_id: build,
                outcome,
            })
            .ok();
    }
}

#[async_trait]
impl BuildProvider for FakeBuildProvider {
    async fn push_credentials(&self) -> Result<Option<Vec<u8>>, ProviderError> {
        self.with(|state| state.push_credentials.clone().unwrap_or(Ok(None)))
    }

    async fn create(&self, spec: &BuildPodSpec) -> Result<(), ProviderError> {
        self.with(|state| {
            state.calls.push(BuildCall::Create(spec.clone()));
            let result = state.create_results.pop_front().unwrap_or(Ok(()));
            if result.is_ok() {
                state.pods.insert(spec.build_id);
            }
            result
        })
    }

    async fn delete(&self, build: ImageBuildId) -> Result<(), ProviderError> {
        self.with(|state| {
            state.calls.push(BuildCall::Delete(build));
            state.pods.remove(&build);
        });
        Ok(())
    }

    async fn pods(&self) -> Result<Vec<ImageBuildId>, ProviderError> {
        Ok(self.existing_pods())
    }

    fn events(&self) -> BoxStream<'static, BuildPodEvent> {
        BroadcastStream::new(self.events_tx.subscribe())
            .filter_map(|event| async move { event.ok() })
            .boxed()
    }

    async fn logs(
        &self,
        build: ImageBuildId,
        container: BuildContainer,
    ) -> Result<BoxStream<'static, Result<String, ProviderError>>, ProviderError> {
        let chunks = self.with(|state| state.logs.get(&(build, container)).cloned());
        Ok(futures::stream::iter(chunks.unwrap_or_default().into_iter().map(Ok)).boxed())
    }
}
