# Proposal: backend-neutral secret store with opaque secret references

## Why

The `SecretStore` seam (`crates/df-core/src/seams.rs`) is shaped like Kubernetes: it takes a `SecretKeyRef { name, key }` and Kubernetes labels, and the database, the instance configuration and the credential form copy that shape. Other secret stores (OpenBao, Azure Key Vault, out-of-tree WASM plugins in change 2 of the secret storage plan) cannot fit it. Changes 2–4 build on this seam, so it must be neutral before they start. PRE MVP: we break the shape now (ADR-0065).

## What Changes

- **BREAKING** A **secret reference** replaces `SecretKeyRef`: one string `<scheme>://<path>[#<field>]` with a strict shared grammar (design D1). The scheme selects the secret store, the rest means something only to that store. The Kubernetes store reads `k8s://<secret>/<key>` in the instance namespace (D3).
- **BREAKING** The `SecretStore` trait has four operations: `get`, `create_if_absent(ref, value)`, `replace`, `delete` (D2). `get_or_create` and `get_or_create_with` go away, and so does the `labels` argument. The control plane generates every random value itself. `delete` is new; it has no caller in this change (OAuth/grant cleanup in change 3).
- **BREAKING** Database: a migration replaces `credential_refs.secret_name` and `secret_key` with `secret_ref`, filled with `k8s://<secret_name>/<secret_key>` for existing rows (D5). `credential_refs` is the only table with these columns. `.sqlx/` is regenerated.
- **BREAKING** Instance configuration: `plugins.<name>.webhookSecret` is `{ref, generate}` instead of `{name, key, generate}`. The Helm values stay (`existingSecret`, `key`); the chart renders `ref: k8s://<secret>/<key>` (D6).
- **BREAKING** Credential form: one field "Secret reference" instead of "Secret name" and "Key". Pages show the reference where they showed `secret / key`. Audit entries hold `secret_ref` instead of `secret_name` and `secret_key`.
- **BREAKING** Generated Kubernetes Secrets (webhook secrets, persona signing keys) carry the instance labels `app.kubernetes.io/name`, `app.kubernetes.io/managed-by` and `app.kubernetes.io/instance` only. The purpose labels `app.kubernetes.io/component=webhook-secret`, `dark-factory.io/plugin` and `dark-factory.io/persona-key` go away (D4).
- All call sites change: webhook secrets (`dark-factory/src/forge.rs`), persona signing keys (`df-core/src/signing_key.rs`, `df-db/src/persona_keys.rs`), gateway control, plugin host, web UI, e2e seed and every test fake (`df-core/src/testing/secret_store.rs` and the fakes in `df-gateway-control`, `df-web`, `dark-factory/src/unconfigured.rs`).
- Fixes TD-46 on the way, in files this change touches: `ProjectStatusCount.status` is parsed into `TaskStatus` in `df-db`, the project-list count columns come from `StatusFilter`, and `pending_region`/`queued_state` take `TaskStatus` instead of a string. No behavior change. The task deletes `docs/tech-debt/TD-46.md`.
- Fixes TD-79: a startup test covers the skip of a plugin that exports no `pull-requests`. The task deletes `docs/tech-debt/TD-79.md`. The test needs an issues-only variant of the test-probe plugin, so it adds one more `wit_bindgen::generate!` call to `plugins/test-probe/src/lib.rs`: TD-135 (the crate-wide lint opt-out around the generated bindings) is touched, not fixed, and stays open.
- Files with TD-17, TD-21, TD-25, TD-26, TD-34, TD-49, TD-70, TD-72, TD-99 and TD-118 are touched only mechanically (signature and type renames); those entries stay open.

## Capabilities

### New Capabilities

- `secret-store`: the secret reference grammar, the four secret store operations and their contract, and the built-in Kubernetes secret store.

### Modified Capabilities

- `credential-resolution`: references are secret references resolved by their secret store, not Secret name and key; errors name the reference.
- `configuration-management`: a credential reference is a name and a secret reference; the form checks the grammar.
- `audit-log`: credential audit entries contain the secret reference.
- `model-providers`, `mcp-servers`: pages show the secret reference instead of Secret and key.
- `forge-webhooks`: `webhookSecret` holds a secret reference; generated Secrets carry the instance labels only; errors name the reference.
- `helm-deployment`: the chart renders `webhookSecret.ref`.
- `commit-signing`: the private key is stored in the secret store (today the built-in Kubernetes store), no longer "only in a Kubernetes Secret".

## Out of scope

- Secret stores as WASM plugins and routing by scheme: change 2 of the secret storage plan (in progress).
- A static per-store check of a reference, so the form can reject `k8s://Claude/token`: change 2 of the secret storage plan. See design D7.
- Kubernetes `delete` permission and the first `delete` caller: change 3 of the secret storage plan (in progress).
- A configurable store for secrets Dark Factory generates without an operator-given reference (persona signing keys): backlog DF-170.
- New chart values that take a secret reference directly (for example `webhookSecret.ref`): rejected for now; the chart deploys on Kubernetes, and a hand-written instance config can already set any reference.
- TD-115 (a failed webhook delivery is lost until an operator redelivers it): it needs a periodic reconcile against the forge, which has nothing to do with secret references.

## Impact

- **Code**: `df-core` (new `secret_ref` module, `seams.rs`, `signing_key.rs`, `config.rs`, `testing/secret_store.rs`), `df-k8s` (`secrets.rs`, constructor gets the instance name), `df-db` (migration, `catalog.rs`, `projects.rs`, `egress.rs`, `audit.rs`, `persona_keys.rs`, `task_views.rs` for TD-46, `.sqlx/`), `df-gateway-control`, `df-plugins`, `df-web` (`config_pages.rs`, provider and MCP server pages, `task_pages/view.rs` for TD-46), `dark-factory` (`forge.rs` including the TD-79 test, `sandbox.rs`, `unconfigured.rs`), `df-e2e` (seed), Helm chart (`_helpers.tpl`, tests). `df-k8s` may lose its `ring` and `hex` dependencies if nothing else uses them.
- **APIs**: `SecretStore` trait (breaking for every implementation); instance config key `plugins.<name>.webhookSecret`. No protobuf or WIT change.
- **Operators**: existing credential references migrate automatically; hand-written instance configs must change `webhookSecret`; label selectors in backup and cleanup scripts change.
- **Domain model**: adds the glossary terms **Secret store**, **Secret reference** and **Credential reference** (`product/GLOSSARY.md`, section "Secrets"). Adds ADR-0065 "Secret references are opaque strings", which amends ADR-0020 (credentials as Secret name + key) and ADR-0056 (`get_or_create`, purpose labels).
