//! Startup verification of the sandbox namespace and control plane RBAC permissions.

use df_core::config::ClusterTargetsConfig;
use k8s_openapi::api::authorization::v1::{
    ResourceAttributes, SelfSubjectAccessReview, SelfSubjectAccessReviewSpec,
};
use k8s_openapi::api::core::v1::Namespace;
use kube::{Api, Client};
use thiserror::Error;
use tracing::info;

use crate::K8S_API_TIMEOUT;

/// Namespace shown in errors for cluster-wide permission checks.
pub const ALL_NAMESPACES: &str = "*";

/// Required permission attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequiredPermission<'a> {
    pub group: &'a str,
    pub resource: &'a str,
    pub verb: &'a str,
    /// One resource name the verb must hold for (`resourceNames`); `None`: any name.
    pub name: Option<&'a str>,
}

/// Required permissions checked in the sandbox namespace at startup.
pub const SANDBOX_PERMISSIONS: &[RequiredPermission<'static>] = &[
    RequiredPermission {
        group: "",
        resource: "persistentvolumeclaims",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "persistentvolumeclaims",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "persistentvolumeclaims",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "persistentvolumeclaims",
        verb: "watch",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "persistentvolumeclaims",
        verb: "patch",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "persistentvolumeclaims",
        verb: "delete",
        name: None,
    },
    RequiredPermission {
        group: "networking.k8s.io",
        resource: "networkpolicies",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "networking.k8s.io",
        resource: "networkpolicies",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "networking.k8s.io",
        resource: "networkpolicies",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "networking.k8s.io",
        resource: "networkpolicies",
        verb: "watch",
        name: None,
    },
    RequiredPermission {
        group: "networking.k8s.io",
        resource: "networkpolicies",
        verb: "patch",
        name: None,
    },
    RequiredPermission {
        group: "networking.k8s.io",
        resource: "networkpolicies",
        verb: "delete",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "watch",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "delete",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "events",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "events",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "events",
        verb: "watch",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods/log",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "resourcequotas",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "limitranges",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "configmaps",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "configmaps",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "configmaps",
        verb: "delete",
        name: None,
    },
];

/// Required permissions checked in the build namespace at startup while image builds are enabled
/// (`pods/log` is the resource `pods` with the subresource `log`).
pub const BUILD_PERMISSIONS: &[RequiredPermission<'static>] = &[
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "watch",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods",
        verb: "delete",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "pods/log",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "configmaps",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "configmaps",
        verb: "delete",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "events",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "events",
        verb: "watch",
        name: None,
    },
];

/// Required permissions checked in the instance namespace at startup (e.g. Lease coordination, Services).
pub const INSTANCE_PERMISSIONS: &[RequiredPermission<'static>] = &[
    RequiredPermission {
        group: "coordination.k8s.io",
        resource: "leases",
        verb: "create",
        name: None,
    },
    RequiredPermission {
        group: "coordination.k8s.io",
        resource: "leases",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "coordination.k8s.io",
        resource: "leases",
        verb: "update",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "services",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "secrets",
        verb: "get",
        name: None,
    },
];

/// Required permissions checked in every cluster-target namespace (or cluster-wide with
/// `clusterTargets.anyNamespace`): resolving Services and watching Services and `EndpointSlices`.
pub const TARGET_PERMISSIONS: &[RequiredPermission<'static>] = &[
    RequiredPermission {
        group: "",
        resource: "services",
        verb: "get",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "services",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "",
        resource: "services",
        verb: "watch",
        name: None,
    },
    RequiredPermission {
        group: "discovery.k8s.io",
        resource: "endpointslices",
        verb: "list",
        name: None,
    },
    RequiredPermission {
        group: "discovery.k8s.io",
        resource: "endpointslices",
        verb: "watch",
        name: None,
    },
];

/// Errors returned by the startup verification check.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StartupCheckError {
    #[error("configured sandbox namespace `{0}` does not exist")]
    NamespaceNotFound(String),
    /// Every missing permission of every checked namespace, each as
    /// `<verb> <resource>[.<group>] in namespace <ns>`.
    #[error("missing required permissions: {}", .missing.join("; "))]
    MissingPermissions { missing: Vec<String> },
    #[error("kubernetes API error during startup check: {0}")]
    Api(String),
}

