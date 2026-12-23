//! Image builds on Kubernetes: one pod per build in the build namespace, a watcher that reports
//! how pods end, and the logs of the builder and the pusher (design D2, D3, D4).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use df_core::config::ImageBuildConfig;
use df_core::{
    BuildContainer, BuildPodEvent, BuildPodOutcome, BuildPodSpec, BuildProvider, ImageBuildId,
    ProviderError,
};
use futures::stream::{BoxStream, Stream};
use futures::{AsyncBufReadExt as _, StreamExt as _, future};
use k8s_openapi::api::core::v1::{ConfigMap, Event, Pod, Secret};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;
use kube::Client;
use kube::api::{Api, DeleteParams, ListParams, LogParams, PostParams};
use kube::runtime::WatchStreamExt as _;
use kube::runtime::reflector::{self, ObjectRef, Store};
use kube::runtime::watcher;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::{info, warn};

use crate::K8S_API_TIMEOUT;
use crate::build_pod::{BUILD_ID_LABEL, BuildRenderError, build_id_of, render_context, render_pod};

pub mod outcome;

use outcome::{failed_mount_reason, live_build_ids, pod_outcome};

/// How often a log reader looks at a container that has not started yet.
const WAIT_FOR_CONTAINER: Duration = Duration::from_millis(500);

/// Kubernetes provider of image builds.
#[derive(Clone)]
pub struct K8sBuildProvider {
    client: Client,
    config: ImageBuildConfig,
    instance: String,
    pod_store: Store<Pod>,
    events_tx: broadcast::Sender<BuildPodEvent>,
}

impl K8sBuildProvider {
    /// Starts a reflector on the build pods of this instance and a watcher on the Events about
    /// pods of the build namespace. The caller owns the returned future and must run it for the
    /// provider to see how pods end.
    pub fn start(
        client: Client,
        config: ImageBuildConfig,
        instance: String,
    ) -> (Arc<Self>, Pin<Box<dyn Future<Output = ()> + Send>>) {
        let selector = format!("dark-factory.io/instance={instance},{BUILD_ID_LABEL}");
        let (pod_store, pod_writer) = reflector::store();
        let pod_api: Api<Pod> = Api::namespaced(client.clone(), &config.namespace);
        let pods = reflector::reflector(
            pod_writer,
            watcher(pod_api, watcher::Config::default().labels(&selector)).default_backoff(),
        );
        let event_api: Api<Event> = Api::namespaced(client.clone(), &config.namespace);
        let events = watcher(
            event_api,
            watcher::Config::default().fields("involvedObject.kind=Pod"),
        )
        .default_backoff()
        .applied_objects();
        let (events_tx, _) = broadcast::channel(128);
        let provider = Arc::new(Self {
            client,
            config,
            instance,
            pod_store,
            events_tx,
        });
        let watching = provider.clone();
        let task = Box::pin(async move { watching.forward(pods.boxed(), events.boxed()).await });
        (provider, task)
    }

    fn api(&self) -> Api<Pod> {
        Api::namespaced(self.client.clone(), &self.config.namespace)
    }

    fn emit(&self, build_id: ImageBuildId, outcome: BuildPodOutcome) {
        // Nobody listens while no replica runs the build manager.
        self.events_tx
            .send(BuildPodEvent { build_id, outcome })
            .ok();
    }

