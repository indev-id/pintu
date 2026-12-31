"""Fills an empty pintu with an example of everything there is to see, the way people would do it themselves: every kind of
resource, rule, role, request and access, and the things that go wrong. guide.json tells the guide where to find it."""
import json, os, socket, subprocess, sys, time
import history, sessions
from lib import wait
from people import PASSWORD, SHARED, URL, Person, code_for, mailed, speak

if (SHARED / "people.json").exists():
    print("The sample data is already there.")
    sys.exit()

DAY = 24 * 60


def say(text):
    print(text, flush=True)


# ---- people

say("People")
link = subprocess.run(["pintu", "server", "--data", "/data", "--url", URL, "setup-link"], capture_output=True, text=True, check=True).stdout.strip()
anna = Person("anna")
anna.do("POST", "/auth/setup", {"code": link.split("#")[1], "email": anna.email, "name": "Anna Wijaya", "password": PASSWORD})
anna.enroll()
anna.do("PUT", "/settings", {"smtp_host": "mail", "smtp_port": 1025, "smtp_security": "none", "smtp_from": "pintu@example.com"})

NAMES = {"budi": "Budi Santoso", "cici": "Cici Lestari", "eko": "Eko Prasetyo", "gita": "Gita Rahma", "indah": "Indah Permata", "joko": "Joko", "dewi": "Dewi Putri", "hadi": "Hadi Wibowo"}
people = {"anna": anna}
for role, keys in (("member", ["budi", "cici", "eko", "gita", "indah", "joko"]), ("auditor", ["dewi"]), ("admin", ["hadi"])):
    for invited in anna.do("POST", "/invites", {"emails": [f"{k}@example.com" for k in keys], "role": role})["invited"]:
        key = invited["email"].split("@")[0]
        p = people[key] = Person(key)
        p.do("POST", "/auth/join", {"token": invited["link"].split("#")[1], "name": NAMES[key], "password": PASSWORD})
        if key != "indah":  # still has to set up an authenticator app
            p.enroll()
budi, cici, eko, gita, indah, joko, dewi, hadi = (people[k] for k in NAMES)
user = {u["email"].split("@")[0]: u["id"] for u in anna.do("GET", "/users")}

joko.do("PUT", "/auth/profile", {"name": "Joko Susilo"})
joko.do("PUT", "/auth/password", {"old": PASSWORD, "new": PASSWORD + " 2"})
anna.do("PUT", f"/users/{user['gita']}", {"role": "auditor"})
anna.do("PUT", f"/users/{user['gita']}", {"role": "member"})
assert gita.call("POST", "/api/auth/login", {"email": gita.email, "password": "not the password"})[0] != 200
assert gita.call("POST", "/api/auth/login", {"email": gita.email, "password": PASSWORD, "otp": "000000"})[0] != 200
gita.do("POST", "/auth/login", {"email": gita.email, "password": PASSWORD, "otp": gita.otp()})

# ---- agents, and what they guard

for agent in ("web-1", "office-1", "staging-1", "test-1"):
    (SHARED / f"token-{agent}").write_text(anna.do("POST", "/agents/token")["token"] + "\n")
say("Waiting for the agents")


def guarded():
    found = anna.do("GET", "/resources")
    return found if len(found) == 25 and all(r["online"] for r in found) and len(anna.do("GET", "/agents")) == 4 else None


found = wait(guarded, 180)
assert found, "The agents didn't come. See: docker compose -f demo/docker-compose.yml logs web-1"
res = {r["name"]: r["id"] for r in found}

def give(by, who, name, level, minutes=None, note=""):
    """Give access, and let everyone else say yes that the rule wants. Tells the number of the access."""
    request = by.give(user[who], res[name], level, minutes, note)
    while request and anna.do("GET", f"/requests/{request}")["status"] == "pending":
        for p in people.values():
            status, r = p.call("GET", f"/api/requests/{request}")
            if p.secret and status == 200 and r["can_approve"]:
                p.approve(request)
                break
        else:
            raise AssertionError(f"Nobody can say yes to request {request}")
    return max(g["id"] for g in anna.do("GET", "/grants?scope=all") if g["user"]["id"] == user[who])


