"""The guide of the demo, http://localhost:3927: who can sign in, their one-time codes, and a link to an example of
everything. It also keeps two people busy, so that something is in use. Only for the demo: it gives everyone's codes away."""
import hashlib, html, http.server, json, pathlib, socket, subprocess, threading, time
from codes import codes
from people import PASSWORD, SHARED, Person, Tunnel, speak

G = json.loads((SHARED / "guide.json").read_text())
R, RES, U, P = G["requests"], G["resources"], G["users"], G["workspaces"]
PINTU, MAIL = "http://{}localhost:3910{}", "http://localhost:3926"
PEOPLE = [
    ("anna", "Anna Wijaya", "Admin", "Sees and sets up everything"),
    ("hadi", "Hadi Wibowo", "Admin", "The second admin, who can approve what Anna asks for"),
    ("dewi", "Dewi Putri", "Auditor", "Sees everything, changes nothing, and approves as a database owner"),
    ("budi", "Budi Santoso", "Member", "Asks a lot: an example of nearly every answer"),
    ("cici", "Cici Lestari", "Member", "Looks after the workspace Webshop, asks, and approves for others"),
    ("eko", "Eko Prasetyo", "Member", "Looks after Webshop testing, and is reading a log right now"),
    ("gita", "Gita Rahma", "Member", "Finance. Entered five wrong codes, and is using the cache right now"),
    ("indah", "Indah Permata", "Member", "Never signed in: starts with the authenticator app and the first steps"),
]


def pintu(path, who="anna"):
    """Each person has an address of their own, so you can be signed in as several at once."""
    return PINTU.format("" if who == "anna" else who + ".", path)


def request(key, who="anna"):
    return pintu(f"/requests/{R[key]}", who)


def resource(name, who="anna"):
    return pintu(f"/resources/{RES[name]}", who)


def recording(key, who="anna"):
    return pintu(f"/recordings/{G['recordings'][key]}", who)


def mail(who):
    return f"{MAIL}/search?q=to%3A{who}%40example.com"


