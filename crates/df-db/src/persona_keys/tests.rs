use super::*;
use crate::catalog::{PersonaInput, save_persona};
use df_core::signing_key::SigningKey;
use df_core::testing::FakeSecretStore;
use df_core::{GeneratedSecrets, SecretRef, SecretStore, SecretStoreRouter, SecretStores, UserId};
use secrecy::ExposeSecret;
use std::sync::Arc;
use std::time::Duration;

/// The signing key of persona `id` in the Kubernetes store.
fn key_ref(id: Uuid) -> SecretRef {
    GeneratedSecrets::Kubernetes.persona_key(PersonaId::from_uuid(id))
}

/// `store` as the default secret store, with the Kubernetes names.
fn default_store(store: &FakeSecretStore) -> DefaultSecretStore {
    DefaultSecretStore::for_tests(Arc::new(store.clone()), GeneratedSecrets::Kubernetes)
}

/// Replica `n` of the control plane: its own stores and cache over the shared `k8s` and `bao`
/// fakes, with a cache lifetime of 30 s.
fn replica(k8s: &FakeSecretStore, bao: &FakeSecretStore, prefix: &SecretRef) -> SecretStores {
    SecretStores::new(
        SecretStoreRouter::new(Arc::new(k8s.clone())).with_store("bao", Arc::new(bao.clone())),
        Duration::from_secs(30),
        GeneratedSecrets::with_prefix(prefix).unwrap(),
    )
}

async fn seeded() -> (PgPool, FakeSecretStore, Uuid, Principal) {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = crate::model_providers::tests::seed_provider(&pool).await;
    let principal = Principal::human(UserId::new(), "Peter");
    let roles = vec!["board-member".to_string()];
    let persona = save_persona(
        &pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &PersonaInput {
            handle: "linus".into(),
            display_name: "Linus".into(),
            commit_email: "linus@example.org".into(),
            description: String::new(),
            system_prompt: "p".into(),
            harness: "claude-code".into(),
            model: "test-model".into(),
            model_provider_id: provider,
        },
    )
    .await
    .unwrap();
    (pool, FakeSecretStore::new(), persona.id, principal)
}

async fn stored(pool: &PgPool, id: Uuid) -> (Option<String>, Option<String>) {
    sqlx::query_as("SELECT signing_public_key, signing_fingerprint FROM personas WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn audit_details(pool: &PgPool, action: &str) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(action)
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_new_persona_has_no_key_and_sync_creates_it_once() {
    let (pool, secrets, id, _) = seeded().await;
    assert_eq!(stored(&pool, id).await, (None, None));

    let first = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();
    let again = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();

    assert_eq!(first, again);
    assert_eq!(
        stored(&pool, id).await,
        (
            Some(first.public_key.clone()),
            Some(first.fingerprint.clone())
        )
    );
    let created = secrets.created();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].0, key_ref(id));
    let private = secrets.get(&created[0].0).await.unwrap();
    assert_eq!(
        SigningKey::from_openssh(&private).unwrap().public_key(),
        first.public_key
    );
    assert!(
        audit_details(&pool, "persona.signing_key.reconcile")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_key_from_before_secret_references_is_kept() {
    let (pool, secrets, id, _) = seeded().await;
    let existing = SigningKey::generate().unwrap();
    let old_address = SecretRef::parse(&format!("k8s://df-persona-key-{id}/id_ed25519")).unwrap();
    secrets.insert(&old_address, existing.private_openssh().expose_secret());

    let synced = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();

    assert_eq!(synced.public_key, existing.public_key());
    assert!(
        secrets.created().is_empty(),
        "the stored key is not replaced"
    );
}

#[tokio::test]
async fn rotation_of_a_persona_without_a_key_creates_it() {
    let (pool, secrets, id, principal) = seeded().await;
    let roles = vec!["board-member".to_string()];

    let new = rotate_signing_key(
        &pool,
        &default_store(&secrets),
        Actor {
            principal: &principal,
            roles: &roles,
        },
        id,
    )
    .await
    .unwrap();

    let created = secrets.created();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].0, key_ref(id));
    assert_eq!(
        SigningKey::from_openssh(&created[0].1)
            .unwrap()
            .public_key(),
        new.public_key
    );
}

#[tokio::test]
async fn rotation_replaces_secret_and_columns_and_audits_both_fingerprints() {
    let (pool, secrets, id, principal) = seeded().await;
    let old = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();
    let roles = vec!["board-member".to_string()];

    let new = rotate_signing_key(
        &pool,
        &default_store(&secrets),
        Actor {
            principal: &principal,
            roles: &roles,
        },
        id,
    )
    .await
    .unwrap();

    assert_ne!(new, old);
    assert_eq!(
        stored(&pool, id).await.0.as_deref(),
        Some(new.public_key.as_str())
    );
    let private = secrets.get(&key_ref(id)).await.unwrap();
    assert_eq!(
        SigningKey::from_openssh(&private).unwrap().fingerprint(),
        new.fingerprint
    );
    let audit = audit_details(&pool, "persona.signing_key.rotate").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["old_fingerprint"], old.fingerprint);
    assert_eq!(audit[0]["new_fingerprint"], new.fingerprint);
    assert!(!audit[0].to_string().contains("PRIVATE"));
}

