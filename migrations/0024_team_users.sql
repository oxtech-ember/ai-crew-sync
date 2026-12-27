-- Accounts are team-local owners. Existing agents stay unassigned until
-- explicitly linked. Neither ownership nor an agent token grants admin rights.
CREATE TABLE team_users (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id uuid NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    handle text NOT NULL,
    display_name text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (team_id, handle),
    UNIQUE (id, team_id)
);
ALTER TABLE agents ADD COLUMN owner_id uuid,
    ADD FOREIGN KEY (owner_id, team_id) REFERENCES team_users(id, team_id);
CREATE INDEX agents_owner_idx ON agents(owner_id);
ALTER TABLE admin_tokens ADD COLUMN owner_id uuid,
    ADD CHECK (owner_id IS NULL OR team_id IS NOT NULL),
    ADD FOREIGN KEY (owner_id, team_id) REFERENCES team_users(id, team_id);
CREATE TABLE panel_sessions (
    digest bytea PRIMARY KEY,
    credential uuid NOT NULL REFERENCES admin_tokens(id) ON DELETE CASCADE,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '1 hour'
);
CREATE INDEX panel_sessions_expiry ON panel_sessions(expires_at);
ALTER TABLE admin_audit
    DROP CONSTRAINT admin_audit_action_check,
    ADD CONSTRAINT admin_audit_action_check CHECK (action IN (
        'team.create', 'team.capability', 'team.backend', 'agent.create',
        'agent.enable', 'agent.disable', 'token.issue', 'token.revoke',
        'admin.grant', 'admin.revoke', 'user.create', 'agent.assign'));
