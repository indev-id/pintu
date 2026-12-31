#!/usr/bin/env python3
"""People: messages with their own Slack, mail server and webhook, approval codes, rules, teams, workspaces and lost sign-ins. Needs no Docker."""
import base64, csv, email, email.policy, hashlib, hmac, http.server, io, json, re, socket, socketserver, subprocess, threading, time, traceback, urllib.parse
from lib import *

URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW = "a long enough password"
DATA = TMP / "data"
slack, mails, hooks, pages, lines, answers = [], [], [], [], [], {}
designs = []  # of every mail: to whom, from whom, whether it brings exactly the pictures it shows, and which
MEMBERS = {}
STRANGER = set()


class Fake(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        """The line that pintu opens to Slack: a very small WebSocket."""
        key = base64.b64encode(hashlib.sha1((self.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101); self.send_header("upgrade", "websocket"); self.send_header("connection", "Upgrade"); self.send_header("sec-websocket-accept", key); self.end_headers()
        self.close_connection = True
        self.say({"type": "hello"})
        lines.append(self)
        while (h := self.rfile.read(2)) and h[0] & 15 == 1:
            n = h[1] & 127
            n = int.from_bytes(self.rfile.read(2), "big") if n == 126 else n
            mask, raw = self.rfile.read(4), self.rfile.read(n)
            m = json.loads(bytes(b ^ mask[i % 4] for i, b in enumerate(raw)))
            answers[m["envelope_id"]] = m["payload"]
        lines.remove(self)

    def say(self, m):
        raw = json.dumps(m).encode()
        self.wfile.write(bytes([0x81]) + (bytes([len(raw)]) if len(raw) < 126 else b"\x7e" + len(raw).to_bytes(2, "big")) + raw); self.wfile.flush()

    def do_POST(self):
        body = self.rfile.read(int(self.headers["content-length"] or 0)).decode()
        out = {"ok": True}
        if self.path == "/hook":
            hooks.append((dict(self.headers), body))
        else:
            f = {k: v[0] for k, v in urllib.parse.parse_qs(body).items()}
            if self.path == "/apps.connections.open":
                out = {"ok": True, "url": f"ws://127.0.0.1:{self.server.server_address[1]}/line?ticket=t1cket"} if self.headers["authorization"] == "Bearer xapp-test" else {"ok": False, "error": "invalid_auth"}
            elif self.headers["authorization"] != "Bearer xoxb-test":
                out = {"ok": False, "error": "invalid_auth"}
            elif self.path == "/users.lookupByEmail":
                out = {"ok": True, "user": {"id": MEMBERS[f["email"]]}} if f["email"] in MEMBERS else {"ok": False, "error": "users_not_found"}
            elif self.path == "/users.info":
                mail = next((m for m, i in MEMBERS.items() if i == f["user"]), "x@example.com")
                out = {"ok": True, "user": {"is_stranger": f["user"] in STRANGER, "profile": {"email": mail}}}
            else:
                slack.append(f)
        raw = json.dumps(out).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(raw))); self.send_header("connection", "close"); self.end_headers(); self.wfile.write(raw)

    def log_message(self, *a):
        pass


class Smtp(socketserver.StreamRequestHandler):
    def handle(self):
        say = lambda s: self.wfile.write(s.encode() + b"\r\n")
        say("220 test"); to = ""
        for line in self.rfile:
            c = line.decode(errors="replace").strip(); up = c.upper()
            if up.startswith("EHLO"):
                say("250 test")
            elif up.startswith("RCPT"):
                to = re.search(r"<(.*)>", c)[1]; say("250 ok")
            elif up == "DATA":
                say("354 go"); data = b""
                for l in self.rfile:
                    if l == b".\r\n":
                        break
                    data += l
                m = email.message_from_bytes(data, policy=email.policy.default)
                mails.append((to, m["subject"], m.get_body(("plain",)).get_content()))
                inside = {str(p["content-id"]).strip("<>"): p.get_content() for p in m.walk() if p.get_content_type() == "image/png"}
                shown = set(re.findall(r'src="cid:([^"]+)"', m.get_body(("html",)).get_content())) if m.get_body(("html",)) else set()
                designs.append((to, str(m["from"]), shown == set(inside) and all(b.startswith(b"\x89PNG") for b in inside.values()), sorted(shown)))
                pages.extend(p.get_content() for p in [m.get_body(("html",))] if p); say("250 ok")
            elif up == "QUIT":
                return say("221 bye")
            else:
                say("250 ok")


def listen(kind, handler):
    s = kind(("127.0.0.1", 0), handler)
    s.daemon_threads = True
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s.server_address[1]


def dm(who, since=0):
    return [m["text"] for m in slack[since:] if m.get("channel") == MEMBERS[f"{who}@example.com"]]


def code_for(who, req):
    return wait(lambda: next((re.search(r"Code: \*([\d ]+)\*", t)[1].replace(" ", "") for t in reversed(dm(who)) if "Code:" in t and f"/requests/{req}|" in t), None), 8)


try:
    fake, smtp = listen(http.server.ThreadingHTTPServer, Fake), listen(socketserver.ThreadingTCPServer, Smtp)
    spawn([BIN, "server", "--data", DATA, "--listen", f"127.0.0.1:{PORT}"], "server", env={"PINTU_SLACK_API": f"http://127.0.0.1:{fake}"})
    assert wait(lambda: urllib.request.urlopen(URL + "/health").status == 200)
    admin = lambda *a: subprocess.run([BIN, "server", "--data", str(DATA), "--listen", f"127.0.0.1:{PORT}", *a], capture_output=True, text=True)
    anna = Http(URL)
    anna.post("/auth/setup", {"code": admin("setup-link").stdout.strip().split("#")[1], "email": "anna@example.com", "name": "Anna", "password": PW, "url": URL})
    anna.enroll()
    who = {"anna": anna}
    for i, n in enumerate(["anna", "budi", "cici", "dewi", "eko"]):
        MEMBERS[f"{n}@example.com"] = f"U{i}"

    print("Settings and messages")
    good = {"slack_token": "xoxb-test", "slack_channel": "#access", "slack_signing": "sign", "smtp_host": "127.0.0.1", "smtp_port": smtp, "smtp_security": "none", "smtp_from": "pintu@example.com", "webhook_url": f"http://127.0.0.1:{fake}/hook", "webhook_secret": "hooked"}
    s, now = anna.get("/settings")
    s, r = anna.put("/settings", {**now, **good})
    ok("settings are saved", s == 200, r)
    s, r = anna.get("/settings")
    ok("secrets are never shown again", all(r[k] == "••••••••" for k in ("slack_token", "slack_signing", "webhook_secret")) and "xoxb-test" not in json.dumps(r), r)
    s, r2 = anna.put("/settings", {**r, "site_name": "Example"})
    ok("saving the dots keeps the secret", s == 200 and all(x["error"] is None for x in anna.post("/settings/test")[1]), anna.post("/settings/test")[1])
    ok("a test reaches Slack, email and the webhook", len(mails) >= 1 and len(hooks) >= 1 and len(slack) >= 2)
    raw = (DATA / "pintu.db").read_bytes() + (DATA / "pintu.db-wal").read_bytes()
    ok("nothing in the database can be read without the key", not any(x in raw for x in (b"xoxb-test", b"hooked", b"anna@example.com", b"Anna", b"CREATE TABLE", b"SQLite format")))

    links = {}
    for n in ("budi", "cici", "dewi", "eko"):
        s, r = anna.post("/invites", {"emails": [f"{n}@example.com"], "role": "member"})
        r = r["invited"][0]
        ok(f"{n} gets an invitation by email", r["sent"] and wait(lambda: any(t == f"{n}@example.com" and r["link"] in b for t, _, b in mails), 5), r)
        h = who[n] = Http(URL)
        assert h.post("/auth/join", {"token": r["link"].split("#")[1], "name": n.title(), "password": PW})[0] == 200
        h.enroll()
    budi, cici, dewi, eko = (who[n] for n in ("budi", "cici", "dewi", "eko"))
    ids = {u["name"].lower(): u["id"] for u in anna.get("/users")[1]}
    n0 = len(mails)
    s, r = anna.post("/invites", {"emails": ["Gita@example.com", " hana@example.com", "budi@example.com", "gita@example.com"], "role": "member"})
    ok("many people are invited at once, each with a link of their own", s == 200 and [x["email"] for x in r["invited"]] == ["gita@example.com", "hana@example.com"] and len({x["link"] for x in r["invited"]}) == 2 and all(x["sent"] for x in r["invited"]), r)
    ok("each gets only their own", wait(lambda: len(mails) >= n0 + 2, 5) and all(any(t == x["email"] and x["link"] in b for t, _, b in mails[n0:]) for x in r["invited"]) and not any(t != x["email"] and x["link"] in b for t, _, b in mails[n0:] for x in r["invited"]))
    ok("who is already here is named, not invited", r["here"] == ["budi@example.com"] and anna.post("/invites", {"emails": ["budi@example.com"], "role": "member"})[0] == 409, r)
    s, r = anna.post("/invites", {"emails": ["ina@example.com", "not an address"], "role": "member"})
    ok("one wrong address stops all, and says which", s == 400 and "not an address" in r["error"] and not any(i["email"] == "ina@example.com" for i in anna.get("/invites")[1]), r)
    ok("only admins invite", budi.post("/invites", {"emails": ["x@example.com"], "role": "admin"})[0] == 403 and anna.post("/invites", {"emails": [], "role": "member"})[0] == 400)

    # Something to ask for.
    log = TMP / "app.log"; log.write_text("one\ntwo\n")
    agent = [BIN, "agent", "--config", str(TMP / "agent.toml"), "--state", str(TMP / "agent")]
    subprocess.run([*agent, "join", URL, "--name", "a1"], input=anna.post("/agents/token")[1]["token"], text=True, check=True, capture_output=True)
    for x in (["--kind", "logs", "--name", "app-log", "--files", str(log)], ["--kind", "tcp", "--name", "web", "--address", f"127.0.0.1:{fake}"]):
        subprocess.run([*agent, "add", *x], check=True, capture_output=True)
    spawn([*agent, "run"], "agent")
    res = wait(lambda: (lambda l: {x["name"]: x for x in l} if len(l) == 2 and all(x["online"] for x in l) else None)(anna.get("/resources")[1]))

    def rule(name, steps, **more):
        s, r = anna.post("/rules", {"name": name, "steps": steps, "max_minutes": 480, "permanent": False, "otp_use": True, "otp_approve": True, "codes": True, "is_default": False, **more})
        assert s == 200, r
        return next(x["id"] for x in anna.get("/rules")[1] if x["name"] == name)

    def use(resource, rid, teams=()):
        s, r = anna.put(f"/resources/{res[resource]['id']}", {"rules": {"*": rid}, "teams": list(teams)})
        assert s == 200, r

    def ask(h, resource="app-log", **more):
        s, r = h.post("/requests", {"resource": res[resource]["id"], "level": res[resource]["levels"][0]["name"], "minutes": 60, "reason": "because", **more})
        assert s == 200, r
        return r["id"]

    one = lambda n: {"kind": "user", "id": ids[n]}

    print("\nCodes")
    use("app-log", rule("Cici or Dewi", [{"mode": "any", "who": [one("cici"), one("dewi")]}]))
    s, r = budi.get(f"/resources/{res['app-log']['id']}/deciders")
    ok("before asking, they see who decides", s == 200 and [(x["mode"], sorted(p["email"] for w in x["who"] for p in w["people"])) for x in r["read"]["steps"]] == [("any", ["cici@example.com", "dewi@example.com"])] and r["read"]["possible"], r)
    r = cici.get(f"/resources/{res['app-log']['id']}/deciders")[1]["read"]
    ok("they don't count themselves", [p["name"] for w in r["steps"][0]["who"] for p in w["people"]] == ["Dewi"] and r["possible"], r)
    use("app-log", rule("Cici and Dewi", [{"mode": "all", "who": [one("cici"), one("dewi")]}]))
    ok("and learn when nobody could approve it for them", not cici.get(f"/resources/{res['app-log']['id']}/deciders")[1]["read"]["possible"] and budi.get(f"/resources/{res['app-log']['id']}/deciders")[1]["read"]["possible"])
    use("app-log", next(x["id"] for x in anna.get("/rules")[1] if x["name"] == "Cici or Dewi"))
    s, r = budi.post("/requests", {"resource": res["app-log"]["id"], "level": "read", "minutes": 60})
    ok("a reason is not needed", s == 200 and budi.get(f"/requests/{r['id']}")[1]["reason"] == "" and wait(lambda: any("Reason: none given" in t for t in dm("cici", 0)), 5), r)
    budi.post(f"/requests/{r['id']}/cancel")
    n0 = len(slack); m0 = len(mails); h0 = len(hooks)
    q = ask(budi, reason="look at <https://evil.example|this> *now*")
    cc, dc = code_for("cici", q), code_for("dewi", q)
    ok("every approver gets a code of their own, in Slack", cc and dc and cc != dc and re.fullmatch(r"\d{8}", cc), (cc, dc))
    ok("and by email", wait(lambda: any(t == "cici@example.com" and cc in b.replace(" ", "") for t, _, b in mails[m0:]), 5), mails[m0:])
    text = next(b for t, _, b in mails[m0:] if t == "cici@example.com" and cc in b.replace(" ", ""))  # one about an earlier request may come in late
    ok("the mail alone is enough to decide: who, what, how long, why", all(x in text for x in ("Budi (budi@example.com)", "read on app-log, for 1 hour", "look at", f"Request {q}")), text)
    ok("the code comes before the link, and nothing depends on that", text.index("Code:") < text.index("http://127") and "If you can reach pintu from here" in text, text)
    ok("the subject doesn't show the code on a locked phone", not any(cc[:4] in s for _, s, _ in mails[m0:]))
    page = next(p for p in pages if f"{cc[:4]} {cc[4:]}" in p)
    ok("the mail shows who asks for what, with a logo, and brings its pictures along", any(t == "cici@example.com" and good and {"pintu@pintu", "logs@pintu"} == set(shown) for t, _, good, shown in designs), designs)
    ok("a reason can't put a link or a picture into the mail", "&lt;https://evil" in page and "<https://evil" not in page, page)
    time.sleep(0.5)
    others = [m for m in slack[n0:] if m["channel"] not in ("U2", "U3")]
    ok("nobody else sees a code: not the channel, the webhook or the one who asks", not any("Code:" in m["text"] or cc in m["text"].replace(" ", "") for m in others) and not any(cc in b or dc in b for _, b in hooks) and any(m["channel"] == "#access" for m in others), others)
    ok("a reason can't fake a link in Slack", "<https://evil" not in "".join(m["text"] for m in slack[n0:]))
    s, r = budi.get(f"/requests/{q}")
    ok("the page of the request doesn't give the code away", cc not in json.dumps(r) and r["code"] is True, r)
    ok("a wrong code does nothing", budi.post(f"/requests/{q}/code", {"code": "00000000"})[0] == 400)
    ok("someone else can't use the code", eko.post(f"/requests/{q}/code", {"code": cc})[0] in (403, 404))
    n1 = len(slack)
    s, r = budi.post(f"/requests/{q}/code", {"code": f"{cc[:4]} {cc[4:]}"})
    ok("the code counts as the yes of its approver", s == 200 and r["approved"] and budi.get(f"/requests/{q}")[1]["decisions"][0]["user"]["name"] == "Cici", r)
    ok("the message names the command that works for a log, by Slack and by email", wait(lambda: any("`pintu logs app-log -f`" in t for t in dm("budi", n1)) and any(t == "budi@example.com" and "Connect with: pintu logs app-log -f" in b for t, _, b in mails[m0:]), 5), (dm("budi", n1), mails[-2:]))
    ok("who hears that their code was used", wait(lambda: any("code" in t.lower() for t in dm("cici", n1)), 5), dm("cici", n1))
    at, sig, body = (lambda h: ({k.lower(): v for k, v in h[0].items()}["x-pintu-time"], {k.lower(): v for k, v in h[0].items()}["x-pintu-signature"], h[1]))(hooks[-1])
    ok("the webhook is signed", len(hooks) > h0 and sig == hmac.new(b"hooked", f"{at}.{body}".encode(), hashlib.sha256).hexdigest())
    q = ask(cici)
    codes = [budi.post(f"/requests/{q}/code", {"code": "1" * 8})[0]] + [cici.post(f"/requests/{q}/code", {"code": f"{i:08d}"})[0] for i in range(6)]
    late = cici.post(f"/requests/{q}/code", {"code": code_for("dewi", q)})
    ok("after five wrong codes not even the right one works", codes[-1] in (400, 403, 429) and late[0] != 200, (codes, late))
    ok("but the approver still can", dewi.post(f"/requests/{q}/approve", {})[1].get("status") == "approved")
    use("app-log", rule("No codes", [{"mode": "any", "who": [one("cici")]}], codes=False))
    n1 = len(slack); q = ask(budi)
    ok("a rule can do without codes", wait(lambda: dm("cici", n1), 5) and "Code:" not in "".join(dm("cici", n1)) and budi.post(f"/requests/{q}/code", {"code": "12345678"})[0] in (400, 403), dm("cici", n1))

    print("\nRules and decisions")
    ok("only approvers can decide", eko.post(f"/requests/{q}/approve", {})[0] in (403, 404) and budi.post(f"/requests/{q}/approve", {})[0] == 403)
    n1 = len(slack)
    s, r = cici.post(f"/requests/{q}/deny", {"note": "not today"})
    ok("one no ends it, and the reason arrives", s == 200 and budi.get(f"/requests/{q}")[1]["status"] == "denied" and wait(lambda: any("not today" in t for t in dm("budi", n1)), 5), r)
    ok("nobody can approve it afterwards", cici.post(f"/requests/{q}/approve", {})[0] >= 400 and not budi.get("/grants")[1][1:])
    q = ask(budi)
    ok("the one who asked can take it back, nobody else", cici.post(f"/requests/{q}/cancel")[0] in (403, 404) and budi.post(f"/requests/{q}/cancel")[0] == 200 and budi.get(f"/requests/{q}")[1]["status"] == "cancelled")
    use("web", rule("Cici and Dewi, then an admin", [{"mode": "all", "who": [one("cici"), one("dewi")]}, {"mode": "any", "who": [{"kind": "admins", "id": 0}]}]))
    q = ask(eko, "web")
    ok("the second level waits for the first", anna.post(f"/requests/{q}/approve", {})[0] >= 400 and not any(x["id"] == q for x in anna.get("/requests?scope=todo")[1]))
    s, r = cici.post(f"/requests/{q}/approve", {})
    ok("with \"and\" one yes is not enough", s == 200 and r["status"] == "pending" and r["waiting_for"] == ["Dewi"], r)
    ok("nobody counts twice", cici.post(f"/requests/{q}/approve", {})[0] >= 400)
    n1 = len(slack)
    s, r = eko.post(f"/requests/{q}/code", {"code": code_for("dewi", q)})
    ok("a code and a click can be mixed", s == 200 and not r["approved"] and eko.get(f"/requests/{q}")[1]["waiting_for"] == ["an admin"], (r, eko.get(f"/requests/{q}")[1]["waiting_for"]))
    ok("then the next level is asked", wait(lambda: any("Code:" in t for t in dm("anna", n1)), 5))
    ok("and the last yes gives access", anna.post(f"/requests/{q}/approve", {})[1]["status"] == "approved" and wait(lambda: any(g["resource"]["name"] == "web" for g in eko.get("/grants")[1]), 3))
    s, r = cici.post("/requests", {"resource": res["web"]["id"], "level": "connect", "minutes": 60, "reason": "x"})
    ok("pintu says so when nobody could approve", s == 400 and "Nobody can approve" in r["error"], r)

    print("\nTeams")
    s, r = anna.post("/teams", {"name": "Backend", "members": [ids["budi"]]})
    team = anna.get("/teams")[1][0]["id"]
    use("web", lead := rule("Backend lead", [{"mode": "any", "who": [{"kind": "team", "id": team}]}]), [team])
    names = lambda h: {x["name"] for x in h.get("/resources")[1]}
    ok("only the team sees it", "web" in names(budi) and "web" not in names(cici))
    s, r = cici.post("/requests", {"resource": res["web"]["id"], "level": "connect", "minutes": 60, "reason": "x"})
    ok("and only the team can ask", s >= 400 and not any(x["resource"]["name"] == "web" for x in cici.get("/requests?scope=mine")[1]), (s, r))
    ok("the refusal doesn't say that it exists", (s, r) == cici.post("/requests", {"resource": 9999, "level": "connect", "minutes": 60, "reason": "x"}), (s, r))
    s, r = anna.delete(f"/teams/{team}")
    ok("a team that a rule needs can't be removed by accident", s == 409 and "still needs" in r["error"], (s, r))

    print("\nWorkspaces")
    ok("members can't make one", budi.post("/workspaces", {"name": "Mine"})[0] == 403)
    s, r = anna.post("/workspaces", {"name": "Shop", "note": "Checkout and payments"})
    shop = r["id"]
    ok("an admin can, once with each name", s == 200 and anna.post("/workspaces", {"name": "shop"})[0] == 409, r)
    log_id, web_id = res["app-log"]["id"], res["web"]["id"]
    ok("a level must exist", anna.put(f"/workspaces/{shop}/resources", {"resources": [{"id": log_id, "level": "write", "minutes": 60}]})[0] == 400)
    s, r = anna.put(f"/workspaces/{shop}/resources", {"resources": [{"id": log_id, "level": "read", "minutes": 120}, {"id": web_id}]})
    ok("what is in a workspace is only for the people in it", s == 200 and "app-log" not in names(eko) and eko.post("/requests", {"resource": log_id, "level": "read", "minutes": 60, "reason": "x"})[0] == 400 and eko.get(f"/resources/{log_id}/deciders")[0] == 404, names(eko))
    ok("whoever already has access keeps seeing it, but can't ask for more", "app-log" in names(cici) and not next(x for x in cici.get("/resources")[1] if x["name"] == "app-log")["ask"] and cici.post("/requests", {"resource": log_id, "level": "read", "minutes": 60, "reason": "x"})[0] == 400)
    ok("others don't hear of the workspace", cici.get("/workspaces")[1] == [] and cici.get(f"/workspaces/{shop}")[0] == 404)
    n1 = len(slack)
    s, r = anna.post(f"/workspaces/{shop}/members", {"users": [ids["eko"], ids["anna"]]})
    mine = lambda h: [g for g in h.get("/grants")[1] if g["status"] == "active" and g["workspace"] == "Shop"]
    g = mine(eko)
    ok("someone who is added gets the starter access right away", s == 200 and len(g) == 1 and g[0]["level"] == "read" and g[0]["otp"] and g[0]["given_by"] == "Anna" and 119 < (g[0]["expires_at"] - g[0]["created_at"]) / 60000 < 121, g)
    ok("and sees the rest, to ask for it", {"app-log", "web"} <= names(eko) and [p["name"] for x in eko.get("/resources")[1] if x["name"] == "web" for p in x["workspaces"]] == ["Shop"])
    ok("and hears about it", wait(lambda: any("workspace Shop" in t and "read on app-log" in t and "web" in t for t in dm("eko", n1)), 5), dm("eko", n1))
    ok("but an admin gives nothing to themselves", mine(anna) == [])
    anna.post(f"/workspaces/{shop}/members", {"users": [ids["eko"], ids["budi"]]})
    ok("adding someone twice gives nothing twice", len(mine(eko)) == 1)
    p = budi.get(f"/workspaces/{shop}")[1]
    ok("colleagues see names, not addresses or progress", {m["name"] for m in p["members"]} == {"Anna", "Budi", "Eko"} and not any("email" in m or "progress" in m for m in p["members"] if not m["me"]) and p["invites"] == [], p["members"])
    ok("members change nothing", budi.post(f"/workspaces/{shop}/members", {"users": [ids["cici"]]})[0] == 403 and budi.delete(f"/workspaces/{shop}/members/{ids['eko']}")[0] == 403 and budi.put(f"/workspaces/{shop}/resources", {"resources": []})[0] == 403 and budi.delete(f"/workspaces/{shop}")[0] == 403)

    def join(by, n, workspace):
        MEMBERS[f"{n}@example.com"] = f"U{len(MEMBERS)}"
        s, r = by.post("/invites", {"emails": [f"{n}@example.com"], "role": "member", "workspace": workspace})
        assert s == 200, r
        return r["invited"][0]["link"].split("#")[1]

    def accept(token, n):
        h = who[n] = Http(URL)
        s, r = h.post("/auth/join", {"token": token, "name": n.title(), "password": PW})
        assert s == 200, r
        h.enroll()
        return h
    token = join(anna, "fajar", shop)
    ok("an invitation can be for a workspace", Http(URL).post("/auth/join/look", {"token": token})[1]["workspace"] == "Shop" and [i["email"] for i in anna.get(f"/workspaces/{shop}")[1]["invites"]] == ["fajar@example.com"] and any("workspace Shop" in b for t, _, b in mails if t == "fajar@example.com"))
    fajar = accept(token, "fajar")
    ok("then the first day starts with access", len(mine(fajar)) == 1 and "app-log" in names(fajar) and fajar.get("/progress")[1] == {"two_factor": True, "computer": False, "used": False}, mine(fajar))
    anna.put(f"/users/{ids['dewi']}", {"role": "admin"})
    token = join(dewi, "gita", shop)
    anna.put(f"/users/{ids['dewi']}", {"role": "member"})
    ok("a link stops working when the one who made it is no admin anymore", Http(URL).post("/auth/join", {"token": token, "name": "Gita", "password": PW})[0] == 400 and Http(URL).post("/auth/join/look", {"token": token})[0] == 400 and not any(i["email"] == "gita@example.com" for i in anna.get("/invites")[1]))
    gita = accept(join(anna, "gita", None), "gita")
    q = ask(eko, "web")
    ok("requests can be narrowed to a workspace", {x["resource"]["name"] for x in anna.get(f"/requests/history?workspace={shop}")[1]["list"]} == {"app-log", "web"} and anna.get("/requests/history?workspace=999")[1]["list"] == [])
    s, r = anna.post("/grants", {"user_id": ids["eko"], "resource": web_id, "level": "connect", "minutes": 60})
    s, r = anna.delete(f"/workspaces/{shop}/members/{ids['eko']}")
    left = [g["resource"]["name"] for g in eko.get("/grants")[1] if g["status"] == "active" and g["resource"]["name"] == "app-log"]
    ok("someone who leaves loses what came with it", s == 200 and mine(eko) == [] and not left and "app-log" not in names(eko), (r, left, names(eko)))
    ok("but keeps what an admin gave them by hand", "web" in names(eko))
    ok("a request that still waited ends too", eko.get(f"/requests/{q}")[1]["status"] == "cancelled")
    ok("other access stays unless you say so", any(g["resource"]["name"] == "web" and g["status"] == "active" for g in eko.get("/grants")[1]))
    anna.post(f"/workspaces/{shop}/members", {"users": [ids["eko"]]}); anna.delete(f"/workspaces/{shop}/members/{ids['eko']}?all=true")
    ok("and goes when you do", not any(g["status"] == "active" and g["resource"]["name"] in ("web", "app-log") for g in eko.get("/grants")[1]))
    s, r = anna.put(f"/workspaces/{shop}/resources", {"resources": [{"id": web_id}]})
    ok("so does what is taken out of the workspace", s == 200 and mine(fajar) == [])
    ok("removing the workspace opens it up again", anna.delete(f"/workspaces/{shop}")[0] == 200 and "app-log" in names(cici) and "web" not in names(cici) and anna.get("/workspaces")[1] == [])

    print("\nWho looks after a workspace")
    ids.update({u["name"].lower(): u["id"] for u in anna.get("/users")[1]})
    s, r = anna.post("/workspaces", {"name": "Lab", "note": "", "stage": "nonsense"})
    ok("what a workspace is for is one of a few words", s == 400, r)
    lab = anna.post("/workspaces", {"name": "Lab", "note": "To try things", "stage": "dev"})[1]["id"]
    other = anna.post("/workspaces", {"name": "Office", "note": "", "stage": "prod"})[1]["id"]
    anna.put(f"/workspaces/{lab}/resources", {"resources": [{"id": log_id, "level": "read", "minutes": 60}, {"id": web_id}]})
    anna.post(f"/workspaces/{lab}/members", {"users": [ids["cici"], ids["eko"]]}); anna.post(f"/workspaces/{other}/members", {"users": [ids["dewi"]]})
    spaces = lambda h: {(w["name"], w["stage"], w["manage"]) for w in h.get("/me")[1]["spaces"]}
    ok("people can switch between the workspaces that they are in", spaces(cici) == {("Lab", "dev", False)} and spaces(dewi) == {("Office", "prod", False)} and spaces(budi) == set() and len(spaces(anna)) == 2, spaces(cici))
    ok("nobody makes themselves a manager", cici.put(f"/workspaces/{lab}/members/{ids['cici']}", {"manager": True})[0] == 403 and cici.post(f"/workspaces/{lab}/people", {"emails": ["budi@example.com"]})[0] == 403)
    n1 = len(slack)
    s, r = anna.put(f"/workspaces/{lab}/members/{ids['cici']}", {"manager": True})
    ok("an admin makes someone a manager, who hears about it", s == 200 and spaces(cici) == {("Lab", "dev", True)} and wait(lambda: any("You now manage the workspace Lab" in t for t in dm("cici", n1)), 5), dm("cici", n1))
    p = cici.get(f"/workspaces/{lab}")[1]
    ok("who then sees how far the others are", p["manage"] and all("email" in m and "progress" in m for m in p["members"]), p["members"])
    n1, m1 = len(slack), len(mails)
    s, r = cici.post(f"/workspaces/{lab}/people", {"emails": ["budi@example.com", "ivan@example.com"]})
    ok("a manager brings people in", s == 200 and [x["name"] for x in r["added"]] == ["Budi"] and spaces(budi) == {("Lab", "dev", False)}, r)
    ok("and invites those who are new, without seeing the link", r["invited"] == [{"email": "ivan@example.com", "sent": True}] and "/join#" not in json.dumps([r, cici.get(f"/workspaces/{lab}")[1]]) and any(t == "ivan@example.com" for t, _, _ in mails[m1:]), r)
    ok("the admins hear about that", wait(lambda: any("ivan@example.com" in t for t in dm("anna", n1)), 5), dm("anna", n1))
    i = next(x for x in cici.get(f"/workspaces/{lab}")[1]["invites"])
    ok("only as a member, and only for there", i["role"] == "member" and cici.post("/invites", {"emails": ["x@example.com"], "role": "admin", "workspace": None})[0] == 403 and cici.get("/invites")[0] == 403)
    ok("an invitation can be taken back", dewi.delete(f"/workspaces/{lab}/invites/{i['id']}")[0] == 404 and cici.delete(f"/workspaces/{lab}/invites/{i['id']}")[0] == 200 and not cici.get(f"/workspaces/{lab}")[1]["invites"])
    anna.put("/settings", {"managers_invite": False})
    s, r = cici.post(f"/workspaces/{lab}/people", {"emails": ["ivan@example.com"]})
    ok("admins can keep inviting to themselves", s == 200 and not r["invited"] and "An admin has to invite them" in r["refused"][0]["why"], r)
    anna.put("/settings", {"managers_invite": True})
    ok("what is in the workspace stays with the admins", {cici.put(f"/workspaces/{lab}/resources", {"resources": []})[0], cici.delete(f"/workspaces/{lab}")[0], cici.put(f"/workspaces/{lab}", {"name": "Mine", "note": "", "stage": ""})[0]} == {403})
    ok("other workspaces stay closed", cici.get(f"/workspaces/{other}")[0] == 404 and cici.post(f"/workspaces/{other}/people", {"emails": ["budi@example.com"]})[0] == 404 and cici.delete(f"/workspaces/{other}/members/{ids['dewi']}")[0] == 404)

    use("web", rule("Whoever runs it", [{"mode": "any", "who": [{"kind": "managers"}]}]))
    q = ask(eko, "web")
    ok("a rule can want the yes of a manager", eko.get(f"/requests/{q}")[1]["status"] == "pending" and cici.get(f"/requests/{q}")[1]["can_approve"] and not budi.get(f"/requests/{q}")[1].get("can_approve") and dewi.post(f"/requests/{q}/approve")[0] in (403, 404), cici.get(f"/requests/{q}"))
    ok("and gets it", cici.post(f"/requests/{q}/approve")[0] == 200 and eko.get(f"/requests/{q}")[1]["status"] == "approved")
    s, r = cici.post("/requests", {"resource": web_id, "level": "connect", "minutes": 60, "reason": "x"})
    ok("but not for themselves: the only manager has to be told that nobody else could", s == 400 and "Nobody can approve" in r["error"], r)
    give = lambda h, n, **more: h.post("/grants", {"user_id": ids[n], "resource": web_id, "level": "connect", "minutes": 60, **more})
    s, r = give(cici, "budi")
    ok("a manager gives access where their own yes is enough", s == 200 and r["request"] is None and any(g["resource"]["name"] == "web" and g["status"] == "active" and g["given_by"] == "Cici" for g in budi.get("/grants")[1]), r)
    ok("for no longer than the rule allows", give(cici, "budi", minutes=500_000)[0] == 400, give(cici, "budi", minutes=500_000))
    ok("not to themselves, and not to people elsewhere", give(cici, "cici")[0] == 403 and give(cici, "dewi")[0] == 403 and give(cici, "gita")[0] == 403)
    ok("others give nothing at all", give(budi, "eko")[0] == 403 and give(eko, "budi")[0] == 403)
    use("web", rule("Runs it, then Dewi", [{"mode": "any", "who": [{"kind": "managers"}]}, {"mode": "any", "who": [one("dewi")]}]))
    n1 = len(slack)
    s, r = give(cici, "eko")
    q = r["request"]
    v = eko.get(f"/requests/{q}")[1]
    ok("where others have to say yes too, it becomes a request", s == 200 and q and v["status"] == "pending" and v["mine"] and dewi.get(f"/requests/{q}")[1]["can_approve"], (r, v))
    ok("and the audit log knows who asked for whom", any(l["who"] == "Cici" and "Eko" in l["text"] for l in anna.get("/audit?about=request")[1]), anna.get("/audit?about=request")[1][:2])
    ok("the last one still decides", dewi.post(f"/requests/{q}/approve")[0] == 200 and eko.get(f"/requests/{q}")[1]["status"] == "approved", eko.get(f"/requests/{q}")[1])

    s, r = cici.delete(f"/workspaces/{lab}/members/{ids['budi']}")
    ok("a manager takes someone out", s == 200 and spaces(budi) == set() and "app-log" not in {g["resource"]["name"] for g in budi.get("/grants")[1] if g["status"] == "active" and g["workspace"] == "Lab"}, r)
    n1 = len(slack)
    cici.put(f"/workspaces/{lab}/members/{ids['eko']}", {"manager": True})
    ok("and makes others managers, which the admins hear", ("Lab", "dev", True) in spaces(eko) and wait(lambda: any("Eko" in t and "manager" in t for t in dm("anna", n1)), 5), dm("anna", n1))
    eko.put(f"/workspaces/{lab}/members/{ids['cici']}", {"manager": False})
    ok("whoever isn't one anymore can do nothing", cici.post(f"/workspaces/{lab}/people", {"emails": ["budi@example.com"]})[0] == 403 and give(cici, "eko")[0] == 403 and spaces(cici) == {("Lab", "dev", False)})
    seen = {l["action"] for l in anna.get(f"/audit?workspace={lab}")[1]}
    ok("all of it is in the audit log", {"workspace.manager", "workspace.unmanager", "workspace.enter", "workspace.leave", "user.invite", "user.uninvite"} <= seen, seen)

    print("\nWhat a manager could try")
    web_ends = lambda h, name: [g for g in h.get("/grants")[1] if g["status"] == "active" and g["resource"]["name"] == name]
    use("web", rule("Someone who runs it", [{"mode": "any", "who": [{"kind": "managers"}]}]))
    MEMBERS["jaka@example.com"] = "U77"
    n1, m1 = len(slack), len(mails)
    s, r = eko.post(f"/workspaces/{lab}/people", {"emails": ["jaka@example.com"]})
    link = wait(lambda: next((x for t, _, b in mails[m1:] if t == "jaka@example.com" for x in re.findall(r"/join#([\w-]+)", b)), None), 5)
    jaka = accept(link, "jaka")
    ids["jaka"] = next(m["id"] for m in eko.get(f"/workspaces/{lab}")[1]["members"] if m["name"] == "Jaka")
    ok("the admins are asked whether someone new is real", wait(lambda: any("Is Jaka a real person?" in t for t in dm("anna", n1)), 5) and next(u for u in anna.get("/users")[1] if u["name"] == "Jaka")["brought_by"] == "Eko" and next(m for m in eko.get(f"/workspaces/{lab}")[1]["members"] if m["name"] == "Jaka")["unconfirmed"], dm("anna", n1))
    s, r = jaka.post("/requests", {"resource": web_id, "level": "connect", "minutes": 60, "reason": "x"})
    ok("until then, nobody says yes to someone that they invited themselves", s == 400 and "has to confirm you first" in r["error"], r)
    s, r = give(eko, "jaka")
    ok("or gives them something", s == 400 and "has to confirm them first" in r["error"] and not web_ends(jaka, "web"), r)
    ok("or makes them a manager", eko.put(f"/workspaces/{lab}/members/{ids['jaka']}", {"manager": True})[0] == 403)
    cici_runs = anna.put(f"/workspaces/{lab}/members/{ids['cici']}", {"manager": True})
    q = ask(jaka, "web")
    ok("another manager can", cici_runs[0] == 200 and cici.get(f"/requests/{q}")[1]["can_approve"] and not eko.get(f"/requests/{q}")[1].get("can_approve") and eko.post(f"/requests/{q}/approve")[0] == 403, eko.post(f"/requests/{q}/approve"))
    ok("only an admin confirms them", eko.post(f"/users/{ids['jaka']}/confirm")[0] == 403 and jaka.post(f"/users/{ids['jaka']}/confirm")[0] == 403 and anna.post(f"/users/{ids['jaka']}/confirm")[0] == 200)
    ok("and then every manager counts", eko.get(f"/requests/{q}")[1]["can_approve"] and eko.post(f"/requests/{q}/approve")[0] == 200 and web_ends(jaka, "web"))
    g = web_ends(jaka, "app-log")
    ok("starter access came with the workspace", len(g) == 1 and g[0]["workspace"] == "Lab", g)
    anna.delete(f"/grants/{g[0]['id']}")
    eko.delete(f"/workspaces/{lab}/members/{ids['jaka']}"); eko.post(f"/workspaces/{lab}/people", {"emails": ["jaka@example.com"]})
    ok("what an admin took away doesn't come back with a manager", ("Lab", "dev", False) in spaces(jaka) and not web_ends(jaka, "app-log"), web_ends(jaka, "app-log"))
    anna.post(f"/workspaces/{lab}/members", {"users": [ids["jaka"]]})
    ok("but with an admin", len(web_ends(jaka, "app-log")) == 1)
    anna.put(f"/workspaces/{other}/resources", {"resources": [{"id": log_id, "level": "read"}]}); anna.post(f"/workspaces/{other}/members", {"users": [ids["jaka"]]})
    seen = [g for g in eko.get(f"/grants?scope=all&workspace={lab}")[1] if g["user"]["name"] == "Jaka"]
    ok("the names of other workspaces stay out of sight", seen and "Office" not in json.dumps(seen) and "Lab" in json.dumps(seen) and "Office" in json.dumps(jaka.get("/grants")[1]), seen)
    eko.delete(f"/workspaces/{lab}/members/{ids['jaka']}?all=true")
    ok("leaving one workspace doesn't end what came with another", [g["workspace"] for g in web_ends(jaka, "app-log")] == ["Office"], web_ends(jaka, "app-log"))
    token = anna.post("/invites", {"emails": ["kiki@example.com"], "role": "member", "workspace": lab})[1]["invited"][0]["link"].split("#")[1]
    s, r = eko.post(f"/workspaces/{lab}/people", {"emails": ["kiki@example.com"]})
    ok("the invitation of an admin stays as it is", "is invited already" in r["refused"][0]["why"] and Http(URL).post("/auth/join/look", {"token": token})[0] == 200, r)
    tries = [eko.post(f"/workspaces/{lab}/people", {"emails": ["lina@example.com"]})[1] for _ in range(4)]
    ok("nobody gets one invitation after the other", all(t["invited"] for t in tries[:3]) and "a lot of invitations" in tries[3]["refused"][0]["why"], tries)
    sofia = accept(join(anna, "sofia", None), "sofia"); ids["sofia"] = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Sofia")
    bare = Http(URL); bare.post("/auth/join", {"token": join(anna, "tono", lab), "name": "Tono", "password": PW}); ids["tono"] = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Tono")
    anna.put(f"/workspaces/{lab}/members/{ids['tono']}", {"manager": True})
    s, r = give(bare, "cici")
    ok("giving needs an authenticator app where a yes needs one", s in (401, 403, 428) and "authenticator app" in json.dumps(r) and not any(g["given_by"] == "Tono" for g in cici.get("/grants")[1]), (s, r))

    print("\nTwo things at once")
    p = anna.get(f"/workspaces/{lab}")[1]
    was = [{k: x[k] for k in ("id", "level", "minutes")} for x in p["resources"]]
    ok("two admins don't undo each other", anna.put(f"/workspaces/{lab}/resources", {"resources": was[:1], "was": was})[0] == 200 and anna.put(f"/workspaces/{lab}/resources", {"resources": was, "was": was})[0] == 409)
    anna.put(f"/users/{ids['sofia']}", {"role": "admin"})
    body = json.dumps({"name": "Mine", "steps": [], "max_minutes": 60, "permanent": True, "otp_use": False, "otp_approve": False, "codes": False, "is_default": True}).encode()
    late = socket.create_connection(("127.0.0.1", PORT), timeout=20)
    late.sendall(f"POST /api/rules HTTP/1.1\r\nhost: 127.0.0.1:{PORT}\r\ncontent-type: application/json\r\nsec-fetch-site: same-origin\r\ncookie: {sofia.cookie}\r\nconnection: close\r\ncontent-length: {len(body)}\r\n\r\n".encode() + body[:5])
    time.sleep(0.5)
    anna.put(f"/users/{ids['sofia']}", {"role": "member"})
    late.sendall(body[5:])
    said = b"".join(iter(lambda: late.recv(4096), b"")).decode()
    ok("whoever is no admin anymore can't finish what they started as one", " 403 " in said.splitlines()[0] and not any(x["name"] == "Mine" for x in anna.get("/rules")[1]), said[:300])
    ok("too much at once is refused", anna.call("POST", "/api/rules", b"x" * 300_000)[0] == 413)
    ok("a very long search is no trouble", anna.get("/requests/history?q=" + "a%25" * 1500)[0] == 200 and anna.get("/audit?q=" + "x" * 5000)[0] == 200, anna.get("/audit?q=" + "x" * 5000))
    for n in ("jaka", "sofia", "tono"):
        anna.delete(f"/users/{ids[n]}")

    print("\nFaces")
    faces = lambda: anna.get("/me")[1]["faces"]
    first = faces()
    keys = re.search(r"FACES: \[&str; \d+\] = \[(.*?)\]", (ROOT / "src/server/faces.rs").read_text(), re.S)[1]
    ok("everyone has one of the 50", len(re.findall(r'"\w[\w-]*"', keys)) == 50 and all(f'"{f}"' in keys for f in first.values()) and str(ids["budi"]) in first, first)
    ok("the same one every time", faces() == first)
    want = next(f for f in re.findall(r'"(\w[\w-]*)"', keys) if f != first[str(ids["budi"])])
    ok("people choose another one", budi.put("/auth/profile", {"name": "Budi", "face": want})[0] == 200 and faces()[str(ids["budi"])] == want, faces())
    ok("but nothing else than a face", budi.put("/auth/profile", {"name": "Budi", "face": "<svg>"})[0] == 400)
    anna.delete(f"/workspaces/{lab}"); anna.delete(f"/workspaces/{other}")
    use("web", lead, [team])

    print("\nAsking from Slack")

    def slash(text, user="U1", secret="sign", at=None):
        b = urllib.parse.urlencode({"text": text, "user_id": user, "command": "/pintu"}).encode()
        t = str(at or int(time.time()))
        return Http(URL).call("POST", "/api/slack/command", b, headers={"content-type": "application/x-www-form-urlencoded", "sec-fetch-site": None, "x-slack-request-timestamp": t, "x-slack-signature": "v0=" + hmac.new(secret.encode(), f"v0:{t}:".encode() + b, hashlib.sha256).hexdigest()})

    use("app-log", next(x["id"] for x in anna.get("/rules")[1] if x["name"] == "Cici or Dewi"))
    ok("a wrong signature is refused", slash("list", secret="other")[0] == 401 and slash("list", at=int(time.time()) - 900)[0] == 401)
    s, r = slash("list")
    ok("/pintu list shows what there is", s == 200 and "app-log" in r["text"], r)
    s, r = slash("request app-log read 1h checkout is slow")
    q = max(x["id"] for x in budi.get("/requests?scope=mine")[1])
    ok("/pintu request asks", budi.get(f"/requests/{q}")[1]["via"] == "slack" and budi.get(f"/requests/{q}")[1]["reason"] == "checkout is slow", r)
    s, r = slash(f"code {q} {code_for('cici', q)}")
    ok("/pintu code enters a code", budi.get(f"/requests/{q}")[1]["status"] == "approved", r)
    STRANGER.add("U1")
    s, r = slash("list")
    ok("guests from another company can't", "app-log" not in r["text"], r)
    ok("neither can someone pintu doesn't know", "app-log" not in slash("list", user="U9")[1]["text"])

    print("\nSlack, when it can't reach pintu")
    STRANGER.clear()

    def typed(text, user="U1"):
        n = f"e{len(answers)}"
        lines[-1].say({"type": "slash_commands", "envelope_id": n, "accepts_response_payload": True, "payload": {"command": "/pintu", "text": text, "user_id": user}})
        return wait(lambda: answers.get(n), 5)

    now = anna.get("/settings")[1]
    anna.put("/settings", {**now, "slack_signing": "", "slack_app_token": "xapp-wrong"})
    ok("a wrong app token shows in the test", any(x["channel"] == "Slack command /pintu" and "invalid_auth" in (x["error"] or "") for x in anna.post("/settings/test")[1]))
    ok("without the signing secret nobody can call in", slash("list", secret="")[0] == 401)
    anna.put("/settings", {**now, "slack_signing": "", "slack_app_token": "xapp-test"})
    ok("pintu calls Slack by itself", wait(lambda: lines, 8))
    ok("the app token is never shown again", anna.get("/settings")[1]["slack_app_token"] == "••••••••")
    r = typed("list")
    ok("/pintu list works over that line", r and "app-log" in r["text"] and r["response_type"] == "ephemeral", r)
    n1 = len(slack)
    r = typed("request app-log read 30m look again")
    q = max(x["id"] for x in budi.get("/requests?scope=mine")[1])
    ok("so does asking", r and f"request {q}" in r["text"], r)
    r = typed(f"code {q} {code_for('dewi', q)}")
    ok("and the code of someone who never opened pintu", r and "Approved" in r["text"] and budi.get(f"/requests/{q}")[1]["status"] == "approved", r)
    ok("a stranger gets nothing there either", "app-log" not in typed("list", user="U9")["text"])
    old = lines[-1]
    old.say({"type": "disconnect", "reason": "refresh_requested"})
    ok("when Slack hangs up, pintu calls again", wait(lambda: lines and lines[-1] is not old, 8) and "app-log" in typed("list")["text"])
    ok("the ticket is in no log", "t1cket" not in (TMP / "server.log").read_text())
    anna.put("/settings", {**now, "slack_app_token": ""})
    ok("without the token pintu hangs up", wait(lambda: not lines, 10))

    print("\nIn a terminal")
    import pty
    HOME = TMP / "home"
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    eko.post("/cli/confirm", {"code": next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))}); login.wait(15)
    pid, tty = pty.fork()
    if pid == 0:
        os.execve(BIN, [BIN, "request", "app-log", "--for", "30m", "--reason", "x"], {**os.environ, "PINTU_HOME": str(HOME)})
    screen = [""]

    def until(what):
        while what not in screen[0]:
            screen[0] += os.read(tty, 4096).decode()
        seen, screen[0] = screen[0], screen[0].split(what, 1)[1]
        return seen

    first = until("Code, or nothing")
    q = max(x["id"] for x in eko.get("/requests?scope=mine")[1])
    ok("pintu request says whom to ask", "Cici or Dewi" in first and "Ask them for it" in first, first)
    os.write(tty, b"11111111\n")
    ok("a wrong code can be typed again", "not right" in until("Code, or nothing"))
    os.write(tty, code_for("cici", q).encode() + b"\n")
    ok("the right one opens the way", "You have access" in until("pintu logs app-log"))
    os.waitpid(pid, 0)
    g = next(g for g in eko.get("/grants")[1] if g["status"] == "active" and g["resource"]["name"] == "app-log")
    ok("an admin takes it away again", anna.post(f"/grants/{g['id']}/revoke")[0] == 200)

    print("\nNo way to send a code")
    anna.put("/settings", {**now, "slack_token": "", "smtp_host": ""})
    q = ask(eko)
    ok("then nobody is asked for one", eko.get(f"/requests/{q}")[1]["code"] is False)
    eko.post(f"/requests/{q}/cancel")
    anna.put("/settings", {**now, "slack_token": "xoxb-test", "smtp_host": "127.0.0.1"})

    print("\nLost phones and passwords")
    h = Http(URL)
    login = lambda h, n, **m: h.post("/auth/login", {"email": f"{n}@example.com", "password": PW, **m})
    ok("a password alone doesn't sign in", login(h, "budi")[1]["code"] == "otp" and h.get("/users")[0] == 401)
    rec = budi.recovery[0]
    ok("a recovery code does, once", login(h, "budi", otp=rec)[0] == 200 and login(Http(URL), "budi", otp=rec)[0] == 403)
    s, r = budi.post("/access", {"grant_id": next(g["id"] for g in budi.get("/grants")[1] if g["status"] == "active")}, otp=budi.recovery[1])
    ok("a recovery code opens no server", s == 403, r)
    n0 = len(mails)
    s, r = anna.post(f"/users/{ids['eko']}/reset")
    ok("a new link goes to its owner, and the admin doesn't see it", s == 200 and r == {"sent": True, "email": "eko@example.com"} and any(t == "eko@example.com" and "/join#" in b and "Anna" in b for t, _, b in mails[n0:]), r)
    reset = next(re.search(r"/join#(\S+)", b)[1] for t, _, b in mails[n0:] if t == "eko@example.com")
    ok("it is listed until it is used", [(i["email"], i["reset"], i["by"]) for i in anna.get("/invites")[1] if i["reset"]] == [("eko@example.com", True, "Anna")])
    ok("the old password still works until it is used, then everything is new", eko.get("/requests?scope=mine")[0] == 200)
    fresh = Http(URL)
    s, r = fresh.post("/auth/join", {"token": reset, "name": "Eko", "password": "another long password"})
    ok("then the old sign-ins are out", s == 200 and eko.get("/requests?scope=mine")[0] == 401 and login(Http(URL), "eko")[0] in (400, 401, 403) and fresh.get("/resources")[1].get("code") == "enroll", r)
    fresh.enroll()
    r = admin("reset-password", "anna@example.com")
    ok("the server's own command line can help the last admin", r.returncode == 0 and "/join#" in r.stdout, r.stderr)
    s, r = anna.put(f"/users/{ids['anna']}", {"role": "member"})
    ok("the last admin can't step down", s == 409 and "only admin" in r["error"], (s, r))
    bad = [login(Http(URL), "dewi", otp=f"{i:06d}")[0] for i in range(12)]
    ok("guessing is slowed down", 429 in bad, bad)

    # Metrics and history: right numbers, and nobody sees more than they should. Eko was signed out above.
    s, m = anna.get("/metrics?days=30&tz=-420")
    r = anna.get("/requests?scope=all")[1]
    kept = [x for x in r if x["status"] != "cancelled"]
    asked = sum(sum(v) for v in m["requests"].values())
    ok("the metrics count every request, except the ones that were taken back", s == 200 and 0 < asked == len(kept) < len(r) and sum(m["requests"]["approved"]) == sum(x["status"] == "approved" for x in r) and sum(m["requests"]["denied"]) == sum(x["status"] == "denied" for x in r), (asked, len(r), m["requests"]))
    ok("all of it today, as the last day", len(m["requests"]["approved"]) == 30 and sum(m["requests"]["approved"][:-1]) == 0 and m["before"]["requests"] == 0, m["requests"])
    ok("who decides, and how fast", any(d["name"].startswith("Cici") and d["yes"] > 0 and d["took"] >= 0 for d in m["deciders"]), m["deciders"])
    ok("an agent that is away is pointed out", all(any(a["what"] == "agent" and a["name"] == x["name"] for a in m["attention"]) for x in anna.get("/agents")[1] if not x["online"]), m["attention"])
    ok("members can't see the metrics", budi.get("/metrics")[0] == 403 and Http(URL).get("/metrics")[0] == 401)
    mine = budi.get("/activity?days=30")[1]
    ok("only what they did themselves", sum(sum(v) for v in mine["requests"].values()) == sum(x["status"] != "cancelled" for x in budi.get("/requests?scope=mine")[1]) and budi.get(f"/activity?user={ids['cici']}")[0] == 404, mine["requests"])
    ok("a resource that isn't there", budi.get("/activity?resource=9999")[0] == 404)
    s, h = anna.get("/requests/history")
    ok("the history has everything, the newest first", s == 200 and [x["id"] for x in h["list"]] == sorted((x["id"] for x in r), reverse=True)[:50], h["more"])
    can = {x["id"] for x in budi.get("/requests?scope=all")[1]}
    b = budi.get("/requests/history")[1]["list"]
    ok("a member's history is as narrow as the list", {x["id"] for x in b} == set(sorted(can, reverse=True)[:50]) and len(b) < len(r), (len(b), len(r)))
    some = anna.get(f"/requests/history?user={ids['budi']}&status=approved")[1]["list"]
    ok("it can be narrowed down", some and all(x["user"]["id"] == ids["budi"] and x["status"] == "approved" for x in some))
    ok("a % in the search is just a %", anna.get("/requests/history?q=%25%25%25")[1]["list"] == [])
    ok("page by page", [x["id"] for x in anna.get(f"/requests/history?before={h['list'][1]['id']}")[1]["list"]][:1] == [h["list"][2]["id"]])
    s, text = anna.get("/requests/history.csv")
    ok("as a file for a spreadsheet", s == 200 and text.startswith("request,asked_at,") and len(list(csv.reader(io.StringIO(text)))) == len(r) + 1, text[:300])
    ok("without the ones that others may not see", len(list(csv.reader(io.StringIO(budi.get("/requests/history.csv")[1])))) == len(can) + 1)
    ok("the audit log is whole", anna.get("/audit/verify")[1]["ok"])
    log = anna.get("/audit?about=workspace")[1]
    ok("the audit log can be narrowed to a subject, a person and a time", log and all(l["action"].startswith("workspace.") for l in log) and all(l["by"] == ids["dewi"] or l["about"]["user"]["id"] == ids["dewi"] for l in anna.get(f"/audit?user={ids['dewi']}")[1]) and anna.get(f"/audit?from={int(time.time() * 1000) + 60000}")[1] == [])
    lines = anna.get(f"/audit?resource={res['app-log']['id']}")[1]
    ok("a line says who it is about, and what", lines and all(l["about"]["resource"]["name"] == "app-log" for l in lines) and any(l["action"] == "request.approve" and l["about"]["user"]["id"] != l["by"] and l["about"]["level"] == "read" and l["about"]["request"] for l in lines), lines[:3])
    ok("also by workspace", all(l["about"]["workspace"]["id"] == shop for l in anna.get(f"/audit?workspace={shop}")[1]) and anna.get(f"/audit?workspace={shop}")[1])
    print("\nWhat one person alone can do")
    anna.put(f"/users/{ids['dewi']}", {"role": "admin"})
    told = lambda name, what, since: wait(lambda: any(what in t for t in dm(name, since)), 5)
    n1 = len(slack)
    s, made = anna.post("/rules", {"name": "Nobody at all", "steps": [], "max_minutes": 60, "permanent": False, "otp_use": True, "otp_approve": True, "codes": True, "is_default": False})
    ok("a new rule is told to the other admins, not to whoever made it", s == 200 and told("dewi", "Nobody at all", n1) and not any("Nobody at all" in t for t in dm("anna", n1)), (s, made))
    n1 = len(slack)
    s, r = anna.put(f"/resources/{web_id}", {"rules": {"*": next(x["id"] for x in anna.get("/rules")[1] if x["name"] == "Nobody at all")}, "teams": []})
    ok("so is a change of who decides about something", s == 200 and told("dewi", "web", n1), (s, r))
    n1, old = len(slack), anna.get("/settings")[1]
    s, r = anna.put("/settings", {"slack_token": "", "smtp_host": ""})
    ok("turning messages off is told the old way first", s == 200 and told("dewi", "settings", n1), (s, r))
    ok("the audit log says what changed, without secrets", any(l["action"] == "settings" and "removed" in l["text"] and "xoxb" not in l["text"] for l in anna.get("/audit?about=settings")[1]))
    s, r = anna.post(f"/users/{ids['eko']}/reset")
    ok("without a way to send it, the admin gets the link", s == 200 and not r["sent"] and "/join#" in r["link"], r)
    ok("and can take it back", anna.delete(f"/invites/{next(i['id'] for i in anna.get('/invites')[1] if i['reset'])}")[0] == 200 and Http(URL).post("/auth/join/look", {"token": r["link"].split("#")[1]})[0] == 400)
    anna.put("/settings", {"slack_token": "xoxb-test", "smtp_host": "127.0.0.1"})

    # Whoever has a stolen sign-in keeps a ticket from before the owner set up the app, to replace it later.
    s, r = anna.post("/invites", {"emails": ["hana@example.com"], "role": "member"})
    hana = Http(URL); hana.post("/auth/join", {"token": r["invited"][0]["link"].split("#")[1], "name": "Hana", "password": PW})
    kept = hana.post("/auth/2fa")[1]
    hana.enroll()
    s, r = hana.post("/auth/2fa/confirm", {"ticket": kept["ticket"], "otp": totp(kept["secret"])})
    ok("an old ticket can't replace an authenticator app", s == 400 and "meantime" in r["error"], (s, r))
    n0 = len(mails)
    bad = [Http(URL).post("/auth/login", {"email": "hana@example.com", "password": PW, "otp": "000000"})[0] for _ in range(3)]
    ok("the owner hears about wrong one-time codes", bad == [403] * 3 and wait(lambda: any(t == "hana@example.com" and "one-time codes" in x for t, x, _ in mails[n0:]), 5), bad)
    ok("and they are in the audit log", sum(l["action"] == "otp.failed" and l["who"] == "Hana" for l in anna.get("/audit?about=otp")[1]) == 3)
    far = lambda i, h, n: h.post("/auth/login", {"email": f"{n}@example.com", "password": "wrong password here"}, headers={"x-forwarded-for": f"203.0.113.{i}"})
    tries = [far(1, Http(URL), "gita")[0] for _ in range(11)]
    ok("guessing from one place doesn't lock the owner out elsewhere", tries[-1] == 429 and far(2, Http(URL), "gita")[0] == 400, tries)

    n2 = len(anna.get("/requests?scope=todo")[1])
    ok("the number on the page is the number of requests that wait", anna.get("/me")[1]["todo"] == n2, (anna.get("/me")[1]["todo"], n2))
    s, r = anna.post("/teams", {"name": "Gate", "members": [ids["cici"]]}); gate = next(t["id"] for t in anna.get("/teams")[1] if t["name"] == "Gate")
    use("web", rule("The gate", [{"mode": "any", "who": [{"kind": "team", "id": gate}]}]))
    q = ask(budi, "web")
    n1 = len(slack)
    anna.put(f"/teams/{gate}", {"name": "Gate", "members": [ids["fajar"]] if "fajar" in ids else [ids["eko"]]})
    ok("when a team changes, the new people are asked", budi.get(f"/requests/{q}")[1]["status"] == "pending" and cici.post(f"/requests/{q}/approve", {})[0] >= 400)
    anna.put(f"/teams/{gate}", {"name": "Gate", "members": []})
    r = budi.get(f"/requests/{q}")[1]
    ok("when nobody is left who could approve, it ends and says so", r["status"] == "cancelled" and told("budi", "nobody is left", n1), r["status"])
    v = anna.get("/audit/verify")[1]
    ok("the check names the last line, to compare it later", v["ok"] and v["lines"] > 50 and len(v["last"]) >= 16, v)
    ok("and knows no codes or secrets", not any(x in json.dumps(anna.get("/audit")[1]) for x in (cc, "xoxb-test", rec, PW)))
    many = [budi.post("/requests", {"resource": 9999, "level": "x", "minutes": 60, "reason": "x"})[0] for _ in range(32)]
    ok("nobody can flood the others with requests", many[0] == 400 and many[-1] == 429, many)
except Exception:
    ok("the test runs through", False, traceback.format_exc())
finally:
    done()
