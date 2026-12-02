//! The `OpenBao` API calls of the four operations: KV version 2, always with check-and-set.
//!
//! Messages never contain values, tokens or response bodies: only the status of a request.

use serde_json::{Map, Value, json};

use crate::Failure;
use crate::reference::Reference;

/// Retries of a delete whose check-and-set lost against another writer.
const DELETE_ATTEMPTS: usize = 3;

/// HTTP methods the plugin uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Post,
}

/// What came back: the status and the body, which only this module reads.
pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

/// Sends requests to the `OpenBao` server of `base-url`; transport failures are `unavailable`.
pub(crate) trait Transport {
    fn send(
        &self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<Response, Failure>;
}

/// How the plugin logs in, from its settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Auth {
    /// A static token (setting `token`).
    Token(String),
    /// The Kubernetes auth method: `role` and the service account token `jwt`.
    Kubernetes {
        role: String,
        jwt: String,
        mount: String,
    },
}

/// The login settings of one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) auth: Auth,
    /// Sent as `X-Vault-Namespace`.
    pub(crate) namespace: Option<String>,
}

impl Settings {
    /// Reads the settings through `get`. A missing or unknown one is `config`, naming the
    /// setting.
    pub(crate) fn read(get: impl Fn(&str) -> Option<String>) -> Result<Self, Failure> {
        let required = |name: &str| {
            get(name)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Failure::Config(format!("setting `{name}` is not set")))
        };
        let auth = match required("auth-method")?.as_str() {
            "token" => Auth::Token(required("token")?),
            "kubernetes" => Auth::Kubernetes {
                role: required("role")?,
                jwt: required("jwt")?,
                mount: get("kubernetes-mount")
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "kubernetes".to_owned()),
            },
            _ => {
                return Err(Failure::Config(
                    "setting `auth-method` must be `token` or `kubernetes`".into(),
                ));
            }
        };
        Ok(Self {
            auth,
            namespace: get("namespace").filter(|n| !n.is_empty()),
        })
    }
}

/// The version of a secret and its fields, as the latest version holds them.
struct Current {
    /// `0` for a secret that does not exist.
    version: u64,
    fields: Map<String, Value>,
}

/// The result of a write with check-and-set.
enum Written {
    Done,
    /// Another writer changed the secret since it was read.
    Mismatch,
}

/// A logged-in client.
pub(crate) struct Bao<'a, T: Transport> {
    transport: &'a T,
    token: String,
    namespace: Option<String>,
}

impl<'a, T: Transport> Bao<'a, T> {
    /// Logs in with `settings`: a token needs no request, the Kubernetes method one.
    pub(crate) fn login(transport: &'a T, settings: Settings) -> Result<Self, Failure> {
        let token = match &settings.auth {
            Auth::Token(token) => token.clone(),
            Auth::Kubernetes { role, jwt, mount } => {
                let body = json!({ "role": role, "jwt": jwt });
                let path = format!("/v1/auth/{mount}/login");
                let response = send(
                    transport,
                    Method::Post,
                    &path,
                    settings.namespace.as_deref(),
                    None,
                    Some(&body),
                )?;
                match response.status {
                    200 => {}
                    400 | 401 => return Err(Failure::Unauthorized("login failed".into())),
                    status => return Err(unexpected("login", status)),
                }
                string_at(&response, &["auth", "client_token"])?
            }
        };
        Ok(Self {
            transport,
            token,
            namespace: settings.namespace,
        })
    }

    fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Response, Failure> {
        send(
            self.transport,
            method,
            path,
            self.namespace.as_deref(),
            Some(&self.token),
            body,
        )
    }

    /// The value of the field.
    pub(crate) fn get(&self, r: &Reference) -> Result<String, Failure> {
        let current = self.read(r)?;
        field_text(&current, r)?.ok_or(Failure::NotFound)
    }

    /// Stores `value` in a field that does not exist yet, and returns the stored value.
    pub(crate) fn create_if_absent(&self, r: &Reference, value: &str) -> Result<String, Failure> {
        let mut fields = Map::new();
        fields.insert(r.field.clone(), Value::String(value.to_owned()));
        let mut expected = 0;
        // A first write against `0`; after a lost race, once more against the empty version a
        // deleted last field left behind. A second loss returns whatever the winner stored.
        for _ in 0..2 {
            if let Written::Done = self.write(r, expected, &fields)? {
                return Ok(value.to_owned());
            }
            let current = self.read(r)?;
            if let Some(stored) = field_text(&current, r)? {
                return Ok(stored);
            }
            if !current.fields.is_empty() {
                // Other fields but not this one: creating would change the secret.
                return Err(Failure::NotFound);
            }
            expected = current.version;
        }
        let current = self.read(r)?;
        field_text(&current, r)?
            .ok_or_else(|| Failure::Conflict("the secret keeps changing".into()))
    }

    /// Replaces the value of an existing field and keeps the other fields.
    pub(crate) fn replace(&self, r: &Reference, value: &str) -> Result<(), Failure> {
        let mut current = self.read(r)?;
        if !current.fields.contains_key(&r.field) {
            return Err(Failure::NotFound);
        }
        current
            .fields
            .insert(r.field.clone(), Value::String(value.to_owned()));
        match self.write(r, current.version, &current.fields)? {
            Written::Done => Ok(()),
            Written::Mismatch => Err(Failure::Conflict(
                "the secret was changed by another writer".into(),
            )),
        }
    }

