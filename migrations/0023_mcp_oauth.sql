-- Opaque MCP grants. Only hashes, never the agent's bearer secret.
CREATE TABLE mcp_oauth_clients (
    id uuid PRIMARY KEY,
    redirects text[] NOT NULL,
    method text NOT NULL,
    secret_digest bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE mcp_oauth_grants (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    client_id uuid NOT NULL REFERENCES mcp_oauth_clients ON DELETE CASCADE,
    parent_id uuid NOT NULL REFERENCES api_tokens ON DELETE CASCADE,
    audience text NOT NULL,
    redirect_uri text NOT NULL,
    challenge text NOT NULL,
    code_digest bytea UNIQUE NOT NULL,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '90 seconds',
    access_digest bytea UNIQUE,
    access_until timestamptz,
    refresh_digest bytea UNIQUE
);
CREATE INDEX mcp_oauth_expiry ON mcp_oauth_grants(expires_at);
CREATE INDEX mcp_oauth_parent ON mcp_oauth_grants(parent_id);
CREATE TABLE mcp_oauth_used (
    digest bytea PRIMARY KEY,
    grant_id uuid NOT NULL REFERENCES mcp_oauth_grants ON DELETE CASCADE
);
CREATE INDEX mcp_oauth_used_grant ON mcp_oauth_used(grant_id);