    /// Reports every pod that ended and every `FailedMount` of the push Secret, until both
    /// streams end.
    async fn forward<P, E>(&self, pods: P, events: E)
    where
        P: Stream<Item = Result<watcher::Event<Pod>, watcher::Error>> + Unpin,
        E: Stream<Item = Result<Event, watcher::Error>> + Unpin,
    {
        enum Watched {
            Pod(Box<Result<watcher::Event<Pod>, watcher::Error>>),
            Event(Box<Result<Event, watcher::Error>>),
        }
        let mut watched = futures::stream::select(
            pods.map(|item| Watched::Pod(Box::new(item))),
            events.map(|item| Watched::Event(Box::new(item))),
        );
        while let Some(item) = watched.next().await {
            match item {
                Watched::Pod(item) => match *item {
                    Ok(watcher::Event::Apply(pod) | watcher::Event::InitApply(pod)) => {
                        if let (Some(id), Some(outcome)) =
                            (build_id_of(&pod.metadata), pod_outcome(&pod))
                        {
                            self.emit(id, outcome);
                        }
                    }
                    Ok(watcher::Event::Delete(pod)) => {
                        if let Some(id) = build_id_of(&pod.metadata) {
                            self.emit(
                                id,
                                BuildPodOutcome::Failed {
                                    reason: "The build pod was deleted.".to_owned(),
                                },
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(error) => warn!(%error, "build pod reflector error"),
                },
                Watched::Event(item) => match *item {
                    Ok(event) => self.forward_event(&event),
                    Err(error) => warn!(%error, "build pod event watcher error"),
                },
            }
        }
    }

    fn forward_event(&self, event: &Event) {
        let Some(reason) = failed_mount_reason(event, &self.config.push_secret) else {
            return;
        };
        let Some(name) = event.involved_object.name.as_deref() else {
            return;
        };
        let pod = self
            .pod_store
            .get(&ObjectRef::new(name).within(&self.config.namespace));
        if let Some(id) = pod.and_then(|pod| build_id_of(&pod.metadata)) {
            self.emit(id, BuildPodOutcome::Failed { reason });
        }
    }

    /// The pods of this instance of `build`.
    async fn pods_of(&self, build: ImageBuildId) -> Result<Vec<Pod>, ProviderError> {
        let selector = format!(
            "dark-factory.io/instance={},{BUILD_ID_LABEL}={build}",
            self.instance
        );
        Ok(api_call(
            "list build pods",
            self.api().list(&ListParams::default().labels(&selector)),
        )
        .await?
        .items)
    }
}

/// Runs a Kubernetes API call under [`K8S_API_TIMEOUT`].
async fn api_call<T>(
    what: &str,
    call: impl Future<Output = Result<T, kube::Error>>,
) -> Result<T, ProviderError> {
    match tokio::time::timeout(K8S_API_TIMEOUT, call).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(ProviderError::Backend(format!("failed to {what}: {err}"))),
        Err(_) => Err(ProviderError::Backend(format!("timeout trying to {what}"))),
    }
}

fn already_exists(err: &kube::Error) -> bool {
    matches!(err, kube::Error::Api(status) if status.code == 409)
}

#[async_trait]
impl BuildProvider for K8sBuildProvider {
    async fn push_credentials(&self) -> Result<Option<Vec<u8>>, ProviderError> {
        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), &self.config.namespace);
        let secret = api_call(
            "read the push Secret",
            secrets.get_opt(&self.config.push_secret),
        )
        .await?;
        Ok(secret
            .and_then(|secret| secret.data)
            .and_then(|mut data| data.remove(".dockerconfigjson"))
            .map(|bytes| bytes.0))
    }

    async fn create(&self, spec: &BuildPodSpec) -> Result<(), ProviderError> {
        let invalid = |e: BuildRenderError| ProviderError::InvalidSpec(e.to_string());
        let pod = render_pod(spec, &self.config, &self.instance).map_err(invalid)?;
        let name = pod.metadata.name.clone().unwrap_or_default();
        let pods = self.api();
        let created =
            match tokio::time::timeout(K8S_API_TIMEOUT, pods.create(&PostParams::default(), &pod))
                .await
            {
                Ok(Ok(created)) => created,
                // Another replica created it: the build is on its way.
                Ok(Err(err)) if already_exists(&err) => return Ok(()),
                Ok(Err(err)) => {
                    return Err(ProviderError::Backend(format!(
                        "failed to create pod `{name}`: {err}"
                    )));
                }
                Err(_) => {
                    return Err(ProviderError::Backend(format!(
                        "timeout trying to create pod `{name}`"
                    )));
                }
            };
        // The pod owns its ConfigMap (the control plane may create but not patch ConfigMaps);
        // the kubelet mounts the volume as soon as the ConfigMap exists.
        let owner = OwnerReference {
            api_version: "v1".to_owned(),
            kind: "Pod".to_owned(),
            name: name.clone(),
            uid: created.metadata.uid.clone().unwrap_or_default(),
            ..Default::default()
        };
        let config_map =
            render_context(spec, &self.instance, &self.config.namespace, owner).map_err(invalid)?;
        let maps: Api<ConfigMap> = Api::namespaced(self.client.clone(), &self.config.namespace);
        let stored = tokio::time::timeout(
            K8S_API_TIMEOUT,
            maps.create(&PostParams::default(), &config_map),
        )
        .await;
        match stored {
            Ok(Ok(_)) => {}
            Ok(Err(err)) if already_exists(&err) => {}
            other => {
                // Without its context the pod would wait for its deadline.
                self.delete(spec.build_id).await.ok();
                return Err(ProviderError::Backend(match other {
                    Ok(Err(err)) => format!("failed to create ConfigMap `{name}`: {err}"),
                    _ => format!("timeout trying to create ConfigMap `{name}`"),
                }));
            }
        }
        info!(build = %spec.build_id, pod = %name, "build pod created");
        Ok(())
    }