# ---- teams and rules

say("Teams, rules and workspaces")
for name, members in (("Database owners", ["cici", "dewi"]), ("Backend", ["budi", "eko"]), ("Finance", ["gita"]), ("Interns", ["joko"])):
    anna.do("POST", "/teams", {"name": name, "members": [user[m] for m in members]})
team = {t["name"]: t["id"] for t in anna.do("GET", "/teams")}
anna.do("PUT", f"/teams/{team['Interns']}", {"name": "Interns of 2026", "members": []})
anna.do("DELETE", f"/teams/{team['Interns']}")

admins, managers = {"kind": "admins", "id": 0}, {"kind": "managers", "id": 0}


def person(key):
    return {"kind": "user", "id": user[key]}


def a_team(name):
    return {"kind": "team", "id": team[name]}


def one_of(*who):
    return {"mode": "any", "who": list(who)}


def all_of(*who):
    return {"mode": "all", "who": list(who)}


def rule(name, steps, hours, **more):
    body = {"name": name, "steps": steps, "max_minutes": hours * 60, "permanent": False, "otp_use": True, "otp_approve": True, "codes": True, "is_default": False, **more}
    anna.do("POST", "/rules", body)
    return next(r["id"] for r in anna.do("GET", "/rules") if r["name"] == name), body


either, _ = rule("Cici or Anna", [one_of(person("cici"), person("anna"))], 8)
both, _ = rule("Two people together", [all_of(person("cici"), admins)], 8)
levels2, _ = rule("Database owners, then an admin", [one_of(a_team("Database owners")), one_of(admins)], 4)
mixed, _ = rule("Changes to tables", [one_of(a_team("Backend"), person("dewi")), all_of(person("cici"), admins)], 4)
five, _ = rule("Payments, five levels", [
    one_of(a_team("Backend"), person("cici")), one_of(a_team("Finance")), all_of(person("cici"), person("dewi")), one_of(person("hadi")), one_of(admins)], 2)
runs_it, _ = rule("A manager of the workspace", [one_of(managers)], 8)
runs_it2, _ = rule("A manager, then an admin", [one_of(managers), one_of(admins)], 4)
free, _ = rule("Nobody has to approve", [], 1, otp_use=False)
trusted, _ = rule("On call, also without an end", [one_of(a_team("Database owners"))], 7 * 24, permanent=True, otp_use=False, otp_approve=False, codes=False)
old, body = rule("Before the audit", [one_of(admins)], 24)
anna.do("PUT", f"/rules/{old}", {**body, "max_minutes": 60})
anna.do("DELETE", f"/rules/{old}")

for name, rules, teams in (
    ("orders-db", {"read": either, "write": levels2, "schema": mixed}, []),
    ("billing-db", {"read": both, "write": levels2, "schema": five}, ["Finance"]),
    ("shop-db", {"*": trusted}, []),
    ("catalog", {"*": either}, []),
    ("sessions", {"*": both}, []),
    ("cache", {"*": free}, []),
    ("invoices", {"read": either, "write": levels2}, []),
    ("media", {"*": either}, []),
    ("backups", {"*": both}, ["Backend", "Finance"]),
    ("assets", {"*": free}, []),
    ("uploads", {"*": either}, []),
    ("archive", {"*": both}, []),
    ("analytics", {"read": free, "write": either}, []),
    ("photos", {"read": free, "write": either}, []),
    ("shop-logs", {"*": free}, []),
    ("web-1", {"ops": both}, []),
    ("reports-db", {"*": either}, []),
    ("crm-db", {"*": either}, []),
    ("legacy-db", {"*": free}, ["Backend"]),
    ("shop-dev", {"*": runs_it}, []),
    ("shop-prod", {"view": runs_it, "edit": runs_it2}, []),
):
    anna.do("PUT", f"/resources/{res[name]}", {"rules": rules, "teams": [team[t] for t in teams]})

