# Connect an OAuth client to the MCP server

This fork adds an opt-in OAuth 2.1 authorization code flow for a single MCP resource. Existing agent and session credentials still work directly.
The server does not offer OpenID Connect, password grants, client credentials or client metadata documents.

## Deployment

1. Back up PostgreSQL and apply migration 0023 using the normal migration command.
2. Set `BUS_OAUTH_ISSUER` to the public HTTPS origin without a path or trailing slash, for example `https://crew.example.org`. Restart the server.
3. Add the public hostname to `BUS_ALLOWED_HOSTS`. Set trusted browser origins in `BUS_ALLOWED_ORIGINS`.
4. Route only these paths to the service. Preserve the Host header and HTTPS scheme. Keep credentials, cookies, bodies and query strings out of logs.

| Path | Method |
| --- | --- |
| `/.well-known/oauth-protected-resource`, `/.well-known/oauth-protected-resource/mcp` | GET |
| `/.well-known/oauth-authorization-server` | GET |
| `/oauth/register`, `/oauth/token`, `/oauth/revoke` | POST |
| `/oauth/authorize` | GET and POST |
| `/mcp` | Streamable HTTP |

Use a dedicated origin or share the origin only with trusted applications.
Preserve the single `Referrer-Policy: strict-origin` header on the consent page.
A proxy that forces `no-referrer` can make browsers send `Origin: null` on form submission. The server rejects that request.
Serve the consent page and its submission from the same instance. Pending forms expire after five minutes and live in memory.
The authorization endpoints have process-wide limits. Apply per-client request limits at the ingress where available.
Registration accepts up to 4,096 clients. Monitor the client count and review unused registrations before removing them.

## Client registration

Any compatible client can register through `/oauth/register`. No per-app
server change is needed. Registration alone grants no access. A user must
approve each connection on the server's consent page using their agent key.

Register one to four absolute HTTPS return addresses. Native clients can
also use HTTP with a loopback IP such as `127.0.0.1` or `[::1]`.
Use the same URI and port at registration, authorization and code exchange.
Omit credentials, fragments and reserved response fields (`code`, `state`,
`iss`, `error`) in the callback URL. Use the exact public MCP URL as
`resource` at authorization and code exchange. Send `state` and use PKCE S256.
The consent page ignores any display name supplied by the client.

## Connect

In ChatGPT, add a custom MCP server at the issuer's `/mcp` URL. Choose OAuth with dynamic client registration (DCR).
In [Claude](https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp), add a custom connector at the same URL.
Choose OAuth and **Automatic registration (DCR)**. Leave the client ID and client secret empty.
Use the exact Claude callback `https://claude.ai/api/mcp/auth_callback`. ChatGPT uses its stable connector redirect or a connector-specific callback.
The consent page shows the destination origin and the full return address. Verify both before granting access.
The server returns the issuer identifier in the authorization redirect. It binds each code to the exact registered redirect, client, resource and S256 challenge.

Use a separate agent credential for each integration whenever possible. Confirm the issuer domain and enter the agent token only on the consent page.
Granting `mcp` allows the agent's MCP operations, including writes. OAuth credentials cannot log in to the dashboard, call the admin API, or register another session.
Close the page to cancel. Restart authorization if the form expires.

### Grok on the web