    async fn delete(&self, build: ImageBuildId) -> Result<(), ProviderError> {
        let pods = self.api();
        for pod in self.pods_of(build).await? {
            let Some(name) = pod.metadata.name else {
                continue;
            };
            match tokio::time::timeout(
                K8S_API_TIMEOUT,
                pods.delete(&name, &DeleteParams::default()),
            )
            .await
            {
                Ok(Ok(_)) => info!(build = %build, pod = %name, "build pod deleted"),
                Ok(Err(kube::Error::Api(e))) if e.code == 404 => {}
                Ok(Err(e)) => {
                    return Err(ProviderError::Backend(format!(
                        "failed to delete pod `{name}`: {e}"
                    )));
                }
                Err(_) => {
                    return Err(ProviderError::Backend(format!(
                        "timeout deleting pod `{name}`"
                    )));
                }
            }
        }
        Ok(())
    }

    async fn pods(&self) -> Result<Vec<ImageBuildId>, ProviderError> {
        let selector = format!(
            "dark-factory.io/instance={},{BUILD_ID_LABEL}",
            self.instance
        );
        let list = api_call(
            "list build pods",
            self.api().list(&ListParams::default().labels(&selector)),
        )
        .await?;
        Ok(live_build_ids(&list.items))
    }

    fn events(&self) -> BoxStream<'static, BuildPodEvent> {
        BroadcastStream::new(self.events_tx.subscribe())
            .filter_map(|res| {
                future::ready(match res {
                    Ok(event) => Some(event),
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => {
                        warn!(skipped, "build event subscriber lagged; events were lost");
                        None
                    }
                })
            })
            .boxed()
    }

    async fn logs(
        &self,
        build: ImageBuildId,
        container: BuildContainer,
    ) -> Result<BoxStream<'static, Result<String, ProviderError>>, ProviderError> {
        let Some(name) = self.wait_for_container(build, container).await? else {
            return Ok(futures::stream::empty().boxed());
        };
        let params = LogParams {
            container: Some(container.as_str().to_owned()),
            follow: true,
            ..LogParams::default()
        };
        let reader = api_call("open the build log", self.api().log_stream(&name, &params)).await?;
        // `lines()` yields lines without their newline: a chunk is a line, the follower groups.
        Ok(reader
            .lines()
            .map(|line| {
                line.map(|line| line + "\n")
                    .map_err(|e| ProviderError::Backend(format!("reading the build log: {e}")))
            })
            .boxed())
    }
}

#[cfg(test)]
mod tests;

impl K8sBuildProvider {
    /// The name of the pod once `container` runs or has run; `None` when it never will: the pod is
    /// gone, or ended without starting the container.
    async fn wait_for_container(
        &self,
        build: ImageBuildId,
        container: BuildContainer,
    ) -> Result<Option<String>, ProviderError> {
        loop {
            let pods = self.pods_of(build).await?;
            let Some(pod) = pods.into_iter().next() else {
                return Ok(None);
            };
            let Some(name) = pod.metadata.name.clone() else {
                return Ok(None);
            };
            let status = pod.status.as_ref();
            let statuses = match container {
                BuildContainer::Builder => {
                    status.and_then(|s| s.init_container_statuses.as_deref())
                }
                BuildContainer::Pusher => status.and_then(|s| s.container_statuses.as_deref()),
            };
            let started = statuses
                .into_iter()
                .flatten()
                .find(|s| s.name == container.as_str())
                .and_then(|s| s.state.as_ref())
                .is_some_and(|state| state.running.is_some() || state.terminated.is_some());
            if started {
                return Ok(Some(name));
            }
            let ended = pod_outcome(&pod).is_some()
                || matches!(
                    status.and_then(|s| s.phase.as_deref()),
                    Some("Failed" | "Succeeded")
                );
            if ended {
                return Ok(None);
            }
            tokio::time::sleep(WAIT_FOR_CONTAINER).await;
        }
    }
}
