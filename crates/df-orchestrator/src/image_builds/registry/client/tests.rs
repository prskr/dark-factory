//! Tests of the OCI delete client against an in-process HTTP stub (design D5, D9).

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response};
use axum::routing::any;
use base64::Engine as _;
use tokio::net::TcpListener;

use super::super::{credential_for_host, image_repository};
use super::*;

const DIGEST: &str = "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

/// A request the stub received.
#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    uri: String,
    authorization: Option<String>,
    accept: Option<String>,
}

/// The scripted answer of one request; `Hang` never answers, `CutBody` answers 200 with a body
/// that fails part-way through the read.
enum Answer {
    Respond {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    },
    CutBody,
    Hang,
}

fn respond(status: u16, body: &str) -> Answer {
    Answer::Respond {
        status,
        headers: Vec::new(),
        body: body.to_owned(),
    }
}

fn challenge(header: &str) -> Answer {
    Answer::Respond {
        status: 401,
        headers: vec![("www-authenticate".to_owned(), header.to_owned())],
        body: String::new(),
    }
}

struct StubInner {
    answers: Mutex<VecDeque<Answer>>,
    seen: Mutex<Vec<Recorded>>,
}

/// An in-process registry stub on loopback: answers each request with the next scripted answer
/// and records every request.
struct Stub {
    inner: Arc<StubInner>,
    addr: SocketAddr,
}

impl Stub {
    async fn start() -> Self {
        let inner = Arc::new(StubInner {
            answers: Mutex::new(VecDeque::new()),
            seen: Mutex::new(Vec::new()),
        });
        let app = Router::new()
            .fallback(any(answer))
            .with_state(inner.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { inner, addr }
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.addr.port())
    }

    fn push(&self, answer: Answer) {
        self.inner.answers.lock().unwrap().push_back(answer);
    }

    fn seen(&self) -> Vec<Recorded> {
        self.inner.seen.lock().unwrap().clone()
    }
}

async fn answer(State(inner): State<Arc<StubInner>>, request: Request<Body>) -> Response<Body> {
    let (parts, _body) = request.into_parts();
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    inner.seen.lock().unwrap().push(Recorded {
        method: parts.method.to_string(),
        uri: parts.uri.to_string(),
        authorization: header("authorization"),
        accept: header("accept"),
    });
    let answer = { inner.answers.lock().unwrap().pop_front() };
    match answer {
        Some(Answer::Respond {
            status,
            headers,
            body,
        }) => {
            let mut builder = Response::builder().status(status);
            for (key, value) in headers {
                builder = builder.header(key, value);
            }
            builder.body(Body::from(body)).unwrap()
        }
        Some(Answer::CutBody) => {
            let stream = futures::stream::iter([
                Ok(r#"{"token":"to"#.to_owned()),
                Err(std::io::Error::other("the body is cut short")),
            ]);
            Response::builder()
                .status(200)
                .body(Body::from_stream(stream))
                .unwrap()
        }
        // No answer scripted, or `Hang`: never answer.
        _ => std::future::pending::<Response<Body>>().await,
    }
}

/// The push credential of the stub's host: user `user`, password `s3cret-pw`.
fn credential(host: &str) -> PushCredential {
    let config =
        format!(r#"{{"auths":{{"{host}":{{"username":"user","password":"s3cret-pw"}}}}}}"#);
    credential_for_host(config.as_bytes(), host)
        .unwrap()
        .expect("a credential for the host")
}

fn basic_auth() -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("user:s3cret-pw")
    )
}

/// A client that reaches the stub over `http`; `realm_scheme` is the token realm policy under
/// test (`https` is the production policy).
fn client(realm_scheme: &'static str) -> OciRegistryClient {
    OciRegistryClient::with_schemes("http", realm_scheme, Duration::from_secs(5)).unwrap()
}

/// Deletes the image of `image_ref`, as the retention scan does: host and repository from the
/// recorded `image_ref`.
async fn delete_image_ref(client: &OciRegistryClient, image_ref: &str) -> DeleteOutcome {
    let image = image_repository(image_ref).expect("a host and repository");
    client
        .delete_manifest(
            &image.host,
            &image.repository,
            DIGEST,
            &credential(&image.host),
        )
        .await
}