# ---- the past weeks, while Joko still worked here

levels = {r["name"]: [l["name"] for l in r["levels"]] for r in found}
kept = {r["name"]: {k: r[k] for k in ("name", "steps", "max_minutes", "permanent", "otp_use", "otp_approve", "codes")} for r in anna.do("GET", "/rules")}
used = {(r["name"], l["name"]): kept[l["rule"]] for r in anna.do("GET", "/resources") for l in r["levels"]}
history.write("/data", user, res, used, levels, {a_team(n)["id"]: [user[m] for m in ms] for n, ms in (("Database owners", ["cici", "dewi"]), ("Backend", ["budi", "eko"]), ("Finance", ["gita"]))}, [user["anna"], user["hadi"]])
give(anna, "joko", "orders-db", "read", 30 * DAY, "Helps with the move")
anna.do("DELETE", f"/users/{user['joko']}")

# ---- workspaces


def workspace(name, note, stage, things, members, manager=None):
    made = anna.do("POST", "/workspaces", {"name": name, "note": note, "stage": stage})["id"]
    if things:
        anna.do("PUT", f"/workspaces/{made}/resources", {"resources": [{"id": res[r], "level": level, "minutes": minutes} for r, level, minutes in things]})
    if members:
        anna.do("POST", f"/workspaces/{made}/members", {"users": [user[m] for m in members]})
    if manager:
        anna.do("PUT", f"/workspaces/{made}/members/{user[manager]}", {"manager": True})
    return made


webshop = workspace("Webshop", "Orders, the server and its logs", "prod", [("shop-prod", "", None), ("orders-db", "", None), ("web-1", "", None), ("shop-logs", "read", None), ("cache", "read", 7 * DAY)], ["budi", "cici", "eko", "indah", "gita"], "cici")
testing = workspace("Webshop testing", "Try things here before customers see them", "dev", [("shop-dev", "view", None), ("assets", "", None)], ["budi", "eko", "indah"], "eko")
catalog = workspace("Catalog", "Products and prices, and who is signed in", "", [("catalog", "", None), ("sessions", "", None), ("media", "", None)], ["budi", "cici"])
billing = workspace("Billing", "", "prod", [("billing-db", "", None), ("orders-db", "", None)], ["gita", "eko"])
empty = workspace("New shop", "Starts next month", "staging", [], [])
mistake = workspace("Test", "", "test", [], [])
anna.do("PUT", f"/workspaces/{empty}", {"name": "New shop in Bali", "note": "Starts next month", "stage": "staging"})
anna.do("DELETE", f"/workspaces/{webshop}/members/{user['gita']}")
anna.do("DELETE", f"/workspaces/{mistake}")
# What a manager does without an admin
cici.do("POST", f"/workspaces/{webshop}/people", {"emails": ["maya@example.com"]})
eko.do("POST", f"/workspaces/{testing}/people", {"emails": ["cici@example.com"]})
# Two who chose their picture. The others have the one that goes with their address
budi.do("PUT", "/auth/profile", {"name": NAMES["budi"], "face": "capybara"})
anna.do("PUT", "/auth/profile", {"name": "Anna Wijaya", "face": "shiba"})

invites = {i["email"]: i["link"].split("#")[1] for i in anna.do("POST", "/invites", {"emails": ["fajar@example.com", "lukman@example.com"], "role": "member", "workspace": webshop})["invited"]}
anna.do("POST", "/invites", {"emails": ["kartika@example.com"], "role": "auditor"})
anna.do("POST", "/invites", {"emails": ["wrong@example.com"], "role": "member"})
anna.do("DELETE", f"/invites/{next(i['id'] for i in anna.do('GET', '/invites') if i['email'] == 'wrong@example.com')}")
anna.do("POST", f"/users/{user['eko']}/reset")
reset = mailed("eko", r"/join#\w+")[0].split("#")[1]

