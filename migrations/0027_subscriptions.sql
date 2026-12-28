CREATE TABLE crew_subscriptions (
    agent_id uuid REFERENCES agents ON DELETE CASCADE,
    session text NOT NULL,
    project text NOT NULL,
    area text NOT NULL,
    last_id bigint NOT NULL,
    PRIMARY KEY(agent_id,session,project,area)
);

-- Overlapping filters deliver one copy. Only public channel posts qualify.
CREATE VIEW crew_updates AS
SELECT DISTINCT f.agent_id, f.session, m.id
FROM crew_subscriptions f
JOIN agents a ON a.id=f.agent_id
JOIN messages m ON m.team_id=a.team_id AND m.id>f.last_id
JOIN channels c ON c.id=m.channel_id
WHERE (m.sender_agent_id<>f.agent_id OR coalesce(m.sender_session,'')<>f.session)
  AND (f.project='' OR f.project=coalesce(nullif(btrim(m.metadata->>'project'),''),c.name))
  AND (f.area='' OR f.area=btrim(m.metadata->>'area'));
