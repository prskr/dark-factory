//! The `network-access` approval type (iter2-egress-approvals, `specs/network-access-requests`):
//! an agent or the control plane asks for `host:port`, and an approval creates the `http-host`
//! entry. New entries settle the pending requests they cover (design D3).

use df_core::host::{
    DEFAULT_HOST_PORT, pattern_matches, validate_allowlist_host, validate_exact_host,
};
use df_core::{Principal, RequestId, RunId, RunState, TaskId, TaskStatus};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde_json::{Value, json};
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use std::collections::HashMap;
use uuid::Uuid;

use crate::catalog::Actor;
use crate::egress::{
    HostScope, allowlist_covers, create_deny_rule, create_http_host_entry, deny_rule_for,
    lock_allowlist,
};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::requests::{
    ApprovalType, NewRequest, Raise, Raised, RequestError, RequestKind, RequestRow, Scope, deny_in,
    raise_in, record_approval_in,
};
use crate::tasks::TaskRow;

/// Name of the approval type.
pub const NETWORK_ACCESS: &str = "network-access";

/// The `network-access` approval type.
pub struct NetworkAccess;

/// The normalized `(host, port)` of a `network-access` payload `{host, port}`; the port defaults
/// to 443 when missing or null. Returns [`RequestError::Invalid`] if the host is missing or
/// invalid, or the port is not an integer in `1..=65535`. The host may be a wildcard pattern.
pub fn requested_target(payload: &Value) -> Result<(String, u16), RequestError> {
    let invalid = |what: &str| RequestError::Invalid(what.to_string());
    let host = payload
        .get("host")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("`host` is required"))?;
    let host = validate_allowlist_host(host).map_err(invalid)?;
    let port = match payload.get("port") {
        None | Some(Value::Null) => DEFAULT_HOST_PORT,
        Some(port) => port
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
            .ok_or_else(|| invalid("`port` must be a number between 1 and 65535"))?,
    };
    Ok((host, port))
}

/// The stored payload of a `network-access` request.
fn target_payload(host: &str, port: u16) -> Value {
    json!({ "host": host, "port": port })
}

