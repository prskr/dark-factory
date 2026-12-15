//! The Secrets of the suite's fake credentials (`setup secrets`): the ones the credential
//! references of the model provider and the MCP servers point at, in the release namespace, and
//! the keys the fake upstreams expect, in their namespace. All values come from [`crate::data`].

use serde_json::{Value, json};

use crate::data;

/// Secret of the fake Anthropic upstream: the key it expects (key `key`).
pub const FAKE_UPSTREAM_KEY_SECRET: &str = "fake-upstream-key";
/// Secret of the fake MCP server: the token it expects (key `token`).
pub const FAKE_MCP_TOKEN_SECRET: &str = "fake-mcp-token";

/// A `v1` `List` of the Secrets for `kubectl apply -f -`; `namespace` is the release namespace.
pub fn manifest(namespace: &str) -> Value {
    let items = vec![
        secret(
            namespace,
            data::MODEL_CREDENTIAL_SECRET,
            data::MODEL_CREDENTIAL_KEY,
            data::MODEL_API_KEY,
        ),
        secret(
            namespace,
            data::MCP_CREDENTIAL_SECRET,
            data::MCP_CREDENTIAL_KEY,
            data::MCP_TOKEN,
        ),
        secret(
            namespace,
            data::MCP_OAUTH_SECRET_NAME,
            "secret",
            data::MCP_OAUTH_CLIENT_SECRET,
        ),
        secret(
            data::FAKE_UPSTREAM_NAMESPACE,
            FAKE_UPSTREAM_KEY_SECRET,
            "key",
            data::MODEL_API_KEY,
        ),
        secret(
            data::FAKE_UPSTREAM_NAMESPACE,
            FAKE_MCP_TOKEN_SECRET,
            "token",
            data::MCP_TOKEN,
        ),
        push_secret(),
    ];
    json!({ "apiVersion": "v1", "kind": "List", "items": items })
}

/// The push Secret of the image builds in the build namespace: a `kubernetes.io/dockerconfigjson`
/// with a made-up credential. The fake pusher reads nothing from it; a build pod needs it because
/// the pod mounts it (`imageBuild.pushSecret` of `deploy/values-e2e.yaml`).
fn push_secret() -> Value {
    let config = json!({ "auths": { "registry.e2e.test": { "auth": "ZTJlOmUyZQ==" } } });
    json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "type": "kubernetes.io/dockerconfigjson",
        "metadata": {
            "name": data::IMAGE_BUILD_PUSH_SECRET,
            "namespace": data::IMAGE_BUILD_NAMESPACE,
        },
        "stringData": { ".dockerconfigjson": config.to_string() },
    })
}

fn secret(namespace: &str, name: &str, key: &str, value: &str) -> Value {
    let mut data = serde_json::Map::new();
    data.insert(key.to_owned(), value.into());
    json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "metadata": { "name": name, "namespace": namespace },
        "stringData": data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secrets_carry_the_values_of_the_suite() {
        let manifest = manifest("df-e2e");

        let items: Vec<(&str, &str, Value)> = manifest["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["metadata"]["namespace"].as_str().unwrap(),
                    item["metadata"]["name"].as_str().unwrap(),
                    item["stringData"].clone(),
                )
            })
            .collect();
        assert_eq!(
            items,
            [
                (
                    "df-e2e",
                    "fake-llm-key",
                    json!({ "key": "e2e-model-api-key" })
                ),
                ("df-e2e", "fake-mcp-key", json!({ "key": "e2e-mcp-token" })),
                (
                    "df-e2e",
                    "fake-mcp-oauth",
                    json!({ "secret": "e2e-oauth-client-secret" })
                ),
                (
                    "fake-upstream",
                    "fake-upstream-key",
                    json!({ "key": "e2e-model-api-key" })
                ),
                (
                    "fake-upstream",
                    "fake-mcp-token",
                    json!({ "token": "e2e-mcp-token" })
                ),
                (
                    "dark-factory-builds",
                    "df-push",
                    json!({ ".dockerconfigjson": r#"{"auths":{"registry.e2e.test":{"auth":"ZTJlOmUyZQ=="}}}"# })
                ),
            ]
        );
        assert_eq!(manifest["kind"], "List");
        assert_eq!(
            manifest["items"][5]["type"],
            "kubernetes.io/dockerconfigjson"
        );
    }
}
