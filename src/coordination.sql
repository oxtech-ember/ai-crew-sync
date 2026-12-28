-- $1 team, $2 human, $3 filters. This read never updates a cursor.
WITH me AS (
 SELECT o.* FROM crew_observers o JOIN team_users u ON u.id=o.user_id
 WHERE o.user_id=$2 AND u.team_id=$1
), visible AS MATERIALIZED (SELECT * FROM crew_visible($2)),
rooms AS (
 SELECT c.id,'channel' AS kind,c.name AS title,c.topic,a.name AS creator,c.created_at,
 NULL::jsonb members FROM channels c LEFT JOIN agents a ON a.id=c.created_by WHERE c.team_id=$1
 UNION ALL
 SELECT c.id,'group',c.title,c.visibility,a.name,c.created_at,
 (SELECT jsonb_agg(jsonb_build_object('agent',s.name,'chat',m.session,'state',m.state,
 'joined',m.accepted_at,'left',m.ended_at) ORDER BY s.name,m.session)
 FROM conversation_memberships m JOIN agents s ON s.id=m.agent_id
 WHERE m.conversation_id=c.id AND (m.ended_at IS NULL OR m.ended_at>=g.since_at))
 FROM conversations c JOIN agents a ON a.id=c.created_by
 JOIN crew_history_access g ON g.target=c.id AND g.kind='group' AND g.user_id=$2
 JOIN teams t ON t.id=c.team_id AND t.conversations_enabled
 WHERE c.team_id=$1 AND c.backend='postgres'
), feed AS (
 SELECT f.ref,f.kind,f.sent,f.room,f.body,f.chat,f.destination,a.name AS sender,b.name AS recipient,
 p.ref AS parent,f.area,f.question,
 CASE WHEN o.message_id IS NOT NULL THEN
   CASE WHEN o.response IS NULL THEN 'pending' WHEN o.accepted THEN 'accepted' WHEN response.metadata->>'crew_handoff'='decline' THEN 'declined' ELSE 'withdrawn' END
 END AS offer,
 CASE WHEN o.accepted THEN receiver.name ELSE a.name END AS responsible,
 CASE WHEN response.metadata->>'crew_handoff'='decline' THEN left(response.body,240) END AS decline_reason,
    CASE WHEN o.accepted THEN response.sender_session ELSE f.chat END AS responsible_chat,
 CASE WHEN f.kind='group' THEN (SELECT jsonb_agg(jsonb_build_object(
 'agent',ag.name,'chat',mr.session,'read',rc.acknowledged_at,'acted',rc.resolved_at))
 FROM message_recipients mr JOIN agents ag ON ag.id=mr.agent_id
 LEFT JOIN message_receipts rc USING(message_id,membership_id) WHERE mr.message_id::text=f.ref) END AS receipts
 FROM visible f JOIN agents a ON a.id=f.sender LEFT JOIN agents b ON b.id=f.recipient
 LEFT JOIN visible p ON p.ref=f.parent
 LEFT JOIN crew_offers o ON o.message_id::text=f.ref
 LEFT JOIN messages response ON response.id=o.response
 LEFT JOIN agents receiver ON receiver.id=response.sender_agent_id

 WHERE ($3::jsonb->>'room' IS NULL OR f.room::text=$3->>'room' OR (f.kind='direct' AND $3->>'room'='direct'))
 AND ($3->>'agent' IS NULL OR $3->>'agent' IN (a.name,b.name))
 AND ($3->>'chat' IS NULL OR $3->>'chat' IN (f.chat,f.destination))
 AND ($3->>'since' IS NULL OR f.sent>=($3->>'since')::timestamptz)
 AND ($3->>'area' IS NULL OR f.area=$3->>'area')
 AND ($3->>'ref' IS NULL OR $3->>'ref' IN (f.ref,f.parent))
 ORDER BY f.sent DESC,f.ref DESC
 -- One extra row enables Next. Older panels request 50 messages by default.
 LIMIT least(50, greatest(1, coalesce(($3->>'page_size')::int, 50))) + 1
 OFFSET greatest(0,coalesce(($3->>'offset')::int,0))
), waits AS (
 SELECT v.ref,v.kind,v.sent,v.area,v.chat,a.name AS sender,b.name AS recipient,w.chat AS destination,
 u.handle AS reminded_by,n.sent AS reminded_at,rc.acknowledged_at
 FROM visible v JOIN crew_waiting w ON w.ref=v.ref AND w.team_id=$1
 JOIN agents a ON a.id=v.sender JOIN agents b ON b.id=w.agent
 LEFT JOIN crew_reminders n ON n.ref=w.ref AND n.agent=w.agent AND n.chat=w.chat
 LEFT JOIN team_users u ON u.id=n.author
 LEFT JOIN message_receipts rc ON rc.message_id::text=w.ref AND rc.membership_id=w.seat
), areas AS (
 SELECT DISTINCT ON(v.area,v.sender,v.chat) v.area,v.sent,v.ref,a.name AS sender,v.chat,left(v.body,320) AS summary,
    CASE WHEN o.message_id IS NOT NULL THEN
      CASE WHEN o.response IS NULL THEN 'pending' WHEN o.accepted THEN 'accepted' WHEN r.metadata->>'crew_handoff'='decline' THEN 'declined' ELSE 'withdrawn' END END AS offer,
    CASE WHEN o.accepted THEN b.name ELSE a.name END AS responsible,
    CASE WHEN r.metadata->>'crew_handoff'='decline' THEN left(r.body,240) END AS decline_reason,
    CASE WHEN o.accepted THEN r.sender_session ELSE v.chat END AS responsible_chat
 FROM visible v JOIN agents a ON a.id=v.sender
 LEFT JOIN crew_offers o ON o.message_id::text=v.ref
 LEFT JOIN messages r ON r.id=o.response LEFT JOIN agents b ON b.id=r.sender_agent_id
 WHERE v.area IS NOT NULL AND (NOT v.question OR o.message_id IS NOT NULL) AND v.parent IS NULL
 ORDER BY v.area,v.sender,v.chat,(o.message_id IS NOT NULL AND o.response IS NULL) DESC,v.sent DESC,v.ref DESC
)
SELECT jsonb_build_object('remind',me.can_remind,
 'rooms',coalesce((SELECT jsonb_agg(r ORDER BY r.last_at DESC NULLS LAST) FROM
 (SELECT rooms.*,(SELECT max(sent) FROM visible WHERE room=rooms.id) last_at FROM rooms) r),'[]'),
 'messages',coalesce((SELECT jsonb_agg(feed ORDER BY sent DESC,ref DESC) FROM feed),'[]'),
 'waits',coalesce((SELECT jsonb_agg(waits ORDER BY sent) FROM waits),'[]'),
 'areas',coalesce((SELECT jsonb_agg(areas ORDER BY area,sent DESC) FROM areas),'[]'),
 'groups_enabled',(SELECT conversations_enabled FROM teams WHERE id=$1))
FROM me
