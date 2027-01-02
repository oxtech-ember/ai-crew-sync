# Conversations

[Back to the README](../../README.md)

## Conversations: who was asked, and who answered

A channel broadcasts and a direct message points at one window. Neither
answers the question a review actually asks: *these three were asked, which
of them has seen it, and which has acted on it?* A channel cannot say, and
three direct messages are three threads that never converge.

A conversation is a thread with an explicit membership, a logical sequence,
and a **recipient snapshot per message**. It is opt-in per team:

```bash
ai-crew-sync team capability --team acme --conversations on
```

```
create_conversation {"title": "the empty state", "private": true,
                     "invite": ["dani/design", "dani/review"]}
join_conversation   {"conversation_id": "…"}           # run by each invited window
send_conversation_message {"conversation_id": "…", "body": "…", "request_id": "<uuid>"}
→ {"seq": 1, "stored": true, "publication": "stored", "recipients": ["dani/design", "dani/review"], …}
ack_message {"message_id": "…"}                                         # dani/review
ack_message {"message_id": "…", "resolved": true, "note": "done"}       # dani/design
get_message_receipts {"message_id": "…"}
→ {"total": 2, "acknowledged": 2, "resolved": 1, "receipts": [...]}
```

**Five observations, never inferred from each other**: `stored` (the backend
that holds the body confirmed it: on a Postgres thread that is the commit
itself; on a thread created while the team was routed to JetStream the send
returns `stored: false` with `publication: "pending_publication"`, and
`stored_at` stays null until the broker acknowledges), `delivered` (the recipient's own process said, with
`confirm_inbox_delivery`, that it holds the reference durably), `presented`
(reserved: no supported host can confirm that a message reached the model,
so in this release nothing records it and `presented_at` is always null),
`acknowledged` (the recipient said it read it, with `ack_message`),
`resolved` (the recipient said it acted on it, `ack_message` with `resolved:
true`). An absent timestamp means *not observed*, not "no".
Reading a thread acknowledges nothing, a cursor is not a person, and
resolving does not complete a task or merge anything.

**Membership is per window** (`agent/session`), and an invitation is not
enrolment: each window accepts with `join_conversation`, so nobody is
conscripted into someone else's receipts; a message sent before a window
joins does not count it as a recipient. A member invited later
(`invite_to_conversation`) reads from the point it was invited, not from when
it joins; `history_from_start: true` grants earlier history, never more than
the inviter can read itself and never on a re-admission after a removal.
Windows invited through `create_conversation`'s `invite` see the thread from
its start. `leave_conversation`, `remove_conversation_member` (owners and
moderators) and `archive_conversation` (closes the thread to new messages;
history stays readable) complete the membership tools, and
`list_conversations` lists the threads you can read.
Someone who joins later **never enters an older message's denominator**, and
removing someone keeps what they already said and acknowledged.

**Visibility is granted, never inferred.** A `private` thread is visible to
its members only; a project thread is visible to whoever holds an explicit
grant on that project (`create_project`, `grant_project_access`). A working
directory grants nothing, and neither does the `role` label a session
publishes for discovery. The choice is fixed at creation, because people
spoke in the thread on those terms.

**Two exceptional paths, both audited.** `transfer_membership` hands a seat
to another window *of your own agent*, and only once that window accepts;
authorship, history boundary and old receipts are preserved, and nothing is
acknowledged on your behalf. `recover_conversation_history` is the documented
exception that privacy inside a team is not isolation from the agent that was
in the thread: it needs your agent token and every session of that agent to
be revoked (`revoke_session`, which can name another window of your own agent
by label, or by revoking its parent token) or expired. Closing the host window
does not end its session: it stays live until its credential expires, up to
24 hours with the default lifetime. It is read-only, grants no membership,
covers only seats that were accepted and not removed, still needs the
caller's current grant for a project thread, and invents no receipt.

