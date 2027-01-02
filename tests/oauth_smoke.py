"""OAuth smoke test. Read one test agent token on stdin. Never follow the client redirect."""
import base64
import hashlib
import http.client
import json
import secrets
import sys
from urllib.parse import parse_qs, urlencode, urlsplit

issuer = sys.argv[1]
origin = urlsplit(issuer)
resource = issuer + "/mcp"
client_name = sys.argv[4] if len(sys.argv) > 4 else "ChatGPT"
callback = {"ChatGPT": "https://chatgpt.com/connector_platform_oauth_redirect",
            "Example": "https://tools.example.org/finish?tenant=example",
            "Grok": "https://grok.com/connectors-oauth-exchange-code/",
            "Claude": "https://claude.ai/api/mcp/auth_callback"}[client_name]
port = int(sys.argv[2]) if len(sys.argv) > 2 else None
agent = sys.stdin.read().strip()
assert agent.startswith("acs_") and origin.scheme == "https"


def call(path, status, *, obj=None, form=None, headers=None):
    h = {"Host": origin.netloc, **(headers or {})}
    data = None
    if obj is not None:
        data = json.dumps(obj)
        h["Content-Type"] = "application/json"
    if form is not None:
        data = urlencode(form)
        h["Content-Type"] = "application/x-www-form-urlencoded"
    if port:
        con = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    else:
        con = http.client.HTTPSConnection(origin.netloc, timeout=15)
    try:
        con.request("GET" if data is None else "POST", path, data, h)
        res = con.getresponse()
        body = res.read()
        assert res.status == status, (path.split("?")[0], res.status, status)
        return res.headers, body
    finally:
        con.close()


def mcp_result(token, method, params):
    _, raw = call("/mcp", 200, obj={
        "jsonrpc": "2.0", "method": method, "id": 1, "params": params
    }, headers={"Accept": "application/json, text/event-stream",
                "Authorization": "Bearer " + token})
    if raw.lstrip().startswith(b"{"):
        return json.loads(raw)["result"]
    return next(json.loads(line[5:])["result"] for line in raw.splitlines()
                if line.startswith(b"data:") and b'"result"' in line)


def initialize(token):
    info = mcp_result(token, "initialize", {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": client_name, "version": "1"}
    })
    assert info["capabilities"]["tools"]["listChanged"] is True
    assert "serverInfo" in info and "reply_to" in info["instructions"]


def check_tool_help(token):
    tools = {t["name"]: t for t in mcp_result(token, "tools/list", {})["tools"]}
    assert "register_session" not in tools  # callable, not offered to a model
    assert (len(tools) == 12 or len(tools) >= 30) and all(t["description"].strip() for t in tools.values())
    assert "agent/session" in tools["post_message"]["description"]
    assert "all its chats" in tools["search_messages"]["description"]
    assert "other chats" in tools["read_messages"]["inputSchema"]["properties"]["all_sessions"]["description"]
    fields = tools["whoami"]["outputSchema"]["properties"]
    for name in ("session", "session_source", "thread_id_present", "diagnostics"):
        assert fields[name]["description"], name
    print(client_name, len(tools), "tools, chat routing and session fields OK")


def whoami(token, metadata, label=None, extra_headers=None):
    headers = {"Accept": "application/json, text/event-stream", "Authorization": "Bearer " + token}
    headers.update(extra_headers or {})
    if label:
        headers["X-Crew-Session"] = label
    _, raw = call("/mcp", 200, obj={
        "jsonrpc": "2.0", "method": "tools/call", "id": 2,
        "params": {"name": "whoami", "arguments": {}, "_meta": metadata}
    }, headers=headers)
    if raw.lstrip().startswith(b"{"):
        reply = json.loads(raw)
    else:
        reply = next(json.loads(line[5:]) for line in raw.splitlines()
                     if line.startswith(b"data:") and b'"result"' in line)
    return reply["result"]["structuredContent"]


