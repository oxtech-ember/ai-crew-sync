"""Disposable loopback database only. Read a freshly enrolled panel key on stdin."""
from concurrent.futures import ThreadPoolExecutor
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
        if isinstance(status, tuple):
            assert res.status in status, (path, res.status, status)
            return res.status, json.loads(body) if res.status == 200 else None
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
issue = dict(op="issue", agent=names[0])
first = request(issue)["key"]
initialize(first)
request(issue, 409)
state = request()
assert first not in json.dumps(state)
kid = next(k["id"] for k in state["keys"] if k["agent"] == names[0])
replace = dict(op="replace", agent=names[0], id=kid)
request({**replace, "agent": names[1]}, 409)
initialize(first)
with ThreadPoolExecutor(max_workers=2) as pool:
    attempts = list(pool.map(lambda _: request(replace, (200, 409)), range(2)))
assert sorted(code for code, _ in attempts) == [200, 409]
second = next(data["key"] for code, data in attempts if code == 200)
assert second != first
initialize(first, 401)
initialize(second)
request(replace, 409)
initialize(second)
keys = [k for k in request()["keys"] if k["agent"] == names[0]]
assert len(keys) == 1 and keys[0]["id"] != kid
request(dict(op="revoke", id=keys[0]["id"]))
initialize(second, 401)
request(replace, 409)
third = request(issue)["key"]
initialize(third)
request(dict(op="disable", agent=names[0]))
admin_headers = headers.copy()
personal = request(dict(op="access", owner=uid, enable=True))["key"]
foreign = next(k for k in request()["keys"] if k["agent"] not in names)
request(dict(op="login", key=personal))
state = request()
headers["X-Crew-CSRF"] = state["csrf"]
assert state["personal"] and not state["observe"]
assert [u["id"] for u in state["users"]] == [uid]
assert sorted(a["name"] for a in state["agents"]) == names
assert all(k["agent"] in names for k in state["keys"])
request(dict(op="access", owner=uid, enable=True), 403)
request(dict(op="agent", owner=uid, name="extra"), 403)
request(dict(op="issue", agent=foreign["agent"]), 404)
request(dict(op="revoke", id=foreign["id"]), 404)
own = request(dict(op="issue", agent=names[1]))["key"]
initialize(own)
kid = next(k["id"] for k in request()["keys"] if k["agent"] == names[1])
new = request(dict(op="replace", agent=names[1], id=kid))["key"]
initialize(own, 401)
initialize(new)
kid = next(k["id"] for k in request()["keys"] if k["agent"] == names[1])
request(dict(op="revoke", id=kid))
initialize(new, 401)
member_headers, headers = headers, admin_headers
request(dict(op="access", owner=uid, enable=False))
headers = member_headers
request(status=401)
request(dict(op="login", key=personal), 401)
headers = admin_headers
print("Personal panel OK: owner scope, key lifecycle, access removal")
request(dict(op="logout"))
request(status=401)
print("Panel OK: one key, rotation, stale confirmation, MCP, revocation, new issue, logout")
