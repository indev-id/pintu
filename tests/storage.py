#!/usr/bin/env python3
"""Keys for S3, R2, B2 and Spaces, against demo/cloud.py, which speaks like all four of them. Needs no Docker.
Runs its parts at the same time. For only one of them: tests/storage.py keys"""
import concurrent.futures, hashlib, re, sqlite3, traceback, urllib.parse
from datetime import datetime, timezone
from lib import *
sys.path.insert(0, str(ROOT / "demo"))
import cloud

PARTS = ["adding", "keys", "command", "trouble"]
if len(sys.argv) < 2:
    with concurrent.futures.ThreadPoolExecutor() as ex:
        good = True
        for r in ex.map(lambda p: subprocess.run([sys.executable, __file__, p], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True), PARTS):
            print(r.stdout, flush=True)
            good = good and r.returncode == 0
    shutil.rmtree(TMP, ignore_errors=True)
    sys.exit(0 if good else 1)
PART = sys.argv[1]

URL, AT = f"http://127.0.0.1:{(PORT := free_port())}", f"http://127.0.0.1:{(CLOUD := free_port())}"
PW = "a long enough password"
DATA, STATE, CONF, HOME = TMP / "data", TMP / "agent", TMP / "agent.toml", TMP / "budi"
SECRET = {"s3": cloud.MAKERS["aws"][1], "r2": cloud.MAKERS["r2"], "b2": cloud.MAKERS["b2"][1], "spaces": cloud.MAKERS["do"]}
FIRST = {"invoices": "readme.txt", "media": "logo.txt", "backups": "orders/monday.txt", "assets": "site.css"}
ALL = ["invoices", "north", "media", "backups", "orders", "assets"]


def server():
    p = spawn([BIN, "server", "--data", DATA, "--listen", f"127.0.0.1:{PORT}"], "server")
    assert wait(lambda: urllib.request.urlopen(URL + "/health").status == 200), "the server does not start"
    return p


def agent():
    n = (TMP / "agent.log").read_text().count("connected to") if (TMP / "agent.log").exists() else 0
    p = spawn([BIN, "agent", "--config", CONF, "--state", STATE, "run"], "agent")
    assert wait(lambda: (TMP / "agent.log").read_text().count("connected to") > n, 40), "the agent does not connect"
    return p


def agentcmd(*a, **kw):
    return subprocess.run([BIN, "agent", "--config", str(CONF), "--state", str(STATE), *map(str, a)], capture_output=True, text=True, **kw)


def there():
    return json.loads(urllib.request.urlopen(AT + "/_/state").read())


def mood(**what):
    urllib.request.urlopen(urllib.request.Request(AT + "/_/mood", json.dumps(what).encode())).read()


def left():
    s = there()
    return sorted({*s["users"], *(k["name"] for k in s["keys"].values())})


def files(c, method, bucket, name="", data=b"", **query):
    """What a program does with a key. Gives back the status and what came."""
    path = urllib.parse.quote(f"/{bucket}" + (f"/{name}" if name else ""))
    q = "&".join(f"{k.replace('_', '-')}={urllib.parse.quote(v, safe='-_.~')}" for k, v in sorted(query.items()))
    host, date, body = c["endpoint"].split("//")[1], datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ"), hashlib.sha256(data).hexdigest()
    names = "host;x-amz-content-sha256;x-amz-date"
    text = f"{method}\n{path}\n{q}\nhost:{host}\nx-amz-content-sha256:{body}\nx-amz-date:{date}\n\n{names}\n{body}"
    scope = f"{date[:8]}/{c['region']}/s3/aws4_request"
    sig = cloud.signature(c["password"], date[:8], c["region"], "s3", f"AWS4-HMAC-SHA256\n{date}\n{scope}\n{hashlib.sha256(text.encode()).hexdigest()}")
    r = urllib.request.Request(f"{c['endpoint']}{path}" + (f"?{q}" if q else ""), data or None, {"x-amz-date": date, "x-amz-content-sha256": body, "authorization": f"AWS4-HMAC-SHA256 Credential={c['access_key']}/{scope}, SignedHeaders={names}, Signature={sig}"}, method=method)
    try:
        with urllib.request.urlopen(r, timeout=20) as x:
            return x.status, x.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def guard():
    """The same as `pintu agent add` for each of them, which the part "adding" tries."""
    near = dict(levels=["read", "write"], endpoint=AT, tls="off", api=AT)
    aws = dict(kind="s3", bucket="invoices", region="eu-central-1", key=cloud.MAKERS["aws"][0], secret=SECRET["s3"], boundary=cloud.BOUNDARY, **near)
    b2 = dict(kind="b2", bucket="backups", region="eu-central-003", key=cloud.MAKERS["b2"][0], secret=SECRET["b2"], **near)
    for name, r in {
        "invoices": aws, "north": {**aws, "folder": "2026/north/"}, "backups": b2, "orders": {**b2, "folder": "orders/"},
        "media": {**near, "kind": "r2", "bucket": "media", "account": cloud.ACCOUNT, "secret": SECRET["r2"], "api": f"{AT}/client/v4"},
        "assets": dict(kind="spaces", bucket="assets", region="fra1", secret=SECRET["spaces"], **near),
    }.items():
        with CONF.open("a") as f:
            f.write("\n[[resource]]\n" + "".join(f"{k} = {json.dumps(v)}\n" for k, v in {"name": name, **r}.items()))