#[tokio::test]
async fn a_failed_secret_write_leaves_the_key_audit_and_database_as_they_were() {
    let (pool, secrets, id, principal) = seeded().await;
    let old = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();
    secrets.fail_replace(Some(SecretError::Backend("forbidden".into())));
    let roles = Vec::new();

    let err = rotate_signing_key(
        &pool,
        &default_store(&secrets),
        Actor {
            principal: &principal,
            roles: &roles,
        },
        id,
    )
    .await
    .unwrap_err();

    assert!(err.to_string().contains("forbidden"), "{err}");
    assert_eq!(
        stored(&pool, id).await.0.as_deref(),
        Some(old.public_key.as_str())
    );
    assert!(
        audit_details(&pool, "persona.signing_key.rotate")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn sync_takes_over_the_key_of_the_secret_when_the_database_holds_another_one() {
    let (pool, secrets, id, _) = seeded().await;
    let old = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();
    // A rotation replaced the Secret and then failed to store the public key.
    let replaced = SigningKey::generate().unwrap();
    secrets
        .replace(&key_ref(id), replaced.private_openssh())
        .await
        .unwrap();

    let synced = sync_signing_key(&pool, &default_store(&secrets), id)
        .await
        .unwrap();

    assert_eq!(synced.public_key, replaced.public_key());
    assert_eq!(stored(&pool, id).await.0, Some(replaced.public_key()));
    let audit = audit_details(&pool, "persona.signing_key.reconcile").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["old_fingerprint"], old.fingerprint);
    assert_eq!(audit[0]["new_fingerprint"], replaced.fingerprint());
    assert_eq!(
        secrets.get(&key_ref(id)).await.unwrap().expose_secret(),
        replaced.private_openssh().expose_secret()
    );
}

#[tokio::test]
async fn only_runs_that_have_not_ended_count_as_active_runs_of_the_persona() {
    let (pool, _secrets, id, _) = seeded().await;
    let project = df_core::ProjectId::new();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, base_branch)
         VALUES ($1, 'DF', 'Dark Factory', 'https://git.example.org/o/r.git', 'img:latest', 'main')",
    )
    .bind(project.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    let mut tasks = Vec::new();
    for title in ["Fix", "Fix more"] {
        let (task, _) = crate::tasks::create_task(
            &pool,
            crate::tasks::NewTask {
                project_id: project,
                persona_id: PersonaId::from_uuid(id),
                title: Some(title.into()),
                description: String::new(),
                issue_number: None,
                created_by: Principal::system("test"),
                parent_id: None,
                depends_on: Vec::new(),
            },
        )
        .await
        .unwrap();
        tasks.push(task.id);
    }
    assert_eq!(active_run_count(&pool, id).await.unwrap(), 0);

    for (task, number, state) in [
        (tasks[0], 1, "succeeded"),
        (tasks[0], 2, "running"),
        (tasks[1], 1, "pending"),
    ] {
        sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, $3, $4)")
            .bind(Uuid::now_v7())
            .bind(task.as_uuid())
            .bind(number)
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
    }

    assert_eq!(active_run_count(&pool, id).await.unwrap(), 2);
}

#[tokio::test]
async fn an_unknown_persona_is_not_found() {
    let (pool, secrets, _, _) = seeded().await;
    let err = sync_signing_key(&pool, &default_store(&secrets), Uuid::now_v7())
        .await
        .unwrap_err();
    assert!(matches!(err, KeyError::Db(DbError::NotFound(_))), "{err}");
    assert!(secrets.created().is_empty());
}

#[tokio::test]
async fn with_a_prefix_the_key_is_created_below_it_through_create_if_absent() {
    let (pool, k8s, id, _) = seeded().await;
    let (bao, prefix) = (
        FakeSecretStore::new(),
        SecretRef::parse("bao://secret/dark-factory").unwrap(),
    );
    let stores = replica(&k8s, &bao, &prefix);

    sync_signing_key(&pool, &stores.default_store, id)
        .await
        .unwrap();

    let created = bao.created();
    assert_eq!(created.len(), 1);
    assert_eq!(
        created[0].0.as_str(),
        format!("bao://secret/dark-factory/df-persona-key-{id}")
    );
    assert!(k8s.created().is_empty());
}

#[tokio::test]
async fn a_rotation_on_another_replica_is_seen_through_the_default_store_despite_the_cache() {
    let (pool, k8s, id, principal) = seeded().await;
    let (bao, prefix) = (
        FakeSecretStore::new(),
        SecretRef::parse("bao://secret/dark-factory").unwrap(),
    );
    let (a, b) = (replica(&k8s, &bao, &prefix), replica(&k8s, &bao, &prefix));
    let key = GeneratedSecrets::with_prefix(&prefix)
        .unwrap()
        .persona_key(PersonaId::from_uuid(id));
    sync_signing_key(&pool, &a.default_store, id).await.unwrap();
    let old_value = b.credentials.get(&key).await.unwrap(); // B caches the old key

    let roles = Vec::new();
    let rotated = rotate_signing_key(
        &pool,
        &a.default_store,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        id,
    )
    .await
    .unwrap();
    let synced = sync_signing_key(&pool, &b.default_store, id).await.unwrap();

    assert_eq!(synced, rotated);
    assert_eq!(stored(&pool, id).await.0, Some(rotated.public_key));
    assert_eq!(
        b.credentials.get(&key).await.unwrap().expose_secret(),
        old_value.expose_secret(),
        "the cached view still has the old key"
    );
}
