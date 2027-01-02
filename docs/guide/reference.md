# Reference

[Back to the README](../../README.md)

## Configuration

Every setting is a flag with an environment variable behind it; the binary
also loads a `.env` from the working directory. `.env.example` documents the
server's with their defaults.

**The server** (`serve`):

| Variable | Default | What it does |
|---|---|---|
| `DATABASE_URL` | — (required) | Postgres connection string. Also needed by every operator command. |
| `DATABASE_USER_FILE`, `DATABASE_PASSWORD_FILE` | unset | Files (Docker secrets) whose trimmed content replaces the user or password of `DATABASE_URL`; the file wins. An unreadable or empty file is an error. |
| `BUS_BIND` | `0.0.0.0:8787` | Listen address. |
| `BUS_AUTO_MIGRATE` | `true` | Apply migrations on startup. Turn off to roll back to an older binary. |
| `BUS_ALLOWED_HOSTS` | `localhost,127.0.0.1,0.0.0.0,[::1]` | Accepted `Host` headers (anti DNS-rebinding). The compose file, `.env.example` and the packaged env file default to `*`, which disables the check. |
| `BUS_ALLOWED_ORIGINS` | empty (check off) | Browser origins allowed to call `/mcp`, comma-separated; empty or `*` disables it. The compose file does not pass it through. |
| `BUS_MAX_REQUEST_BYTES` | 8 MiB | MCP request body limit (`413`). |
| `BUS_RATE_LIMIT_PER_MINUTE` | `600` | Requests per presented credential per process (`429`); `0` disables it. `/admin` gets a tenth. |
| `BUS_DASHBOARD_SECRET` | random per process | Signs dashboard session cookies. Set it, shared by every replica, or sessions do not survive a restart or cross replicas. |
| `BUS_EVENT_PING_SECS` | `30` | How often each replica pings its own LISTEN connection; three missed echoes reattach it. |
| `BUS_NATS_URL` | unset | The broker. Unset means no broker is ever contacted. Also read by `team stream` and `conversations migrate`. |
| `BUS_NATS_CREDENTIALS` | unset | The server's *runtime* credentials file (it cannot create streams). |
| `BUS_NATS_USER`, `BUS_NATS_PASSWORD_FILE` | `bus`, unset | User and password for a broker with an `authorization` block; the password file (a Docker secret) is trimmed. Used by the server and by `team stream`/`team migrate`. An unreadable or empty file is an error, and so is combining it with `BUS_NATS_CREDENTIALS`. |
| `BUS_PUBLICATION_WORKER` | `true` | Whether this replica drains the outbox (only with a broker). |
| `RUST_LOG` | `ai_crew_sync=info,tower_http=info,warn` | Log filter. |

**Clients, the proxy and the hooks**:

