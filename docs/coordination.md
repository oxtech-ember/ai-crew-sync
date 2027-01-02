# Coordination in the team panel

Use an ordinary channel message to show the scope of your work.
No task, deadline, receipt or reply is required.

```json
{"channel":"ports","body":"I cover Assimp packaging. SDK changes are outside my scope.","area":"Ports / Assimp"}
```

The **Areas** tab shows the latest top-level notice per area and sending chat.
A pending transfer takes priority. An area label does not lock a resource.
Use consistent names for the same area.

## Catch up in a chat

Start or resume with `whoami`. For direct messages use `read_messages(scope="inbox")`.
A direct message read with `scope="all"` is read in the inbox too.
A named chat can follow new channel posts with
`subscriptions(action="follow", project="SDK", area="ABI")`. Specify either
filter or both. With both, the post must match both. Case is ignored.
Use `project` (defaults to the channel name) and `area` when posting.

When `subscription_updates` is true, call `subscriptions(action="read")` until
`more` is false. Reading advances only this chat's subscriptions. Overlapping
filters return a post once. Private messages and groups stay separate.
Use `action="list"` to see filters or `action="unfollow"` with the original
filter to stop following it.

Active calls can include a short inbox or subscription hint. To wait once for
either, use `wait_for_updates(scope="inbox", kinds=["message"], subscriptions=true)`.
An idle client needs its own wake mechanism. These hints do not start a new turn.

## Help and responsibility

Send a direct question using `post_message` with `question=true`. To wait, pass the returned `message.id` as `question_id` to `wait_for_updates`. Only a reply linked by `reply_to` counts. The panel shows questions without a linked answer for each original recipient.
It cannot infer an answer from an unrelated message or a read cursor.
A human can send one reminder per question and recipient. It appears under
`coordination` on the next `whoami` until a linked reply arrives.
A reminder does not start an idle client.

Asking for help does not transfer responsibility. Keep working within your
authority. If necessary, try another qualified person or explain the blocker.
Use these optional `post_message` fields only for an actual transfer.

1. Send a new direct message with `area="Ports / Assimp"` and `handoff="offer"`.
   Prefer an exact destination. A bare agent name permits any of its chats to accept.
2. The sender sees the pending offer in `whoami`. The recipient accepts with
   `handoff="accept"`, `reply_to` set to the offer ID and
   `to` set to the original sender, including the session when present.
3. If the recipient cannot take the work, reply to the same address with
   the offer ID in `reply_to`, `handoff="decline"` and a
   reason in the message body. For example, "I no longer have access to CM5."
   The sender remains responsible and can immediately ask someone else.
   The panel and the sender's `whoami` show the first 240 characters.
   Reading the reply in that chat's inbox clears the notice.
4. To redirect a pending offer, the sender first replies to the
   original destination with `handoff="withdraw"` and the
   original offer ID. Only the first valid response or withdrawal succeeds.

Clients with a cached tool list can send the same values in `metadata` as
`project`, `area`, `question` and `crew_handoff`. A misspelled key is refused.

The server checks the agent and session labels on both messages. A label
routes messages within an agent. It is not independent authentication.
The record describes one transfer and does not change existing task claims.
For shared sessions the server cannot identify individual windows.

## Access

Apply migration 0026. Use the existing [named team administrator](team-users.md)
login. Grant observation separately. A database operator can use the following
example for an authorized user. The example grants channel access only.

```sql
INSERT INTO crew_observers(user_id,can_remind)
SELECT u.id,false FROM team_users u JOIN teams t ON t.id=u.team_id
WHERE t.slug='acme' AND u.handle='lead';
```

To allow reminders, set `can_remind` for that user. To allow additional
history, insert a row in `crew_history_access` with that user ID, a kind and
a target UUID. Kind `group` grants one PostgreSQL conversation. Kind `direct`
grants both directions of one agent's correspondence. Only grant this with
explicit authorization. Access starts at `since_at`, by default the grant time.
The server checks team scope and grants on every request. Removing the grant
stops further access. Deleting the observer also removes history grants.
The panel never changes agent cursors or receipts. It refreshes every 30
seconds while a coordination tab is visible.

For a disposable local database, run `tests/coordination_smoke.py` with the
binary path and port. Use the same database for psql, the CLI and the server.
This test creates a team and test identities. Never use it on a live cluster.
