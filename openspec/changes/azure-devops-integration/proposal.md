# Proposal

## Why

Many teams keep their code, pull requests, pipelines and work items in Azure DevOps. Dark Factory can't serve them: there's no plugin. Microsoft restricts personal access tokens (PATs) and recommends Entra ID service principals with workload identity federation, which needs a public service-account issuer; many clusters, including homelab and local ones, don't have one. `forge-contract-generalization` makes the contract fit Azure DevOps. This change adds the plugin and both ways to authenticate.

## What Changes

Builds on `forge-contract-generalization`. Independent of `jira-issue-tracker`: the issue side uses the issue contract that exists when this change is implemented (today: `issue-ref {repo, number}`); whichever of the two is implemented second adapts the other (Jira's tracker scope would be `organization/project`, the issue key the work item id).

- **Plugin `azure-devops`** (`plugins/azure-devops`, world `forge-with-registration`) for Azure DevOps Services on `dev.azure.com` (REST API `7.1`):
  - Pull requests with native drafts (`isDraft`).
  - Top-level comments as threads with status `closed`.
  - Review threads, and votes as reviews.
  - Merge with the merge strategy that branch policies allow, in the order no-fast-forward, squash, rebase, never bypassing policies.
  - Branches.
- **Work items as the project's issues** in the repository's project: type from setting `work-item-type` (default `Issue`), descriptions and comments in Markdown, tags as labels, state categories Completed and Removed as closed, listing through WIQL.
- **CI from Azure Pipelines:** one check per job of the builds of a commit plus commit statuses, and for a pull request the builds of `refs/pull/<n>/merge` and its statuses; job logs from the build timeline; job id `{buildId}/{logId}`.
- **Service hooks:** the plugin creates five subscriptions itself (`webhook-registration`): votes, status changes, PR comments, failed builds, work item comments. The webhook secret is the Basic password, checked with `verify-secret`; headers `X-DF-Event` and `X-DF-Repository` name the kind and the repository. Builds and status changes are parsed from the payload; votes and comments are completed through the API with `resolve`, because their payloads lack the voter, the file context and mention ids.
- **Identities:** logins are identity GUIDs, with display names. `member` = transitive member of a group from setting `member-groups` (default `[Project]\Contributors`, `[Project]\Project Administrators`).
- **Entra ID workload identity federation** (new auth scheme `entra`): the control plane exchanges a projected service-account token for Azure DevOps tokens, caches them and renews them before they expire. Projects on an `entra` route need no forge credential.
- **PAT** (new auth scheme `basic-token`): the project's forge credential holds the PAT of a dedicated Azure DevOps user; the host sends `Authorization: Basic base64(":" + PAT)`, the Git proxy uses it unchanged as the Basic password.
- **Git proxy:** a forge credential can be a bearer token; for `entra` routes the gateway sends `Authorization: Bearer` to Azure DevOps and gets renewed tokens through policy distribution before the old ones expire.
- **Repository URLs** on `*.visualstudio.com` are rejected with a message showing the `dev.azure.com` form.
- **Delivery:** `ForgeKind::AzureDevOps` with its own icon; plugin image `plugin-azure-devops`; a commented `plugins.azure-devops` example in the chart's `values.yaml`; a Helm value for the projected token.
- **Docs:** plugin README (settings, API calls, permissions, error mapping), setup guide (federation: app registration, federated credential with the cluster issuer, service principal in the organisation; PAT: dedicated user and token scopes; permissions for both).

## Capabilities

### New Capabilities
- `azure-devops-integration`: the Azure DevOps plugin: pull requests, reviews, merges, work items, CI, service hooks, identities, errors.
- `entra-authentication`: tokens from Entra ID by workload identity federation for a plugin route: caching, renewal, failures.

### Modified Capabilities
- `plugin-host`: auth schemes `entra` and `basic-token`.
- `git-proxy`: bearer credentials toward the forge.
- `egress-policy-distribution`: Git route credentials can be bearer tokens that are renewed.
- `configuration-management`: no forge credential for projects on an `entra` route; `visualstudio.com` URLs rejected; the Azure DevOps icon.
- `build-pipeline`: the Azure DevOps plugin component and image.
- `helm-deployment`: projected service-account token for Entra federation.

## Impact

- **Code:** new crate `plugins/azure-devops`; `crates/df-core` (`AuthScheme::Entra`, routing, `ForgeKind`), `crates/df-plugins` (token source, bindings, tests), `crates/dark-factory` (token renewal task), `crates/df-gateway` and `contract/proto/darkfactory/gateway/v1/gateway.proto` (bearer credential, field numbers `<n1>`…), `crates/df-web` (project form, icon), `tools/xtask` (`update-azure-devops-spec`), `deploy/` (image, chart), docs.
- **External:** Azure DevOps Services REST API 7.1, Microsoft Entra ID token endpoint. Verified while planning (design, Context and D5): the Microsoft Learn facts named there, the Azure CLI's merge-strategy policy, and deliveries recorded in a real organisation on 2026-11-30, which corrected the documented comment payload and showed that `git.pullrequest.merged` fires for merge previews. Further API details are checked while implementing (tasks group 1).
- **Domain model:** no new glossary terms (Azure DevOps terms stay in the plugin docs). New ADR-0068 (Azure DevOps through workload identity federation or a PAT).
- **Out of scope:**
  - Azure DevOps Server (backlog (proposed at archive)).
  - Entra client secret and client certificate (backlog (proposed at archive)).
  - A keyword trigger as a fallback for mentions (backlog (proposed at archive)).
  - `*.visualstudio.com` URLs (rejected: Microsoft redirects them to `dev.azure.com`).
  - Several Entra identities per plugin entry (backlog (proposed at archive)).