SECTIONS = [
    ("New: two looks, workspaces, managers and pictures", [
        ("The admin panel, to set up and look back. You can't give access in there. The switch is at the bottom of the menu", [("As Anna", pintu("/"))]),
        ("The team view, to ask, approve and give. Members only have this one", [("As Budi", pintu("/", "budi"))]),
        ("Switch between workspaces, at the top of the page. Production has a red mark", [("As Budi", pintu("/", "budi"))]),
        ("A manager looks after a workspace: brings people in, takes them out, gives access", [("As Cici, Webshop", pintu(f"/workspaces/{P['webshop']}", "cici")), ("As Eko, Webshop testing", pintu(f"/workspaces/{P['testing']}", "eko")), ("As Budi, who doesn't", pintu(f"/workspaces/{P['webshop']}", "budi"))]),
        ("Waits for the manager of the workspace", [("As Eko, who can approve it", request("manager", "eko")), ("As Budi, who asked", request("manager", "budi"))]),
        ("A manager said yes, now an admin", [("As Hadi", request("manager2", "hadi"))]),
        ("50 pictures to choose from: click your name, then Profile", [("As Eko", pintu("/profile", "eko"))]),
        ("The address in the lines that install an agent, to change for a private network", [("As Anna", pintu("/agents/new"))]),
    ]),
    ("Kubernetes, a small real one without a machine, so its pods wait", [
        ("What it looks like", [("To try things", resource("shop-dev")), ("Production", resource("shop-prod"))]),
        ("Use it, on the command line below", [("target/debug/pintu connect shop-dev --level edit -- kubectl get deployments,pods", "")]),
        ("The steps to guard your own", [("Guard Kubernetes", pintu("/agents/guard/kubernetes"))]),
    ]),
    ("Connect a GUI, like DBeaver or Compass", [
        ("Without a terminal: Connect on shop-db, then Make an account now. It is a MariaDB", [("As Budi", pintu("/", "budi"))]),
        ("Through pintu: sign in on the command line below, open the database, and paste what it shows", [("target/debug/pintu connect catalog", ""), ("target/debug/pintu connect orders-db", "")]),
        ("Files, like with Cyberduck: Connect on photos, then Make a key now. It is a real Silo, which carries on MinIO", [("As Budi", pintu("/", "budi"))]),
        ("Files at Hetzner or Google go through the agent: this lists a bucket, if you have the aws command", [("target/debug/pintu connect archive -- aws s3 ls --recursive {url}", ""), ("As Budi", pintu("/", "budi"))]),
        ("The search on top, or ⌘K: type a name, and press Enter to connect or to ask", [("As Budi", pintu("/", "budi"))]),
        ("Who uses what right now. End it there, and the GUI is thrown out", [("As Anna", pintu("/access"))]),
    ]),
    ("Requests", [
        ("Waits for the first of two levels", [("As Budi, who asked", request("level1", "budi")), ("Codes in Cici's mail", mail("cici")), ("As Anna", request("level1"))]),
        ("Waits for you: approve or reject", [("As Anna", pintu("/requests#todo")), ("As Cici", pintu("/#requests", "cici"))]),
        ("What you asked for yourself", [("As Budi", pintu("/#requests", "budi"))]),
        ("Level 1 said yes, now an admin", [("As Anna", request("level2"))]),
        ('"And": one of two said yes', [("As Anna", request("half")), ("As Budi", request("half", "budi"))]),
        ("For files", [("As Gita, who asked", request("files", "gita")), ("As Dewi", request("files", "dewi"))]),
        ("Five levels, in the middle of the third, with a long reason", [("As Anna", request("five")), ("As Eko", request("five", "eko"))]),
        ("Without an end and without a reason", [("As Anna", request("endless"))]),
        ("Waits for hours already", [("As Anna", request("late"))]),
        ("Your own, which you can't approve", [("As Anna", request("own")), ("As Hadi, who can't either", request("own", "hadi"))]),
        ("For something that is not connected", [("As Anna", request("offline"))]),
        ("Approved with a code", [("As Budi", request("code", "budi"))]),
        ("Approved on the page", [("As Budi", request("approved", "budi"))]),
        ("Nobody had to approve", [("As Eko", request("auto", "eko"))]),
        ("Denied, with and without a word", [("With", request("denied", "budi")), ("Without", request("denied_silent", "cici"))]),
        ("Taken back, and never decided", [("Taken back", request("cancelled", "budi")), ("Never decided", request("expired", "gita"))]),
        ("Five wrong codes: no code works anymore", [("As Gita", request("locked", "gita"))]),
        ("All of them, to search, filter and download", [("History", pintu("/requests/history"))]),
    ]),
    ("Asking for access", [
        ('The popup: "or", "and", several levels, nobody, without an end', [("As Budi", pintu("/", "budi")), ("As Anna", pintu("/resources"))]),
        ("Something nobody could ever approve: billing-db, schema", [("As Gita", pintu("/", "gita"))]),
    ]),
    ("Resources", [
        ("Every kind, as cards", [("As Anna", pintu("/resources"))]),
        ("Databases", [("PostgreSQL", resource("orders-db")), ("MySQL", resource("billing-db")), ("MariaDB, also reachable directly", resource("shop-db")), ("MongoDB", resource("catalog")), ("Redis", resource("sessions")), ("Valkey", resource("cache")), ("SQL Server, only to look at", resource("crm-db"))]),
        ("Files", [("Amazon S3, one folder", resource("invoices")), ("Cloudflare R2", resource("media")), ("Backblaze B2", resource("backups")), ("DigitalOcean Spaces", resource("assets")), ("Linode", resource("uploads")), ("Hetzner, through the agent", resource("archive")), ("Google Cloud Storage, through the agent", resource("analytics")), ("Silo, a real one", resource("photos"))]),
        ("Other kinds", [("Linux server", resource("web-1")), ("Log files", resource("shop-logs")), ("Any port", resource("mailbox"))]),
        ("Not connected, with an account that stayed behind", [("reports-db", resource("reports-db"))]),
        ("The agent can't sign in to it anymore", [("legacy-db", resource("legacy-db"))]),
        ("Not guarded anymore", [("old-cache", resource("old-cache"))]),
    ]),
    ("Access", [
        ("In use now, and two accounts that could not be removed", [("Access", pintu("/access"))]),
        ("Who has access: given, asked for, from a workspace, with and without an end, never used", [("Access", pintu("/access#has"))]),
        ("What was over: expired, taken away, given back", [("Access", pintu("/access#earlier"))]),
        ("What a member has, with one that ends soon", [("As Budi", pintu("/", "budi"))]),
    ]),
    ("Rules, workspaces and people", [
        ("Every rule: nobody, one, or, and, two, three and five levels", [("Approval rules", pintu("/rules"))]),
        ("Workspaces: with everything, for a team, and empty", [("Webshop", pintu(f"/workspaces/{P['webshop']}")), ("Webshop testing", pintu(f"/workspaces/{P['testing']}")), ("Billing", pintu(f"/workspaces/{P['billing']}")), ("Empty", pintu(f"/workspaces/{P['empty']}")), ("All", pintu("/workspaces"))]),
        ("Each role, someone without an authenticator app, and invitations", [("Team", pintu("/team")), ("The teams", pintu("/team#teams"))]),
        ("A person: a lot, a little, nothing", [("Budi", pintu(f"/team/{U['budi']}")), ("Gita", pintu(f"/team/{U['gita']}")), ("Indah", pintu(f"/team/{U['indah']}"))]),
        ("Agents: works, switched off, never started", [("Agents", pintu("/agents"))]),
        ("The steps to guard each provider", [("Guard something", pintu("/agents/guard"))]),
    ]),
    ("MCP, for AI assistants", [
        ("Personal tokens, and how to connect Claude Code, Cursor, VS Code, Codex or Gemini CLI", [("As Budi", pintu("/mcp", "budi")), ("As Eko, only to look", pintu("/mcp", "eko")), ("As Anna, sees everyone", pintu("/mcp"))]),
        ("A request that came from an assistant", [("As Cici, who can approve it", request("assistant", "cici")), ("As Budi", request("assistant", "budi"))]),
        ("The tokens of someone else, and turning all of it off", [("Budi", pintu(f"/team/{U['budi']}")), ("Settings", pintu("/settings"))]),
    ]),
    ("Recordings of web-1", [
        ("In a terminal: every command and what came back. The password that Budi typed isn't there", [("As Anna", recording("terminal")), ("As Budi, whose own it is", recording("terminal", "budi"))]),
        ("A single command, and one that didn't work", [("It worked", recording("command")), ("It didn't", recording("failed"))]),
        ("Files that were copied, renamed and deleted", [("As Dewi, the auditor", recording("files", "dewi"))]),
        ("Ended in the middle", [("As Anna", recording("cut"))]),
        ("All of them, to search and filter", [("Recordings", pintu("/recordings")), ("Budi only sees their own", pintu("/recordings", "budi"))]),
        ("What people see before it is recorded", [("As Budi, connect to web-1", pintu("/", "budi"))]),
    ]),
    ("Looking back", [
        ("Metrics, and everything that needs a look", [("Metrics", pintu("/metrics")), ("Home", pintu("/"))]),
        ("The audit log, with nearly every kind of line", [("Audit log", pintu("/audit"))]),
    ]),
    ("Signing in", [
        ("An invitation", [("Open it", pintu("/join#" + G["invite"], "fajar"))]),
        ("An invitation that is not good anymore", [("Open it", pintu("/join#" + "0" * 64, "fajar"))]),
        ("Choose a new password. After that, the codes of Eko above don't count anymore", [("As Eko", pintu("/join#" + G["reset"], "eko-new"))]),
        ("First time, without an authenticator app", [("As Indah", pintu("/", "indah"))]),
        ("I lost my phone: a recovery code of Budi", [(c, "") for c in G["recovery"][:3]]),
    ]),
]

