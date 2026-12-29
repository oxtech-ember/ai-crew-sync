-- A fresh link gets a fresh id. Unlinking invalidates all its reply routes.
CREATE TABLE mm_links (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_id uuid UNIQUE NOT NULL REFERENCES team_users ON DELETE CASCADE,
    mm_user text NOT NULL,
    channel text NOT NULL,
    since_ms bigint NOT NULL,
    UNIQUE (channel)
);
CREATE TABLE mm_codes (
    owner_id uuid PRIMARY KEY REFERENCES team_users ON DELETE CASCADE,
    digest bytea UNIQUE NOT NULL,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '5 minutes'
);
CREATE TABLE mm_threads (
    root text PRIMARY KEY,
    link_id uuid NOT NULL REFERENCES mm_links ON DELETE CASCADE,
    question bigint UNIQUE NOT NULL REFERENCES messages ON DELETE CASCADE
);
ALTER TABLE messages ADD COLUMN mm_post text UNIQUE;
-- Human identities never authenticate as agents.
ALTER TABLE agents ADD CONSTRAINT human_identity CHECK
    (name NOT LIKE 'human:%' OR (disabled_at IS NOT NULL AND owner_id IS NULL));
