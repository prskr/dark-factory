-- OAuth grants Dark Factory obtains and refreshes itself (ADR-0066).
--
-- Kind `oauth` of a credential reference: it has no secret reference. Its client secret, if any, is
-- on its OAuth client. The replacement keeps every condition of `credential_refs_kind`.
ALTER TABLE credential_refs ALTER COLUMN secret_ref DROP NOT NULL;
ALTER TABLE credential_refs DROP CONSTRAINT credential_refs_kind,
    ADD CONSTRAINT credential_refs_kind CHECK (
        (kind = 'token' AND secret_ref IS NOT NULL
            AND github_app_id IS NULL AND github_installation_id IS NULL AND github_api_url IS NULL)
        OR (kind = 'github-app' AND secret_ref IS NOT NULL
            -- IS NOT NULL first: a comparison with NULL is NULL, and a CHECK accepts NULL.
            AND github_app_id IS NOT NULL AND github_installation_id IS NOT NULL
            AND github_api_url IS NOT NULL
            AND github_app_id > 0 AND github_installation_id > 0
            AND github_api_url ~ '^https?://' AND octet_length(github_api_url) <= 2048)
        OR (kind = 'oauth' AND secret_ref IS NULL
            AND github_app_id IS NULL AND github_installation_id IS NULL AND github_api_url IS NULL)),
    ADD CONSTRAINT credential_refs_id_kind UNIQUE (id, kind);

-- A sealed value (`df_core::sealed`): `$<algorithm>$k=<key id>$<nonce>$<ciphertext>`.
CREATE TABLE oauth_clients (
    id                  UUID PRIMARY KEY,
    credential_ref_id   UUID NOT NULL UNIQUE,
    credential_kind     TEXT NOT NULL DEFAULT 'oauth' CHECK (credential_kind = 'oauth'),
    client_id           TEXT NOT NULL CHECK (client_id <> '' AND octet_length(client_id) <= 2048),
    token_endpoint      TEXT NOT NULL
        CHECK (token_endpoint ~ '^https?://' AND octet_length(token_endpoint) <= 2048),
    -- RFC 8707 resource indicator, sent in token requests; NULL when the server needs none.
    resource            TEXT CHECK (resource ~ '^https?://[^#]*$' AND octet_length(resource) <= 2048),
    scopes              TEXT[] NOT NULL DEFAULT '{}',
    token_endpoint_auth TEXT NOT NULL,
    -- Client secret an operator provides: a secret reference.
    client_secret_ref   TEXT CHECK (octet_length(client_secret_ref) <= 1024),
    -- Client secret Dark Factory obtained by registration: sealed.
    client_secret       TEXT CONSTRAINT oauth_clients_client_secret_sealed CHECK (
        client_secret ~ '^\$(xchacha20poly1305|aes-256-gcm)\$k=[1-9][0-9]{0,8}\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+$'),
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT oauth_clients_owner FOREIGN KEY (credential_ref_id, credential_kind)
        REFERENCES credential_refs (id, kind) ON DELETE CASCADE,
    CONSTRAINT oauth_clients_auth CHECK (
        (token_endpoint_auth IN ('client_secret_basic', 'client_secret_post')
            AND num_nonnulls(client_secret_ref, client_secret) = 1)
        OR (token_endpoint_auth = 'none' AND client_secret_ref IS NULL AND client_secret IS NULL))
);

CREATE TABLE oauth_grants (
    id              UUID PRIMARY KEY,
    oauth_client_id UUID NOT NULL REFERENCES oauth_clients(id) ON DELETE CASCADE,
    subject         TEXT NOT NULL CHECK (subject <> '' AND octet_length(subject) <= 512),
    access_token    TEXT NOT NULL CONSTRAINT oauth_grants_access_token_sealed CHECK (
        access_token ~ '^\$(xchacha20poly1305|aes-256-gcm)\$k=[1-9][0-9]{0,8}\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+$'),
    refresh_token   TEXT CONSTRAINT oauth_grants_refresh_token_sealed CHECK (
        refresh_token ~ '^\$(xchacha20poly1305|aes-256-gcm)\$k=[1-9][0-9]{0,8}\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+$'),
    -- When the current tokens were obtained; with expires_at it gives the lifetime.
    obtained_at     TIMESTAMPTZ NOT NULL,
    -- 9999-01-01 for a token without a known expiry.
    expires_at      TIMESTAMPTZ NOT NULL,
    scopes          TEXT[] NOT NULL DEFAULT '{}',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Both tokens of a grant use one key and algorithm.
    CONSTRAINT oauth_grants_one_key CHECK (refresh_token IS NULL
        OR split_part(refresh_token, '$', 2) || split_part(refresh_token, '$', 3)
         = split_part(access_token, '$', 2) || split_part(access_token, '$', 3)),
    CONSTRAINT oauth_grants_lifetime CHECK (expires_at > obtained_at),
    CONSTRAINT oauth_grants_client_subject UNIQUE (oauth_client_id, subject)
);

CREATE INDEX oauth_grants_refresh_due ON oauth_grants (expires_at) WHERE refresh_token IS NOT NULL;