STYLE = """
:root{color-scheme:dark;--bg:#191919;--card:#1d1d1d;--line:#2a2a2a;--text:#f3f3f3;--soft:#9c9c9c;--ok:#4cc38a}
@media(prefers-color-scheme:light){:root{color-scheme:light;--bg:#fff;--card:#fafafa;--line:#e6e6e6;--text:#171717;--soft:#636363;--ok:#18794e}}
*{box-sizing:border-box}body{margin:0 auto;max-width:1040px;padding:40px 24px 80px;background:var(--bg);color:var(--text);font:15px/1.5 system-ui,sans-serif}
h1{font-size:24px;margin:0 0 6px}h2{font-size:16px;margin:40px 0 10px}p{margin:0 0 8px;color:var(--soft)}a{color:inherit;text-underline-offset:3px;text-decoration-color:var(--soft)}
code{font:13px ui-monospace,monospace;background:var(--card);border:1px solid var(--line);border-radius:6px;padding:2px 6px}
table{width:100%;border-collapse:collapse}td{padding:11px 12px 11px 0;border-top:1px solid var(--line);vertical-align:top}td small{display:block;color:var(--soft);font-size:13.5px}
.code{font:600 18px ui-monospace,monospace;letter-spacing:.06em;white-space:nowrap}.used{color:var(--soft)}.links{display:flex;flex-wrap:wrap;gap:6px 16px}
input{width:17px;height:17px;margin:2px 0 0;accent-color:var(--ok)}td:first-child:has(input){width:32px}tr:has(input:checked) label{color:var(--soft);text-decoration:line-through}
pre{margin:8px 0 0;padding:14px 16px;background:var(--card);border:1px solid var(--line);border-radius:10px;overflow:auto;font:13px/1.7 ui-monospace,monospace}
@media(max-width:640px){td{display:block;border:0;padding:2px 0}tr{display:block;border-top:1px solid var(--line);padding:12px 0}}
"""
SCRIPT = """
const tick=async()=>{try{const {codes,left}=await (await fetch('/codes')).json();for(const [k,c] of Object.entries(codes)){const e=document.getElementById('code-'+k);if(e)e.textContent=c.slice(0,3)+' '+c.slice(3)}document.getElementById('left').textContent=left}catch{document.getElementById('left').textContent='?'}};
tick();setInterval(tick,1000);
for(const i of document.querySelectorAll('input')){i.checked=localStorage.getItem(i.id)==='1';i.onchange=()=>localStorage.setItem(i.id,i.checked?'1':'0')}
"""