def check_refresh(token):
    if client_name == "Grok":
        key = "gen_ai.conversation.id"
        a, b = (whoami(token, {key: c * 64}) for c in "ab")
        assert a["session_source"] == key and a["session"] != b["session"]
        assert whoami(token, {key: "a" * 64})["session"] == a["session"]
    if client_name in ("Example", "Grok"):
        check_tool_help(token)
        assert whoami(token, {})["session_source"] == "shared"
        return
    key = "com.anthropic/session" if client_name == "Claude" else "openai/session"
    for chat in ("fresh-a", "fresh-b"):
        for expected in (1, 0):
            _, raw = call("/mcp", 200, obj={
                "jsonrpc": "2.0", "method": "tools/call", "id": 3,
                "params": {"name": "whoami", "arguments": {}, "_meta": {key: chat}}
            }, headers={"Accept": "application/json, text/event-stream",
                        "MCP-Protocol-Version": "2025-06-18",
                        "Authorization": "Bearer " + token})
            frames = ([json.loads(raw)] if raw.lstrip().startswith(b"{") else
                      [json.loads(line[5:]) for line in raw.splitlines() if line.startswith(b"data:") and line[5:].strip()])
            assert len(frames) == expected + 1, len(frames)
            if expected:
                assert frames[0]["method"] == "notifications/tools/list_changed"
                check_tool_help(token)
            assert frames[-1]["id"] == 3
            assert frames[-1]["result"]["structuredContent"]["session_source"] == key


def check_diagnostics(token):
    marker = secrets.token_hex(16)
    info = whoami(token, {"example/chat_id": marker, "nested": {"private": marker}},
                  extra_headers={"X-Example-Chat": marker})
    if len(sys.argv) < 6:
        return
    assert sys.argv[5] in ("on", "off")
    if sys.argv[5] == "off":
        assert "diagnostics" not in info
        return
    diag = info["diagnostics"]
    assert diag["raw_meta_keys"] == diag["meta_keys"]
    assert {"example/chat_id", "nested"} <= set(diag["meta_keys"])
    assert "x-example-chat" in diag["header_names"]
    assert not diag["omitted"]
    assert all(v not in json.dumps(info) for v in (marker, token, '"private"'))
    # A different call must not inherit names from the previous request.
    again = whoami(token, {})["diagnostics"]
    assert "x-example-chat" not in again["header_names"]
    assert "example/chat_id" not in again["meta_keys"]


def chat_sessions(token):
    first = whoami(token, {"threadId": "conversation-one"})
    second = whoami(token, {"threadId": "conversation-two"})
    assert first["agent"] == second["agent"]
    assert first.get("thread_id_present", True) and first["session_source"] == "threadId"
    assert first["session"] and first["session"] != second["session"]
    assert "conversation-one" not in first["session"]
    assert whoami(token, {"threadId": "conversation-one"})["session"] == first["session"]
    web = whoami(token, {"openai/session": "web-chat"})
    assert web["session_source"] == "openai/session" and not web.get("thread_id_present")
    assert web["session"] and not web.get("session_identity")
    def claude(chat, call_id):
        return whoami(token, {"com.anthropic/session": chat, "claudecode/toolUseId": call_id})
    a = claude("chat-a", "first")
    b = claude("chat-b", "second")
    assert a["session_source"] == "com.anthropic/session" and not a.get("thread_id_present")
    assert a["agent"] == b["agent"] == first["agent"]
    assert a["session"] and b["session"] and a["session"] != b["session"]
    assert "chat-a" not in a["session"] and not a.get("session_identity")
    assert claude("chat-a", "third")["session"] == a["session"]
    assert whoami(token, {"claudecode/toolUseId": "other"})["session"] is None
    assert whoami(token, {"com.anthropic/session": {}})["session"] is None
    assert whoami(token, {"com.anthropic/session": "chat-a"}, "manual")["session"] == "manual"
    assert whoami(token, {"threadId": "conversation-one"}, "manual")["session"] == "manual"
    assert whoami(token, {"threadId": "  ", "progressToken": 7})["session"] is None
    return first["session"]