def use(name, level="read"):
    s, r = budi.post("/access", {"grant_id": grants[name, level]["id"]})
    assert s == 200, r
    return r


def end(*list):
    for a in list:
        budi.post(f"/access/{a['id']}/end")


def adding():
    near = ["--endpoint", AT, "--tls", "off", "--levels", "read,write", "--api", AT]
    aws = ["--kind", "s3", "--bucket", "invoices", "--region", "eu-central-1", "--key", cloud.MAKERS["aws"][0], "--boundary", cloud.BOUNDARY, *near]
    r2 = ["--kind", "r2", "--bucket", "media", "--account", cloud.ACCOUNT, *near[:-1], f"{AT}/client/v4"]
    b2 = ["--kind", "b2", "--bucket", "backups", "--region", "eu-central-003", "--key", cloud.MAKERS["b2"][0], *near]
    spaces = ["--kind", "spaces", "--bucket", "assets", "--region", "fra1", *near]
    # This one only shows after a while, so it runs next to the others, with settings of its own.
    shutil.copy(CONF, TMP / "other.toml")
    slow = subprocess.Popen([BIN, "agent", "--config", str(TMP / "other.toml"), "--state", str(TMP / "other"), "add", "--name", "wrong", *aws[:3], "private", *aws[4:], "--secret", SECRET["s3"]], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    started.append(slow)
    add = lambda name, args, key=None: agentcmd("add", "--name", name, *args, env={**os.environ, "PINTU_STORAGE_SECRET": key or SECRET[args[1]]})
    for name, args in (("invoices", aws), ("north", [*aws, "--folder", "2026/north/"]), ("media", r2), ("backups", b2), ("orders", [*b2, "--folder", "orders/"]), ("assets", spaces)):
        r = add(name, args)
        ok(f"adds {name}, {args[1]}", r.returncode == 0 and "made a key, used it, and removed it" in r.stdout + r.stderr, r.stdout + r.stderr)
    ok("notices a bucket that the boundary leaves out", "could not use it" in (out := slow.communicate(timeout=40)[0]), out)
    ok("trying it leaves nothing behind", not left(), left())
    for what, args, key, says in (
        ("a wrong secret", aws, "nope", "does not match"), ("a wrong token", r2, "nope", "authenticate"), ("a bucket that isn't there", [*b2[:3], "nothing", *b2[4:]], None, "no bucket called nothing"),
        ("a wrong region", [*spaces[:5], "nyc3", *spaces[6:]], None, "region"), ("another boundary than the agent may use", [x.replace("pintu-invoices", "none") for x in aws], None, "not authorized"),
        ("a folder where keys are for all of a bucket", [*r2, "--folder", "press/"], None, "whole bucket"), ("plain http without saying so", [x for x in spaces if x not in ("--tls", "off")], None, "https"),
    ):
        r = add("wrong", args, key)
        out = r.stdout + r.stderr
        ok(f"notices {what}", r.returncode != 0 and says in out and '"wrong"' not in CONF.read_text(), out)
        ok("and names no secret", all(x not in out for x in SECRET.values()), out)
    ok("also then nothing is left", not left(), left())
    r = add("open", [x for x in aws if x not in ("--boundary", cloud.BOUNDARY)])
    ok("an agent at AWS can't leave out its boundary", r.returncode != 0 and "not authorized" in r.stdout + r.stderr, r.stdout + r.stderr)
    CONF.write_text(CONF.read_text().replace(f'secret = "{cloud.MAKERS["do"]}"', 'secret = "${SPACES_TOKEN}"'))
    os.environ["SPACES_TOKEN"] = cloud.MAKERS["do"]
    r = agentcmd("check")
    ok("the token can come from the environment", r.returncode == 0 and '"${SPACES_TOKEN}"' in CONF.read_text(), r.stdout + r.stderr)


def added():
    a = use("assets")
    ok("and the agent works with what was added", files(a["credentials"], "GET", "assets", "site.css")[0] == 200, a)
    end(a)
    ok("which is gone afterwards", wait(lambda: not left(), 10), left())


def keys():
    for n, name in FIRST.items():
        a, w = use(n), use(n, "write")
        c, cw = a["credentials"], w["credentials"]
        ok(f"{n}: the key has all that a program needs", c["access_key"] and c["password"] and c["endpoint"] == AT and c["region"] and c["database"] == n and re.fullmatch(r"pintu_budi_read_\d+", c["username"]), c)
        ok(f"{n}: with read, people list and download", files(c, "GET", n, list_type="2")[0] == 200 and files(c, "GET", n, name)[0] == 200, files(c, "GET", n, list_type="2"))
        ok(f"{n}: but can't upload or delete", {files(c, "PUT", n, "x.txt", b"x")[0], files(c, "DELETE", n, name)[0]} == {403})
        ok(f"{n}: with write they can", files(cw, "PUT", n, "new.txt", b"tea")[0] == 200 and files(cw, "GET", n, "new.txt")[1] == "tea" and files(cw, "DELETE", n, "new.txt")[0] == 204)
        ok(f"{n}: no other bucket opens", all(files(cw, "GET", b, list_type="2")[0] in (400, 403, 404) for b in cloud.buckets if b != n))
        seen = there()
        named = [x.replace("_", "-") if n == "backups" else x for x in (c["username"], cw["username"])]
        ok(f"{n}: both are named after Budi there", set(named) <= {k["name"] for k in seen["keys"].values()}, seen["keys"])
        ends = [seen["ends"].get(named[0])] if n != "invoices" else [datetime.strptime(s["Condition"]["DateLessThan"]["aws:CurrentTime"], "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() for s in seen["policies"][named[0]]["Statement"]]
        if n == "assets":
            ok(f"{n}: DigitalOcean has no end for keys", ends == [None])
        else:
            ok(f"{n}: the key ends by itself, too", all(abs(e - a["expires_at"] / 1000) < 3 for e in ends), (ends, a["expires_at"]))
        end(a, w)
        ok(f"{n}: once ended, both are gone", wait(lambda: not left(), 10) and files(c, "GET", n, list_type="2")[0] == 403, left())
    for n, bucket, inside, outside in (("north", "invoices", "2026/north/0001.txt", "2026/south/0001.txt"), ("orders", "backups", "orders/monday.txt", "secret.txt")):
        a = use(n, "write")
        c = a["credentials"]
        folder = c["folder"]
        good = files(c, "GET", bucket, inside)[0] == 200 and files(c, "GET", bucket, list_type="2", prefix=folder)[0] == 200 and files(c, "PUT", bucket, folder + "a.txt", b"a")[0] == 200 and files(c, "DELETE", bucket, folder + "a.txt")[0] == 204
        ok(f"{n}: opens its folder", folder and good, c)
        ok(f"{n}: and nothing outside of it", {files(c, "GET", bucket, outside)[0], files(c, "PUT", bucket, outside, b"x")[0], files(c, "GET", bucket, list_type="2")[0], files(c, "GET", bucket, list_type="2", prefix=folder.split("/")[0][:-1])[0]} == {403})
        end(a)
    assert wait(lambda: not left(), 10), left()


def command():
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    budi.post("/cli/look", {"code": code})
    assert budi.post("/cli/confirm", {"code": code})[0] == 200 and login.wait(15) == 0
    p = subprocess.Popen([BIN, "connect", "north", "--level", "read"], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
    started.append(p)
    text = ""
    while "Ctrl-C" not in text and (line := p.stdout.readline()):
        text += line
    ok("connect shows the key", all(x in text for x in ("Access key", "Secret key", AT, "eu-central-1", "invoices", "2026/north/")), text)
    p.send_signal(2)
    ok("Ctrl-C deletes it", p.wait(15) == 0 and wait(lambda: not left(), 10), left())
    p = subprocess.Popen([BIN, "connect", "media", "--level", "read", "--json"], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
    started.append(p)
    j = json.loads(p.stdout.readline())
    c = {"access_key": j["access_key"], "password": j["secret_key"], "endpoint": j["endpoint"], "region": j["region"]}
    ok("with --json, a program can use it", files(c, "GET", j["bucket"], "logo.txt")[0] == 200 and j["url"] == "s3://media/", j)
    p.send_signal(2)
    p.wait(15)
    show = 'echo "$AWS_ACCESS_KEY_ID|$AWS_SECRET_ACCESS_KEY|$AWS_REGION|$AWS_ENDPOINT_URL_S3|$PINTU_URL|${AWS_SESSION_TOKEN-none}|${AWS_PROFILE-none}|{url}"'
    r = cli(HOME, "connect", "orders", "--level", "read", "--", "sh", "-c", show, env={"AWS_SESSION_TOKEN": "old", "AWS_PROFILE": "work"})
    x = r.stdout.strip().split("|")
    ok("a command gets it from the environment, and nothing that was there before", len(x) == 8 and x[0] and x[1] and x[2:] == ["eu-central-003", AT, "s3://backups/orders/", "none", "none", "s3://backups/orders/"], r)
    r = cli(HOME, "connect", "media", "--level", "read", "--", "sh", "-c", "exit 7")
    ok("and its exit code comes back", r.returncode == 7 and wait(lambda: not left(), 10), r)
    ok("a bucket has no port", (r := cli(HOME, "connect", "media", "--level", "read", "--port", "9999")).returncode != 0 and "no port" in r.stderr, r)
    if tool := shutil.which("aws"):
        run = lambda name, level, *a: cli(HOME, "connect", name, "--level", level, "--", tool, "s3", *a, env={"AWS_PAGER": "", "AWS_EC2_METADATA_DISABLED": "true"})
        (TMP / "up.txt").write_text("from the aws command\n")

        def with_aws(n):
            return [run(n, "read", "ls", f"s3://{n}/"), run(n, "write", "cp", TMP / "up.txt", f"s3://{n}/up.txt"), run(n, "read", "cp", f"s3://{n}/up.txt", "-"), run(n, "read", "rm", f"s3://{n}/up.txt"), run(n, "write", "rm", f"s3://{n}/up.txt")]

        with concurrent.futures.ThreadPoolExecutor() as ex:
            tried = dict(zip(FIRST, ex.map(with_aws, FIRST)))
        for n, r in tried.items():
            ok(f"{n}: the aws command works with it", [x.returncode == 0 for x in r] == [True, True, True, False, True] and "from the aws command" in r[2].stdout and "AccessDenied" in r[3].stderr, r)
    else:
        print("  --      the aws command is not here, so it isn't tried")
    assert wait(lambda: not left(), 10), left()

    print("\nWho knows what")
    a = use("backups")
    c = a["credentials"]
    con = sqlite3.connect(DATA / "pintu.db")
    everything = "\n".join(con.iterdump()) + json.dumps(anna.get("/audit")[1]) + json.dumps(anna.get("/resources")[1]) + "".join(f.read_text(errors="replace") for f in TMP.glob("*.log"))
    ok("the server keeps neither the key nor what made it", all(x not in everything for x in (c["password"], c["access_key"], *SECRET.values())))
    ok("nor does the agent write the key down", all(x not in f.read_text(errors="replace") for f in STATE.rglob("*") if f.is_file() for x in (c["password"], c["access_key"])))
    ok("the audit log says whose key it was", c["username"] in json.dumps(anna.get("/audit")[1]))
    token = json.loads((HOME / "login.json").read_text())["token"]
    s, x = budi.call("POST", "/api/access", {"grant_id": grants["media", "read"]["id"]}, bearer=token, headers={"cookie": None})
    assert s == 200, x
    r = subprocess.run([sys.executable, "-c", f"""
import socket,base64
s=socket.create_connection(('127.0.0.1',{PORT}),10)
s.sendall(b'GET /api/access/{x['id']}/tunnel HTTP/1.1\\r\\nHost: 127.0.0.1:{PORT}\\r\\nAuthorization: Bearer {token}\\r\\nUpgrade: websocket\\r\\nConnection: Upgrade\\r\\nSec-WebSocket-Version: 13\\r\\nSec-WebSocket-Key: '+base64.b64encode(b'0'*16)+b'\\r\\n\\r\\n')
s.settimeout(10); d=b''
try:
    while b'by themselves' not in d and (g:=s.recv(4096)): d+=g
except OSError: pass
print(d)"""], capture_output=True, text=True)
    ok("there is no tunnel to a bucket", "by themselves" in r.stdout, r.stdout + r.stderr)
    s, r = anna.delete(f"/agents/{next(x['id'] for x in anna.get('/agents')[1])}")
    ok("an agent whose keys are still there isn't removed by accident", s >= 400 and "pintu_budi_read" in json.dumps(r), r)
    end(a, x)
    ok("in the end nothing is left", wait(lambda: not left(), 15), left())


def trouble():
    ag = found
    mood(lag=3)
    t = time.time()
    a = use("invoices")
    ok("a key that takes a moment is only shown once it works", time.time() - t > 2.5 and files(a["credentials"], "GET", "invoices", list_type="2")[0] == 200, time.time() - t)
    mood(lag=0)
    mood(keep=True)
    end(a)
    ok("when it can't be deleted, everyone can see that", wait(lambda: any(x["error"] for x in anna.get("/access?scope=now")[1] if x["id"] == a["id"]), 15) and left(), anna.get("/access?scope=now"))
    mood(keep=False)
    ok("and it is tried again until it is gone", wait(lambda: not left(), 60), left())
    for n in FIRST:
        a = use(n)
        mood(blind=1)
        end(a)
        ok(f"{n}: a key that isn't listed yet is removed too", wait(lambda: not left(), 8) and there()["mood"]["blind"] == 0, left())
    mood(down=True)
    s, r = budi.post("/access", {"grant_id": grants["media", "read"]["id"]})
    ok("a provider that doesn't answer is a clear error", s == 409 and "Cloudflare" in json.dumps(r) and SECRET["r2"] not in json.dumps(r), r)
    mood(down=False)
    held = [use(n) for n in FIRST]
    ag.kill()
    ag.wait()
    end(*held)
    ok("without the agent, the keys stay for now", len(left()) == 4, left())
    mood(down=True)
    ag = agent()
    time.sleep(1)
    mood(down=False)
    ok("when it is back, it removes them, also when the provider only answers later", wait(lambda: not left(), 60), left())
    held = [use(n) for n in FIRST]
    stop(ag)
    ag = agent()
    ok("keys stay when the agent is only restarted", files(held[0]["credentials"], "GET", "invoices", list_type="2")[0] == 200 and len(left()) == 4, left())
    end(*held)
    ok("and it still knows which ones to remove", wait(lambda: not left(), 30), left())


try:
    print(f"== {PART}")
    spawn([sys.executable, ROOT / "demo/cloud.py", CLOUD], "cloud")
    assert wait(there), "the stand-in does not start"
    srv = server()
    anna, budi = Http(URL), Http(URL)
    link = subprocess.run([BIN, "server", "--data", str(DATA), "--listen", f"127.0.0.1:{PORT}", "setup-link"], capture_output=True, text=True).stdout.strip()
    s, r = anna.post("/auth/setup", {"code": link.split("#")[1], "email": "anna@example.com", "name": "Anna", "password": PW, "url": URL})
    assert s == 200, r
    anna.enroll()
    s, r = anna.post("/invites", {"emails": ["budi@example.com"], "role": "member"})
    budi.post("/auth/join", {"token": r["invited"][0]["link"].split("#")[1], "name": "Budi", "password": PW})
    budi.enroll()
    s, r = anna.post("/rules", {"name": "Quick", "steps": [], "max_minutes": 240, "permanent": True, "otp_use": False, "otp_approve": False, "codes": False, "is_default": True})
    assert s == 200, r
    s, t = anna.post("/agents/token")
    assert agentcmd("join", URL, "--name", "prod-1", "--token", t["token"]).returncode == 0
    adding() if PART == "adding" else guard()
    found = agent()
    res = wait(lambda: (x := {r["name"]: r for r in budi.get("/resources")[1]}) and len(x) == 6 and all(r["online"] for r in x.values()) and x, 15)
    ok("people see them, each with its own logo", res and {n: r["brand"] for n, r in res.items()} == {"invoices": "s3", "north": "s3", "media": "r2", "backups": "b2", "orders": "b2", "assets": "spaces"}, res)
    uid = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Budi")
    for n in ALL:
        for level in ("read", "write"):
            s, r = anna.post("/grants", {"user_id": uid, "resource": res[n]["id"], "level": level, "minutes": 60})
            assert s == 200, r
    grants = {(g["resource"]["name"], g["level"]): g for g in budi.get("/grants")[1]}
    {"adding": added, "keys": keys, "command": command, "trouble": trouble}[PART]()
except Exception:
    ok("the test runs through", False, traceback.format_exc())
finally:
    done()