#[async_trait::async_trait]
impl ApprovalType for NetworkAccess {
    fn name(&self) -> &'static str {
        NETWORK_ACCESS
    }

    fn validate(&self, _task: &TaskRow, payload: &Value) -> Result<Value, RequestError> {
        requested_target(payload).map(|(host, port)| target_payload(&host, port))
    }

    fn fingerprint(&self, payload: &Value) -> String {
        requested_target(payload)
            .map_or_else(|_invalid| payload.to_string(), |(h, p)| format!("{h}:{p}"))
    }

    fn scopes(&self) -> &'static [Scope] {
        &[Scope::Task, Scope::Project, Scope::Instance]
    }

    async fn lock(&self, tx: &mut Transaction<'_, Postgres>) -> Result<(), DbError> {
        lock_allowlist(tx).await
    }

    async fn refused(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        payload: &Value,
    ) -> Result<Option<String>, RequestError> {
        let (host, _port) = requested_target(payload)?;
        Ok(deny_rule_for(&mut **tx, &host).await?.map(|pattern| {
            format!(
                "{host} is denied by instance policy (deny rule {pattern}); do not request it again"
            )
        }))
    }

    async fn granted(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        task: &TaskRow,
        payload: &Value,
    ) -> Result<bool, RequestError> {
        let (host, port) = requested_target(payload)?;
        Ok(allowlist_covers(tx, task.id.as_uuid(), &host, port).await?)
    }

    async fn apply(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &RequestRow,
        scope: Scope,
        decider: Actor<'_>,
    ) -> Result<(), RequestError> {
        let (host, port) = requested_target(&request.payload)?;
        let task_id = request.task_id.as_uuid();
        let project_id = sqlx::query_scalar!("SELECT project_id FROM tasks WHERE id = $1", task_id)
            .fetch_one(&mut **tx)
            .await?;
        let scope = HostScope::for_approval(scope, task_id, project_id)
            .ok_or(RequestError::ScopeNotOffered(scope))?;
        match create_http_host_entry(tx, scope, &host, port, decider, Some(request.id)).await {
            // The entry exists already: what the approval asks for is in place.
            Ok(_) | Err(DbError::Conflict(_)) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// A denial refuses the host and port for the task: the gateways learn of it (design D2).
    async fn denied(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        _request: &RequestRow,
    ) -> Result<(), DbError> {
        publish(&mut **tx, &Notification::EgressPolicy).await
    }

    fn describe(&self, request: &RequestRow) -> String {
        match requested_target(&request.payload) {
            Ok((host, port)) => format!("network access to {host}:{port}"),
            Err(_invalid) => "network access".to_string(),
        }
    }
}

/// What [`raise_from_denial`] did with a denial report.
#[derive(Debug, Clone, PartialEq)]
pub enum DenialOutcome {
    /// The request, or [`Raised::AlreadyGranted`] if the run's effective allowlist covers host
    /// and port now.
    Raised(Raised),
    /// No run has this id.
    UnknownRun,
    /// The run is no longer active.
    RunEnded,
    /// The run's task is completed or cancelled.
    TaskClosed,
    /// A deny rule matches the host; nothing was raised.
    DenyRule,
    /// A `network-access` request of the task for this host and port was denied; nothing was
    /// raised.
    Refused,
}

/// Raises a non-blocking `network-access` request, raised by the control plane, for a
/// `not-allowlisted` denial of `run_id` reported by the gateway (design D2). Takes the allowlist
/// lock and then the task row lock, like entry creation and marking the task done, so the request
/// is either settled or closed by them or not raised at all.
///
/// Returns [`RequestError::Invalid`] for an invalid or wildcard host or a port outside
/// `1..=65535`, and [`RequestError::TooManyPending`] if a new request would exceed the task's
/// pending limit. Database errors are propagated.
pub async fn raise_from_denial(
    pool: &PgPool,
    run_id: RunId,
    host: &str,
    port: u32,
) -> Result<DenialOutcome, RequestError> {
    raise_from_hold(pool, run_id, host, port, None).await
}

/// [`raise_from_denial`] for a request the gateway holds until `held_until` (design D3): the
/// raised or merged pending request keeps the later of its deadline and `held_until`, and the
/// change is published.
pub async fn raise_from_hold(
    pool: &PgPool,
    run_id: RunId,
    host: &str,
    port: u32,
    held_until: Option<Timestamp>,
) -> Result<DenialOutcome, RequestError> {
    let (host, port) = requested_target(&json!({ "host": host, "port": port }))?;
    validate_exact_host(&host).map_err(|error| RequestError::Invalid(error.into()))?;
    let Some(task_id) =
        sqlx::query_scalar!("SELECT task_id FROM runs WHERE id = $1", run_id.as_uuid())
            .fetch_optional(pool)
            .await?
    else {
        return Ok(DenialOutcome::UnknownRun);
    };

    let mut tx = pool.begin().await?;
    lock_allowlist(&mut tx).await?;
    let status = sqlx::query_scalar!("SELECT status FROM tasks WHERE id = $1 FOR UPDATE", task_id)
        .fetch_one(&mut *tx)
        .await?;
    let state = sqlx::query_scalar!("SELECT state FROM runs WHERE id = $1", run_id.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
    if state
        .parse::<RunState>()
        .map_err(DbError::from)?
        .is_terminal()
    {
        return Ok(DenialOutcome::RunEnded);
    }
    if matches!(
        status.parse::<TaskStatus>().map_err(DbError::from)?,
        TaskStatus::Completed | TaskStatus::Cancelled
    ) {
        return Ok(DenialOutcome::TaskClosed);
    }
    if deny_rule_for(&mut *tx, &host).await?.is_some() {
        return Ok(DenialOutcome::DenyRule);
    }
    if allowlist_covers(&mut tx, task_id, &host, port).await? {
        return Ok(DenialOutcome::Raised(Raised::AlreadyGranted));
    }
    if denied_for_task(&mut tx, task_id, &target_payload(&host, port)).await? {
        return Ok(DenialOutcome::Refused);
    }
    let actor = Principal::system("egress.denied");
    let reason = format!("The egress proxy denied {host}:{port}");
    let payload = target_payload(&host, port);
    let fingerprint = NetworkAccess.fingerprint(&payload);
    let (mut request, new) = raise_in(
        &mut tx,
        NewRequest {
            from: Raise {
                task_id: TaskId::from_uuid(task_id),
                run_id: None,
                actor: &actor,
                blocking: false,
            },
            kind: RequestKind::Approval,
            approval_type: Some(NETWORK_ACCESS.to_string()),
            payload,
            reason: &reason,
            fingerprint,
            addressee_task_id: None,
        },
    )
    .await?;
    if let Some(held_until) = held_until {
        extend_hold(&mut tx, &mut request, new, held_until).await?;
    }
    tx.commit().await?;
    Ok(DenialOutcome::Raised(Raised::Request {
        request: Box::new(request),
        new,
    }))
}

/// Clears the running hold deadlines of the task's pending `network-access` requests when its run
/// ends: the gateway released those connections, so no agent waits for the decision any longer.
/// The requests stay pending; each cleared one is published.
pub(crate) async fn release_holds(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<(), DbError> {
    let released = sqlx::query_scalar!(
        "UPDATE agent_requests SET held_until = NULL
         WHERE task_id = $1 AND approval_type = $2 AND state = 'pending' AND held_until > now()
         RETURNING id",
        task_id.as_uuid(),
        NETWORK_ACCESS
    )
    .fetch_all(&mut **tx)
    .await?;
    for request_id in released {
        let request_id = RequestId::from_uuid(request_id);
        publish(
            &mut **tx,
            &Notification::RequestChanged {
                task_id,
                request_id,
            },
        )
        .await?;
    }
    Ok(())
}

/// Stores `held_until` on the pending `request` unless it has a later deadline, and publishes the
/// change if the request existed already (a new request was published when it was raised).
async fn extend_hold(
    tx: &mut Transaction<'_, Postgres>,
    request: &mut RequestRow,
    new: bool,
    held_until: Timestamp,
) -> Result<(), DbError> {
    let stored = sqlx::query_scalar!(
        r#"UPDATE agent_requests SET held_until = GREATEST(held_until, $2) WHERE id = $1
           RETURNING held_until AS "held_until!""#,
        request.id.as_uuid(),
        held_until.to_sqlx()
    )
    .fetch_one(&mut **tx)
    .await?;
    request.held_until = Some(stored.to_jiff());
    if !new {
        publish(
            &mut **tx,
            &Notification::RequestChanged {
                task_id: request.task_id,
                request_id: request.id,
            },
        )
        .await?;
    }
    Ok(())
}

/// Whether the task has a denied `network-access` request with exactly this `payload`.
async fn denied_for_task(
    tx: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    payload: &Value,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM agent_requests
             WHERE task_id = $1 AND approval_type = $2 AND state = 'denied' AND payload = $3)
           AS "exists!""#,
        task_id,
        NETWORK_ACCESS,
        payload
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// The host and port pairs of the denied `network-access` requests of `task_ids`, by task id: the
/// pairs the gateway does not hold a request for (design D2). A task without one has no entry.
pub async fn refused_targets(
    executor: impl PgExecutor<'_>,
    task_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<(String, u16)>>, DbError> {
    let denied = sqlx::query!(
        "SELECT task_id, payload FROM agent_requests
         WHERE approval_type = $1 AND state = 'denied' AND task_id = ANY($2)
         ORDER BY created_at, id",
        NETWORK_ACCESS,
        task_ids
    )
    .fetch_all(executor)
    .await?;
    let mut refused: HashMap<Uuid, Vec<(String, u16)>> = HashMap::new();
    for row in denied {
        // A stored payload is valid (`validate`); one that is not refuses nothing.
        if let Ok(target) = requested_target(&row.payload) {
            refused.entry(row.task_id).or_default().push(target);
        }
    }
    Ok(refused)
}

/// Approves, with `actor` as decider and without applying them again, the pending
/// `network-access` requests that the new entry (`scope`, `host`, `port`) covers, except
/// `deciding`. Runs in the entry's transaction, under the allowlist lock.
pub(crate) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    scope: HostScope,
    host: &str,
    port: u16,
    actor: Actor<'_>,
    deciding: Option<RequestId>,
) -> Result<(), DbError> {
    let pending = sqlx::query!(
        "SELECT r.id, r.payload FROM agent_requests r JOIN tasks t ON t.id = r.task_id
         WHERE r.state = 'pending' AND r.kind = 'approval' AND r.approval_type = $1
           AND ($2::uuid IS NULL OR r.task_id = $2) AND ($3::uuid IS NULL OR t.project_id = $3)
         ORDER BY r.created_at, r.id",
        NETWORK_ACCESS,
        scope.task_id(),
        scope.project_id()
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in pending {
        let id = RequestId::from_uuid(row.id);
        let covered = requested_target(&row.payload)
            .is_ok_and(|(h, p)| p == port && pattern_matches(host, &h));
        if covered && deciding != Some(id) {
            record_approval_in(tx, &NetworkAccess, id, actor, scope.into()).await?;
        }
    }
    Ok(())
}

/// Denies, as the system principal, the pending `network-access` requests that the new deny rule
/// `pattern` matches on any port, except `deciding`. Runs in the rule's transaction, under the
/// allowlist lock.
pub(crate) async fn deny_matching(
    tx: &mut Transaction<'_, Postgres>,
    pattern: &str,
    deciding: Option<RequestId>,
) -> Result<(), DbError> {
    let pending = sqlx::query!(
        "SELECT id, payload FROM agent_requests
         WHERE state = 'pending' AND kind = 'approval' AND approval_type = $1
         ORDER BY created_at, id",
        NETWORK_ACCESS
    )
    .fetch_all(&mut **tx)
    .await?;
    let system = Principal::system("egress.deny_rule");
    let actor = Actor {
        principal: &system,
        roles: &[],
    };
    let comment = format!("Denied by deny rule {pattern}");
    for row in pending {
        let id = RequestId::from_uuid(row.id);
        let covered = requested_target(&row.payload)
            .is_ok_and(|(host, _port)| pattern_matches(pattern, &host));
        if !covered || deciding == Some(id) {
            continue;
        }
        match deny_in(tx, Some(&NetworkAccess), id, actor, Some(&comment)).await {
            // Decided in the meantime: nothing left to deny.
            Ok(_) | Err(RequestError::AlreadyDecided | RequestError::NotFound) => {}
            Err(RequestError::Db(error)) => return Err(error),
            Err(other) => return Err(DbError::InvalidData(other.to_string())),
        }
    }
    Ok(())
}

/// Denies the pending `network-access` request `request_id` as `decider`, with their `comment`,
/// and creates a deny rule for exactly its host ("Deny always", design D5). A deny rule that
/// exists already counts as created. Returns [`RequestError::Invalid`] for a request of another
/// type; the caller checked `approval:decide`.
pub async fn deny_always(
    pool: &PgPool,
    request_id: RequestId,
    decider: &Principal,
    roles: &[String],
    comment: Option<&str>,
) -> Result<RequestRow, RequestError> {
    let mut tx = pool.begin().await?;
    // Same lock order as deciding: the type's locks, then the task.
    NetworkAccess.lock(&mut tx).await?;
    let actor = Actor {
        principal: decider,
        roles,
    };
    let denied = deny_in(&mut tx, Some(&NetworkAccess), request_id, actor, comment).await?;
    if denied.approval_type.as_deref() != Some(NETWORK_ACCESS) {
        return Err(RequestError::Invalid(
            "only network-access requests can be denied always".into(),
        ));
    }
    let (host, _port) = requested_target(&denied.payload)?;
    match create_deny_rule(&mut tx, &host, actor, Some(request_id)).await {
        // The rule exists already: what the decision asks for is in place.
        Ok(_) | Err(DbError::Conflict(_)) => {}
        Err(error) => return Err(error.into()),
    }
    tx.commit().await?;
    Ok(denied)
}

#[cfg(test)]
mod tests;
