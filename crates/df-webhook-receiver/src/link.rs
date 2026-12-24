//! The link the control plane leader dials: one stream at a time, over which the receiver sends
//! events and status and gets routes and acks.

mod session;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use df_proto::webhook::v1::webhook_receiver_server::WebhookReceiver;
use df_proto::webhook::v1::{ControlMessage, ReceiverMessage};
use futures::Stream;
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};

use crate::auth::Verifier;
use crate::intake::Intake;

/// Outbound buffer of a stream; the window bounds what is really in flight.
const OUTBOUND_BUFFER: usize = 16;

/// Settings of the delivery.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Delivery {
    /// Unacked events at most.
    pub(crate) in_flight: usize,
    /// Reported in `Status`.
    pub(crate) retention_max_age: Duration,
    /// Reported in `Status`.
    pub(crate) retention_max_bytes: u64,
}

/// The state shared by the gRPC service and its sessions.
pub(crate) struct Link {
    intake: Arc<Intake>,
    verifier: Verifier,
    delivery: Delivery,
    /// Set once shutdown started: no new stream.
    stopping: AtomicBool,
    /// The task of the current session.
    session: Mutex<Option<JoinHandle<()>>>,
    connected: AtomicBool,
}

impl Link {
    pub(crate) fn new(intake: Arc<Intake>, verifier: Verifier, delivery: Delivery) -> Arc<Self> {
        Arc::new(Self {
            intake,
            verifier,
            delivery,
            stopping: AtomicBool::new(false),
            session: Mutex::new(None),
            connected: AtomicBool::new(false),
        })
    }

    /// Whether a control plane holds a stream.
    pub(crate) fn connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    /// Refuses new streams from now on.
    pub(crate) fn refuse_new(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }

    /// Ends the current session and waits for its task.
    pub(crate) async fn end_session(&self) {
        self.stop_task(&mut *self.session.lock().await).await;
    }

    async fn stop_task(&self, session: &mut Option<JoinHandle<()>>) {
        let Some(task) = session.take() else {
            return;
        };
        // Cancels the session even while it waits to send to a peer that does not read.
        task.abort();
        if let Err(error) = task.await
            && error.is_panic()
        {
            tracing::warn!(%error, "session task panicked");
        }
        self.disconnected();
    }

    fn disconnected(&self) {
        if self.connected.swap(false, Ordering::SeqCst) {
            tracing::info!("control plane disconnected");
        }
    }

    /// Runs the delivery over one stream, replacing the one before.
    pub(crate) async fn start_session<S>(
        self: &Arc<Self>,
        inbound: S,
        outbound: mpsc::Sender<Result<ReceiverMessage, Status>>,
    ) where
        S: Stream<Item = Result<ControlMessage, Status>> + Send + Unpin + 'static,
    {
        let mut session = self.session.lock().await;
        self.stop_task(&mut session).await;
        // Shutdown may have ended the sessions while this stream was being opened.
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        tracing::info!("control plane connected");
        self.connected.store(true, Ordering::SeqCst);
        let link = self.clone();
        *session = Some(tokio::spawn(async move {
            session::run(&link, inbound, outbound).await;
            link.disconnected();
        }));
    }
}

/// The gRPC service of a [`Link`].
pub(crate) struct Service(pub(crate) Arc<Link>);

#[tonic::async_trait]
impl WebhookReceiver for Service {
    type ConnectStream = ReceiverStream<Result<ReceiverMessage, Status>>;

    async fn connect(
        &self,
        request: Request<Streaming<ControlMessage>>,
    ) -> Result<Response<Self::ConnectStream>, Status> {
        let link = &self.0;
        if link.stopping.load(Ordering::SeqCst) {
            return Err(Status::unavailable("shutting down"));
        }
        let token = request
            .metadata()
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or_else(|| Status::unauthenticated("no bearer token"))?;
        let now = jiff::Timestamp::now().as_second();
        link.verifier.verify(token, now).map_err(|error| {
            tracing::warn!(%error, "control plane token refused");
            Status::unauthenticated(error.to_string())
        })?;
        let (outbound, messages) = mpsc::channel(OUTBOUND_BUFFER);
        link.start_session(request.into_inner(), outbound).await;
        Ok(Response::new(ReceiverStream::new(messages)))
    }
}

#[cfg(test)]
mod tests;
