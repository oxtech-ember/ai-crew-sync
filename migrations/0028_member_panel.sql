-- A personal panel login is never an admin or MCP credential.
CREATE TABLE panel_access (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_id uuid UNIQUE NOT NULL REFERENCES team_users ON DELETE CASCADE,
    digest bytea UNIQUE NOT NULL
);
ALTER TABLE panel_sessions ALTER COLUMN credential DROP NOT NULL,
    ADD COLUMN member_access uuid REFERENCES panel_access ON DELETE CASCADE,
    ADD CHECK (num_nonnulls(credential, member_access)=1);
ALTER TABLE admin_audit ADD COLUMN actor_user_id uuid,
    DROP CONSTRAINT admin_audit_action_check,
    ADD CONSTRAINT admin_audit_action_check CHECK (action IN (
        'team.create', 'team.capability', 'team.backend', 'agent.create',
        'agent.enable', 'agent.disable', 'token.issue', 'token.revoke',
        'admin.grant', 'admin.revoke', 'user.create', 'agent.assign',
        'panel.grant','panel.revoke'));
