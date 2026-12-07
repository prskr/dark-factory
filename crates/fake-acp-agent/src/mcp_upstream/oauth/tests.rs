use super::*;

const HOST: &str = "fake-mcp.fake-upstream.svc:8081";
const MCP: &str = "/mcp/oauth-linear";
const REDIRECT: &str = "https://df.example.org/oauth/callback";
const RESOURCE: &str = "http://fake-mcp.fake-upstream.svc:8081/mcp/oauth-linear";

fn call(
    oauth: &OAuth,
    method: &Method,
    path: &str,
    query: &str,
    authorization: Option<&str>,
    body: &str,
) -> Reply {
    oauth.handle(&Req {
        method,
        path,
        query,
        host: HOST,
        authorization,
        body: body.as_bytes(),
    })
}

fn json_of(reply: &Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap_or_else(|_| panic!("JSON: {}", reply.body))
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (name, value) in pairs {
        serializer.append_pair(name, value);
    }
    serializer.finish()
}

fn verifier_and_challenge() -> (&'static str, String) {
    let verifier = "a-verifier-of-sufficient-length-0123456789";
    (
        verifier,
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
    )
}

/// Registers a client and runs the authorization request; returns the client ID and the code.
fn authorized(oauth: &OAuth, challenge: &str) -> (String, String, Reply) {
    let registered = call(
        oauth,
        &Method::POST,
        "/register",
        "",
        None,
        &json!({ "redirect_uris": [REDIRECT] }).to_string(),
    );
    let client = json_of(&registered)["client_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let query = form(&[
        ("response_type", "code"),
        ("client_id", &client),
        ("redirect_uri", REDIRECT),
        ("state", "st"),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("resource", RESOURCE),
    ]);
    let reply = call(oauth, &Method::GET, "/authorize", &query, None, "");
    let location = reply
        .headers
        .iter()
        .find(|(name, _)| *name == "location")
        .map_or_else(String::new, |(_, value)| value.clone());
    let code = url::Url::parse(&location)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(name, _)| name == "code")
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_default();
    (client, code, reply)
}

fn exchange(oauth: &OAuth, client: &str, code: &str, verifier: &str) -> Reply {
    call(
        oauth,
        &Method::POST,
        "/token",
        "",
        None,
        &form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", REDIRECT),
            ("client_id", client),
            ("resource", RESOURCE),
        ]),
    )
}

fn mcp_call(oauth: &OAuth, token: &str) -> Reply {
    call(
        oauth,
        &Method::POST,
        MCP,
        "",
        Some(&format!("Bearer {token}")),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(),
    )
}

#[test]
fn an_unauthenticated_call_gets_the_challenge_naming_the_metadata_of_its_path() {
    let oauth = OAuth::default();

    let reply = call(&oauth, &Method::POST, MCP, "", None, "{}");

    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let challenge = &reply.headers[0].1;
    assert!(
        challenge.contains(&format!(
            "resource_metadata=\"http://{HOST}/.well-known/oauth-protected-resource{MCP}\""
        )),
        "{challenge}"
    );
}

#[test]
fn the_metadata_names_the_resource_the_issuer_and_the_iss_support() {
    let oauth = OAuth::default();

    let resource = call(
        &oauth,
        &Method::GET,
        &format!("/.well-known/oauth-protected-resource{MCP}"),
        "",
        None,
        "",
    );
    let server = call(
        &oauth,
        &Method::GET,
        "/.well-known/oauth-authorization-server",
        "",
        None,
        "",
    );

    let resource = json_of(&resource);
    assert_eq!(resource["resource"], RESOURCE);
    assert_eq!(
        resource["authorization_servers"][0],
        format!("http://{HOST}")
    );
    let server = json_of(&server);
    assert_eq!(server["issuer"], format!("http://{HOST}"));
    assert_eq!(server["code_challenge_methods_supported"][0], "S256");
    assert_eq!(
        server["authorization_response_iss_parameter_supported"],
        true
    );
}

