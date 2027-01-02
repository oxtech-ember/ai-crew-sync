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

modules = os.getenv("BUS_MODULES","")
catalogue = request("/mcp", {"id":1, "method":"tools/list","jsonrpc":"2.0","params":{}},
                    {"Authorization":"Bearer "+keys["build"],"Accept":"application/json, text/event-stream"})
tools = {t["name"]:t for t in catalogue["result"]["tools"]}
core = {"whoami","find_recipient","list_channels","post_message","read_messages",
        "search_messages","notify_user","subscriptions","wait_for_updates"}
assert core <= set(tools) and all("outputSchema" not in tools[k] for k in core)
assert set(tools["wait_for_updates"]["inputSchema"]["properties"]) == {"message_id","timeout_seconds"}
if modules in ("","locks"):
    assert set(tools)-core == ({"acquire_lock","release_lock","list_locks"} if modules else set())
assert not {"ask_agent","list_sessions","list_agents"}.intersection(tools)
offline = mcp("build","find_recipient",agent="review")["sessions"]
assert len(offline)==1 and offline[0]["address"]=="review" and not offline[0]["exact"]
assert all(tools[n]["annotations"]["openWorldHint"] for n in ("post_message","notify_user"))
identity = mcp("build","whoami")
assert ("agent_id" in identity) == bool(modules)
print("MCP tools",len(tools),"catalogue bytes",len(json.dumps(tools)),"whoami bytes",len(json.dumps(identity)))
mcp("build", "create_channel", name="general")
mcp("build","post_message",channel="general",question=True,body="Who?",refused=True)
announcement = mcp("build", "post_message", channel="general", body="Building ports", area="Ports")
comment = mcp("review", "post_message", reply_to=announcement["message"]["id"], body="Noted")
assert comment["message"]["channel"] == "general"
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
mcp("review", "post_message", channel="general", reply_to=int(ref), body="Private", refused=True)
older=mcp("review","post_message",to="build/alpha",body="Earlier")["message"]
reply = mcp("review", "post_message", reply_to=int(ref), body="Verified")["message"]
assert reply["to_session"] == "alpha" and reply["channel"] is None
assert not panel()["waits"] and not mcp("review", "whoami").get("coordination")
sql(f"DELETE FROM crew_history_access WHERE user_id='{uid}'")
assert not panel(filters={"ref": ref})["messages"]
print("Panel grants, area notices, exact reminders and replies passed")

unseen = mcp("build", "post_message", to="review/unseen", body="Ready?", question=True)
assert unseen["warning"]
answer = mcp("build","wait_for_updates", message_id=int(ref), timeout_seconds=5)
assert answer["answer"]["id"] == reply["id"]
assert [m["id"] for m in mcp("build","read_messages")["messages"]]==[older["id"],reply["id"]]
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
accepted=mcp("build","wait_for_updates",message_id=second,timeout_seconds=5)
assert accepted["answer"]["body"]=="Taking ABI"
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
    mcp("review", "subscriptions", chat, action="list", hint="New messages")
    subscriptions = request("/admin?data=1", None, headers)["subscriptions"]
    assert [(s["chat"], s["unread"]) for s in subscriptions] == [(me["session"], 1)]
    assert mcp("review", "whoami", chat)["subscription_updates"]
    assert not mcp("review", "whoami", other)["subscription_updates"]
    wake=mcp("review","wait_for_updates",chat,timeout_seconds=5)
    assert wake["events"]
    updates=mcp("review","read_messages",chat)
    assert [m["body"] for m in updates["messages"]]==["Question","Change"]
    assert not mcp("review","read_messages",chat)["messages"]
    for field in ({"project": "SDK"}, {"area": "ABI"}):
        mcp("review", "subscriptions", chat, action="unfollow", **field)
    assert not mcp("review", "subscriptions", chat, action="list")["filters"]
    print(source, "chat isolation, deduplication, inbox and subscription hints")

# Opt in only on a disposable instance configured for this loopback stub.
if os.getenv("BUS_MATTERMOST_URL") == "http://127.0.0.1:19274":
    import http.server
    import threading
    import time

    posts, sent = {}, []
    dm = uuid.uuid4().hex

    class Bot(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def respond(self, data):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps(data).encode())

        def do_GET(self):
            if self.path == "/api/v4/users/me/channels":
                self.respond([{"id": dm, "type": "D"}])
            else:
                self.respond({"posts": posts if dm in self.path else {}})

        def do_POST(self):
            data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert self.path == "/api/v4/posts" and data["channel_id"] == dm
            assert "build/phone" in data["message"]
            sent.append(data)
            self.respond({"id": dm if len(sent) == 1 else dm[:-1] + str(len(sent))})

    def post(key, text, root="", user="owner"):
        posts[key] = dict(id=dm + key, channel_id=dm, root_id=root, user_id=user,
                          message=text, type="", delete_at=0)

    def until(check):
        for _ in range(24):
            if check():
                return
            time.sleep(.5)
        raise AssertionError("Mattermost sync timed out")

    with http.server.HTTPServer(("127.0.0.1", 19274), Bot) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        sql(f"UPDATE agents SET owner_id='{uid}' WHERE team_id='{team}' AND name='build'")
        link = request("/admin", {"op":"mattermost", "disconnect":False}, headers)
        post("link", link["command"])
        until(lambda: request("/admin?data=1", None, headers)["linked"])
        question = mcp("build", "notify_user", "phone", message="Ready?", type="question")
        post("outside", "unrelated")
        post("wrong", "wrong user", dm, "someone")
        post("reply", "yes", dm)
        until(lambda: mcp("build", "whoami", "phone")["unread_direct_messages"])
        def wait(q):
            return mcp("build","wait_for_updates","phone",message_id=q["message"]["id"],timeout_seconds=6)["answer"]["body"]
        assert wait(question)=="yes"
        assert not mcp("build","read_messages","phone")["messages"]
        inbox = dict(scope="inbox", only_new=False)
        msgs = mcp("build", "read_messages", "phone", **inbox)["messages"]
        assert [(m["from"],m["body"],m["reply_to"]) for m in msgs] == [
            ("human:lead","yes",question["message"]["id"])]
        assert not mcp("build", "read_messages", "other", **inbox)["messages"]
        # An ordinary reply to the person reaches Mattermost too.
        before = len(sent)
        back = mcp("build", "post_message", "phone", body="Again?",question=True,
                   reply_to=msgs[0]["id"])
        assert back["message"]["reply_to"] == msgs[0]["id"] and len(sent) == before + 1
        post("second","again",dm)
        assert wait(back)=="again"
        assert sent[-1]["root_id"] == dm and "root_id" not in sent[0]
        mcp("build", "post_message", "other", reply_to=msgs[0]["id"], body="Wrong chat", refused=True)
        mcp("build", "post_message", "phone", to="human:other", body="Hi", refused=True)
        request("/admin", {"op":"mattermost", "disconnect":True}, headers)
        mcp("build", "notify_user", "phone", message="Ready?", refused=True)
        server.shutdown()
        print("Mattermost link, private thread, sender, chat isolation, deduplication and unlink passed")