#[tokio::test]
async fn registry_deletes_the_image_with_the_basic_handshake() {
    let stub = Stub::start().await;
    stub.push(challenge(r#"Basic realm="https://registry.example.org""#));
    stub.push(respond(202, ""));

    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

    assert_eq!(outcome, DeleteOutcome::Deleted);
    let seen = stub.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    // The first delete goes without credentials, to the path of the recorded image_ref.
    assert_eq!(seen[0].method, "DELETE");
    assert_eq!(seen[0].uri, format!("/v2/df/df/manifests/{DIGEST}"));
    assert_eq!(seen[0].authorization, None);
    assert!(
        seen[0].accept.as_deref().is_some_and(|accept| accept
            .contains("application/vnd.oci.image.manifest.v1+json")
            && accept.contains("application/vnd.docker.distribution.manifest.v2+json")),
        "{:?}",
        seen[0].accept
    );
    // The challenge is answered with the Basic credential.
    assert_eq!(seen[1].method, "DELETE");
    assert_eq!(
        seen[1].authorization.as_deref(),
        Some(basic_auth().as_str())
    );
}

#[tokio::test]
async fn registry_deletes_the_image_with_the_bearer_handshake() {
    for token_field in ["token", "access_token"] {
        let stub = Stub::start().await;
        let realm = format!("http://{}/token", stub.host());
        stub.push(challenge(&format!(
            r#"Bearer realm="{realm}",service="registry.example.org",scope="repository:df/df:delete""#
        )));
        stub.push(respond(200, &format!(r#"{{"{token_field}":"the-token"}}"#)));
        stub.push(respond(202, ""));

        let outcome =
            delete_image_ref(&client("http"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

        assert_eq!(outcome, DeleteOutcome::Deleted, "{token_field}");
        let seen = stub.seen();
        assert_eq!(seen.len(), 3, "{token_field}: {seen:?}");
        // The token request carries the Basic credential and the constructed scope.
        assert_eq!(seen[1].method, "GET", "{token_field}");
        let url = Url::parse(&format!("http://{}{}", stub.host(), seen[1].uri)).unwrap();
        let pairs: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(
            pairs.get("service").map(String::as_str),
            Some("registry.example.org"),
            "{token_field}"
        );
        assert_eq!(
            pairs.get("scope").map(String::as_str),
            Some("repository:df/df:delete"),
            "{token_field}"
        );
        assert_eq!(
            seen[1].authorization.as_deref(),
            Some(basic_auth().as_str()),
            "{token_field}"
        );
        // The delete is repeated with the bearer token.
        assert_eq!(seen[2].method, "DELETE", "{token_field}");
        assert_eq!(
            seen[2].authorization.as_deref(),
            Some("Bearer the-token"),
            "{token_field}"
        );
    }
}

#[tokio::test]
async fn a_registry_without_delete_support_is_refused() {
    let long_message = "x".repeat(300);
    let cases = [
        (
            "405 with the registry's error message",
            405,
            r#"{"errors":[{"code":"UNSUPPORTED","message":"The operation is unsupported."}]}"#
                .to_owned(),
            "405 Method Not Allowed: The operation is unsupported.".to_owned(),
        ),
        (
            "405 without a body",
            405,
            String::new(),
            "405 Method Not Allowed".to_owned(),
        ),
        (
            "an UNSUPPORTED error code on another 4xx",
            400,
            r#"{"errors":[{"code":"UNSUPPORTED","message":"delete is unsupported"}]}"#.to_owned(),
            "400 Bad Request: delete is unsupported".to_owned(),
        ),
        (
            "a refusal truncated to 200 characters",
            405,
            format!(r#"{{"errors":[{{"code":"UNSUPPORTED","message":"{long_message}"}}]}}"#),
            format!(
                "405 Method Not Allowed: {}",
                "x".repeat(200 - "405 Method Not Allowed: ".len())
            ),
        ),
    ];
    for (name, status, body, expected) in cases {
        let stub = Stub::start().await;
        stub.push(respond(status, &body));

        let outcome =
            delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

        assert_eq!(outcome, DeleteOutcome::Refused(expected), "{name}");
    }
}

#[tokio::test]
async fn an_image_already_gone_counts_as_deleted() {
    for status in [200, 202, 404] {
        let stub = Stub::start().await;
        stub.push(respond(status, ""));

        let outcome =
            delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

        assert_eq!(outcome, DeleteOutcome::Deleted, "{status}");
    }
}

#[tokio::test]
async fn a_registry_not_reachable_is_unavailable() {
    // Transport error: nothing listens on the port.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    drop(listener);
    let outcome = client("https")
        .delete_manifest(&host, "df/df", DIGEST, &credential(&host))
        .await;
    assert!(
        matches!(outcome, DeleteOutcome::Unavailable(_)),
        "{outcome:?}"
    );

    // A 5xx answer.
    let stub = Stub::start().await;
    stub.push(respond(500, ""));
    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;
    assert!(
        matches!(outcome, DeleteOutcome::Unavailable(_)),
        "{outcome:?}"
    );

    // A 5xx answer with an `UNSUPPORTED` error body: the code counts only on a 4xx answer
    // (design D5), so this stays `Unavailable`.
    let stub = Stub::start().await;
    stub.push(respond(
        500,
        r#"{"errors":[{"code":"UNSUPPORTED","message":"The operation is unsupported."}]}"#,
    ));
    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;
    assert!(
        matches!(outcome, DeleteOutcome::Unavailable(_)),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_rejected_credential_is_a_config_fault() {
    // 401 after the Basic credential was sent.
    let stub = Stub::start().await;
    stub.push(challenge(r#"Basic realm="https://registry.example.org""#));
    stub.push(respond(401, ""));
    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;
    assert!(
        matches!(outcome, DeleteOutcome::ConfigFault(_)),
        "{outcome:?}"
    );
    assert_eq!(stub.seen().len(), 2, "{:?}", stub.seen());

    // The token endpoint refuses the credential (403): no delete with a token is sent.
    let stub = Stub::start().await;
    let realm = format!("http://{}/token", stub.host());
    stub.push(challenge(&format!(
        r#"Bearer realm="{realm}",service="registry.example.org""#
    )));
    stub.push(respond(403, ""));
    let outcome =
        delete_image_ref(&client("http"), &format!("{}/df/df:ab12cd-2", stub.host())).await;
    assert!(
        matches!(outcome, DeleteOutcome::ConfigFault(_)),
        "{outcome:?}"
    );
    assert_eq!(stub.seen().len(), 2, "{:?}", stub.seen());

    // A 403 from the registry itself (error code `DENIED`: a valid credential without the delete
    // right, verified on Zot in task 1.1) is a config fault too, not a refusal: the operator can
    // fix the credential's rights, so nothing is recorded and the next scan tries again.
    let stub = Stub::start().await;
    stub.push(respond(
        403,
        r#"{"errors":[{"code":"DENIED","message":"requested access to the resource is denied"}]}"#,
    ));
    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;
    assert!(
        matches!(outcome, DeleteOutcome::ConfigFault(_)),
        "{outcome:?}"
    );

    // No outcome text contains the password.
    let stub = Stub::start().await;
    stub.push(challenge(r#"Basic realm="https://registry.example.org""#));
    stub.push(respond(401, ""));
    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;
    let text = format!("{outcome:?}");
    assert!(!text.contains("s3cret-pw"), "{text}");
}

#[tokio::test]
async fn a_token_answer_whose_body_fails_to_read_is_unavailable() {
    // The token endpoint answers 200, but the body fails part-way through the read: like a send
    // error this is `Unavailable` (retried at the next scan), not a configuration fault.
    let stub = Stub::start().await;
    let realm = format!("http://{}/token", stub.host());
    stub.push(challenge(&format!(
        r#"Bearer realm="{realm}",service="registry.example.org""#
    )));
    stub.push(Answer::CutBody);

    let outcome =
        delete_image_ref(&client("http"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

    assert!(
        matches!(outcome, DeleteOutcome::Unavailable(_)),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn an_http_token_realm_is_a_config_fault() {
    // The production realm policy (https); the registry scheme is http only to reach the stub.
    let stub = Stub::start().await;
    let realm = format!("http://{}/token", stub.host());
    stub.push(challenge(&format!(
        r#"Bearer realm="{realm}",service="registry.example.org""#
    )));

    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

    assert!(
        matches!(outcome, DeleteOutcome::ConfigFault(_)),
        "{outcome:?}"
    );
    // The credential never went to the plain-http realm: only the anonymous delete was sent.
    assert_eq!(stub.seen().len(), 1, "{:?}", stub.seen());
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let stub = Stub::start().await;
    stub.push(Answer::Respond {
        status: 302,
        headers: vec![("location".to_owned(), "/elsewhere".to_owned())],
        body: String::new(),
    });

    let outcome =
        delete_image_ref(&client("https"), &format!("{}/df/df:ab12cd-2", stub.host())).await;

    assert!(
        matches!(outcome, DeleteOutcome::ConfigFault(_)),
        "{outcome:?}"
    );
    assert_eq!(
        stub.seen().len(),
        1,
        "the redirect target was requested: {:?}",
        stub.seen()
    );
}

#[tokio::test(start_paused = true)]
async fn a_registry_that_does_not_answer_times_out_after_30_seconds() {
    let stub = Stub::start().await;
    stub.push(Answer::Hang);
    let client = OciRegistryClient::with_schemes("http", "https", REQUEST_TIMEOUT).unwrap();

    let started = tokio::time::Instant::now();
    let outcome = delete_image_ref(&client, &format!("{}/df/df:ab12cd-2", stub.host())).await;
    let elapsed = started.elapsed();

    assert!(
        matches!(outcome, DeleteOutcome::Unavailable(_)),
        "{outcome:?}"
    );
    assert_eq!(elapsed, REQUEST_TIMEOUT);
}

#[test]
fn the_request_timeout_is_30_seconds() {
    assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(30));
}
