# ADR-0068: Azure DevOps through workload identity federation or a personal access token

- **Status:** Proposed (change `azure-devops-integration`)
- **Date:** 2026-12-01
- **Related:** [ADR-0010](0010-credentials-in-the-sandbox.md), [ADR-0029](0029-egress-gateway-and-generated-network-policies.md), [ADR-0065](0065-secret-references-are-opaque-strings.md), [ADR-0067](0067-forge-neutral-plugin-contract.md)

## Context

The usual way to automate Azure DevOps is a personal access token (PAT). Microsoft restricts PATs (organisation policies can block them, global tokens are retired) and recommends Entra ID service principals or managed identities, with workload identity federation preferred over certificates and client secrets. Federation needs a service-account issuer that Entra can reach over the internet; homelab and local clusters often don't have one. Entra tokens expire after about an hour, while the forge credentials of Dark Factory are long-lived Secret values today, also in the gateway.

## Decision

- Two ways to authenticate, chosen per plugin entry:
  - **Workload identity federation** (auth scheme `entra`): an Entra ID service principal; the control plane exchanges a projected service-account token for Azure DevOps tokens, caches and renews them, injects them into plugin calls and sends them to the gateway in the policy snapshot as bearer credentials, renewed before they expire. Projects on such a route need no forge credential. Only the control plane talks to Entra.
  - **PAT** (auth scheme `basic-token`): the project's forge credential holds the token of a dedicated Azure DevOps user; the host sends `Authorization: Basic base64(":" + token)`, the Git proxy sends it as the Basic password as for other forges.
- Federation is the documented default; PAT is for clusters without a public issuer, local setups and tests.
- Entra client secrets and certificates are not supported in the first version.

## Consequences

- No long-lived Azure DevOps secret where the cluster has a public issuer.
- With federation, the gateway's forge credentials can expire; the control plane keeps them fresh, so a control plane outage longer than the token lifetime stops pushes.
- With a PAT, Dark Factory does not track expiry: calls fail with `unauthorized` and the operator rotates the secret. Organisations that block PATs need federation.
- The identity (service principal or PAT user) needs an access level that includes Azure Repos: Basic or higher (Microsoft Learn: "Azure Repos access requires Basic or a higher functional access level"), a paid licence after the free users.

## Alternatives considered

- **Entra only, no PATs:** cleaner, but unusable on clusters without a public issuer and slower to try out.
- **Entra client secret as the second flow:** a long-lived secret like a PAT, but more code (token exchange) for the same exposure; backlog.
- **Entra client certificate:** safer than a secret, more setup and code; backlog.
- **PAT through a generic `basic` scheme (`user:token` in the secret, as `jira-issue-tracker` plans):** the Git proxy uses the same secret as the password; a separate scheme keeps one secret value (the bare token) for both.
- **authentik as the federation issuer:** Entra would need it to be publicly reachable with matching `sub` and `aud`; the operator's setup does not allow it.