    /// Writes the secret without the field, then destroys the versions up to the one that held
    /// it. The metadata stays: removing it has no check-and-set.
    pub(crate) fn delete(&self, r: &Reference) -> Result<(), Failure> {
        for _ in 0..DELETE_ATTEMPTS {
            let mut current = self.read(r)?;
            if current.fields.remove(&r.field).is_none() {
                return Ok(());
            }
            if let Written::Done = self.write(r, current.version, &current.fields)? {
                return self.destroy(r, current.version);
            }
        }
        Err(Failure::Conflict(
            "the secret was changed by another writer".into(),
        ))
    }

    fn read(&self, r: &Reference) -> Result<Current, Failure> {
        let response = self.request(Method::Get, &r.api("data"), None)?;
        match response.status {
            200 => Ok(Current {
                version: u64_at(&response, &["data", "metadata", "version"])?,
                fields: fields_of(&response)?,
            }),
            // A latest version that was deleted or destroyed is 404 with its metadata: it holds
            // no fields, but a write has to name its version.
            404 => Ok(Current {
                version: u64_at(&response, &["data", "metadata", "version"]).unwrap_or(0),
                fields: Map::new(),
            }),
            status => Err(unexpected("read", status)),
        }
    }

    fn write(
        &self,
        r: &Reference,
        cas: u64,
        fields: &Map<String, Value>,
    ) -> Result<Written, Failure> {
        let body = json!({ "options": { "cas": cas }, "data": fields });
        let response = self.request(Method::Post, &r.api("data"), Some(&body))?;
        match response.status {
            200 => Ok(Written::Done),
            400 if mentions_check_and_set(&response) => Ok(Written::Mismatch),
            status => Err(unexpected("write", status)),
        }
    }

    fn destroy(&self, r: &Reference, up_to: u64) -> Result<(), Failure> {
        let versions: Vec<u64> = (1..=up_to).collect();
        let body = json!({ "versions": versions });
        let response = self.request(Method::Post, &r.api("destroy"), Some(&body))?;
        match response.status {
            200 | 204 => Ok(()),
            status => Err(unexpected("destroy", status)),
        }
    }
}

/// Sends one request and maps the statuses every operation treats alike: `403` is
/// `unauthorized`, `429` and `5xx` are `unavailable`.
fn send<T: Transport>(
    transport: &T,
    method: Method,
    path: &str,
    namespace: Option<&str>,
    token: Option<&str>,
    body: Option<&Value>,
) -> Result<Response, Failure> {
    let mut headers = vec![("content-type", "application/json")];
    if let Some(token) = token {
        headers.push(("x-vault-token", token));
    }
    if let Some(namespace) = namespace {
        headers.push(("x-vault-namespace", namespace));
    }
    let bytes = body
        .map(serde_json::to_vec)
        .transpose()
        .map_err(|_unserializable| Failure::Internal("cannot encode the request".into()))?;
    let response = transport.send(method, path, &headers, bytes.as_deref())?;
    match response.status {
        403 => Err(Failure::Unauthorized("the request was denied".into())),
        429 | 500..=599 => Err(Failure::Unavailable(format!(
            "the server answered {}",
            response.status
        ))),
        _ => Ok(response),
    }
}

fn unexpected(what: &str, status: u16) -> Failure {
    Failure::Internal(format!("{what} failed with status {status}"))
}

fn mentions_check_and_set(response: &Response) -> bool {
    String::from_utf8_lossy(&response.body).contains("check-and-set")
}

fn json_body(response: &Response) -> Result<Value, Failure> {
    serde_json::from_slice(&response.body)
        .map_err(|_not_json| Failure::Internal("the answer is not JSON".into()))
}

fn at<'v>(value: &'v Value, path: &[&str]) -> Option<&'v Value> {
    path.iter().try_fold(value, |v, key| v.get(key))
}

fn u64_at(response: &Response, path: &[&str]) -> Result<u64, Failure> {
    at(&json_body(response)?, path)
        .and_then(Value::as_u64)
        .ok_or_else(|| Failure::Internal("the answer has no version".into()))
}

fn string_at(response: &Response, path: &[&str]) -> Result<String, Failure> {
    at(&json_body(response)?, path)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Failure::Internal("the answer has no token".into()))
}

fn fields_of(response: &Response) -> Result<Map<String, Value>, Failure> {
    match at(&json_body(response)?, &["data", "data"]) {
        Some(Value::Object(fields)) => Ok(fields.clone()),
        Some(Value::Null) | None => Ok(Map::new()),
        Some(_) => Err(Failure::Internal("the answer has no fields".into())),
    }
}

/// The field's value; `None` when the secret has no such field.
fn field_text(current: &Current, r: &Reference) -> Result<Option<String>, Failure> {
    match current.fields.get(&r.field) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(Failure::Internal("the field is not a string".into())),
    }
}

#[cfg(test)]
mod tests;
