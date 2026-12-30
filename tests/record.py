#!/usr/bin/env python3
"""Recording what people do on a server: with a real sshd, and also when something goes wrong. Needs no Docker.
Runs its three parts at the same time. For only one of them: tests/record.py terminal"""
import concurrent.futures, fcntl, getpass, json, os, pty, re, select, shlex, shutil, signal, struct, subprocess, sys, termios, time, traceback
from lib import *

PARTS = ["terminal", "files", "trouble"]
if len(sys.argv) < 2:
    with concurrent.futures.ThreadPoolExecutor() as ex:
        good = True
        for r in ex.map(lambda p: subprocess.run([sys.executable, __file__, p], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True), PARTS):
            print(r.stdout, flush=True)
            good = good and r.returncode == 0
    shutil.rmtree(TMP, ignore_errors=True)
    sys.exit(0 if good else 1)
PART = sys.argv[1]

URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW = "a long enough password"
DATA, STATE, CONF, HOME = TMP / "data", TMP / "agent", TMP / "agent.toml", TMP / "budi"
SHELF = STATE / "recordings"
me = getpass.getuser()
# So that it can be found among everything else that runs here.
LONG = 100000 + os.getpid()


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


class Terminal:
    """Someone at a keyboard."""

    def __init__(self, *args, cols=90, rows=25):
        self.pid, self.fd = pty.fork()
        if not self.pid:
            os.environ.update(PINTU_HOME=str(HOME), PINTU_NO_BROWSER="1", TERM="xterm")
            os.execv(BIN, [BIN, *args])
        self.size(cols, rows)
        self.seen = ""

    def size(self, cols, rows):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def until(self, what, seconds=15):
        """Read on until `what` comes, and forget everything up to there."""
        end = time.time() + seconds
        while what not in self.seen and time.time() < end:
            if select.select([self.fd], [], [], 0.2)[0]:
                try:
                    self.seen = self.seen[-2000:] + os.read(self.fd, 65536).decode(errors="replace")
                except OSError:
                    break
        good = what in self.seen
        self.seen = self.seen.split(what, 1)[1] if good else self.seen
        return good

    def type(self, text):
        os.write(self.fd, text.encode())

    def over(self, seconds=15):
        def gone():
            try:
                if select.select([self.fd], [], [], 0)[0]:
                    os.read(self.fd, 65536)
            except OSError:
                pass
            return os.waitpid(self.pid, os.WNOHANG)[0]
        return wait(gone, seconds)


