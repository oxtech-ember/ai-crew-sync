"""Disposable loopback database only. Read a freshly enrolled panel key on stdin."""
import http.client
import json
import sys
from urllib.parse import urlsplit

origin, port = sys.argv[1:]
headers = {"Origin": origin, "Host": urlsplit(origin).netloc, "Content-Type": "application/json"}


def request(data=None, status=200, path=None, **extra):
    con = http.client.HTTPConnection("127.0.0.1", int(port), timeout=10)
    try:
        post = data is not None
        path = path or ("/admin" if post else "/admin?data=1")
        con.request("POST" if post else "GET", path, json.dumps(data) if post else None,
                    {**headers, **extra})
        res = con.getresponse()
        body = res.read()
        assert res.status == status, (path, res.status, status)
        if path == "/mcp":
            if status == 200:
                assert b'"serverInfo"' in body
            return
        assert "no-store" in res.headers["Cache-Control"]
        if res.status != 200:
            return
        if "Set-Cookie" in res.headers:
            cookie = res.headers["Set-Cookie"]
            assert all(x in cookie for x in ("Secure", "HttpOnly", "SameSite=Strict", "Path=/admin"))
            headers["Cookie"] = cookie.split(";")[0]
        return json.loads(body)
    finally:
        con.close()


def initialize(key, status=200):
    request({"jsonrpc": "2.0", "method": "initialize", "id": 1,
             "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                        "clientInfo": {"name": "panel-test", "version": "1"}}},
            status, "/mcp", Authorization="Bearer " + key, Accept="application/json, text/event-stream")


request(status=401)
request(dict(op="login", key=sys.stdin.read().strip()))
state = request()
assert any(u["admin"] and u["handle"] == state["me"] and
           any(a["owner"] == u["id"] for a in state["agents"]) for u in state["users"])
headers["X-Crew-CSRF"] = state["csrf"]
user = dict(op="user", handle="panel-test", name="Тест")
uid = request(user)["id"]
request(user, 409)
names = ["panel-one", "panel-two"]
for name in names:
    request(dict(op="agent", owner=uid, name=name))
state = request()
assert sorted(a["name"] for a in state["agents"] if a["owner"] == uid) == names
issue = dict(op="issue", agent=names[0], label="primary")
first = request(issue)["key"]
second = request({**issue, "label": "secondary"})["key"]
initialize(first)
initialize(second)
state = request()
assert first not in json.dumps(state)
kid = next(k["id"] for k in state["keys"] if k["label"] == "primary" and k["agent"] == names[0])
request(dict(op="revoke", id=kid))
initialize(first, 401)
initialize(second)
request(dict(op="disable", agent=names[0]))
request(dict(op="logout"))
request(status=401)
print("Panel OK: ownership, multiple agents, key issuance, MCP, independent revocation, disable, logout")