meta = json.loads(call("/.well-known/oauth-protected-resource/mcp", 200)[1])
assert meta["resource"] == resource and meta["authorization_servers"] == [issuer]
info = json.loads(call("/.well-known/oauth-authorization-server", 200)[1])
assert info["issuer"] == issuer and info["code_challenge_methods_supported"] == ["S256"]
headers, _ = call("/mcp", 401, obj={})
assert 'resource_metadata="' + issuer + '/.well-known/oauth-protected-resource/mcp"' in headers["WWW-Authenticate"]
initialize(agent)
check_diagnostics(agent)
method = sys.argv[3] if len(sys.argv) > 3 else "none"
if client_name in ("Example", "Grok"):
    rejected = call("/oauth/register", 400, obj={
        "redirect_uris": [callback, callback + "#fragment"], "token_endpoint_auth_method": method
    })[1]
    assert json.loads(rejected)["error"] == "invalid_redirect_uri"
registered = json.loads(call("/oauth/register", 201, obj={
    "client_name": "Unverified app name", "redirect_uris": [callback], "token_endpoint_auth_method": method,
    "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"]
})[1])
assert registered["redirect_uris"] == [callback]
cid = registered["client_id"]
auth = {"client_id": cid}
extra = {}
if method == "client_secret_post":
    auth["client_secret"] = registered["client_secret"]
if method == "client_secret_basic":
    value = cid + ":" + registered["client_secret"]
    extra["Authorization"] = "Basic " + base64.b64encode(value.encode()).decode()
    auth = {}
verifier = secrets.token_urlsafe(48)
challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
state = secrets.token_urlsafe(32)
query = dict(client_id=cid, response_type="code", redirect_uri=callback, state=state,
             resource=resource, scope="mcp", code_challenge=challenge, code_challenge_method="S256")
mismatch = dict(query, redirect_uri=callback + "other")
assert json.loads(call("/oauth/authorize?" + urlencode(mismatch), 400)[1])["error"] == "invalid_client"
headers, page = call("/oauth/authorize?" + urlencode(query), 200)
# The browser needs the actual origin for the consent form POST.
assert headers.get_all("Referrer-Policy") == ["strict-origin"]
cookie = headers["Set-Cookie"].split(";")[0]
nonce = cookie.split("=", 1)[1]
assert b"Unverified app name" not in page
assert ("<strong>https://" + urlsplit(callback).netloc + "</strong>").encode() in page
assert ("<code>" + callback + "</code>").encode() in page
assert nonce.encode() in page and "Secure" in headers["Set-Cookie"]
location = call("/oauth/authorize", 303, form={"nonce": nonce, "token": agent},
                headers={"Origin": issuer, "Cookie": cookie})[0]["Location"]
assert location.startswith(callback + ("&" if "?" in callback else "?"))
params = parse_qs(urlsplit(location).query)
assert params["state"] == [state] and params["iss"] == [issuer]
data = dict(auth, grant_type="authorization_code", resource=resource,
            redirect_uri=callback, code=params["code"][0], code_verifier=verifier)
wrong = dict(data, redirect_uri=callback + "other")
assert json.loads(call("/oauth/token", 400, form=wrong, headers=extra)[1])["error"] == "invalid_grant"
grant = json.loads(call("/oauth/token", 200, form=data, headers=extra)[1])
initialize(grant["access_token"])
check_refresh(grant["access_token"])
check_diagnostics(grant["access_token"])
chat = chat_sessions(grant["access_token"])
renewed = json.loads(call("/oauth/token", 200, form=dict(auth, grant_type="refresh_token",
                     refresh_token=grant["refresh_token"], resource=resource), headers=extra)[1])
assert renewed["refresh_token"] != grant["refresh_token"]
initialize(renewed["access_token"])
assert whoami(renewed["access_token"], {"threadId": "conversation-one"})["session"] == chat
call("/oauth/revoke", 200, form=dict(auth, token=renewed["refresh_token"]), headers=extra)
call("/mcp", 401, obj={}, headers={"Authorization": "Bearer " + renewed["access_token"]})
print("Discovery, DCR, consent, PKCE, MCP, rotation and revocation passed:", client_name, method)