# ---- requests of today, one for each way they can go

say("Requests")
ask = {}
ask["level1"] = budi.ask("orders-db", "write", 120, "Order 4711 has the wrong amount, I need to correct it. Ticket SHOP-88.")
ask["admin"] = cici.ask("web-1", "deploy", 60, "Restart the shop after the update")
ask["level2"] = eko.ask("orders-db", "write", 60, "Correct the address on order 4709")
cici.approve(ask["level2"])
ask["half"] = budi.ask("sessions", "write", 60, "Someone can't sign out. Ticket SHOP-91.")
cici.approve(ask["half"])
ask["five"] = eko.ask("billing-db", "schema", 60, "Add a column for the tax number, so that invoices are right from January on. Tested on the copy, takes a few seconds, and nobody has to stop working. Ticket PAY-12.")
for p in (budi, gita, cici):
    p.approve(ask["five"])
ask["endless"] = cici.ask("shop-db", "write", None)
ask["late"] = hadi.ask("mailbox", "connect", 60, "Look for the mail of a customer")
ask["own"] = anna.ask("orders-db", "read", 60, "Numbers for the meeting on Monday")
ask["offline"] = budi.ask("reports-db", "read", 60, "Monthly numbers for finance")
ask["code"] = budi.ask("orders-db", "read", 240, "Compare the totals with the bank")
budi.do("POST", f"/requests/{ask['code']}/code", {"code": code_for("cici", ask["code"])})
ask["approved"] = budi.ask("web-1", "deploy", 480, "Renew the certificate")
anna.approve(ask["approved"])
ask["denied"] = budi.ask("sessions", "read", 60, "Just looking around")
anna.deny(ask["denied"], "Please say what you need it for")
ask["denied_silent"] = cici.ask("catalog", "write", 60, "New prices for the sale")
anna.deny(ask["denied_silent"])
ask["cancelled"] = budi.ask("catalog", "write", 60, "Stock of the grinder is off")
budi.do("POST", f"/requests/{ask['cancelled']}/cancel")
ask["expired"] = gita.ask("mailbox", "connect", 30, "Did the bank answer?")
ask["locked"] = gita.ask("orders-db", "write", 60, "Order 4710 was paid twice")
for _ in range(5):
    assert gita.call("POST", f"/api/requests/{ask['locked']}/code", {"code": "00000000"})[0] != 200
ask["files"] = gita.ask("invoices", "write", 60, "Replace the invoice of order 4711, the amount was wrong")
ask["manager"] = budi.ask("shop-dev", "admin", 60, "Let the new test robot restart things")
ask["manager2"] = eko.ask("shop-prod", "edit", 60, "Start two more of the shop for the sale")
cici.approve(ask["manager2"])
ask["auto"] = eko.ask("cache", "write", 60, "Clear the page of the grinder")

say("MCP")
claude = budi.assistant("Claude Code on my laptop", "claude", 90)
ask["assistant"] = budi.tell(claude, "request_access", resource="media", level="read", how_long="2h", reason="Find the photo of the grinder for the new page")["id"]
eko.assistant("Codex", "codex", ask=False)
anna.tell(anna.assistant("Claude Code", "claude", everyone=True), "who_has_access")

# ---- access without asking

