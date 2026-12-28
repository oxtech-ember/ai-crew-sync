"""Run against a disposable local cluster and a loopback instance only."""
import http.client
import json
import os
import subprocess
import sys
import uuid

binary, port = sys.argv[1:]
assert os.environ["PGHOST"].startswith("/") and os.environ["BUS_BIND"] == "127.0.0.1:" + port
slug = "pilot-" + uuid.uuid4().hex[:8]


def cli(*args):
    return subprocess.check_output([binary, *args], text=True)


def sql(query):
    return subprocess.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-c", query], text=True).strip()


def request(path, data, headers, status=200):
    con = http.client.HTTPConnection("127.0.0.1", int(port), timeout=8)
    try:
        con.request("POST" if data else "GET", path, json.dumps(data) if data else None,
                    {"Host": "localhost", "Content-Type": "application/json", **headers})
        res = con.getresponse()
        raw = res.read()
        assert res.status == status, (path, res.status)
        if res.getheader("Set-Cookie"):
            headers["Cookie"] = res.getheader("Set-Cookie").split(";")[0]
        if res.status == 200:
            if raw.startswith(b"{"):
                return json.loads(raw)
            return next(json.loads(x[5:]) for x in raw.splitlines()
                        if x.startswith(b"data:") and (b'"result"' in x or b'"error"' in x))
    finally:
        con.close()


def mcp(who, tool, chat="alpha", refused=False, hint=None, **arguments):
    data = {"id": 1, "method": "tools/call", "jsonrpc": "2.0",
            "params": {"name": tool, "arguments": arguments}}
    headers = {"Authorization": "Bearer " + keys[who], "Accept": "application/json, text/event-stream"}
    if isinstance(chat, dict):
        data["params"]["_meta"] = chat
    else:
        headers["X-Crew-Session"] = chat
    reply = request("/mcp", data, headers)
    if refused:
        assert "error" in reply or reply["result"].get("isError")
        return
    assert "result" in reply and not reply["result"].get("isError"), (tool, reply.get("error"))
    if hint:
        assert any(hint in item.get("text", "") for item in reply["result"]["content"][1:])
    return reply["result"]["structuredContent"]


def panel(action="overview", status=200, **args):
    if action == "overview":
        args.setdefault("filters", {})
    return request("/admin", {"op": "coordinate", "command": {"action": action, **args}}, headers, status)


cli("team", "create", "--slug", slug)
keys = {name: next(x for x in cli("agent", "add", "--team", slug, "--name", name).split()
                   if x.startswith("acs_")) for name in ["build", "review"]}
key = next(x for x in cli("panel-admin", "--team", slug, "--user", "lead",
                          "--display-name", "Lead").split() if x.startswith("acsa_"))
headers = {"Origin": os.environ["BUS_PANEL_ORIGIN"]}
request("/admin", {"op": "login", "key": key}, headers)
headers["X-Crew-CSRF"] = request("/admin?data=1", None, headers)["csrf"]
panel(status=403)
team = sql(f"SELECT id FROM teams WHERE slug='{slug}'")
uid = sql(f"SELECT id FROM team_users WHERE team_id='{team}' AND handle='lead'")
sql(f"INSERT INTO crew_observers VALUES ('{uid}',true)")

mcp("build", "create_channel", name="general")
mcp("build", "post_message", channel="general", body="Building ports", metadata={"area": "Ports"})
assert panel()["areas"][0]["area"] == "Ports" and not panel()["waits"]
sql(f"INSERT INTO crew_history_access(user_id,kind,target) SELECT '{uid}','direct',id FROM agents WHERE team_id='{team}' AND name='review'")
msg = mcp("build", "post_message", to="review/alpha", body="Check ABI?", metadata={"question": True})["message"]
ref = str(msg["id"])
assert panel()["waits"][0]["ref"] == ref
assert panel(filters={"ref": ref})["messages"][0]["body"] == "Check ABI?"
for _ in range(2):
    panel("remind", message=ref, recipient="review", chat="alpha")
assert not mcp("review", "whoami", "other").get("coordination")
info = mcp("review", "whoami")
assert len(info["coordination"]) == 1 and info["unread_direct_messages"] == 1
mcp("review", "post_message", to="build/alpha", reply_to=int(ref), body="Verified")
assert not panel()["waits"] and not mcp("review", "whoami").get("coordination")
sql(f"DELETE FROM crew_history_access WHERE user_id='{uid}'")
assert not panel(filters={"ref": ref})["messages"]
print("Panel grants, area notices, exact reminders and replies passed")

cli("team", "capability", "--team", slug, "--conversations", "on")
cid = mcp("build", "create_conversation", title="Ports", private=True, invite=["review/alpha"])["id"]
mcp("review", "join_conversation", conversation_id=cid)
assert all(room["id"] != cid for room in panel()["rooms"])
sql(f"INSERT INTO crew_history_access(user_id,kind,target) VALUES ('{uid}','group','{cid}')")
mcp("build", "send_conversation_message", conversation_id=cid, body="Review?",
    metadata={"question": True}, request_id=str(uuid.uuid4()))