def page():
    e = html.escape
    rows = "".join(f'<tr><td><b>{e(name)}</b><small>{e(role)}</small></td><td>{e(what)}<small>{key}@example.com</small></td><td class="code" id="code-{key}">{"sets it up first" if key == "indah" else ""}</td><td><a href="{pintu("/", key)}" target="_blank">Open</a></td></tr>' for key, name, role, what in PEOPLE)
    body = ""
    for title, items in SECTIONS:
        body += f"<h2>{e(title)}</h2><table>"
        for text, links in items:
            i = "seen-" + hashlib.sha1((title + text).encode()).hexdigest()[:10]
            to = "".join(f'<a href="{e(url)}" target="_blank">{e(label)}</a>' if url else f"<code>{e(label)}</code>" for label, url in links)
            body += f'<tr><td><input type="checkbox" id="{i}"></td><td><label for="{i}">{e(text)}</label></td><td class="links">{to}</td></tr>'
        body += "</table>"
    return f"""<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Look around in pintu</title><style>{STYLE}</style>
<h1>Look around in pintu</h1><p>An example of everything, with a link to each. Tick what you have seen. All mail ends up in <a href="{MAIL}" target="_blank">this mailbox</a>.</p>
<h2>Sign in</h2><p>The password is <code>{PASSWORD}</code>. The codes are new in <span id="left">?</span> seconds, and each works once. Everyone has an address of their own, so you can be several people at once, each in a tab.</p>
<table>{rows}</table>{body}
<h2>The command line</h2><p>From the folder of pintu, on your own computer:</p>
<pre>cargo build
target/debug/pintu login http://budi.localhost:3910 --insecure   # as Budi. Only a demo needs --insecure
target/debug/pintu list
target/debug/pintu connect catalog                    # MongoDB, for Compass or mongosh
target/debug/pintu connect orders-db                  # PostgreSQL, for DBeaver or psql
target/debug/pintu connect shop-dev --level edit -- kubectl get pods   # Kubernetes, if you have kubectl
target/debug/pintu ssh deploy@web-1                   # recorded: see it under Recordings afterwards
target/debug/pintu logs shop-logs -f
target/debug/pintu request sessions read --for 1h</pre>
<h2>An empty pintu</h2><p>How it looks on the first day, with the setup of the first admin:</p>
<pre>target/debug/pintu server --data /tmp/pintu-empty --listen 127.0.0.1:3930</pre>
<script>{SCRIPT}</script></html>""".encode()


class Guide(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        what = {"/": ("text/html; charset=utf-8", page), "/codes": ("application/json", lambda: json.dumps(codes()).encode())}.get(self.path)
        kind, body = (what[0], what[1]()) if what else ("text/plain", b"Not here")
        self.send_response(200 if what else 404)
        self.send_header("content-type", kind)
        self.send_header("cache-control", "no-store")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def keep(what):
    """Again and again: a use of pintu ends after eight hours by itself."""
    while True:
        try:
            what()
        except Exception as e:
            print(f"{what.__name__}: {e}", flush=True)
        time.sleep(30)


def gita_uses_the_cache():
    t = Tunnel(Person("gita").env(), "cache", "write")
    with socket.create_connection(("127.0.0.1", t.told["port"])) as s:
        speak(s, "AUTH", t.told["username"], t.told["password"])
        while t.process.poll() is None and speak(s, "GET", "page:grinder"):
            time.sleep(20)
    t.close()


def eko_reads_a_log():
    subprocess.run(["pintu", "logs", "shop-logs", "-f"], env=Person("eko").env(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


if __name__ == "__main__":
    for busy in (gita_uses_the_cache, eko_reads_a_log):
        threading.Thread(target=keep, args=(busy,), daemon=True).start()
    http.server.ThreadingHTTPServer(("", 3927), Guide).serve_forever()
