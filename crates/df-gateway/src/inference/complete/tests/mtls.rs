//! Who may call `Complete`: the control plane's certificate only, over the real mTLS port.

use df_proto::inference::v1::CompleteRequest;
use df_proto::inference::v1::inference_client::InferenceClient;
use df_tls::testing::TestPki;
use df_tls::{TlsReloader, mtls_incoming};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::Code;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};

use super::{Route, setup};
use crate::flow::FlowLog;
use crate::inference::testing::FakeUpstream;
use crate::link::{GrpcConnector, MtlsConnector};
use crate::tail::serve;
use df_proto::gateway::v1 as pb;

const CONTROL_PLANE: &str = "df-control-plane";
const GATEWAY: &str = "df-gateway";

fn call() -> CompleteRequest {
    CompleteRequest {
        instructions: "Write a title.".into(),
        input: "data".into(),
        max_output_tokens: 100,
        caller: None,
    }
}

/// A gateway on mTLS with `Complete` served for `CONTROL_PLANE`, in front of the fake upstream.
async fn gateway(pki: &TestPki, upstream: &FakeUpstream) -> std::net::SocketAddr {
    let dir = tempfile::tempdir().unwrap();
    let files = pki.write_peer_tls(dir.path(), GATEWAY).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let incoming = mtls_incoming(listener, TlsReloader::load(&files).await.unwrap());
    let service = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );
    tokio::spawn(async move {
        let _keep = (dir, service.policy);
        serve(
            std::sync::Arc::new(FlowLog::new(1)),
            incoming,
            Some(CONTROL_PLANE.into()),
            Some(service.service),
            std::future::pending(),
        )
        .await
        .ok();
    });
    addr
}

#[tokio::test]
async fn the_control_plane_certificate_may_call_complete() {
    let (pki, upstream) = (TestPki::new().unwrap(), FakeUpstream::start().await);
    let addr = gateway(&pki, &upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let files = pki.write_peer_tls(dir.path(), CONTROL_PLANE).unwrap();
    let channel = MtlsConnector::new(files, GATEWAY)
        .connect(&addr.to_string())
        .await
        .unwrap();

    let reply = InferenceClient::new(channel)
        .complete(call())
        .await
        .unwrap();

    assert_eq!(reply.into_inner().text, "hello");
}

#[tokio::test]
async fn a_sandbox_pod_certificate_of_the_instance_ca_is_denied_and_no_upstream_is_contacted() {
    let (pki, upstream) = (TestPki::new().unwrap(), FakeUpstream::start().await);
    let addr = gateway(&pki, &upstream).await;
    let pod = pki
        .pod_client("spiffe://dark-factory/ns/sb/pod/run/uid")
        .unwrap();
    let tls = ClientTlsConfig::new()
        .ca_certificate(Certificate::from_pem(&pki.ca_pem))
        .identity(Identity::from_pem(pod.cert_pem, pod.key_pem))
        .domain_name(GATEWAY);
    let channel: Channel = Endpoint::from_shared(format!("https://{addr}"))
        .unwrap()
        .tls_config(tls)
        .unwrap()
        .connect()
        .await
        .unwrap();

    let status = InferenceClient::new(channel)
        .complete(call())
        .await
        .unwrap_err();

    assert_eq!(status.code(), Code::PermissionDenied);
    assert!(upstream.requests().is_empty());
}

#[tokio::test]
async fn a_gateway_without_a_control_plane_name_does_not_serve_complete() {
    let upstream = FakeUpstream::start().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );
    tokio::spawn(async move {
        let _keep = service.policy;
        serve(
            std::sync::Arc::new(FlowLog::new(1)),
            TcpListenerStream::new(listener),
            None,
            Some(service.service),
            std::future::pending(),
        )
        .await
        .ok();
    });
    let channel = Endpoint::from_shared(format!("http://{addr}"))
        .unwrap()
        .connect()
        .await
        .unwrap();

    let status = InferenceClient::new(channel)
        .complete(call())
        .await
        .unwrap_err();

    assert_eq!(status.code(), Code::Unimplemented);
    assert!(upstream.requests().is_empty());
}
