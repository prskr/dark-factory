-- The MCP server owns its OAuth credential reference (mcp-oauth-server-form, D2 and D10).

ALTER TABLE mcp_servers
    -- The server created the credential reference it points at and deletes it with itself.
    ADD COLUMN owns_credential BOOLEAN NOT NULL DEFAULT false;

-- An OAuth credential reference that servers already use becomes owned by the oldest of them.
UPDATE mcp_servers
SET owns_credential = true
WHERE id IN (
    SELECT DISTINCT ON (s.credential_ref_id) s.id
    FROM mcp_servers s
    JOIN oauth_clients o ON o.credential_ref_id = s.credential_ref_id AND o.resource IS NOT NULL
    ORDER BY s.credential_ref_id, s.created_at, s.id
);

CREATE UNIQUE INDEX mcp_servers_owned_credential_idx
    ON mcp_servers (credential_ref_id) WHERE owns_credential;

-- The server's "Private network" switch now decides the control plane's OAuth requests too.
UPDATE oauth_clients o
SET block_private_addresses = NOT s.private_network
FROM mcp_servers s
WHERE s.owns_credential AND s.credential_ref_id = o.credential_ref_id;

-- Automatically registered clients were registered with the redirect URI `/oauth/callback`;
-- saving their server registers them again (grants cascade).
DELETE FROM oauth_clients WHERE registered_automatically;
