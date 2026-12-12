//! Message size limits of the runtime's channel client.

use df_proto::agent::v1::{
    AgentMessage, Assign, Continuation, ControlMessage, Hello, agent_message, control_message,
};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;

use crate::connection::{TlsFiles, connect_channel};
use crate::test_harness::{MockControlPlane, TestPki};

#[tokio::test]
async fn the_runtime_client_receives_an_assign_with_a_5_mib_session_state() {
    let server_name = "control-plane.darkfactory.local";
    let pki = TestPki::generate(server_name).expect("pki generation failed");
    let mut server =
        MockControlPlane::start(&pki.server_cert_pem, &pki.server_key_pem, &pki.ca_cert_pem)
            .await
            .expect("server start failed");
    let temp_dir = tempfile::tempdir().expect("tempdir");
    pki.write_client_tls_dir(temp_dir.path())
        .expect("write certs");
    let tls_files = TlsFiles::load_from_dir(temp_dir.path()).expect("load certs");

    let mut client = connect_channel(&format!("https://{}", server.addr), server_name, &tls_files)
        .await
        .expect("client connect failed");
    let (out_tx, out_rx) = tokio::sync::mpsc::channel(10);
    let mut in_stream = client
        .connect(ReceiverStream::new(out_rx))
        .await
        .expect("connect rpc failed")
        .into_inner();
    out_tx
        .send(AgentMessage {
            seq: 0,
            body: Some(agent_message::Body::Hello(Hello::default())),
        })
        .await
        .expect("send hello");
    server.recv_agent_message().await.expect("hello");

    let assign = Assign {
        continuation: Some(Continuation {
            session_state: vec![7; 5 * 1024 * 1024].into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    server
        .send_control_message(ControlMessage {
            ack: 0,
            body: Some(control_message::Body::Assign(assign)),
        })
        .await
        .expect("server send assign");

    let received = in_stream
        .next()
        .await
        .expect("client received item")
        .expect("a 5 MiB message must not exceed the client's receive limit");
    let Some(control_message::Body::Assign(assign)) = received.body else {
        panic!("expected Assign, got {received:?}");
    };
    assert_eq!(
        assign
            .continuation
            .expect("continuation")
            .session_state
            .len(),
        5 * 1024 * 1024
    );
    server.shutdown();
}