say("Access")
give(anna, "budi", "catalog", "read", 7 * DAY, "Price check for the sale")
give(anna, "budi", "mailbox", "connect", 45, "Find one mail")
give(anna, "budi", "shop-db", "write", 30 * DAY, "Try it with DBeaver")
give(anna, "budi", "invoices", "read", 30 * DAY, "Try it with a program for files")
give(anna, "budi", "photos", "write", 30 * DAY, "Try it with Cyberduck")
give(anna, "budi", "archive", "write", 30 * DAY, "Try it with a program for files")
give(anna, "budi", "shop-dev", "edit", 30 * DAY, "Try it with kubectl")
give(eko, "cici", "shop-dev", "edit", 480, "Help with the new checkout")
give(anna, "cici", "orders-db", "read", None, "On call")
give(anna, "gita", "shop-db", "read", None, "Counts the stock every week")
give(anna, "gita", "cache", "write", 30 * DAY, "Clears pages after a price change")
give(anna, "hadi", "web-1", "ops", DAY, "Updates of December")
give(hadi, "anna", "catalog", "read", 30 * DAY)
give(anna, "eko", "legacy-db", "read", 7 * DAY, "Look up old products")
give(anna, "eko", "reports-db", "read", 7 * DAY)
expired = give(anna, "gita", "mailbox", "connect", 30, "Only for the letter of the bank")
revoked = give(anna, "eko", "web-1", "deploy", 480, "By mistake")
anna.do("POST", f"/grants/{revoked}/revoke")
returned = give(anna, "cici", "cache", "read", 480)
cici.do("POST", f"/grants/{returned}/revoke")

with socket.create_connection(("sessions", 6379)) as s:
    speak(s, "AUTH", "demo-root")
    for who in ("sari", "agus", "maya"):
        speak(s, "SET", f"session:{who}", "signed in")
with socket.create_connection(("cache", 6379)) as s:
    speak(s, "AUTH", "demo-root")
    for page in ("coffee-beans", "grinder", "kettle"):
        speak(s, "SET", f"page:{page}", f"<h1>{page}</h1>")

# ---- using it, and what can go wrong with that

say("Using it")
for p in (budi, eko, gita, hadi):
    p.connect_computer()
t = budi.open("catalog", "read", otp=True)
socket.create_connection(("127.0.0.1", t.told["port"])).close()
time.sleep(1)
t.close()
doing = sessions.start(budi, hadi)

stuck, lost = eko.open("legacy-db", "read"), eko.open("reports-db", "read", otp=True)
(SHARED / "office-off").touch()  # the machine in the office loses its power
assert wait(lambda: not next(r for r in anna.do("GET", "/resources") if r["name"] == "reports-db")["online"], 90), "office-1 didn't stop"
lost.close()


def names():
    return {r["name"]: r["gone"] for r in anna.do("GET", "/resources")}


(SHARED / "step-2").touch()
assert wait(lambda: names()["mailbox"] and names()["try-out"], 60), "web-1 didn't notice step 2"
(SHARED / "step-3").touch()  # from here on, legacy-db doesn't let the agent in
assert wait(lambda: not names()["mailbox"] and names()["old-cache"], 60), "web-1 didn't notice step 3"
stuck.close()
try:
    eko.open("legacy-db", "read").close()
    raise AssertionError("legacy-db should not work anymore")
except RuntimeError as e:
    say(f"As it should be: {e}")
anna.do("DELETE", f"/resources/{res['try-out']}")
anna.do("DELETE", f"/agents/{next(a['id'] for a in anna.do('GET', '/agents') if a['name'] == 'test-1')}")

say("Waiting for the recordings")
recordings = sessions.done(doing, anna)

history.age("/data", late=ask["late"], expired_request=ask["expired"], expired_grant=expired)
assert wait(lambda: anna.do("GET", f"/requests/{ask['expired']}")["status"] == "expired", 20)

secrets = {k: p.secret for k, p in people.items() if p.secret and k != "joko"}
guide = {"requests": ask, "resources": res, "users": user, "recordings": recordings, "workspaces": {"webshop": webshop, "testing": testing, "catalog": catalog, "billing": billing, "empty": empty}, "invite": invites["fajar@example.com"], "reset": reset, "recovery": budi.recovery}
(SHARED / "guide.json").write_text(json.dumps(guide))
(SHARED / "people.json").write_text(json.dumps(secrets))
say("Ready: http://localhost:3910, and what to look at: http://localhost:3927")