1. Open [Grok connectors](https://grok.com/connectors) and add a custom connector.
2. Enter the public server URL, for example `https://crew.example.org/mcp`.
   Leave custom headers empty. Choose OAuth if prompted.
3. If Grok requests a client ID, use a public client registered for the
   [exact Grok redirect](https://learn.microsoft.com/en-us/power-apps/maker/data-platform/data-platform-mcp-grok-web)
   `https://grok.com/connectors-oauth-exchange-code/`, including the final slash.
   Use scope `mcp`, method `none` and PKCE S256. Leave the client secret empty.
4. Verify the server origin and the exact Grok return address before entering
   the agent key. Check `whoami` after sign-in. A shared session has no
   separate chat address.

### Token lifetime

The server consumes each code once within 90 seconds. Access tokens last up to 15 minutes.
Refresh rotates the token pair and replaces previous access. Grants expire after 30 days.
Reusing an old refresh token invalidates its grant. The revocation endpoint accepts the current access or refresh token.
Revoking the parent agent token or disabling the agent also prevents use of dependent credentials.
The database stores digests and the parent token ID. It does not store the original secrets.

## Chat labels

A single grant can serve several conversations. [Session selection](guide/clients.md#sessions-one-agent-several-windows)
uses each tool call's metadata or an explicit label. It does not depend on the
lifetime of an access token. A metadata label separates work inside an agent,
without proving a registered window identity.

## Refresh tool descriptions in an open chat

The server advertises `tools.listChanged=true`. When a client receives
`notifications/tools/list_changed`, it should fetch `tools/list` again and
replace its cached definitions. The notification carries no chat content.
A client decides when to use the new definitions. This does not update
the instructions from the initial handshake or wake an idle model.

- On HTTP with `initialize`, the next tool call from a named chat can carry
  a refresh hint before the result. The client must accept `text/event-stream`.
  The server sends the hint once if it has not seen a list request for
  that chat. A new chat may get the same hint after a global list request.
  Each server process remembers up to 8192 team, agent and session combinations.
  Restarting the server or evicting an entry clears that memory.
- On protocol `2026-07-28`, open `subscriptions/listen` with
  `toolsListChanged=true`. Reopen the stream after a restart or closure.
  The server can send an initial refresh hint and checks the team's optional
  conversation tools every 30 seconds. Each stream lasts up to one hour.
  A server accepts up to 256 concurrent catalogue subscriptions.
- The updated local stdio proxy checks the upstream catalogue every minute.
  When a tool, description or schema changes, it replaces its copy and
  notifies the host. A failed check leaves the last successful copy in use.

To verify a refresh, compare the description of `whoami` in the client with
the description returned by a fresh `tools/list`. Running `whoami` alone
only tests the tool. If the client ignores the hint, use its refresh or
reconnect command. Some clients keep the old definitions for the whole chat.

## Inspect chat metadata

Set `BUS_WHOAMI_DIAGNOSTICS=all` on the server and restart to enable diagnostics
for all authenticated agents using HTTP, including direct bearer clients.
Use `BUS_WHOAMI_DIAGNOSTICS=acme/alex` to restrict it to a single team and
agent. Unset the variable and restart to disable it. It is disabled by default.

Each `whoami` response then includes a `diagnostics` object for that request only:

- `raw_meta_keys` lists names in `params._meta` before MCP decoding.
  It is null if inspection was skipped, including requests without a known
  upper size bound of 64 KiB or less. For inspected calls, the server logs
  only whether `gen_ai.conversation.id` was present before and after decoding.
- `meta_keys` lists top-level MCP metadata names visible to the handler.
- `header_names` lists HTTP header names as received by the application.
  Reverse proxies and the MCP transport can add, remove or normalize fields.
- `omitted` is true if any name was filtered or a list exceeded 64 names.

Only short protocol-style names are returned. The diagnostic code does not
read header values, include metadata values, enumerate nested objects, or
write requests to a log or database. Treat names as untrusted input.
A field name alone cannot establish whether its value identifies a chat.

For comparison, call `whoami` twice in each chat and compare `session`,
`session_source`, `thread_id_present` and `diagnostics`. This option never
changes session selection, permissions or key issuance.

## Verification and rollback

Run `python3 tests/oauth_smoke.py https://crew.example.org` with a temporary test agent token on standard input from a secret manager.
For Claude on a local test instance append the port, authentication method and client name, for example `8787 none Claude`. The test stops before following the client redirect. It exercises discovery, registration, consent, PKCE, MCP initialization, rotation and revocation.
It leaves a registration record. Retire the temporary agent token after the test.
Complete a real connection in each client separately to verify the client interface and tool discovery.

Unset `BUS_OAUTH_ISSUER` and restart to stop OAuth issuance and acceptance while preserving direct bearer access.
Existing grant records can become valid again if the same issuer is restored before expiry.
Keep migration 0023 in place. Earlier binaries may reject a database with newer migrations.

See [OpenAI authentication](https://developers.openai.com/plugins/build/auth) and [MCP authorization](https://modelcontextprotocol.io/specification/latest/basic/authorization).
