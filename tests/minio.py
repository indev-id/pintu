#!/usr/bin/env python3
"""Keys for MinIO and Silo, against the real programs in Docker. Both at the same time. For only one: tests/minio.py silo"""
import concurrent.futures, re, traceback
from lib import *

# Silo carries on where MinIO stopped, and speaks the same language. MinIO took its images away, but the programs are still
# on its page at GitHub. So its last one goes into the image of Silo, which also has the command mc.
SILO, LAST = "pgsty/silo:RELEASE.2026-12-26T00-00-00Z", "RELEASE.2025-09-07T16-13-09Z"
SUMS = {"amd64": "7c5bd8512c6e966455b1d198209358b2d191c77a83ab377c4073281065fb855f", "arm64": "5c83cd2cf151717ba0243f73e1c7802ff36e272b67144bdd7f1f7d684fd6f03d"}


def image(kind):
    if kind == "silo":
        return SILO
    name, cpu = f"pintu-test-minio:{LAST}", docker("version", "-f", "{{.Server.Arch}}").stdout.strip()
    url = f"https://github.com/minio/minio/releases/download/{LAST}/minio.linux-{cpu}.{LAST}"
    docker("build", "-t", name, "-", input=f"FROM {SILO}\nADD --checksum=sha256:{SUMS[cpu]} --chmod=755 {url} /usr/bin/minio\nENTRYPOINT [\"minio\"]\n")
    return name


if len(sys.argv) < 2:
    with concurrent.futures.ThreadPoolExecutor() as ex:
        good = True
        for r in ex.map(lambda p: subprocess.run([sys.executable, __file__, p], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True), ("minio", "silo")):
            print(r.stdout, flush=True)
            good = good and r.returncode == 0
    shutil.rmtree(TMP, ignore_errors=True)
    sys.exit(0 if good else 1)
KIND = sys.argv[1]
NAME = {"minio": "MinIO", "silo": "Silo"}[KIND]

URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW, ROOT_PW, SECRET = "a long enough password", "the-admin-of-it-all", "the-one-that-makes-keys"
DATA, STATE, CONF, HOME = TMP / "data", TMP / "agent", TMP / "agent.toml", TMP / "budi"
# As in docs/agent.md, for two buckets.
POLICY = {"Version": "2012-10-17", "Statement": [{"Effect": "Allow", "Resource": [f"arn:aws:s3:::{b}{x}" for b in ("photos", "papers") for x in ("", "/*")],
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject", "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"]}]}


def mc(*a, text=None):
    r = docker("exec", "-i", box, "mc", *a, input=text, check=False)
    return r.returncode == 0, r.stdout + r.stderr


def write(path, x):
    docker("exec", "-i", box, "sh", "-c", f"cat > {path}", input=json.dumps(x))


def agentcmd(*a, **kw):
    return subprocess.run([BIN, "agent", "--config", str(CONF), "--state", str(STATE), *map(str, a)], capture_output=True, text=True, **kw)


def agent():
    n = (TMP / "agent.log").read_text().count("connected to") if (TMP / "agent.log").exists() else 0
    p = spawn([BIN, "agent", "--config", CONF, "--state", STATE, "run"], "agent")
    assert wait(lambda: (TMP / "agent.log").read_text().count("connected to") > n, 40), "the agent does not connect"
    return p


def there():
    """Every key that people have at the moment, as the server itself shows it."""
    good, text = mc("admin", "accesskey", "ls", "it", "--all", "--json")
    assert good, text
    ids = [k["accessKey"] for l in text.splitlines() for k in json.loads(l).get("svcaccs") or []]
    return {i: json.loads(mc("admin", "accesskey", "info", "it", i, "--json")[1]) for i in ids}


def use(name, level="read"):
    s, r = budi.post("/access", {"grant_id": grants[name, level]["id"]})
    assert s == 200, r
    return r


def end(*list):
    for a in list:
        budi.post(f"/access/{a['id']}/end")


def adding():
    def add(name, *more, key="agent", secret=SECRET, bucket="photos", near=("--tls", "off"), **kw):
        return agentcmd("add", "--kind", KIND, "--name", name, "--levels", "read,write", "--bucket", bucket, "--key", key, "--endpoint", AT, *near, *more, env={**os.environ, "PINTU_STORAGE_SECRET": secret}, **kw)

    for name, more in (("photos", {}), ("papers", {"bucket": "papers"})):
        r = add(name, **more)
        ok(f"adds {name}", r.returncode == 0 and "made a key, used it, and removed it" in r.stdout and "admin" not in r.stdout, r)
    r = add("north", "--folder", "2026/north/")
    ok("adds a folder", r.returncode == 0, r)
    before = CONF.read_text()
    r = add("wide", key="root", secret=ROOT_PW)
    ok("says that an admin is more than the agent needs", r.returncode == 0 and f"is an admin of {NAME}" in r.stdout, r)
    CONF.write_text(before)
    for what, more, says in (
        ("a wrong password", {"secret": "something else"}, "does not match"), ("a user that isn't there", {"key": "nobody"}, "does not exist"),
        ("a bucket that this user may not open", {"bucket": "private"}, "policy of that user"), ("a bucket that isn't there", {"bucket": "nothing"}, "Is there such a bucket"),
        ("plain http without saying so", {"near": ()}, "https"),
    ):
        r = add("wrong", **more)
        ok(f"notices {what}", r.returncode != 0 and says in r.stdout + r.stderr and '"wrong"' not in CONF.read_text() and SECRET not in r.stdout + r.stderr, r)
    ok("trying it leaves nothing behind", not there(), there())


def keys():
    a, w, n = use("photos"), use("photos", "write"), use("north", "write")
    c, cw, cn = a["credentials"], w["credentials"], n["credentials"]
    ok("the key has all that a program needs", re.fullmatch(r"pintu\w{15}", c["access_key"]) and c["password"] and c["endpoint"] == AT and c["region"] == "us-east-1" and c["database"] == "photos", c)
    ok("with read, people list and download", files(c, "GET", "photos", list_type="2")[0] == 200 and files(c, "GET", "photos", "2026/north/a.txt") == (200, "tea"), files(c, "GET", "photos", "2026/north/a.txt"))
    ok("but can't upload or delete", {files(c, "PUT", "photos", "x.txt", b"x")[0], files(c, "DELETE", "photos", "2026/north/a.txt")[0]} == {403})
    ok("with write they can", files(cw, "PUT", "photos", "new.txt", b"rice")[0] == 200 and files(cw, "GET", "photos", "new.txt")[1] == "rice" and files(cw, "DELETE", "photos", "new.txt")[0] == 204)
    ok("no other bucket opens, also not one that the agent has", {files(cw, "GET", b, x)[0] for b, x in (("papers", "b.txt"), ("private", "b.txt"))} | {files(cw, "GET", "papers", list_type="2")[0]} == {403})
    ok("a folder opens", files(cn, "GET", "photos", "2026/north/a.txt")[0] == 200 and files(cn, "GET", "photos", list_type="2", prefix="2026/north/")[0] == 200 and files(cn, "PUT", "photos", "2026/north/c.txt", b"c")[0] == 200)
    ok("and nothing outside of it", {files(cn, "GET", "photos", "2026/south/a.txt")[0], files(cn, "PUT", "photos", "d.txt", b"x")[0], files(cn, "GET", "photos", list_type="2")[0]} == {403})
    seen = there()
    ok("the server shows whose keys these are", {(i, k["name"]) for i, k in seen.items()} == {(x["access_key"], x["username"]) for x in (c, cw, cn)} and re.fullmatch(r"pintu_budi_read_\d+", c["username"]), seen)
    k = seen[c["access_key"]]
    until = {t for s in k["policy"]["Statement"] if s["Effect"] == "Allow" for t in s["Condition"]["DateLessThan"]["aws:CurrentTime"]}
    seconds = [datetime.strptime(t, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() for t in until]
    ok("the key ends by itself, too", len(seconds) == 1 and abs(seconds[0] - a["expires_at"] / 1000) < 3 and k["expiration"][:4] >= "2026", k)

    # Someone turns the key against the server.
    ok("mc accepts the key", mc("alias", "set", "budi", "http://127.0.0.1:9000", cw["access_key"], cw["password"])[0])
    write("/tmp/all.json", {"Version": "2012-10-17", "Statement": [{"Effect": "Allow", "Action": ["s3:*"], "Resource": ["arn:aws:s3:::*"]}]})
    for what, cmd in (
        ("make another key, without an end", ("admin", "accesskey", "create", "budi/", "--access-key", "forever", "--secret-key", "forever-and-ever")),
        ("allow itself more", ("admin", "accesskey", "edit", "budi/", cw["access_key"], "--policy", "/tmp/all.json")),
        ("see the keys of others", ("admin", "accesskey", "ls", "budi/")), ("change the password of the agent", ("admin", "user", "add", "budi", "agent", "a-new-password")),
        ("make a user", ("admin", "user", "add", "budi", "mallory", "a-new-password")),
    ):
        good, text = mc(*cmd)
        ok(f"it can't {what}", not good and "ERROR" in text, text)
    ok("and all is as it was", set(there()) == set(seen), there())
    # The end that MinIO itself watches over, with the very policy that pintu made.
    soon = json.loads(json.dumps(k["policy"]).replace(until.pop(), datetime.fromtimestamp(time.time() + 3, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")))
    write("/tmp/soon.json", soon)
    mc("alias", "set", "agent", "http://127.0.0.1:9000", "agent", SECRET)
    good, text = mc("admin", "accesskey", "create", "agent/", "--access-key", "short", "--secret-key", "short-lived-key", "--policy", "/tmp/soon.json")
    s = {**c, "access_key": "short", "password": "short-lived-key"}
    first = files(s, "GET", "photos", "2026/north/a.txt")[0]
    ok("a key whose time is up opens nothing, even if nobody removes it", first == 200 and wait(lambda: files(s, "GET", "photos", "2026/north/a.txt")[0] == 403 and files(s, "GET", "photos", list_type="2")[0] == 403, 8), (good, text, first))
    mc("admin", "accesskey", "rm", "agent/", "short")
    end(a, w, n)
    ok("once ended, all are gone", wait(lambda: not there(), 10) and {files(x, "GET", "photos", "2026/north/a.txt")[0] for x in (c, cw, cn)} == {403}, there())


def trouble(ag):
    a, b = use("photos"), use("papers")
    mc("admin", "accesskey", "rm", "it", a["credentials"]["access_key"])
    end(a)
    ok("a key that someone else removed is no trouble", wait(lambda: not any(x["id"] == a["id"] for x in anna.get("/access?scope=now")[1]), 10), anna.get("/access?scope=now"))
    docker("pause", box)
    end(b)
    said = wait(lambda: next((x["error"] for x in anna.get("/access?scope=now")[1] if x["id"] == b["id"] and x["error"]), None), 25)
    s, r = budi.post("/access", {"grant_id": grants["photos", "read"]["id"]})
    docker("unpause", box)
    ok("when the server doesn't answer, that is a clear error", said and NAME in said and s == 409 and NAME in json.dumps(r) and SECRET not in json.dumps(r), (said, s, r))
    ok("and the keys go once it does", wait(lambda: not there(), 90, 1), there())
    a = use("photos")
    ag.kill()
    ag.wait()
    end(a)
    ok("without the agent, the key stays for now", len(there()) == 1, there())
    ag = agent()
    ok("when it is back, it knows which one to remove", wait(lambda: not there(), 30), there())
    a = use("photos")
    c = a["credentials"]
    log = "".join(f.read_text(errors="replace") for f in TMP.glob("*.log")) + json.dumps(anna.get("/audit")[1]) + json.dumps(anna.get("/resources")[1])
    ok("nobody writes a secret down", all(x not in log for x in (c["password"], SECRET)) and all(c["password"] not in f.read_text(errors="replace") for f in STATE.rglob("*") if f.is_file()))
    end(a)
    ok("in the end nothing is left", wait(lambda: not there(), 15), there())


try:
    print(f"== {NAME}")
    box, port = container(KIND, image(KIND), 9000, env=("MINIO_ROOT_USER=root", f"MINIO_ROOT_PASSWORD={ROOT_PW}"), cmd=("server", "/data"))
    AT = f"http://127.0.0.1:{port}"
    assert wait(lambda: mc("alias", "set", "it", "http://127.0.0.1:9000", "root", ROOT_PW)[0], 40), "it does not start"
    mc("mb", "it/photos", "it/papers", "it/private")
    for path, text in (("photos/2026/north/a.txt", "tea"), ("photos/2026/south/a.txt", "salt"), ("papers/b.txt", "b"), ("private/b.txt", "b")):
        assert mc("pipe", f"it/{path}", text=text)[0]
    write("/tmp/agent.json", POLICY)
    for cmd in (("policy", "create", "it", "agent", "/tmp/agent.json"), ("user", "add", "it", "agent", SECRET), ("policy", "attach", "it", "agent", "--user", "agent")):
        good, text = mc("admin", *cmd)
        assert good, text
    spawn([BIN, "server", "--data", DATA, "--listen", f"127.0.0.1:{PORT}"], "server")
    assert wait(lambda: urllib.request.urlopen(URL + "/health").status == 200), "the server does not start"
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
    adding()
    found = agent()
    res = wait(lambda: (x := {r["name"]: r for r in budi.get("/resources")[1]}) and len(x) == 3 and all(r["online"] for r in x.values()) and x, 15)
    ok("people see them, with the right logo", res and {r["brand"] for r in res.values()} == {KIND}, res)
    uid = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Budi")
    for r in res.values():
        for level in ("read", "write"):
            s, x = anna.post("/grants", {"user_id": uid, "resource": r["id"], "level": level, "minutes": 60})
            assert s == 200, x
    grants = {(g["resource"]["name"], g["level"]): g for g in budi.get("/grants")[1]}
    keys()
    trouble(found)
except Exception as e:
    ok("the test runs through", False, traceback.format_exc() + str(getattr(e, "stderr", None) or ""))
finally:
    done()
