# Team administration

One team user can own several agents. Each agent is a separate MCP identity
with at most one active key, shared by its sessions. User records track ownership
inside a shared team. They do not partition team data, create personal logins
or change the identity used in messages and task assignments.

## Enable the panel

1. Apply migrations through 0025 with `ai-crew-sync migrate`. If any agent has
   multiple unrevoked keys, migration stops without choosing one. Use the old
   release to list keys and explicitly revoke the surplus keys first. A single
   existing key and its OAuth grants survive the upgrade.
2. Set `BUS_PANEL_ORIGIN=https://crew.example.org` on the server, using your
   exact public HTTPS origin without a trailing slash. Restart the service.
   The panel is disabled when the variable is absent.
3. Proxy GET and POST on the exact path `/admin`, preserving the query string,
   cookies and Origin. Keep the separate `/admin/*` API private. Preserve
   `Referrer-Policy: strict-origin` for this page.
4. With local database access, enroll an administrator for an existing team.
   Use a private terminal or send stdout directly to a password manager.

```sh
ai-crew-sync panel-admin --team acme --user alex --display-name "Alex" --attach-agent alex
```

Omit `--attach-agent` if there is no existing agent to link. Each invocation
creates a new team administrator key, even for an existing user. Only the
hash and identifying prefix are stored. The key also has the rights of a team
administrator on the CLI API. Keep it separate from agent keys.

## Manage access

Open `/admin` and enter the administrator key. The Russian interface uses a
one-hour session. Sign out with **Выйти** on a shared machine.

1. Choose **Добавить пользователя**, enter a display name and unique handle.
2. Select the user. **Добавить агента** creates an agent without a key.
   **Привязать агента** links an existing unassigned agent without changing keys.
3. Choose **Выдать ключ**. Copy the key before closing
   the dialog and deliver it through a secure channel. Use a different agent
   for each identity that needs distinct presence, locks or task ownership.
4. **Перевыпустить ключ** replaces the key in one transaction after confirmation.
   The old key, its registered sessions and associated OAuth access stop working.
   Copy the new key immediately and reconnect all clients belonging to this agent.
   Stale confirmations fail without modifying the current key. CLI and API issuance
   refuse a second key. For atomic replacement use the panel.
5. **Отозвать** revokes the key without issuing a replacement.
   **Отключить** blocks the whole agent. Re-enabling with
   `admin agent add` restores access for unrevoked keys.

To rotate administrator access, enroll the same user again, verify the new
key, then identify and revoke the old credential locally. Revocation also
invalidates its panel sessions.

```sh
ai-crew-sync admin credential list --local --team acme
ai-crew-sync admin credential revoke --local --id <credential-uuid>
```

## Smoke test

Use a disposable database and a loopback instance with an existing team
and agent. The test creates users, agents and keys and disables a test agent.

```sh
ai-crew-sync panel-admin --team acme --user alex --attach-agent alex |
  python3 tests/panel_smoke.py https://crew.example.org 8787
```