/// The variant `oauth-noiss-*` names an authorization server under `/noiss` that does not announce
/// RFC 9207 and sends no `iss` in the redirect.
#[test]
fn a_noiss_server_names_an_authorization_server_without_rfc_9207() {
    let oauth = OAuth::default();
    let mcp = "/mcp/oauth-noiss-kaneo";

    let resource = call(
        &oauth,
        &Method::GET,
        &format!("/.well-known/oauth-protected-resource{mcp}"),
        "",
        None,
        "",
    );
    let metadata = call(
        &oauth,
        &Method::GET,
        "/.well-known/oauth-authorization-server/noiss",
        "",
        None,
        "",
    );
    let registered = call(
        &oauth,
        &Method::POST,
        "/noiss/register",
        "",
        None,
        &json!({ "redirect_uris": [REDIRECT] }).to_string(),
    );
    let client = json_of(&registered)["client_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, challenge) = verifier_and_challenge();
    let redirect = call(
        &oauth,
        &Method::GET,
        "/noiss/authorize",
        &form(&[
            ("response_type", "code"),
            ("client_id", &client),
            ("redirect_uri", REDIRECT),
            ("state", "st"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]),
        None,
        "",
    );

    let issuer = format!("http://{HOST}/noiss");
    assert_eq!(json_of(&resource)["authorization_servers"][0], issuer);
    let metadata = json_of(&metadata);
    assert_eq!(metadata["issuer"], issuer);
    assert_eq!(metadata["token_endpoint"], format!("{issuer}/token"));
    assert!(
        metadata
            .get("authorization_response_iss_parameter_supported")
            .is_none(),
        "{metadata}"
    );
    let location = &redirect.headers[0].1;
    assert!(
        location.contains("code=") && location.contains("state=st") && !location.contains("iss="),
        "{location}"
    );
}

#[test]
fn a_code_with_the_right_verifier_gives_tokens_and_a_wrong_one_does_not() {
    let oauth = OAuth::default();
    let (verifier, challenge) = verifier_and_challenge();
    let (client, code, redirect) = authorized(&oauth, &challenge);
    let location = &redirect.headers[0].1;
    assert!(
        location.starts_with(REDIRECT)
            && location.contains("state=st")
            && location.contains(&format!("iss=http%3A%2F%2F{}", HOST.replace(':', "%3A"))),
        "{location}"
    );

    let wrong = exchange(&oauth, &client, &code, "not-the-verifier");
    // A code is used once, also when the verifier was wrong.
    let again = exchange(&oauth, &client, &code, verifier);
    let (client, code, _redirect) = authorized(&oauth, &challenge);
    let right = exchange(&oauth, &client, &code, verifier);

    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(right.status, StatusCode::OK);
    let tokens = json_of(&right);
    assert_eq!(
        mcp_call(&oauth, tokens["access_token"].as_str().unwrap()).status,
        StatusCode::OK
    );
}

#[test]
fn a_refresh_rotates_the_refresh_token() {
    let oauth = OAuth::default();
    let (verifier, challenge) = verifier_and_challenge();
    let (client, code, _redirect) = authorized(&oauth, &challenge);
    let tokens = json_of(&exchange(&oauth, &client, &code, verifier));
    let refresh = tokens["refresh_token"].as_str().unwrap().to_owned();
    let request = form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &refresh),
        ("resource", RESOURCE),
    ]);

    let first = call(&oauth, &Method::POST, "/token", "", None, &request);
    let replay = call(&oauth, &Method::POST, "/token", "", None, &request);

    assert_eq!(first.status, StatusCode::OK);
    let rotated = json_of(&first);
    assert_ne!(rotated["refresh_token"], tokens["refresh_token"]);
    assert_eq!(
        replay.status,
        StatusCode::BAD_REQUEST,
        "the old refresh token is spent"
    );
}

#[test]
fn revoke_all_ends_the_access_tokens_but_not_the_refresh_tokens() {
    let oauth = OAuth::default();
    let (verifier, challenge) = verifier_and_challenge();
    let (client, code, _redirect) = authorized(&oauth, &challenge);
    let tokens = json_of(&exchange(&oauth, &client, &code, verifier));
    let access = tokens["access_token"].as_str().unwrap();
    assert_eq!(mcp_call(&oauth, access).status, StatusCode::OK);

    call(&oauth, &Method::POST, "/revoke-all", "", None, "");

    assert_eq!(mcp_call(&oauth, access).status, StatusCode::UNAUTHORIZED);
    let refreshed = call(
        &oauth,
        &Method::POST,
        "/token",
        "",
        None,
        &form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", tokens["refresh_token"].as_str().unwrap()),
        ]),
    );
    assert_eq!(refreshed.status, StatusCode::OK);
    let new_access = json_of(&refreshed)["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(mcp_call(&oauth, &new_access).status, StatusCode::OK);
}

#[test]
fn client_credentials_need_the_basic_secret_and_a_resource_and_give_no_refresh_token() {
    let oauth = OAuth::default();
    let basic = format!(
        "Basic {}",
        STANDARD.encode(format!(
            "{CLIENT_CREDENTIALS_ID}:{CLIENT_CREDENTIALS_SECRET}"
        ))
    );
    let wrong = format!("Basic {}", STANDARD.encode("dark-factory-e2e:wrong"));
    let body = form(&[("grant_type", "client_credentials"), ("resource", RESOURCE)]);

    let refused = call(&oauth, &Method::POST, "/token", "", Some(&wrong), &body);
    let no_resource = call(
        &oauth,
        &Method::POST,
        "/token",
        "",
        Some(&basic),
        &form(&[("grant_type", "client_credentials")]),
    );
    let granted = call(&oauth, &Method::POST, "/token", "", Some(&basic), &body);

    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert_eq!(json_of(&refused)["error"], "invalid_client");
    assert_eq!(no_resource.status, StatusCode::BAD_REQUEST);
    let token = json_of(&granted);
    assert_eq!(token["expires_in"], 300);
    assert!(token.get("refresh_token").is_none());
    assert_eq!(
        mcp_call(&oauth, token["access_token"].as_str().unwrap()).status,
        StatusCode::OK
    );
}