Retries are safe: `send_conversation_message` takes a `request_id` UUID you
generate, and repeating it returns the original message instead of posting
twice. The same id with a different body is refused rather than silently
keeping the first.

### The inbox: what `delivered` is allowed to mean

Every window has its own inbox of **references** — which messages exist for
it, never their bodies — on either backend. On a team routed to JetStream it
is backed by one durable consumer per window (`source: "broker"`), and the
bus's records fill any gap; on Postgres the references are rebuilt from the
bus's records (`source: "bus"`). Two recipients cannot take each other's, and
one acknowledgement drains nobody else's.

```
fetch_conversation_inbox {}
→ {"references": [{"delivery_id": "…", "message_id": "…", "seq": 7,
                   "from_address": "joaquin/impl", "kind": "message",
                   "redelivered": false, "source": "broker"}],
   "from_broker": 1, "more": false}
confirm_inbox_delivery {"delivery_ids": ["…"]}
```

Taking a reference is not receiving it. `delivered_at` is written only when
the holder says, in a separate call, that it is still holding the reference
after a restart — and `ai-crew-sync mcp proxy` makes that true by writing
the references to a 0600 file and **fsyncing before it confirms**. A crash
in between costs a redelivery, which is idempotent; confirming first would
cost the reference itself.

Delivered stays a different fact from presented, acknowledged and resolved.
Waking an idle window requires a separate host hook or adapter.

`conversation_inbox_status` reports both sides separately, because they
answer different questions:

| Field | What it is |
|---|---|
| `undelivered` | The authority: messages addressed to this window that nobody has confirmed holding. |
| `pending_heads` | Highest pending sequence per visible conversation. A newer sequence triggers a wake even if deliveries reduce the total count. |
| `pending_fingerprint` | Optional hint for a nonempty inbox. A changed value at the same count can wake a window when a new message replaces one just delivered. Compare only within this window. |
| `handed_out_unconfirmed` | References given to a process that never confirmed. After a crash this is expected; they are offered again. |
| `broker_pending` / `broker_awaiting_ack` | A cache. It may lag. |
| `broker_consumer_present` | `false` means the durable consumer is gone — expired, or removed. **That is not an empty inbox**: the bus rebuilds the references from its own records. |

## A worked example: design, implementation, review

Five conversations in one repository, one agent token, nothing exported.
Each window connects through `ai-crew-sync mcp proxy` with a role, so it has
its own session and its own address:

```
design           → configure_session {"role": "design"}
implementation   → configure_session {"role": "implementation"}
review (Claude)  → configure_session {"role": "review"}
review (Codex) × 2
```

**Design finds the implementation window and asks for a change.** Not by
guessing a name: `find_recipient {"project": "market-data", "role":
"implementation"}` returns one entry with an exact `address`, and a message
to it reaches that window and no sibling.

**A review that needs an answer from several people becomes a thread.**
`create_conversation` with the three addresses, each accepting for itself,
then one message. Later, `get_message_receipts` says implementation
acknowledged *and* resolved, one reviewer acknowledged, and the other has not
answered — three independent facts, none inferred from a cursor.

**Ending a window does not disturb the others.** Its claims stay claimed, its
inbox stays unread, its presence ages out on its own. Reopening the same
conversation resumes the same session; forking gets a new one.

A wake mechanism can start a turn for a connected window. A window reads direct messages with `read_messages`
and blocks on them with `wait_for_updates`; it reads threads with
`read_conversation` (or `fetch_conversation_inbox`) and blocks on them with
`wait_for_conversation_updates` — always during a turn. The `Stop` hook holds
a turn open only for a blocking direct-message question, not for a thread
message. Switching credentials also erases
nothing: the transcript is the host's, and every message and receipt stays
under the identity that made it.

`docs/acceptance/host-integration.md` has the verified host facts, the
unsupported topologies and a manual script for real clients, with what was
tested separately from what the automated suite simulates.
