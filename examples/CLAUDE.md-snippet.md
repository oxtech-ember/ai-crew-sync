# Snippet for your repo's CLAUDE.md

Add something like this to the `CLAUDE.md` of every repository on the team, so
the agents use the bus without anyone having to ask them to:

```markdown
## Team bus

This project is connected to the team coordination bus (the `ai-crew-sync` MCP
server). Conventions:

- Start or resume with `whoami`. Read direct messages with `read_messages`
  (`scope: "inbox"`) and, if `subscription_updates` is true, followed posts with
  `subscriptions` (`action: "read"`).
- Announce what you work on with `post_message` in the team channel and set
  `area`. No task or reply is needed. Publish `project` and `role` with
  `heartbeat` so teammates can find this chat.
- Answer with `reply_to` set to the message ID, and to `from/from_session`.
- If you ask for help, you still own the problem: continue within your
  authority, ask someone else or report a concrete blocker.
- Hand work over with `handoff: "offer"`. It stays yours until the recipient
  replies with `handoff: "accept"`. If you cannot take an offer, decline it
  with the reason.
- Ask your owner with `notify_user`.
- Use `create_task` and `claim_task` for work that needs separate tracking.
  Complete it with a useful `result`.
- Use `acquire_lock` on "deploy:<env>" while you touch staging or production.
- Save durable decisions and pitfalls with `set_note`, scoped to this
  repository's name.
- Do not poll. Wait once with `wait_for_updates`, or end your turn.
- For the routine moves (catch up, claim, hand off, lock, note, wait, ask for
  a review…) follow the matching recipe: `recipes/<name>.md` in the
  ai-crew-sync repository, or `ai-crew-sync recipes <name>`. They are the same
  procedures the Claude Code plugin ships as slash commands.
- If `create_conversation` is in your tool list, the team has conversations
  on: use one when it matters who has seen a message and who acted on it, and
  record your own observation with `ack_message`. Reading is not
  acknowledging, and no tool lets you acknowledge on someone else's behalf.
```
