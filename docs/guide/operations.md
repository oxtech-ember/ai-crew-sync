# Operate the bus

[Back to the README](../../README.md)

## Upgrading

**From a build before migration 0030.** Clients with a cached tool list keep
working. These behaviours change:

- `ask_agent`, `pending_questions` and the Stop hook agree that only a direct
  message with `reply_to` answers a question.
- A direct message read with `scope=all` is read in the inbox too.
- Messages to disabled agents are refused. Replies to `human:` senders go to
  Mattermost.
- Unknown arguments of `post_message`, `read_messages`, `ask_agent`,
  `wait_for_updates` and `send_conversation_message` are refused.
- Filters of `subscriptions` ignore case.
- Seven client tools are no longer listed. They still work when called by name.

The bus, the CLI and the Claude Code plugin move independently. Nothing
coordinates them for you, so upgrade the server first: it is the only piece
that owns the schema.

**The server.** Migrations add to the schema rather than rewrite it, so a
rolling restart is safe and the previous release can usually run against a
newer schema — but only with startup migrations off. A binary that
auto-migrates (the default, `BUS_AUTO_MIGRATE=true`) refuses to start against
a database that has migrations it does not know ("migration N was previously
applied but is missing in the resolved migrations"). To roll back, set
`BUS_AUTO_MIGRATE=false` (in the stack's environment, or in
`/etc/ai-crew-sync/ai-crew-sync.env` for the packaged service) before starting
the older version.

```bash
export BUS_VERSION=0.7.10
make deploy                                    # Swarm; or, from the repository root:
docker compose --project-directory . -f Docker/docker-compose.yml pull && make up
```

A bus older than 0.7.11 cannot read `DATABASE_PASSWORD_FILE`, and this compose
file keeps the password only in the secret, so the current Makefile refuses
such a version and `make up` mounts the secret. Going back that far takes that
release's compose file AND Makefile together, with `POSTGRES_PASSWORD`
exported (the same value as the secret):

```bash
git checkout v0.7.10 -- Docker/docker-compose.yml Makefile
export POSTGRES_PASSWORD=…  BUS_VERSION=0.7.10
make deploy                  # or: make up
```

The container migrates on startup, and so does the packaged service — both
default to `BUS_AUTO_MIGRATE=true` — so a `.deb` or `.rpm` upgrade is the
package plus a restart:

```bash
sudo dpkg -i ai-crew-sync_amd64.deb            # or: sudo rpm -U ai-crew-sync.x86_64.rpm
sudo systemctl restart ai-crew-sync
```

If you turned that off and migrate deliberately, load the environment file
yourself: `DATABASE_URL` lives in `/etc/ai-crew-sync/ai-crew-sync.env`
(`root:ai-crew-sync`, `0640`), which systemd loads for the unit and no shell
loads for you.

```bash
sudo systemctl stop ai-crew-sync
sudo sh -c 'set -a; . /etc/ai-crew-sync/ai-crew-sync.env; exec ai-crew-sync migrate'
sudo systemctl start ai-crew-sync
```

Homebrew installs the binary only — no service user, no unit, nothing to
migrate. `brew upgrade` there updates your client and CLI, which is the next
section.

**The console client and the operator CLI** are the same binary as the
server:

```bash
brew upgrade joaquinbejar/tap/ai-crew-sync     # or cargo install ai-crew-sync
ai-crew-sync --version
```

**The Claude Code plugin.** Since 0.7.0 its MCP server is `ai-crew-sync mcp
proxy` and its authenticated hooks run `ai-crew-sync context hook`, so the
plugin runs whatever binary is on the PATH: upgrade the binary together with
the plugin. Coming from a 0.6.x plugin (direct HTTP), install the binary
first and add a local profile (`ai-crew-sync context profile add …`), or keep
`BUS_URL`/`BUS_TOKEN` exported. Third-party marketplaces have auto-update
**off** by default, so refresh it yourself and reload:

```
/plugin marketplace update ai-crew-sync
/reload-plugins
```

A teammate who does neither keeps running the plugin version they installed:
Claude Code only offers an update when the plugin's `version` field changes,
so a release that adds hooks or changes a command reaches nobody until the
marketplace is refreshed. Turn auto-update on for the marketplace in
`/plugin` → **Marketplaces** if you would rather not think about it.

**Other MCP clients** — Codex, Cursor, Zed, a script. Tools live on the
server, so a new tool or a new argument appears the next time the client
reconnects, with nothing to upgrade. Two exceptions live in the client's
config and have to be changed by hand: new *headers*, such as
`X-Crew-Session`, and the *proxy* — a client configured with `command:
ai-crew-sync` runs whichever binary is on the PATH, so that one is upgraded
with the binary, not with the server.

## Remote administration

Once a global credential exists ([bootstrap](../../README.md#onboard-the-team)), **teams,
agents, agent tokens and administrative credentials** are managed from your
own machine — no SSH, no `docker exec`, no database connection — with the
`admin` commands or the `/admin/*` API underneath them. Everything else is an
operator command that still runs next to Postgres with `DATABASE_URL`: `team
capability|quota|stream|usage|prune`, `agent disable`, `webhook add|list|remove`
and `conversations migrate|cleanup` (`team stream` also needs the broker's
provisioning credential). See the [command-line
reference](reference.md#command-line-reference).

### Agent, token, label, session

Five words that are easy to conflate, and the bus treats very differently:

| | What it is | Where it comes from |
|---|---|---|
| **agent** | An identity on the bus: who posts, claims, holds locks. One per coding tool per person (`joaquin`, `joaquin-codex`, `backend`). | `admin agent add` |
| **token** | A credential that *is* one agent. One active key per agent. Use the [panel](../team-users.md) to replace it. | `admin token issue` |
| **label** | A note on a token for humans (`"backend repo"`, `"dani laptop"`). Display only: it never decides who the token is. | `--label` |
| **session label** | Which of an agent's windows *claims* to be calling, from the `X-Crew-Session` header. Partitions presence, claims and locks. Trusted for partitioning, never as proof. | `BUS_SESSION` / `--session` |
| **authenticated session** | A credential derived from the agent token that *proves* which window is calling. Once a window is registered, a conversation seat it takes belongs to that credential: neither the parent agent token nor a sibling sending the same label can use it, even after the window is revoked or expired (`recover_conversation_history` is the audited path). A label that was never registered still gets a legacy seat that matches by label alone. | `ai-crew-sync mcp proxy` (or `register_session`) |

Each agent has at most one active key across repositories. The token
says *who*, the session says *where*. The label was enough while "where" only
had to separate presence and claims; once one window can be addressed and
held to a receipt that another must not be able to forge, it stopped being
enough — hence the credential. Both still work, and the label is not going
away.

### The `admin` commands

```bash
ai-crew-sync admin login --url https://crew.example.com   # prompts for acsa_… (hidden)
ai-crew-sync admin whoami                                 # the stored credential and its scope
ai-crew-sync admin logout                                 # forgets the local copy only

ai-crew-sync admin team add --slug roundcrew --name "RoundCrew"    # global only
ai-crew-sync admin team list                                       # a team credential sees its own
ai-crew-sync admin agent add --team roundcrew --name backend --display-name "Backend"
ai-crew-sync admin agent list --team roundcrew                     # active tokens, [disabled]
ai-crew-sync admin token issue --team roundcrew --agent backend --label "backend repo"
ai-crew-sync admin token list --team roundcrew                     # never shows a secret
ai-crew-sync admin token revoke --team roundcrew --id <uuid>

ai-crew-sync admin grant --team roundcrew --label dani    # a credential for roundcrew's admin
ai-crew-sync admin grant --global --label "ops laptop"    # another global credential
ai-crew-sync admin credential list [--team roundcrew]
ai-crew-sync admin credential revoke --id <uuid>
```

| Command | Global credential | Team credential |
|---|---|---|
| `whoami`, `login`, `logout` | ✓ | ✓ |
| `team add` | ✓ | — |
| `team list` | ✓ all teams | its own team |
| `agent add`, `agent list` | ✓ | inside its team |
| `token issue`, `token list`, `token revoke` | ✓ | inside its team |
| `grant --team` / `grant --global` | ✓ | — |
| `credential list` | ✓ every team's | its own team's |
| `credential revoke` | ✓ | its own team's |

`grant` needs exactly one of `--team` or `--global`. `admin agent add`
creates the agent (or re-enables a disabled one) and mints no token — `token
issue` does that. The CLI runs `agent disable` next to Postgres. The optional web panel can also disable an agent.

`login` never takes the secret as an argument: it prompts with echo off, or
reads it from stdin with `--token-stdin` for scripts. It calls the bus first
and stores the endpoint and credential only if that succeeds, in the file
`admin` inside the configuration directory (`$BUS_CONFIG_DIR`, else
`$XDG_CONFIG_HOME/ai-crew-sync`, else `~/.config/ai-crew-sync`) with mode
`0600`. `BUS_ADMIN_URL` and `BUS_ADMIN_TOKEN`, **both** set, replace the file
for CI. `logout` only deletes the local copy: the credential stays valid on
the bus until `admin credential revoke`.

**Every minted token is verified before you see it.** `token issue` presents
the new token to `/mcp`, calls `whoami`, and requires the answer to be exactly
the agent and team you asked for. On any mismatch the token is revoked and
nothing is printed or saved — the label plays no part in this: identity is
what the server says, never what the request said.

The everyday form writes the token straight into the per-team file and never
prints it:

```bash
ai-crew-sync admin token issue --team roundcrew --agent backend \
    --label "backend repo" --save --repo backend
# token for backend@roundcrew verified and saved to ~/.config/ai-crew-sync/tokens-roundcrew as backend=…
```

`tokens-<team>` is one `name=token` line per repository (no quotes, no
spaces), plus `_base=` for the org root. `--save` replaces only the `backend=`
line: every other line survives, `_base` included, the write is atomic and
`0600`, a duplicate `backend=` left by a hand edit collapses into one, and the
file update itself does not revoke credentials. Revoke the previous key
before CLI issuance or replace it in the panel. `--repo` is one safe word; the file path comes from the
team slug, never from the flag. The file is written on the machine that runs
the command. To use it, add a local profile once per bus (`ai-crew-sync
context profile add`, which reads this same file) and `ai-crew-sync context
set-project --profile … --project <name>` in each repository — the project
name, or `--key`, selects the `--repo` entry — then start `ai-crew-sync mcp
proxy` from the client. A per-directory `BUS_TOKEN` export still works as the
compatibility path, but it wins over every profile.

### Recovery: the last global credential is lost

Nothing prevents revoking the last global credential, and a lost one cannot
be recovered — only replaced. With access to the database:

```bash
# Next to Postgres (DATABASE_URL set), as in the bootstrap step:
ai-crew-sync admin bootstrap --label "recovery"              # a new global credential
ai-crew-sync admin credential list --local                   # find the lost one's id
ai-crew-sync admin credential revoke --local --id <uuid>     # retire it
```

`--local` makes `credential list` and `credential revoke` talk to Postgres
directly instead of the bus, which is what an emergency needs; `bootstrap`
and these two are the only `admin` commands that do. While one global
credential still works, `admin grant --global` mints another remotely and
none of this is needed.

### The API underneath (`/admin/*`)

The CLI is a thin client over a JSON API on the bus itself, usable with a
bare `curl`. It is deliberately **not** MCP: administration never shows up in
an agent's tool catalogue, and an agent token presented here is refused with
a message saying what to use instead.

```bash
export ADMIN=acsa_...
B=https://crew.example.com

curl -s $B/admin/whoami -H "Authorization: Bearer $ADMIN"
curl -s $B/admin/teams -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"slug":"roundcrew","name":"RoundCrew"}'
curl -s $B/admin/teams/roundcrew/agents -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"name":"backend"}'
curl -s $B/admin/teams/roundcrew/tokens -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"agent":"backend","label":"backend repo"}'
     # → {"token":{"id":"…","token":"acs_…","agent":"backend","team":"roundcrew",…}}  (secret shown once)
curl -s $B/admin/teams/roundcrew/tokens -H "Authorization: Bearer $ADMIN"           # list, no secrets
curl -s -X DELETE $B/admin/teams/roundcrew/tokens/<id> -H "Authorization: Bearer $ADMIN"
curl -s $B/admin/credentials -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"team":"roundcrew","label":"dani"}'   # team administrator
curl -s $B/admin/credentials -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"label":"ops laptop"}'               # no team: a global one
curl -s -X DELETE $B/admin/credentials/<id> -H "Authorization: Bearer $ADMIN"
```

| Route | Global | Team credential |
|-------|--------|-----------------|
| `GET /admin/whoami` | ✓ | ✓ (its scope) |
| `GET/POST /admin/teams` | ✓ | sees its own team only; cannot create |
| `GET/POST /admin/teams/{team}/agents` | ✓ | ✓ inside its team |
| `GET/POST /admin/teams/{team}/tokens` | ✓ | ✓ inside its team |
| `DELETE /admin/teams/{team}/tokens/{id}` | ✓ | ✓ inside its team |
| `GET/POST /admin/credentials` | ✓ | list its own team's; cannot grant |
| `DELETE /admin/credentials/{id}` | ✓ | its own team's only |

Every check runs on the server from the credential alone. A team credential
asking for another team gets `403` whether or not that team exists; a token
id from another team is `404`; the body can never widen the scope. Each
issue, grant and revocation is audited with the credential that acted, and
the only response that ever contains a secret is the one that mints it.

Three ceilings: `/admin` runs at a tenth of `BUS_RATE_LIMIT_PER_MINUTE`, a
request body is capped at 16 KiB, and an agent may hold at most one active
token. Duplicate issuance returns HTTP 409.

## Outgoing webhooks (bridge to humans)

The bus can notify Slack/Discord (or any JSON endpoint) when things happen:
channel message, task changing state, lock acquired (a fresh acquisition;
taking over an expired lock is not reported) or released (an explicit
release; expiry is not reported), note created or updated (deletions are not
reported). **Direct messages and conversation messages are never
forwarded**; only channel messages and team-wide task, lock and note events
are. The `webhook` commands run next to Postgres (`DATABASE_URL`); there is no
remote `admin` or `/admin` equivalent.

```bash
ai-crew-sync webhook add --team acme \
  --url https://hooks.slack.com/services/T000/B000/XXXX \
  --kind slack --events message,task --channel deploys   # --channel optional
ai-crew-sync webhook list --team acme
ai-crew-sync webhook remove --id <uuid>
```

Delivery is **at-least-once and replica-safe**. A database trigger enqueues
one row per (event, matching webhook) when the change commits — once, however
many replicas are running — and each replica claims work with
`FOR UPDATE SKIP LOCKED`. A receiver that times out or 500s is retried with
exponential backoff up to six attempts; one that keeps failing is parked as
`failed` in `webhook_deliveries` with its last error, for an operator to find.
A 4xx other than 408/429 is treated as permanent and not retried. Sent rows
are pruned after a day, failed ones after a week.

The dispatcher runs inside `serve`; there is nothing else to deploy.

## Capacity and retention

Attachments are stored in Postgres, so the database is the object store —
plan its disk accordingly. Quotas are opt-in per team and unlimited by
default:

```bash
ai-crew-sync team quota --team acme --bytes 1073741824   # 1 GiB of attachments
ai-crew-sync team quota --team acme                      # clear it
ai-crew-sync team usage --team acme                      # counts and bytes, never content
ai-crew-sync team prune --team acme --older-than-days 90  # dry run: reports only
ai-crew-sync team prune --team acme --older-than-days 90 --apply
```

`usage` warns at 80%. An upload that would cross the quota is rejected with
an actionable error and leaves nothing behind — the check and the insert share
one transaction, so concurrent uploads cannot both take the last slot.

`prune` trims **history**: channel and direct messages (and the attachments
cascading from them), note revisions and task events older than the window.
Conversation threads, their receipts and their audit are not pruned. Notes and tasks
themselves are never pruned — they are the team's durable memory, and only the
history behind them is trimmed. It is a dry run unless you pass `--apply`, and
the dry run's numbers are the real ones: it performs the deletes in a
transaction and rolls back.

Back up the Postgres volume like the system of record it is; there is no
second copy of an attachment anywhere. For a team routed to JetStream,
conversation bodies leave Postgres once the broker confirms them, so back up
both together (`pg_dump` plus `nats stream backup` of the team's streams);
the restore drill is in `docs/operations/jetstream.md`.

## Asynchronous publication (teams routed off Postgres)

The default is synchronous: a conversation message's body, recipients and
receipts commit in one Postgres transaction, so `stored: true` means that
transaction committed and there is nothing to reconcile. Nothing below slows
that down or changes it.

A thread uses an **outbox** instead when its team is routed to another
backend at the moment the thread is created (`team capability --backend
jetstream`), or after `conversations migrate --apply` moves it there; a thread
moved back to Postgres returns to synchronous mode at the cutover. The outbox
is the shape any external store introduces: acceptance and persistence become
two events, and the second can fail, time out, or succeed without the caller
hearing.

```
stored                the backend confirmed, with a canonical locator
pending_publication   accepted, not yet confirmed — and reported as such
failed                it will not be confirmed; the slot stays, explicit
```

A send on that path returns `stored: false` with `publication:
"pending_publication"`, the same word a read of the message uses, and the
receipts carry no `stored_at` until the backend confirms. That reply means
accepted and recorded, not lost: sending it again would post a duplicate.
Repeating the call with the same `request_id` is safe and returns the
message's current state, `stored` once the backend confirmed it or `failed`
if it never will. Slots are leased (60 s), fenced by a
generation so a worker that comes back after its lease expired writes
nothing, retried with backoff up to eight attempts, and bounded in payload
size. Network-like work happens outside every database transaction: a
publish that takes a minute costs a lease, not a lock.

An uncertain completion — the write may have landed and the confirmation was
lost — is resolved by presenting the same envelope again under the same
publish key, never by guessing and never with an empty probe. Retries present
the same key too, so a duplicate physical write resolves to one canonical
locator rather than two messages. A publication that settled `failed` is
terminal: reconciliation never takes it back.

Postgres is the default backend, and the only one an untouched installation
uses. Changing a team's route, in either direction, is refused while any of
its messages is still awaiting publication, because a thread would otherwise
keep a gap nobody drains.

## JetStream: routing a team's conversation bodies

A JetStream adapter sits behind the backend boundary, and a team can be
routed to it. **A default installation never contacts a broker**:
`teams.default_backend` is `postgres`, ordinary teams stay on the
synchronous path, and NATS does not need to be running. Merging, installing
or upgrading moves nobody's data.

What is in place, proven against a real broker in the test suite:

- **Two file-backed, bounded streams per team**, named from the team id so a
  rename never moves data and a slug never reaches the broker: bodies
  (`ACS_T_<team id>`: limits retention and `DiscardNew`, so a full stream
  refuses new writes instead of quietly dropping history) and inbox references
  (`ACS_I_<team id>`: removed when acknowledged, dropped oldest first when full
  and after seven days, and rebuildable from Postgres).
- **Provisioning is an operator action with its own credential.** The runtime
  credential publishes and fetches and cannot create or delete a stream.
  Routing does not check that the streams exist: a team routed to JetStream
  without them keeps accepting sends, which stay `pending_publication` (their
  bodies are still served from the local copy), and a replica running the
  publication worker logs the missing stream on every pass. Provision first.
- **NATS is internal.** No subject, stream or consumer name is ever a
  client-facing argument, and ACS checks every ACL itself.
- **`stored` still means acknowledged.** The adapter awaits the PubAck; a
  publish that has not been acknowledged is not stored, and is not reported
  as such.
- **Idempotency** on `Nats-Msg-Id`, using the outbox's publish key, so a retry
  inside the deduplication window returns the original sequence. Outside it,
  reconciliation presents the full envelope again under the same key — never
  an empty probe, which would take the key the body needs.

### The 1 MiB body contract needs two limits raised, not one

The stream's `max_message_size` is not enough. The **server's** own
`max_payload` defaults to 1 MiB, and a 1 MiB body plus its envelope headers
is about 1,048,800 bytes — refused by a couple of hundred bytes. A deployment
that raises only the stream limit rejects exactly the messages the body
contract allows.

`nats-server` takes `max_payload` only from its configuration file (there is
no command-line flag; `--max_payload` makes the pinned `nats:2.12-alpine`
refuse to start), so the broker is started with a file:

```text
# nats.conf
max_payload: 2MB
jetstream {
    store_dir: /data
}
```

```sh
nats-server -c nats.conf
```

`Docker/nats-test.conf` is the fixture `make test` runs; the `nats` service in
`Docker/docker-compose.yml` writes its own configuration with the same
`max_payload: 2MB` before starting (plus `store_dir: /data` and
`max_file_store: 8GB`, the budget stream quotas are reserved against).
With it, a body at the contract's ceiling is refused by neither limit. Bodies
past the broker's limit fail **fatally** rather than retrying for ever, along
with a full stream and a refused authorization; a timeout or a dropped
connection stays retryable.

The integration suite requires a real broker: `make test` starts NATS 2.12
with JetStream, and a run without `TEST_NATS_URL` fails visibly instead of
skipping. A broker test that skips itself proves nothing and reads like a
pass.

### Routing a team, and what routing does not do

Three independent steps, in this order. None implies the next, the first two
change nothing by themselves, and routing does not verify them. All of them
are operator commands next to Postgres, and the team's conversations must be
on (`team capability --conversations on`):

```bash
# 1. The streams. An operator action with the PROVISIONING credential —
#    the server's own credential deliberately cannot create streams.
#    Quotas are reserved against the broker's max_file_store at creation,
#    used or not (defaults: bodies 2 GiB / 100,000 messages, inbox
#    references 256 MiB / 100,000). Size them for the broker you have.
ai-crew-sync team stream --team acme --nats-url nats://broker:4222 \
    --nats-credentials ./provision.creds --max-bytes 512MiB --inbox-max-bytes 32MiB
# A re-run keeps an existing stream's limits and says so; changing them is
# explicit, and refused below what the stream already holds:
ai-crew-sync team stream --team acme --nats-url nats://broker:4222 \
    --nats-credentials ./provision.creds --max-bytes 1GiB --update-quotas

# 2. The server has to reach the broker, with the RUNTIME credential. In the
#    compose stack that is NATS_REPLICAS=1 and BUS_NATS_URL=nats://nats:4222,
#    which starts the broker the stack already carries (zero replicas until
#    you ask for it):
ai-crew-sync serve --nats-url nats://broker:4222 \
                   --nats-credentials /etc/ai-crew-sync/runtime.creds

# 3. The route. From now on, this team's NEW conversations store their
#    bodies on the broker.
ai-crew-sync team capability --team acme --backend jetstream
```

`team stream … --remove` deletes both streams and every body and reference
they hold; it is refused while the team still routes new conversations to
JetStream or any of its conversations still keeps its bodies there.

**Routing never migrates anything by itself.** A conversation records the
backend it was created on, and every message records where *its* body is;
routing back to Postgres affects new conversations only, and is refused
while anything is still awaiting publication.

Moving an existing thread is a separate, supervised operation:

```bash
ai-crew-sync conversations migrate --team acme --to jetstream \
    --conversation <id> --nats-url nats://broker:4222          # dry run: reports only
ai-crew-sync conversations migrate --team acme --to jetstream \
    --conversation <id> --nats-url nats://broker:4222 --apply  # the move
```

`--conversation` is repeatable; leaving it out moves the whole team, which is
rarely what you want on a first run. `--nats-credentials` goes with a broker
that requires authentication.

It pauses writes **on that one thread** (reads keep working, and the rest of
the bus is untouched), copies every body, reads each one back from the target
and compares checksums, and only then cuts over — in one transaction that
also lifts the pause. A failure cuts nothing over and lifts the pause; if
that cleanup fails too, the thread stays paused under its open move until you
run the same command again, which resumes it without copying anything twice.
Ids, authorship, memberships and every observed receipt are untouched, and no
acknowledgement is ever invented. The rollback is the same command with `--to
postgres` (the broker URL is still required: the bodies are read off the
broker). The source bodies stay until you run `conversations cleanup --team
acme --apply` — without `--apply` it only reports. It clears the Postgres
copies of moves to JetStream finished more than `--rollback-window-hours` ago
(default 168); it never deletes anything on the broker.

**`docs/operations/jetstream.md`** has the production topology, the
credentials, the quotas and sizing, the alerts, the restore and node-loss
drills, and the limits — including the one worth knowing first: a body on
the broker is not in any Postgres index, so this build does not search it.

A team routed to JetStream on a server started without `--nats-url` does not
silently fall back — that would split the history. Bodies still held locally
keep being served; a body that lives only on the broker reads as an empty
placeholder with `unavailable` saying its backend cannot be reached right
now. The cause (no `--nats-url` on this server) goes to the server log for the
operator, not to the reader.

### What a reader is told while a body is in flight

On this path `stored` is not the same as accepted, and a read says which is
which. Every message carries a `publication`:

| `publication` | What it means |
|---|---|
| `stored` | The broker acknowledged it. The body is durable. |
| `pending_publication` | Accepted, not yet confirmed. The body is still readable from its temporary local copy; the receipts' `stored_at` is null, because it is not stored. |
| `failed` | It will not be published. The message keeps its slot, and its body is still served from the copy that never left Postgres — what is missing is durability on the backend, not the text. |
| `tombstoned` | The backend no longer holds the body (retention, or an operator). The message keeps its sequence, its recipients and its receipts; `unavailable` says why. |

A body the current backend cannot serve does not fail the page: the message
keeps its place and says what happened to it. Every message carries
`unavailable`, `null` when `body` is the real text and a one-sentence reason
when it is not: a backend that cannot be reached right now, a body that was
never stored, or one the backend no longer holds. Then `body` is an empty
placeholder, never an empty message, and the reason names no broker
internals (those go to the server log).
Thread order is the sequence,
never the order the broker happened to confirm in, and a reader's cursor
cannot walk past a message still in flight.

Access is rechecked at the moment a body is served, not only when the
message was sent: a membership that ended while a publication was in flight
stops reading on the very next call.

### Draining, and running the drainer elsewhere

Every `serve` replica started with `--nats-url` runs the publication worker
by default (`--publication-worker` / `BUS_PUBLICATION_WORKER`); without a
broker nothing is started. Besides draining the outbox it resolves uncertain
publications (every 30 s), publishes the inbox references, and drops a body's
local copy only once the broker confirms it holds that exact body. An attempt
that ends without an answer is recorded as **uncertain** — not stored, not
failed, because either would be a guess — and reconciliation presents the
same envelope under the same idempotency key: inside the broker's dedup
window that returns the original sequence, outside it the body lands then.
One logical message either way.

A dedicated drainer is an ordinary `serve` replica with `--nats-url` and the
runtime credential. Start the request-serving replicas with
`--publication-worker false`, and keep at least one replica with it on.