group = panel(filters={"room": cid})
assert len(group["waits"]) == 1 and group["messages"][0]["receipts"][0]["read"] is None
ref = group["waits"][0]["ref"]
panel("remind", message=ref, recipient="review", chat="alpha")
assert mcp("review", "whoami")["coordination"][0]["conversation"] == cid
mcp("review", "ack_message", message_id=ref)
assert panel()["waits"][0]["acknowledged_at"]
mcp("review", "send_conversation_message", conversation_id=cid, body="OK",
    reply_to=ref, request_id=str(uuid.uuid4()))
assert not panel()["waits"]
print("Group visibility, receipts and response passed")

# Asking, reading and replying do not transfer responsibility.
sql(f"INSERT INTO crew_history_access(user_id,kind,target) SELECT '{uid}','direct',id FROM agents WHERE team_id='{team}' AND name='review'")


def offer():
    return mcp("build", "post_message", to="review/alpha", body="Can you take ABI?",
               metadata={"area": "ABI", "crew_handoff": "offer"})["message"]["id"]


first = offer()
mcp("review", "post_message", "other", refused=True, to="build/alpha", reply_to=first,
    body="Wrong chat", metadata={"crew_handoff": "accept"})
mcp("review", "post_message", to="build/alpha", reply_to=first, body="I will check")
assert mcp("build", "whoami")["coordination"][0]["message"] == str(first)
assert panel(filters={"ref": str(first)})["messages"][-1]["responsible"] == "build"
mcp("build", "post_message", to="review/alpha", reply_to=first, body="I am handling this",
    metadata={"crew_handoff": "withdraw"})
assert not mcp("build", "whoami").get("coordination")
declined = offer()
reason = "I no longer have access to the CM5 bench."
mcp("review", "post_message", "other", refused=True, to="build/alpha", reply_to=declined,
    body=reason, metadata={"crew_handoff": "decline"})
mcp("review", "post_message", to="build/alpha", reply_to=declined,
    body=reason, metadata={"crew_handoff": "decline"})
status = panel(filters={"ref": str(declined)})["messages"][-1]
assert status["offer"] == "declined" and status["responsible"] == "build"
assert status["decline_reason"] == reason
assert not mcp("build", "whoami", "other").get("coordination")
notice = mcp("build", "whoami")["coordination"][0]
assert notice["action"] == "declined_continue_or_redirect" and notice["reason"] == reason
mcp("build", "read_messages", scope="inbox")
assert not mcp("build", "whoami").get("coordination")
print("Decline, reason, unchanged owner and immediate retry")
second = offer()
mcp("review", "post_message", refused=True, to="build/alpha", reply_to=first,
    body="Late acceptance", metadata={"crew_handoff": "accept"})
mcp("review", "post_message", to="build/alpha", reply_to=second, body="Taking ABI",
    metadata={"crew_handoff": "accept"})
assert panel(filters={"ref": str(second)})["messages"][-1]["responsible"] == "review"
assert not mcp("build", "whoami").get("coordination")
print("Ownership retained on silence and plain reply, withdrawn and explicitly accepted")

for source in ("openai/session", "com.anthropic/session"):
    chat = {source: str(uuid.uuid4())}
    other = {source: str(uuid.uuid4())}
    me = mcp("review", "whoami", chat)
    assert me["session_source"] == source
    for field in ({"project": "SDK"}, {"area": "ABI"}):
        mcp("review", "subscriptions", chat, action="follow", **field)
    mcp("build", "post_message", channel="general", body="Unrelated")
    mcp("build", "post_message", to="review/" + me["session"], body="Question", metadata={"area": "ABI"})
    assert not mcp("review", "whoami", chat)["subscription_updates"]
    mcp("build", "post_message", channel="general", body="Change", metadata={"project": "SDK", "area": "ABI"})
    mcp("review", "subscriptions", chat, action="list", hint="New posts")
    subscriptions = request("/admin?data=1", None, headers)["subscriptions"]
    assert [(s["chat"], s["unread"]) for s in subscriptions] == [(me["session"], 1)]
    assert mcp("review", "whoami", chat)["subscription_updates"]
    assert not mcp("review", "whoami", other)["subscription_updates"]
    wake = mcp("review", "wait_for_updates", chat, subscriptions=True, scope="inbox", kinds=["message"])
    assert any(event["kind"] == "subscription" for event in wake["events"])
    updates = mcp("review", "subscriptions", chat, action="read", hint="Unread inbox")
    assert [m["body"] for m in updates["messages"]] == ["Change"]
    assert not mcp("review", "whoami", chat)["subscription_updates"]
    assert len(mcp("review", "read_messages", chat, scope="inbox")["messages"]) == 1
    for field in ({"project": "SDK"}, {"area": "ABI"}):
        mcp("review", "subscriptions", chat, action="unfollow", **field)
    assert not mcp("review", "subscriptions", chat, action="list")["filters"]
    print(source, "chat isolation, deduplication, inbox and subscription hints")
