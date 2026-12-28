-- A named panel account has no coordination privileges until explicitly enrolled.
CREATE TABLE crew_observers (
    user_id uuid PRIMARY KEY REFERENCES team_users ON DELETE CASCADE,
    can_remind boolean NOT NULL DEFAULT false
);
CREATE TABLE crew_history_access (
    user_id uuid REFERENCES crew_observers ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('group','direct')),
    target uuid NOT NULL,
    since_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY(user_id,kind,target)
);
-- Direct grants are for a single agent's correspondence. Group grants are per thread.
CREATE VIEW crew_feed AS
SELECT m.team_id, m.id::text AS ref, m.created_at AS sent,
       CASE WHEN m.channel_id IS NULL THEN 'direct' ELSE 'channel' END AS kind,
       m.channel_id AS room, m.sender_agent_id AS sender, coalesce(m.sender_session,'') AS chat,
       m.recipient_agent_id AS recipient, coalesce(m.recipient_session,'') AS destination,
       m.body, m.reply_to::text AS parent, nullif(btrim(left(m.metadata->>'area',120)),'') AS area, m.metadata @> '{"question":true}'::jsonb AS question
FROM messages m
UNION ALL
SELECT c.team_id,m.id::text,m.created_at,'group',c.id,m.sender_agent,m.sender_session,
       NULL::uuid,'',m.body,m.reply_to::text,nullif(btrim(left(m.metadata->>'area',120)),''),m.metadata @> '{"question":true}'::jsonb
FROM conversation_messages m JOIN conversations c ON c.id=m.conversation_id
JOIN teams t ON t.id=c.team_id
WHERE t.conversations_enabled AND c.backend='postgres'
  AND m.publication_state='stored' AND m.deleted_at IS NULL AND m.body IS NOT NULL;

CREATE FUNCTION crew_visible(viewer uuid) RETURNS SETOF crew_feed
LANGUAGE sql STABLE AS $$
 SELECT f.* FROM crew_feed f JOIN team_users u ON u.team_id=f.team_id
 JOIN crew_observers o ON o.user_id=u.id
 WHERE u.id=viewer AND (f.kind='channel' OR EXISTS(
 SELECT 1 FROM crew_history_access g WHERE g.user_id=viewer AND g.kind=f.kind
 AND g.since_at<=f.sent AND ((f.kind='group' AND g.target=f.room) OR (f.kind='direct' AND g.target IN (f.sender,f.recipient)))))
$$;

-- Broadcasts and ordinary notifications never create an expectation.
CREATE VIEW crew_waiting AS
WITH targets AS (
 SELECT f.team_id,f.ref,f.recipient AS agent,f.destination AS chat,NULL::uuid AS seat
 FROM crew_feed f WHERE f.kind='direct' AND f.question
 UNION ALL
 SELECT f.team_id,f.ref,r.agent_id,r.session,r.membership_id
 FROM crew_feed f JOIN message_recipients r ON r.message_id::text=f.ref
 WHERE f.kind='group' AND f.question
)
SELECT t.* FROM targets t JOIN crew_feed q ON q.ref=t.ref AND q.team_id=t.team_id
WHERE NOT EXISTS (
 SELECT FROM crew_feed r WHERE r.team_id=q.team_id AND r.kind=q.kind AND r.parent=q.ref
 AND r.sender=t.agent AND (t.chat='' OR r.chat=t.chat)
 AND ((r.kind='group' AND r.room=q.room) OR
     (r.kind='direct' AND r.recipient=q.sender AND (r.destination='' OR r.destination=q.chat)))
);

CREATE TABLE crew_reminders (
    ref text NOT NULL,
    agent uuid REFERENCES agents ON DELETE CASCADE,
    chat text NOT NULL,
    author uuid NOT NULL REFERENCES team_users ON DELETE CASCADE,
    sent timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY(ref,agent,chat)
);

-- Only an explicit acceptance transfers responsibility. A sender may withdraw
-- a pending offer before asking somebody else. Locking one row resolves races.
CREATE TABLE crew_offers (
    message_id bigint PRIMARY KEY REFERENCES messages ON DELETE CASCADE,
    sender uuid NOT NULL REFERENCES agents ON DELETE CASCADE,
    chat text NOT NULL,
    area text NOT NULL,
    response bigint UNIQUE REFERENCES messages ON DELETE RESTRICT,
    accepted boolean,
    CHECK ((response IS NULL) = (accepted IS NULL))
);
CREATE UNIQUE INDEX crew_pending_area ON crew_offers(sender,chat,lower(area))
 WHERE response IS NULL;
