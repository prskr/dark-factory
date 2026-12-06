-- OAuth for third-party MCP servers (mcp-oauth-servers).

ALTER TABLE oauth_clients
    -- Whether the control plane refuses private addresses for every request it makes for this
    -- credential (D6). Forgejo clients keep false: their URLs are operator configuration.
    ADD COLUMN block_private_addresses BOOLEAN NOT NULL DEFAULT false,
    -- The client was registered by Dark Factory (RFC 7591) instead of entered; the credential
    -- form and page tell the two apart.
    ADD COLUMN registered_automatically BOOLEAN NOT NULL DEFAULT false,
    -- `client_credentials`: a machine client without sign-in (D12).
    ADD COLUMN grant_type TEXT NOT NULL DEFAULT 'authorization_code'
        CONSTRAINT oauth_clients_grant_type_check
        CHECK (grant_type IN ('authorization_code', 'client_credentials')),
    ALTER COLUMN authorization_endpoint DROP NOT NULL,
    ADD CONSTRAINT oauth_clients_authorization_endpoint_needed
        CHECK (grant_type = 'client_credentials' OR authorization_endpoint IS NOT NULL),
    ADD CONSTRAINT oauth_clients_client_credentials_complete
        CHECK (grant_type = 'authorization_code'
            OR (resource IS NOT NULL AND client_secret_ref IS NOT NULL AND token_endpoint_auth <> 'none'));

ALTER TABLE credential_refs
    DROP CONSTRAINT credential_refs_authorization_needed_reason_check,
    ADD CONSTRAINT credential_refs_authorization_needed_reason_check
        CHECK (authorization_needed_reason IN
            ('refresh-rejected', 'key-discarded', 'expired', 'client-rejected'));

ALTER TABLE mcp_calls
    DROP CONSTRAINT mcp_calls_outcome_check,
    ADD CONSTRAINT mcp_calls_outcome_check CHECK (outcome IN (
        'ok', 'tool-error', 'rejected', 'upstream-error', 'timeout', 'too-large', 'cancelled',
        'not-authorized'
    ));