try:
    print("Setting up")
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(TMP / "hostkey")], check=True)
    srv = server()
    anna, budi, cici = Http(URL), Http(URL), Http(URL)
    link = subprocess.run([BIN, "server", "--data", str(DATA), "--listen", f"127.0.0.1:{PORT}", "setup-link"], capture_output=True, text=True).stdout.strip()
    s, r = anna.post("/auth/setup", {"code": link.split("#")[1], "email": "anna@example.com", "name": "Anna", "password": PW, "url": URL})
    assert s == 200, r
    anna.enroll()
    for who, name in ((budi, "Budi"), (cici, "Cici")):
        s, r = anna.post("/invites", {"emails": [f"{name.lower()}@example.com"], "role": "member"})
        who.post("/auth/join", {"token": r["invited"][0]["link"].split("#")[1], "name": name, "password": PW})
        who.enroll()
    s, r = anna.post("/rules", {"name": "Quick", "steps": [], "max_minutes": 240, "permanent": True, "otp_use": False, "otp_approve": False, "codes": False, "is_default": True})
    assert s == 200, r
    s, t = anna.post("/agents/token")
    assert agentcmd("join", URL, "--name", "prod-1", "--token", t["token"]).returncode == 0

    sshport = free_port()
    r = agentcmd("add", "--name", "web-1", "--kind", "ssh", "--address", f"127.0.0.1:{sshport}", "--levels", me, "--record", "--force")
    ok("a server is added with --record", r.returncode == 0 and "record = true" in CONF.read_text(), r.stderr)
    r = agentcmd("add", "--name", "web-2", "--kind", "ssh", "--address", f"127.0.0.1:{sshport}", "--levels", me, "--force")
    ok("a script that doesn't say it gets no recording", r.returncode == 0 and CONF.read_text().count("record = true") == 1, r.stderr)
    key = " ".join((TMP / "hostkey.pub").read_text().split()[:2])
    CONF.write_text(CONF.read_text().replace('name = "web-1"', f'name = "web-1"\nhost_keys = ["{key}"]'))
    (TMP / "nobody.pub").write_text(key + "\n")
    trust = (TMP / "ca.pub")
    trust.write_text((TMP / "nobody.pub").read_text() if PART == "terminal" else agentcmd("trust-ssh", "--print").stdout)
    (TMP / "sshd_config").write_text(f"Port {sshport}\nListenAddress 127.0.0.1\nHostKey {TMP}/hostkey\nPidFile none\nTrustedUserCAKeys {trust}\nAuthorizedKeysFile none\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nLogLevel VERBOSE\nSubsystem sftp internal-sftp\n")
    spawn(["/usr/sbin/sshd", "-D", "-e", "-f", TMP / "sshd_config"], "sshd")
    ag = agent()
    things = wait(lambda: (x := {r["name"]: r for r in budi.get("/resources")[1]}) and len(x) == 2 and all(r["online"] for r in x.values()) and x, 15)
    ok("people see beforehand that it is recorded", things["web-1"]["recorded"] and not things["web-2"]["recorded"], things)
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    s, r = budi.post("/cli/confirm", {"code": code})
    assert s == 200 and login.wait(15) == 0, r
    r = cli(HOME, "request", "web-1", me, "--for", "4h", "--reason", "test")
    assert "You have access" in r.stdout, r.stderr
    ok("the command line says it too", "What you do there is recorded" in r.stdout, r.stdout)

    def recs(who=None, q=""):
        s, r = (who or anna).get(f"/recordings{q}")
        assert s == 200, r
        return r

    def newest(before, seconds=15):
        """The next recording that comes in after `before`, with its events."""
        r = wait(lambda: (x := max(recs(), key=lambda r: r["id"], default=None)) and x["id"] > before and x, seconds)
        assert r, f"nothing came in after {before}: " + (TMP / "agent.log").read_text()[-800:] + (TMP / "server.log").read_text()[-800:]
        s, text = budi.get(f"/recordings/{r['id']}/cast")
        assert s == 200, text
        lines = [json.loads(l) for l in text.splitlines()]
        return r, lines[0], [tuple(e[1:]) for e in lines[1:]]

    last = lambda: max((r["id"] for r in recs()), default=0)
    said = lambda ev, code="o": "".join(t for c, t in ev if c == code)

    if PART == "terminal":
        print("\nOne command")
        r = cli(HOME, "ssh", "web-1", "true")
        ok("without its trust, the server says what is missing", r.returncode != 0 and "trust-ssh" in r.stderr, r.stderr)
        trust.write_text(agentcmd("trust-ssh", "--print").stdout)
        r = cli(HOME, "ssh", "web-1", "echo out; echo err >&2; exit 7")
        ok("it works like any other", (r.returncode, r.stdout) == (7, "out\n") and "err" in r.stderr, (r.returncode, r.stdout, r.stderr))
        ok("and says that it is recorded", "What you do on web-1 is recorded" in r.stderr, r.stderr)
        m, h, ev = newest(0)
        ok("the recording has the command and what came of it", m["command"] == "echo out; echo err >&2; exit 7" and m["exit"] == 7 and m["kind"] == "command" and {"out\r\n", "err\r\n"} <= {t for _, t in ev} and ev[-1] == ("x", "7"), (m, ev))
        ok("and whose it is", m["user"]["name"] == "Budi" and m["level"] == me and h["pintu"]["who"] == "budi@example.com", (m, h))
        ok("the agent keeps nothing of it", wait(lambda: not list(SHELF.iterdir()), 5), list(SHELF.iterdir()))
        ok("sshd still writes down who it was", "pintu:budi@example.com:" in (TMP / "sshd.log").read_text())
        b = last()
        r = cli(HOME, "ssh", "web-1", "sh", input="echo from a script\n")
        m, h, ev = newest(b)
        ok("a script that is piped in is kept too", r.stdout == "from a script\n" and "echo from a script" in said(ev, "i") and "from a script" in said(ev), (r, ev))
        b = last()
        blob = os.urandom(3_000_000) + b"\0" * 9_000_000
        p = subprocess.run([BIN, "ssh", "web-1", "cat"], input=blob, capture_output=True, timeout=60, env={**os.environ, "PINTU_HOME": str(HOME)})
        ok("12 MB go there and back untouched", p.returncode == 0 and p.stdout == blob, (p.returncode, len(p.stdout), p.stderr[-300:]))
        m, h, ev = newest(b)
        ok("but aren't kept", m["size"] < 200_000 and "is not text" in said(ev), m)

        print("\nIn a terminal")
        b = last()
        t = Terminal("ssh", "web-1", "-t", "env PS1='go> ' ENV= HISTFILE= sh -i")
        ok("a shell opens", t.until("go> "), t.seen)
        t.type("echo $((40+2))\r")
        ok("it answers", t.until("42") and t.until("go> "), t.seen)
        t.type("stty -echo; printf 'Password: '; read p; stty echo; echo; echo got ${#p}\r")
        t.until("\nPassword: ", 15)  # not the one in the command itself
        t.type("hunter2-secret\r")
        ok("it can ask for a password", t.until("got 14") and t.until("go> "), t.seen)
        t.size(120, 40)
        ok("the window can change", wait(lambda: (t.type("stty size\r"), t.until("40 120", 1))[1], 8), t.seen)
        held = list(SHELF.iterdir())
        ok("nothing reaches pintu while it goes on", last() == b and len(held) == 1 and oct(held[0].stat().st_mode)[-3:] == "600", held)
        ok("the agent writes it down as it happens", wait(lambda: "40 120" in held[0].read_text(), 3))
        t.type("exit\r")
        ok("it ends", t.over())
        m, h, ev = newest(b)
        text = said(ev)
        ok("afterwards all of it is there", m["kind"] == "terminal" and m["exit"] == 0 and "echo $((40+2))" in text and "42" in text and "got 14" in text, (m, text))
        ok("but not the password", "hunter2" not in json.dumps(ev), text)
        ok("nor any other key", {c for c, _ in ev} == {"o", "m", "r", "x"} and ("r", "120x40") in ev, {c for c, _ in ev})
        marked = "".join("|" if c == "m" else x for c, x in ev if c in "om")
        ok("the end of every typed line is marked", re.search(r"echo \$\(\(40\+2\)\)\|\r\n42", marked) and "|\r\ngot 14" in marked.replace("\r\n\r\n", "\r\n"), marked)
        b = last()
        t = Terminal("ssh", "web-1", "-t", "env PS1='go> ' ENV= HISTFILE= sh -i")
        t.until("go> ")
        t.type("yes 'a line that repeats itself' | head -c 8000000; echo; echo done here\r")
        ok("a flood of output passes", t.until("\ndone here", 40), t.seen[-200:])
        t.type("exit\r")
        t.over()
        m, h, ev = newest(b)
        ok("only its beginning is kept", 4_000_000 < m["size"] < 4_400_000 and "left out here" in said(ev), m["size"])

    if PART == "files":
        print("\nFiles, and other programs")
        b = last()
        port = free_port()
        tun = subprocess.Popen([BIN, "ssh", "web-1", "--tunnel", "--port", str(port)], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
        started.append(tun)
        line = next(l for l in iter(tun.stdout.readline, "") if l.strip().startswith("ssh -p"))
        o = shlex.split(line)[3:-1]
        ssh = lambda *a, **kw: subprocess.run(["ssh", "-F", "none", "-p", str(port), *o, *a], capture_output=True, text=True, timeout=30, **kw)
        host = f"{me}@127.0.0.1"
        (TMP / "up.txt").write_text("the content of a file")
        away = TMP / "away"
        away.mkdir()
        script = f"put {TMP}/up.txt {away}/a.txt\nrename {away}/a.txt {away}/b.txt\nchmod 600 {away}/b.txt\nget {away}/b.txt {TMP}/down.txt\nrm {away}/b.txt\n-rm {away}/nothing\n"
        r = subprocess.run(["sftp", "-F", "none", "-P", str(port), *o, "-b", "-", host], input=script, capture_output=True, text=True, timeout=30)
        ok("sftp works", (TMP / "down.txt").exists() and (TMP / "down.txt").read_text() == "the content of a file" and not list(away.iterdir()), r.stderr)
        m, h, ev = newest(b)
        text = said(ev)
        ok("the recording lists what happened to which file", m["kind"] == "files" and all(x in text for x in (f"upload {away}/a.txt", f"rename {away}/a.txt to {away}/b.txt", f"rights 600 of {away}/b.txt", f"download {away}/b.txt", f"delete {away}/b.txt", f"delete {away}/nothing")) and "didn't work" in text, text)
        ok("but not what is in them", "the content of a file" not in json.dumps(ev))
        b = last()
        r = subprocess.run(["scp", "-F", "none", "-P", str(port), *o, str(TMP / "up.txt"), f"{host}:{away}/c.txt"], capture_output=True, text=True, timeout=30)
        ok("scp works", (away / "c.txt").exists(), r.stderr)
        ok("and is recorded the same way", f"upload {away}/c.txt" in said(newest(b)[2]) or f"scp -t {away}/c.txt" in newest(b)[0]["command"])

        b = last()
        mux = ["-o", f"ControlPath=/tmp/pintu-{os.getpid()}", "-o", "ControlMaster=auto", "-o", "ControlPersist=20"]
        a = subprocess.Popen(["ssh", "-F", "none", "-p", str(port), *o, *mux, host, "echo one; sleep 2; echo two"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        a.stdout.readline()
        r = ssh(*mux, host, "echo three")
        ok("two windows share a connection", r.stdout == "three\n" and a.communicate(timeout=20)[0] == "two\n", r.stderr)
        ok("and get a recording each", wait(lambda: last() >= b + 2, 10) and [x["command"] for x in recs()[:2]] == ["echo three", "echo one; sleep 2; echo two"], recs()[:2])
        ssh("-O", "exit", *mux, host)

        print("\nWays around it")
        web = free_port()
        r = ssh("-o", "ExitOnForwardFailure=yes", "-R", f"{web}:127.0.0.1:{PORT}", host, "true")
        ok("no port from there to here", r.returncode != 0 and "forward" in r.stderr, r.stderr)
        f = subprocess.Popen(["ssh", "-F", "none", "-p", str(port), *o, "-N", "-L", f"{web}:127.0.0.1:{PORT}", host], stderr=subprocess.PIPE, text=True)
        started.append(f)
        def through():
            with socket.create_connection(("127.0.0.1", web), 2) as c:
                c.settimeout(5)
                try:
                    c.sendall(b"GET /health HTTP/1.0\r\n\r\n")
                    return c.recv(100)
                except ConnectionError:
                    return b""
        wait(lambda: socket.create_connection(("127.0.0.1", web), 1).close() or True, 8)
        ok("and none from here to there", through() == b"")
        stop(f)
        direct = lambda *a: subprocess.run(["ssh", "-F", "none", "-p", str(sshport), *o, "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", *a, host, "echo in"], capture_output=True, text=True, timeout=20)
        r = direct()
        ok("the key doesn't open the server without the agent", r.returncode != 0 and "in" not in r.stdout.split(), r.stdout)
        ok("and there is no certificate to take", not list((HOME / "ssh").rglob("*cert*")), list((HOME / "ssh").rglob("*")))
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(TMP / "eve")], check=True)
        r = subprocess.run(["ssh", "-F", "none", "-p", str(port), "-i", str(TMP / "eve"), "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", host, "true"], capture_output=True, text=True, timeout=30)
        ok("another key doesn't get in through the tunnel", r.returncode != 0 and "Permission denied" in r.stderr, r.stderr)
        r = ssh("root@127.0.0.1", "true")
        ok("and nobody becomes another user", r.returncode != 0 and "Permission denied" in r.stderr, r.stderr)
        tun.send_signal(signal.SIGINT)
        tun.wait(15)

        print("\nWho may look")
        n = last()
        ok("people see their own", {x["user"]["name"] for x in recs(budi)} == {"Budi"} and budi.get(f"/recordings/{n}")[0] == 200)
        ok("and nobody else's", recs(cici) == [] and cici.get(f"/recordings/{n}")[0] == 404 and cici.get(f"/recordings/{n}/cast")[0] == 404)
        ok("a stranger sees nothing", Http(URL).get("/recordings")[0] == 401 and Http(URL).get(f"/recordings/{n}/cast")[0] == 401)
        seen = lambda: [l for l in anna.get("/audit?about=recording")[1] if l["action"] == "recording.view"]
        ok("looking at their own is nobody's business", seen() == [], seen())
        s, text = anna.get(f"/recordings/{n}/cast")
        ok("an admin's look is written down", s == 200 and len(seen()) == 1 and seen()[0]["who"] == "Anna" and "what Budi did on web-1" in seen()[0]["text"], seen())
        ok("the audit log has the fingerprint", any(hashlib.sha256(text.encode()).hexdigest() in l["text"] for l in anna.get("/audit?about=recording")[1]))
        # As if the oldest had been handed over last.
        def shift(by):
            with Database(DATA) as db:
                db.execute("UPDATE recordings SET started_at=started_at+? WHERE id=?", (by, n))
        shift(-3600000)
        every, page = recs(), recs(q="?limit=2")
        while page and len(more := recs(q=f"?limit=2&before={page[-1]['id']}")):
            page += more
        ok("the list goes by when it happened, page by page", page == every and [r["started_at"] for r in every] == sorted((r["started_at"] for r in every), reverse=True) and every[-1]["id"] == n and len(every) > 2, [r["id"] for r in page])
        shift(3600000)
        used = anna.get("/settings")[1]["recordings"]
        ok("the settings say how much space they take", used["count"] == len(recs()) and 0 < used["bytes"] < 100_000, used)
        ok("they can be found", len(recs(q="?kind=files")) == 2 and recs(q="?q=nobody") == [] and recs(q="?q=web-1&limit=1") == recs()[:1] and len(recs(q=f"?access={recs()[0]['access']}")) >= 1)
        raw = (DATA / "pintu.db").read_bytes() + b"".join(x.read_bytes() for x in DATA.glob("*wal*"))
        ok("the database gives nothing away", b"echo three" not in raw and b"b.txt" not in raw)

    if PART == "trouble":
        print("\nWhen something goes wrong")
        b = last()
        t = Terminal("ssh", "web-1", "-t", f"echo off we go; exec sleep {LONG}")
        t.until("off we go")
        pid = lambda: subprocess.run(["pgrep", "-f", f"^sleep {LONG}$"], capture_output=True, text=True).stdout.split()
        ok("something runs", wait(pid, 8))
        x = [a for a in anna.get("/access?scope=now")[1]][0]
        s, r = anna.post(f"/access/{x['id']}/end")
        ok("when an admin ends it, it stops at once", s == 200 and wait(lambda: not pid(), 8) and t.over(), pid())
        m, h, ev = newest(b)
        ok("and the recording says that it was cut off", m["exit"] is None and ev[-1] == ("x", ""), (m, ev))

        b = last()
        t = Terminal("ssh", "web-1", "-t", f"echo before the crash; sleep {LONG}")
        t.until("before the crash", 10)
        time.sleep(0.3)
        ag.kill(); ag.wait()
        with open(next(SHELF.iterdir()), "a") as f:
            f.write('[9.5,"o","ha')
        t.over()
        ag = agent()
        m, h, ev = newest(b)
        ok("after a crash of the agent it comes in later", "before the crash" in said(ev) and m["exit"] is None and wait(lambda: not list(SHELF.iterdir()), 5), (m, ev))

        b = last()
        t = Terminal("ssh", "web-1", "-t", f"echo without a server; sleep {LONG}")
        t.until("without a server", 10)
        stop(srv)
        ok("when the server goes, the session goes", t.over(40) and wait(lambda: not pid(), 10), pid())
        ok("the agent holds on to it", len(list(SHELF.iterdir())) == 1)
        srv = server()
        ok("and hands it over when the server is back", "without a server" in said(newest(b, 60)[2]))

        os.chmod(SHELF, 0o500)
        b = last()
        r = cli(HOME, "ssh", "web-1", "echo unseen")
        os.chmod(SHELF, 0o700)
        ok("what can't be written down doesn't happen", r.returncode != 0 and "unseen" not in r.stdout and "can't write the recording" in r.stderr, (r.stdout, r.stderr))

        c = CONF.read_text()
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(TMP / "other")], check=True)
        CONF.write_text(c.replace(key, " ".join((TMP / "other.pub").read_text().split()[:2])))
        ok("a server that shows another host key is not trusted", wait(lambda: "host key" in (r := cli(HOME, "ssh", "web-1", "true")).stderr and r.returncode != 0, 12, 1))
        CONF.write_text(c)
        ok("with the right one it is", wait(lambda: cli(HOME, "ssh", "web-1", "true").returncode == 0, 12, 1))

        print("\nKeeping them")
        s, r = anna.put("/settings", {"keep_recordings": 9999})
        ok("the time to keep them has a limit", s == 400, r)
        s, r = anna.put("/settings", {"keep_recordings": 30})
        ok("it can be set", s == 200 and anna.get("/settings")[1]["keep_recordings"] == 30, r)
        wait(lambda: not list(SHELF.iterdir()), 5)
        stop(srv)
        n = subprocess.run([BIN, "server", "--data", str(DATA), "backup", str(TMP / "copy.db")], capture_output=True, text=True)
        # Putting it back takes the copy and the key.
        back = TMP / "back"
        back.mkdir()
        (TMP / "copy.db").rename(back / "pintu.db")
        shutil.copy(DATA / "pintu.key", back)
        with Database(back) as db:
            copied = db.execute("SELECT COUNT(*) FROM recordings")[0][0]
        with Database(DATA) as db:
            count = db.execute("SELECT COUNT(*) FROM recordings")[0][0]
            ok("a backup has them too", copied == count >= 4, n.stderr)
            (old,), (bad,) = db.execute("SELECT id FROM recordings ORDER BY id LIMIT 2")
            db.execute("UPDATE recordings SET ended_at=ended_at-31*86400000 WHERE id=?", (old,))
            db.execute("UPDATE recordings SET data=(SELECT data FROM recordings ORDER BY id DESC LIMIT 1) WHERE id=?", (bad,))
        srv = server()
        ok("what is older is deleted", wait(lambda: old not in [x["id"] for x in recs()], 5) and len(recs()) == count - 1)
        ok("and the audit log says so", any(l["action"] == "recording.forget" for l in anna.get("/audit?about=recording")[1]))
        ok("one that was swapped in the file is not shown", anna.get(f"/recordings/{bad}/cast")[0] == 500)
except Exception:
    ok("the test ran to its end", False, traceback.format_exc())
done()