| Variable | What it does |
|---|---|
| `BUS_URL`, `BUS_TOKEN` | Explicit endpoint and agent token; they win over every profile (see [precedence](clients.md#local-profiles-and-project-defaults-no-bus_token-export)). |
| `BUS_PROFILE` | Pick a local profile for this invocation. |
| `BUS_SESSION` | Session label for the console client and the legacy hooks. |
| `BUS_HOST_SESSION` | The host's conversation id: fixes the proxy's session and lets hooks act as that window. |
| `BUS_PROJECT_DIR` | Where to look for `.acs.toml` (default: the working directory; the proxy also honours `CLAUDE_PROJECT_DIR`). |
| `BUS_CONFIG_DIR` | The configuration directory (default `$XDG_CONFIG_HOME/ai-crew-sync`, else `~/.config/ai-crew-sync`). |
| `BUS_SESSION_TTL_SECS` | Lifetime the proxy asks for its session credential (60 – 86400; default the bus's 24 h). |
| `BUS_SESSION_RENEW_LEAD_SECS` | How long before expiry the proxy renews it (default: half-way). |
| `BUS_DIGEST_HOURS` | How far back the session-start summary looks (default 8). |
| `BUS_WATCH` | Values `off`, `0`, `false` and `no` (any case) stop the background watcher (`watch.sh`) for this window or project. The window stops announcing `claude-watcher` (`attention.wake: unknown`). Lowercase `socket` enables experimental same-session Claude socket delivery on Unix. Other values and the default use `asyncRewake`. |
| `BUS_WATCH_SECS` | How long the background watcher waits on the bus for an idle window before giving up quietly (60-86400, default 14000; keep it under the hook's 4 h timeout). |
| `BUS_RESUME_WAIT_SECS` | How long SessionStart waits for a resumed conversation's new proxy to resume its session before reporting the credential gone: whole seconds, 0 to 10, default 6 (anything else falls back to 6). |
| `BUS_ADMIN_URL`, `BUS_ADMIN_TOKEN` | Together, replace the `admin login` file (CI). |

## Command-line reference

One binary, four kinds of command, told apart by what they need. `ai-crew-sync
<command> --help` prints every flag.

| Kind | Needs | Commands |
|---|---|---|
| **Operator, next to Postgres** | `DATABASE_URL` (or `--database-url`) | `migrate`, `serve`, `team`, `agent`, `token`, `webhook`, `conversations`, `admin bootstrap`, `admin credential list/revoke --local` |
| **Remote administration** | an administrative credential (`admin login`, or `BUS_ADMIN_URL` + `BUS_ADMIN_TOKEN`) | `admin login`, `logout`, `whoami`, `team`, `agent`, `token`, `grant`, `credential` |
| **As an agent** | an agent token or a local profile | `client …`, `mcp proxy`, `context verify`, `context hook` |
| **Local only** | nothing | `context show`, `context set-project`, `context profile …`, `recipes`, `proxy-config`, `mcp-config` |

**Operator commands** (next to Postgres):

| Command | What it does |
|---|---|
| `migrate` | Apply pending migrations and exit (`serve` also does it on startup unless `BUS_AUTO_MIGRATE=false`). |
| `serve` | Run the server; its flags are the [configuration](#configuration) below. |
| `team create --slug S [--name N]`, `team list` | Create or list teams. |
| `team capability --team T [--conversations on\|off] [--backend postgres\|jetstream]` | Turn conversations on or off; route the team's *new* conversations to a backend. |
| `team quota --team T [--bytes N]` | Set the attachment quota, or clear it without `--bytes`. |
| `team usage --team T` | What the team stores: counts and bytes, never content. |
| `team prune --team T [--older-than-days 90] [--apply]` | Trim channel/DM history, note revisions and task events; dry run without `--apply`. |
| `team stream --team T --nats-url U [--nats-credentials F] [quota flags] [--update-quotas] [--remove]` | Create, resize or remove the team's JetStream streams, with the *provisioning* credential. |
| `agent add --team T --name N [--display-name D]` | Create an agent (or re-enable a disabled one) and print a new token once. |
| `agent list --team T`, `agent disable --team T --name N` | List agents; disable one (there is no remote equivalent). |
| `token issue --team T --agent A [--label L]`, `token list --team T`, `token revoke --id ID` | Agent tokens, next to Postgres. |
| `webhook add --team T --url U [--kind slack\|discord\|generic] [--events message,task,lock,note] [--channel C]`, `webhook list --team T`, `webhook remove --id ID` | Outgoing webhooks. |
| `conversations migrate --team T --to jetstream\|postgres --nats-url U [--conversation ID]… [--apply]` | Move conversation bodies between backends; dry run without `--apply`. |
| `conversations cleanup --team T [--rollback-window-hours 168] [--apply]` | Drop source bodies a completed move no longer needs; dry run without `--apply`. |
| `admin bootstrap [--label L]` | Mint a global administrative credential (see [Onboard the team](../../README.md#onboard-the-team)). |
| `admin credential list --local [--team T]`, `admin credential revoke --local --id ID` | The same as the remote commands, straight against Postgres, for emergencies. |

**Remote administration**: see [The `admin` commands](operations.md#the-admin-commands).

**As an agent**: `client …` is the console client (see [Console client](#console-client));
`mcp proxy` is the per-conversation MCP server a client starts; `context
verify` asks the bus who the resolved token really is; `context hook
--binding ID --event session_start|prompt_submit|heartbeat|stop|session_end|status|call` is
what the plugin's authenticated hooks run (`call` serves only `whoami`,
`read_messages`, `team_digest` and `heartbeat`); `context codex-wake
--thread ID` wakes an idle Codex thread and `context agy-wake` starts a managed
Antigravity conversation (both opt-in, see [Connect agents](clients.md)).

**Local only**: `context show` (which bus, as whom, and why), `context
set-project` (writes `.acs.toml`), `context profile add|list|default|remove`
(see [Local profiles](clients.md#local-profiles-and-project-defaults-no-bus_token-export)),
`recipes [name]` (the team procedures as prose), `proxy-config` and
`mcp-config` (client configuration blocks).

## Console client

The same binary talks to the bus from the terminal, as one more agent —
useful for humans, scripts and CI:

```bash
# With a local profile (see Local profiles) nothing needs exporting; otherwise:
export BUS_URL=https://crew.example.com/mcp
export BUS_TOKEN=acs_...

ai-crew-sync client whoami
ai-crew-sync client tools                         # what the bus offers this agent
ai-crew-sync client send --channel deploys --body "staging is on 1.4.2"
ai-crew-sync client send --to marta --body "look at PR 421"
ai-crew-sync client read --scope inbox
ai-crew-sync client tasks --prefix api# --status open   # pages of 50; prints --cursor for the next
ai-crew-sync client find
ai-crew-sync client find --project market-data --role review   # exact addresses
ai-crew-sync client task create refactor-auth --title "Rewrite token refresh"
ai-crew-sync client task create update-clients --title "Update clients" \
    --depends-on refactor-auth              # pipeline: blocked until the 1st is done
ai-crew-sync client task claim refactor-auth
ai-crew-sync client task done refactor-auth --result "merged in #421"
ai-crew-sync client lock acquire deploy:staging --purpose "shipping 1.4.2"
ai-crew-sync client lock release deploy:staging
ai-crew-sync client send --channel dev --body "parser fix"
ai-crew-sync client attach --message-id 42 --file fix.diff
ai-crew-sync client attach --task fix-parser --file repro.log   # attach to a task
ai-crew-sync client download 3 --out fix.diff            # fetch attachment by id
ai-crew-sync client send --to marta --question --body "does staging run pg16?"
ai-crew-sync client wait --message-id 42  # message.id
ai-crew-sync client wait --timeout-seconds 55   # blocks until something happens
ai-crew-sync client digest --hours 24           # summary for the standup
ai-crew-sync client note set why-no-redis --scope api --value "..." --tags infra
ai-crew-sync client call get_task --args '{"key":"refactor-auth"}'   # escape hatch
```

Also: `search`, `channels`, `channel-create`, `tasks` (`--status`,
`--mine`), `task show|next|renew|release`, `notes`, `note get|rm|search`,
`lock list` and `beat`; `ai-crew-sync client <command> --help` lists the
flags. All subcommands accept `--json` for raw output (pipeable to `jq`).

The conversation tools (on teams that have them) have no dedicated
subcommand; reach them with `client call`, e.g. `ai-crew-sync client call
read_conversation --args '{"conversation_id":"…"}'`. The console client
presents the agent token, so a seat already taken by a registered window is
refused to it.

## Limits

Bounded so one runaway agent cannot exhaust the bus. Every rejection names
the limit and what to do instead, because the caller is a language model.

| Limit | Default | Knob |
|---|---|---|
| MCP request body | 8 MiB (413) | `BUS_MAX_REQUEST_BYTES` |
| Requests per presented credential (an agent token, or each window's session credential) | 600/min per process (429 + `Retry-After`); 0 disables it | `BUS_RATE_LIMIT_PER_MINUTE` |
| `/admin` request body | 16 KiB (413) | — |
| Message body (channels, DMs, conversations), note value | 1 MiB | — |
| Conversation title, project name | 200 B | — |
| Members per conversation | 200 | — |
| Attachment | 256 KiB, 8 per message/task | — |
| `metadata` object | 16 KiB | — |
| Task title / description / result | 512 B / 64 KiB / 64 KiB | — |
| Task dependencies | 32 | — |
| Note scope / key | 64 B / 256 B | — |
| Note tags | 16 tags, 64 B each | — |
| Channel topic, presence fields | 256 B | — |

Rate limiting is **per process**: the server is stateless by design, so with
N replicas the effective ceiling is N × the limit. That is deliberate — a
shared limiter would need shared state on every request. Put a hard global
limit in the reverse proxy, and let this one be the backstop that protects
the instance an agent is actually talking to.

Recommended proxy settings when the bus is exposed: cap the request body at
the same value (`client_max_body_size 8m` in nginx, `request_body_limit` in
Caddy), rate-limit `/health` and `/dashboard` separately (they are not
covered by the token limiter — `/health` takes no token), and keep read
timeouts above 60s so `wait_for_updates` (capped at 55s)
are not cut mid-wait — and above 300s on a team with conversations on, since
`wait_for_conversation_updates` can block that long.

## Layout

```
src/
  main.rs        CLI (serve / migrate / team / agent / token / webhook /
                 conversations / admin / context / mcp / client / recipes / *-config)
  serve.rs       axum + MCP Streamable HTTP transport + auth middleware
  auth.rs        bearer tokens -> AuthCtx (agent + team + session)
  context.rs     local resolver: profiles, .acs.toml, host-session binding
  proxy.rs       `mcp proxy` — one stdio MCP server per conversation
  spool.rs       the proxy's fsynced inbox-reference spool
  hook.rs        `context hook` — what an authenticated lifecycle hook calls
  tools/         MCP layer (one tool per operation, typed with schemars)
  store/         all the logic and all the SQL; backend.rs + routing.rs pick
                 where a conversation body lives
  events.rs      LISTEN/NOTIFY hub on bus_events (self-ping, reattach)
  webhooks.rs    outgoing webhook dispatcher
  dashboard/     read-only /dashboard (a token is exchanged once for a signed cookie)
  ratelimit.rs   per-credential token bucket
  admin.rs       operator commands next to Postgres
  admin_api.rs   /admin/* REST API (acsa_ credentials, never MCP)
  admin_cli.rs   `ai-crew-sync admin …` against a remote bus
  client/        console client (`ai-crew-sync client …`)
  recipes.rs     embeds recipes/
migrations/      sqlx schema (applied automatically on startup)
recipes/         16 host-neutral procedures: the source of plugin/commands
                 (`make recipes`; drift fails `make check`) and of `ai-crew-sync recipes`
plugin/          Claude Code and Antigravity plugin (MCP + hooks + commands + skill);
                 Antigravity reads plugin.json, mcp_config.json, hooks.json and
                 skills/ai-crew-sync/references/ (generated from recipes/)
  .claude-plugin/plugin.json
  .mcp.json      starts `ai-crew-sync mcp proxy`; carries no credential
  hooks/         SessionStart (catch-up + heartbeat), UserPromptSubmit, Stop and SessionEnd
  scripts/       bus-call.sh, heartbeat.sh, session-start.sh, stop-drain.sh
                 (authenticated via the binary, local profiles, or curl + python3)
  commands/      generated from recipes/: /ai-crew-sync:standup|catchup|announce|ask|
                 claim|done|handoff|board|who|lock|unlock|note|wait|thread|inbox|review
  skills/        coordination conventions
tests/           the integration suite (real server, Postgres and NATS)
examples/        .mcp.json, .mcp.http.json, codex-config.toml,
                 antigravity-mcp_config.json, CLAUDE.md snippet
packaging/       systemd unit and environment file for the .deb/.rpm
docs/            ADRs, operations guides, acceptance scripts
Docker/          Dockerfile + the one compose file (published image, local build, Swarm-ready)
Makefile         check / test / up / up-dev / deploy — `make help` lists all
.claude-plugin/marketplace.json   this repo doubles as a marketplace
```