/// Verifies that `sandbox_namespace` exists and that the client holds all required permissions
/// in the sandbox namespace, the instance namespace and every cluster-target namespace.
pub async fn verify_startup(
    client: &Client,
    sandbox_namespace: &str,
    instance_namespace: &str,
    cluster_targets: &ClusterTargetsConfig,
) -> Result<(), StartupCheckError> {
    // 1. Verify sandbox namespace exists
    let namespaces: Api<Namespace> = Api::all(client.clone());
    let get_fut = tokio::time::timeout(K8S_API_TIMEOUT, namespaces.get(sandbox_namespace));
    match get_fut.await {
        Ok(Ok(_)) => {}
        Ok(Err(kube::Error::Api(err))) if err.code == 404 => {
            return Err(StartupCheckError::NamespaceNotFound(
                sandbox_namespace.to_string(),
            ));
        }
        // The chart grants `get` on exactly this namespace, so 403 means the grant is missing.
        Ok(Err(kube::Error::Api(err))) if err.code == 403 => {
            return Err(StartupCheckError::MissingPermissions {
                missing: vec![format!("get namespaces/{sandbox_namespace} (cluster-wide)")],
            });
        }
        Ok(Err(err)) => return Err(StartupCheckError::Api(err.to_string())),
        Err(_) => {
            return Err(StartupCheckError::Api(format!(
                "timeout checking existence of sandbox namespace `{sandbox_namespace}`"
            )));
        }
    }

    // 2. SelfSubjectAccessReview per namespace and permission set
    let ssar_api: Api<SelfSubjectAccessReview> = Api::all(client.clone());
    let mut checks = vec![
        (Some(sandbox_namespace), SANDBOX_PERMISSIONS),
        (Some(instance_namespace), INSTANCE_PERMISSIONS),
    ];
    if cluster_targets.any_namespace {
        checks.push((None, TARGET_PERMISSIONS));
    } else {
        checks.extend(
            cluster_targets
                .namespaces
                .iter()
                .map(|ns| (Some(ns.as_str()), TARGET_PERMISSIONS)),
        );
    }
    // Check everything first so the error names every gap, not only the first namespace's.
    let mut missing = Vec::new();
    for (namespace, permissions) in checks {
        let ns = namespace.unwrap_or(ALL_NAMESPACES);
        missing.extend(
            check_permissions(&ssar_api, namespace, permissions)
                .await?
                .into_iter()
                .map(|perm| format!("{perm} in namespace `{ns}`")),
        );
    }
    if !missing.is_empty() {
        return Err(StartupCheckError::MissingPermissions { missing });
    }

    info!(
        sandbox_namespace,
        instance_namespace,
        target_namespaces = cluster_targets.namespaces.len(),
        any_target_namespace = cluster_targets.any_namespace,
        "sandbox, instance and cluster-target RBAC permissions verified"
    );
    Ok(())
}

/// Verifies that the build namespace `namespace` exists and that the client holds
/// [`BUILD_PERMISSIONS`] and `get` on the push Secret `push_secret` there (design D4 of
/// `image-build-retention`). The control plane never creates the namespace.
///
/// # Errors
///
/// The namespace is missing, a permission is missing (every one is named), or the API fails.
pub async fn verify_build_namespace(
    client: &Client,
    namespace: &str,
    push_secret: &str,
) -> Result<(), StartupCheckError> {
    let namespaces: Api<Namespace> = Api::all(client.clone());
    match tokio::time::timeout(K8S_API_TIMEOUT, namespaces.get(namespace)).await {
        Ok(Ok(_)) => {}
        Ok(Err(kube::Error::Api(err))) if err.code == 404 => {
            return Err(StartupCheckError::NamespaceNotFound(namespace.to_string()));
        }
        Ok(Err(kube::Error::Api(err))) if err.code == 403 => {
            return Err(StartupCheckError::MissingPermissions {
                missing: vec![format!("get namespaces/{namespace} (cluster-wide)")],
            });
        }
        Ok(Err(err)) => return Err(StartupCheckError::Api(err.to_string())),
        Err(_) => {
            return Err(StartupCheckError::Api(format!(
                "timeout checking existence of build namespace `{namespace}`"
            )));
        }
    }
    let ssar_api: Api<SelfSubjectAccessReview> = Api::all(client.clone());
    let mut permissions: Vec<RequiredPermission<'_>> = BUILD_PERMISSIONS.to_vec();
    permissions.push(RequiredPermission {
        group: "",
        resource: "secrets",
        verb: "get",
        name: Some(push_secret),
    });
    let missing = check_permissions(&ssar_api, Some(namespace), &permissions).await?;
    if !missing.is_empty() {
        return Err(StartupCheckError::MissingPermissions {
            missing: missing
                .into_iter()
                .map(|perm| format!("{perm} in namespace `{namespace}`"))
                .collect(),
        });
    }
    info!(
        namespace,
        "build namespace and its RBAC permissions verified"
    );
    Ok(())
}

