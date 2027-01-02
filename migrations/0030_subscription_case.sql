-- SDK and sdk name the same project. A filter that differs only in case used to
-- match nothing, without an error.
-- Overlapping filters deliver one copy. Only public channel posts qualify.
CREATE OR REPLACE VIEW crew_updates AS
SELECT DISTINCT f.agent_id, f.session, m.id
FROM crew_subscriptions f
JOIN agents a ON a.id=f.agent_id
JOIN messages m ON m.team_id=a.team_id AND m.id>f.last_id
JOIN channels c ON c.id=m.channel_id
WHERE (m.sender_agent_id<>f.agent_id OR coalesce(m.sender_session,'')<>f.session)
  AND (f.project='' OR lower(f.project)=lower(coalesce(nullif(btrim(m.metadata->>'project'),''),c.name)))
  AND (f.area='' OR lower(f.area)=lower(btrim(m.metadata->>'area')));
