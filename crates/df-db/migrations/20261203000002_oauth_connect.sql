-- Connect flow for `oauth` credential references (forgejo-oauth-app, ADR-0069).
--
-- `NOT NULL` without default is safe: no UI created an OAuth client before this migration.
ALTER TABLE oauth_clients
    ADD COLUMN issuer TEXT NOT NULL
        CHECK (issuer ~ '^https?://' AND octet_length(issuer) <= 2048),
    ADD COLUMN authorization_endpoint TEXT NOT NULL
        CHECK (authorization_endpoint ~ '^https?://' AND octet_length(authorization_endpoint) <= 2048),
    -- Bumped by a disconnect and by an issuer or client ID change; a connect stores its grant only
    -- if it is unchanged since the connect started.
    ADD COLUMN generation BIGINT NOT NULL DEFAULT 0;

-- On the credential reference, not the OAuth client: the discard of a data key can delete the client.
ALTER TABLE credential_refs
    ADD COLUMN authorization_needed_since TIMESTAMPTZ,
    ADD COLUMN authorization_needed_reason TEXT
        CHECK (authorization_needed_reason IN ('refresh-rejected', 'key-discarded')),
    ADD CONSTRAINT credential_refs_authorization_needed CHECK (
        (authorization_needed_since IS NULL) = (authorization_needed_reason IS NULL)
        AND (authorization_needed_since IS NULL OR kind = 'oauth'));

CREATE INDEX credential_refs_authorization_needed_idx
    ON credential_refs (authorization_needed_since) WHERE authorization_needed_since IS NOT NULL;

ALTER TABLE oauth_grants
    -- Login of the account the grant acts as, from the forge; not a secret. NULL for clients
    -- without an account step.
    ADD COLUMN account TEXT CHECK (account ~ '^[A-Za-z0-9._-]{1,255}$');
