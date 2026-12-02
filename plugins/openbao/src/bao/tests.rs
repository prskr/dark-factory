use std::cell::RefCell;
use std::collections::VecDeque;

use super::*;

/// Answers with the queued responses and records the requests.
struct Scripted {
    answers: RefCell<VecDeque<Result<Response, Failure>>>,
    requests: RefCell<Vec<(Method, String)>>,
}

impl Scripted {
    fn new(answers: Vec<Response>) -> Self {
        Self {
            answers: RefCell::new(answers.into_iter().map(Ok).collect()),
            requests: RefCell::new(Vec::new()),
        }
    }
}

impl Transport for Scripted {
    fn send(
        &self,
        method: Method,
        path: &str,
        _headers: &[(&str, &str)],
        _body: Option<&[u8]>,
    ) -> Result<Response, Failure> {
        self.requests.borrow_mut().push((method, path.to_owned()));
        self.answers
            .borrow_mut()
            .pop_front()
            .expect("an answer for every request")
    }
}

fn answer(status: u16, body: &str) -> Response {
    Response {
        status,
        body: body.as_bytes().to_vec(),
    }
}

fn settings(pairs: &[(&str, &str)]) -> Result<Settings, Failure> {
    Settings::read(|name| {
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| (*v).to_owned())
    })
}

fn reference() -> Reference {
    Reference::parse("bao://secret/df/a#token").unwrap()
}

fn client(transport: &Scripted) -> Bao<'_, Scripted> {
    Bao::login(
        transport,
        settings(&[("auth-method", "token"), ("token", "s.TOKEN")]).unwrap(),
    )
    .unwrap()
}

#[test]
fn login_settings_name_the_missing_or_unknown_setting_and_never_a_value() {
    let missing = [
        (vec![], "auth-method"),
        (vec![("auth-method", "token")], "token"),
        (vec![("auth-method", "kubernetes"), ("jwt", "j")], "role"),
        (vec![("auth-method", "kubernetes"), ("role", "r")], "jwt"),
        (vec![("auth-method", "approle")], "auth-method"),
    ];
    for (pairs, setting) in missing {
        let Err(Failure::Config(message)) = settings(&pairs) else {
            panic!("{pairs:?}");
        };
        assert!(message.contains(&format!("`{setting}`")), "{message}");
        assert!(!message.contains("approle"), "{message}");
    }
    let kubernetes = settings(&[
        ("auth-method", "kubernetes"),
        ("role", "dark-factory"),
        ("jwt", "j"),
    ])
    .unwrap();
    assert_eq!(
        kubernetes.auth,
        Auth::Kubernetes {
            role: "dark-factory".into(),
            jwt: "j".into(),
            mount: "kubernetes".into()
        }
    );
}

#[test]
fn a_token_login_sends_no_request() {
    let transport = Scripted::new(vec![]);
    client(&transport);
    assert!(transport.requests.borrow().is_empty());
}

#[test]
fn error_messages_carry_the_status_only_never_a_value_token_or_body() {
    let secret_body = r#"{"errors":["s.TOKEN value-of-the-secret"],"data":{"data":{"token":"value-of-the-secret"}}}"#;
    let cases = [
        (403, "unauthorized"),
        (429, "unavailable"),
        (503, "unavailable"),
        (418, "internal"),
    ];
    for (status, kind) in cases {
        let transport = Scripted::new(vec![answer(status, secret_body)]);
        let failure = client(&transport).get(&reference()).unwrap_err();
        let text = format!("{failure:?}");
        assert!(
            !text.contains("s.TOKEN") && !text.contains("value-of-the-secret"),
            "{status}: {text}"
        );
        assert!(text.to_lowercase().contains(kind), "{status}: {text}");
    }
}

#[test]
fn a_secret_that_is_not_there_is_not_found_and_a_non_string_field_is_internal() {
    let transport = Scripted::new(vec![answer(404, r#"{"errors":[]}"#)]);
    assert_eq!(client(&transport).get(&reference()), Err(Failure::NotFound));

    let body = r#"{"data":{"data":{"token":7},"metadata":{"version":1}}}"#;
    let transport = Scripted::new(vec![answer(200, body)]);
    assert!(matches!(
        client(&transport).get(&reference()),
        Err(Failure::Internal(_))
    ));
}

#[test]
fn a_write_conflict_that_is_not_check_and_set_is_an_error_not_a_race() {
    let transport = Scripted::new(vec![answer(
        400,
        r#"{"errors":["permission denied by policy"]}"#,
    )]);
    let failure = client(&transport)
        .create_if_absent(&reference(), "v")
        .unwrap_err();
    assert!(matches!(failure, Failure::Internal(_)), "{failure:?}");
}