async fn check_permissions(
    ssar_api: &Api<SelfSubjectAccessReview>,
    namespace: Option<&str>,
    permissions: &[RequiredPermission<'_>],
) -> Result<Vec<String>, StartupCheckError> {
    let mut missing = Vec::new();
    for perm in permissions {
        let (resource, subresource) = match perm.resource.split_once('/') {
            Some((resource, subresource)) => (resource, Some(subresource.to_string())),
            None => (perm.resource, None),
        };
        let req = SelfSubjectAccessReview {
            spec: SelfSubjectAccessReviewSpec {
                resource_attributes: Some(ResourceAttributes {
                    namespace: namespace.map(str::to_string),
                    group: if perm.group.is_empty() {
                        None
                    } else {
                        Some(perm.group.to_string())
                    },
                    resource: Some(resource.to_string()),
                    subresource,
                    verb: Some(perm.verb.to_string()),
                    name: perm.name.map(str::to_string),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };

        let pp = kube::api::PostParams::default();
        let create_fut = tokio::time::timeout(K8S_API_TIMEOUT, ssar_api.create(&pp, &req));
        match create_fut.await {
            Ok(Ok(review)) => {
                let allowed = review.status.is_some_and(|s| s.allowed);
                if !allowed {
                    let desc = match (perm.group.is_empty(), perm.name) {
                        (true, None) => format!("{} {}", perm.verb, perm.resource),
                        (false, None) => {
                            format!("{} {}.{}", perm.verb, perm.resource, perm.group)
                        }
                        (true, Some(name)) => {
                            format!("{} {}/{}", perm.verb, perm.resource, name)
                        }
                        (false, Some(name)) => {
                            format!("{} {}/{}.{}", perm.verb, perm.resource, name, perm.group)
                        }
                    };
                    missing.push(desc);
                }
            }
            Ok(Err(err)) => return Err(StartupCheckError::Api(err.to_string())),
            Err(_) => {
                return Err(StartupCheckError::Api(format!(
                    "timeout checking permission {} {} in {}",
                    perm.verb,
                    perm.resource,
                    namespace.unwrap_or(ALL_NAMESPACES)
                )));
            }
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::authorization::v1::SubjectAccessReviewStatus;
    use tower_test::mock;

    #[tokio::test]
    async fn test_verify_startup_namespace_not_found() {
        let (mock_service, mut handle) = mock::pair();
        let client = Client::new(mock_service, "default");

        let check_fut = tokio::spawn(async move {
            verify_startup(
                &client,
                "nonexistent-ns",
                "test-instance",
                &ClusterTargetsConfig::default(),
            )
            .await
        });

        let (req, send_resp) = handle.next_request().await.expect("received request");
        assert_eq!(req.uri().path(), "/api/v1/namespaces/nonexistent-ns");
        send_resp.send_response(
            http::Response::builder()
                .status(404)
                .header("Content-Type", "application/json")
                .body(
                    serde_json::to_string(&serde_json::json!({
                        "kind": "Status",
                        "apiVersion": "v1",
                        "code": 404,
                        "message": "namespaces \"nonexistent-ns\" not found"
                    }))
                    .unwrap(),
                )
                .unwrap(),
        );

        let err = check_fut.await.unwrap().unwrap_err();
        assert_eq!(
            err,
            StartupCheckError::NamespaceNotFound("nonexistent-ns".to_string())
        );
    }

    /// A recorded `SelfSubjectAccessReview` request: (namespace, resource, name, verb).
    type Seen = Vec<(Option<String>, String, Option<String>, String)>;

    /// Answers every `SelfSubjectAccessReview` with `allow(namespace, resource, name, verb)` and
    /// records the requested `(namespace, resource, name, verb)` quadruples; `resource` carries
    /// the subresource (`pods/log`).
    fn spawn_ssar_responder(
        mut handle: mock::Handle<http::Request<kube::client::Body>, http::Response<String>>,
        allow: impl Fn(Option<&str>, &str, Option<&str>, &str) -> bool + Send + 'static,
    ) -> tokio::task::JoinHandle<Seen> {
        tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Some((req, send)) = handle.next_request().await {
                let path = req.uri().path().to_string();
                let body = if path.starts_with("/api/v1/namespaces/") {
                    serde_json::to_string(&Namespace::default()).unwrap()
                } else {
                    let bytes = http_body_util::BodyExt::collect(req.into_body())
                        .await
                        .unwrap()
                        .to_bytes();
                    let review: SelfSubjectAccessReview = serde_json::from_slice(&bytes).unwrap();
                    let attrs = review.spec.resource_attributes.clone().unwrap();
                    let resource = match &attrs.subresource {
                        Some(sub) => format!("{}/{sub}", attrs.resource.clone().unwrap()),
                        None => attrs.resource.clone().unwrap(),
                    };
                    let (ns, name, verb) = (
                        attrs.namespace.clone(),
                        attrs.name.clone(),
                        attrs.verb.clone().unwrap(),
                    );
                    let allowed = allow(ns.as_deref(), &resource, name.as_deref(), &verb);
                    seen.push((ns, resource, name, verb));
                    serde_json::to_string(&SelfSubjectAccessReview {
                        status: Some(SubjectAccessReviewStatus {
                            allowed,
                            ..Default::default()
                        }),
                        ..review
                    })
                    .unwrap()
                };
                send.send_response(
                    http::Response::builder()
                        .status(200)
                        .header("Content-Type", "application/json")
                        .body(body)
                        .unwrap(),
                );
            }
            seen
        })
    }

    #[tokio::test]
    async fn startup_checks_watch_permissions_in_every_target_namespace() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |ns, resource, _, verb| {
            !(ns == Some("nativelink") && resource == "endpointslices" && verb == "watch")
        });
        let client = Client::new(mock_service, "default");
        let targets = ClusterTargetsConfig {
            any_namespace: false,
            namespaces: vec!["forgejo".to_string(), "nativelink".to_string()],
        };

        let err = verify_startup(&client, "sandboxes", "instance", &targets)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec![
                    "watch endpointslices.discovery.k8s.io in namespace `nativelink`".to_string()
                ],
            }
        );
        drop(client);
        let seen = responder.await.unwrap();
        assert!(seen.contains(&(
            Some("forgejo".to_string()),
            "services".to_string(),
            None,
            "watch".to_string()
        )));
    }

    #[tokio::test]
    async fn startup_checks_cluster_wide_permissions_with_any_namespace() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |ns, _, _, _| ns.is_some());
        let client = Client::new(mock_service, "default");
        let targets = ClusterTargetsConfig {
            any_namespace: true,
            namespaces: Vec::new(),
        };

        let err = verify_startup(&client, "sandboxes", "instance", &targets)
            .await
            .unwrap_err();
        assert!(
            matches!(&err, StartupCheckError::MissingPermissions { missing } if missing.iter().all(|m| m.ends_with("in namespace `*`"))),
            "{err}"
        );
        drop(client);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn startup_succeeds_when_everything_is_allowed() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |_, _, _, _| true);
        let client = Client::new(mock_service, "default");
        let targets = ClusterTargetsConfig {
            any_namespace: false,
            namespaces: vec!["forgejo".to_string()],
        };

        verify_startup(&client, "sandboxes", "instance", &targets)
            .await
            .unwrap();
        drop(client);
        let seen = responder.await.unwrap();
        let expected =
            SANDBOX_PERMISSIONS.len() + INSTANCE_PERMISSIONS.len() + TARGET_PERMISSIONS.len();
        assert_eq!(seen.len(), expected);
    }

    #[tokio::test]
    async fn forbidden_namespace_lookup_is_a_missing_permission() {
        let (mock_service, mut handle) = mock::pair();
        let client = Client::new(mock_service, "default");
        let check = tokio::spawn(async move {
            verify_startup(
                &client,
                "sandboxes",
                "instance",
                &ClusterTargetsConfig::default(),
            )
            .await
        });

        let (_, send_resp) = handle.next_request().await.expect("namespace GET");
        send_resp.send_response(
            http::Response::builder()
                .status(403)
                .header("Content-Type", "application/json")
                .body(
                    serde_json::json!({
                        "kind": "Status", "apiVersion": "v1", "code": 403,
                        "reason": "Forbidden", "message": "forbidden"
                    })
                    .to_string(),
                )
                .unwrap(),
        );

        assert_eq!(
            check.await.unwrap().unwrap_err(),
            StartupCheckError::MissingPermissions {
                missing: vec!["get namespaces/sandboxes (cluster-wide)".to_string()],
            }
        );
    }

    #[tokio::test]
    async fn startup_reports_gaps_in_every_namespace_not_only_the_first() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |ns, resource, _, verb| {
            let denied = (ns == Some("sandboxes")
                && resource == "persistentvolumeclaims"
                && verb == "create")
                || (ns == Some("instance") && resource == "secrets")
                || (ns == Some("forgejo") && resource == "services" && verb == "list");
            !denied
        });
        let client = Client::new(mock_service, "default");
        let targets = ClusterTargetsConfig {
            any_namespace: false,
            namespaces: vec!["forgejo".to_string()],
        };

        let err = verify_startup(&client, "sandboxes", "instance", &targets)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec![
                    "create persistentvolumeclaims in namespace `sandboxes`".to_string(),
                    "get secrets in namespace `instance`".to_string(),
                    "list services in namespace `forgejo`".to_string(),
                ],
            }
        );
        drop(client);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn missing_pod_create_permission_is_named() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |ns, resource, _, verb| {
            !(ns == Some("sandboxes") && resource == "pods" && verb == "create")
        });
        let client = Client::new(mock_service, "default");
        let err = verify_startup(
            &client,
            "sandboxes",
            "instance",
            &ClusterTargetsConfig::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec!["create pods in namespace `sandboxes`".to_string()],
            }
        );
        drop(client);
        responder.await.unwrap();
    }

    /// The permissions missing when `resource` can't be `verb`ed in the sandbox namespace.
    async fn missing_in_sandbox(resource: &'static str, verb: &'static str) -> StartupCheckError {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, move |ns, r, _name, v| {
            !(ns == Some("sandboxes") && r == resource && v == verb)
        });
        let client = Client::new(mock_service, "default");
        let targets = ClusterTargetsConfig::default();
        let err = verify_startup(&client, "sandboxes", "instance", &targets)
            .await
            .unwrap_err();
        drop(client);
        responder.await.unwrap();
        err
    }

    fn missing(permission: &str) -> StartupCheckError {
        StartupCheckError::MissingPermissions {
            missing: vec![format!("{permission} in namespace `sandboxes`")],
        }
    }

    #[tokio::test]
    async fn a_missing_pod_log_permission_is_named() {
        assert_eq!(
            missing_in_sandbox("pods/log", "get").await,
            missing("get pods/log")
        );
    }

    #[tokio::test]
    async fn a_missing_quota_permission_is_named() {
        assert_eq!(
            missing_in_sandbox("resourcequotas", "list").await,
            missing("list resourcequotas")
        );
    }

    #[tokio::test]
    async fn a_missing_limit_range_permission_is_named() {
        assert_eq!(
            missing_in_sandbox("limitranges", "list").await,
            missing("list limitranges")
        );
    }

    #[tokio::test]
    async fn a_missing_config_map_permission_is_named() {
        for verb in ["create", "get", "delete"] {
            assert_eq!(
                missing_in_sandbox("configmaps", verb).await,
                missing(&format!("{verb} configmaps"))
            );
        }
    }

    #[tokio::test]
    async fn startup_names_missing_event_permissions() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |ns, resource, _, _verb| {
            !(ns == Some("sandboxes") && resource == "events")
        });
        let client = Client::new(mock_service, "default");
        let err = verify_startup(
            &client,
            "sandboxes",
            "instance",
            &ClusterTargetsConfig::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec![
                    "get events in namespace `sandboxes`".to_string(),
                    "list events in namespace `sandboxes`".to_string(),
                    "watch events in namespace `sandboxes`".to_string(),
                ],
            }
        );
        drop(client);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn a_missing_pod_log_permission_in_the_build_namespace_is_named() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |_, resource, _, _| resource != "pods/log");
        let client = Client::new(mock_service, "default");

        let err = verify_build_namespace(&client, "df-builds", "df-push")
            .await
            .unwrap_err();

        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec!["get pods/log in namespace `df-builds`".to_string()],
            }
        );
        drop(client);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn missing_list_and_watch_on_events_in_the_build_namespace_are_named() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |_, resource, _, verb| {
            !(resource == "events" && (verb == "list" || verb == "watch"))
        });
        let client = Client::new(mock_service, "default");

        let err = verify_build_namespace(&client, "df-builds", "df-push")
            .await
            .unwrap_err();

        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec![
                    "list events in namespace `df-builds`".to_string(),
                    "watch events in namespace `df-builds`".to_string(),
                ],
            }
        );
        drop(client);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn the_build_namespace_is_verified_and_never_created() {
        let (mock_service, handle) = mock::pair();
        let responder = spawn_ssar_responder(handle, |_, _, _, _| true);
        let client = Client::new(mock_service, "default");

        verify_build_namespace(&client, "df-builds", "df-push")
            .await
            .unwrap();

        drop(client);
        let seen = responder.await.unwrap();
        for (verb, resource) in [
            ("create", "pods"),
            ("get", "pods/log"),
            ("create", "configmaps"),
            ("delete", "configmaps"),
            ("watch", "events"),
        ] {
            assert!(
                seen.contains(&(Some("df-builds".into()), resource.into(), None, verb.into())),
                "{verb} {resource}"
            );
        }
        // The push Secret is checked by name (resourceNames), not every Secret.
        assert!(seen.contains(&(
            Some("df-builds".into()),
            "secrets".into(),
            Some("df-push".into()),
            "get".into()
        )));
        assert!(
            seen.iter()
                .filter(|(_, resource, _, _)| resource == "secrets")
                .all(|(_, _, name, _)| name.as_deref() == Some("df-push")),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn a_missing_push_secret_permission_in_the_build_namespace_is_named() {
        let (mock_service, handle) = mock::pair();
        // Only `get` on the push Secret by name is denied; any other Secret access is allowed.
        let responder = spawn_ssar_responder(handle, |_, resource, name, verb| {
            !(resource == "secrets" && name == Some("df-push") && verb == "get")
        });
        let client = Client::new(mock_service, "default");

        let err = verify_build_namespace(&client, "df-builds", "df-push")
            .await
            .unwrap_err();

        assert_eq!(
            err,
            StartupCheckError::MissingPermissions {
                missing: vec!["get secrets/df-push in namespace `df-builds`".to_string()],
            }
        );
        drop(client);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn a_missing_build_namespace_is_reported() {
        let (mock_service, mut handle) = mock::pair();
        let client = Client::new(mock_service, "default");
        let check =
            tokio::spawn(
                async move { verify_build_namespace(&client, "df-builds", "df-push").await },
            );

        let (req, send_resp) = handle.next_request().await.expect("received request");
        assert_eq!(req.uri().path(), "/api/v1/namespaces/df-builds");
        send_resp.send_response(
            http::Response::builder()
                .status(404)
                .header("Content-Type", "application/json")
                .body(
                    serde_json::to_string(&serde_json::json!({
                        "kind": "Status", "apiVersion": "v1", "code": 404,
                        "message": "namespaces \"df-builds\" not found"
                    }))
                    .unwrap(),
                )
                .unwrap(),
        );

        assert_eq!(
            check.await.unwrap().unwrap_err(),
            StartupCheckError::NamespaceNotFound("df-builds".to_string())
        );
    }

    #[test]
    fn no_agent_sandbox_permission_is_required() {
        assert!(
            SANDBOX_PERMISSIONS
                .iter()
                .all(|p| p.group != "agents.x-k8s.io")
        );
    }
}
