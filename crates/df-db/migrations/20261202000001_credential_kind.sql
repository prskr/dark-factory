-- A credential reference has a kind: a fixed `token` (`secret_ref` names it) or a `github-app`
-- (`secret_ref` names the App's private key; the App ID, installation ID and API URL are stored
-- with it). Existing references stay tokens. The default stays so that the previous image can
-- still insert references after a rollback.
ALTER TABLE credential_refs
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'token',
    ADD COLUMN github_app_id BIGINT,
    ADD COLUMN github_installation_id BIGINT,
    ADD COLUMN github_api_url TEXT;
ALTER TABLE credential_refs
    ADD CONSTRAINT credential_refs_kind CHECK (
        (kind = 'token'
            AND github_app_id IS NULL AND github_installation_id IS NULL AND github_api_url IS NULL)
        OR (kind = 'github-app'
            -- IS NOT NULL first: a comparison with NULL is NULL, and a CHECK accepts NULL.
            AND github_app_id IS NOT NULL AND github_installation_id IS NOT NULL
            AND github_api_url IS NOT NULL
            AND github_app_id > 0 AND github_installation_id > 0
            AND github_api_url ~ '^https?://' AND octet_length(github_api_url) <= 2048));
