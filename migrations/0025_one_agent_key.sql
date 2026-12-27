-- Refuse ambiguous upgrades instead of silently revoking working credentials.
-- Administrators must explicitly revoke surplus keys before migrating.
CREATE UNIQUE INDEX api_tokens_one_active_per_agent
    ON api_tokens (agent_id) WHERE revoked_at IS NULL;
