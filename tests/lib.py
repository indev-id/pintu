"""What the tests share. Only the standard library, docker and the pintu binary are needed."""
import base64, hashlib, hmac, json, os, pathlib, shutil, socket, struct, subprocess, sys, tempfile, threading, time, urllib.error, urllib.parse, urllib.request
from datetime import datetime, timezone

ROOT = pathlib.Path(__file__).resolve().parent.parent
BIN = os.environ.get("PINTU_BIN", str(ROOT / "target/debug/pintu"))
TMP = pathlib.Path(tempfile.mkdtemp(prefix="pintu-test-"))
RUN = f"pintu-test-{os.getpid()}"
started, containers, passed, failed = [], [], [], []


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def ok(name, good, detail=""):
    (passed if good else failed).append(name)
    print(f"  {'ok    ' if good else 'FAILED'}  {name}" + ("" if good else f"\n          {str(detail)[:1500]}"), flush=True)
    return good


def wait(f, seconds=20, every=0.2):
    end = time.time() + seconds
    while time.time() < end:
        try:
            r = f()
            if r:
                return r
        except Exception:
            pass
        time.sleep(every)
    return None


def spawn(args, name, env=None, **kw):
    log = open(TMP / f"{name}.log", "ab")
    p = subprocess.Popen([str(a) for a in args], stdout=kw.pop("stdout", log), stderr=log, env={**os.environ, **(env or {})}, **kw)
    started.append(p)
    return p


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(8)
        except subprocess.TimeoutExpired:
            p.kill()


def docker(*a, check=True, **kw):
    return subprocess.run(["docker", *map(str, a)], capture_output=True, text=True, check=check, **kw)


# What a container calls this machine. Docker on a Mac knows the name already, Docker on Linux has to be told.
HOST = "host.docker.internal"
LINUX = sys.platform == "linux"


def container(name, image, port, *args, env=(), cmd=()):
    """Start one of our own and give back the port on this machine."""
    full, here = f"{RUN}-{name}", free_port()
    known = ("--add-host", f"{HOST}:host-gateway") if LINUX else ()
    docker("run", "-d", "--rm", "--name", full, "-p", f"127.0.0.1:{here}:{port}", *known, *[x for e in env for x in ("-e", e)], *args, image, *cmd)
    containers.append(full)
    return full, here


def certificates(folder, **hosts):
    """An authority of our own in ca.pem, and for each name a certificate that it signed for that address."""
    folder.mkdir()

    def openssl(*a):
        subprocess.run(["openssl", *a], check=True, capture_output=True, cwd=folder)

    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2", "-subj", "/CN=test-ca", "-addext", "basicConstraints=critical,CA:TRUE")
    for name, host in hosts.items():
        (folder / f"{name}.ext").write_text(f"subjectAltName=IP:{host}\nbasicConstraints=CA:FALSE\n")
        openssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", f"{name}.key", "-out", f"{name}.csr", "-subj", f"/CN={name}")
        openssl("x509", "-req", "-in", f"{name}.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "2", "-extfile", f"{name}.ext", "-out", f"{name}.pem")
        (folder / f"{name}.both").write_text((folder / f"{name}.key").read_text() + (folder / f"{name}.pem").read_text())


class Database:
    """The database file is encrypted, so whoever looks into it goes through pintu. Everything counts once it is closed."""

    def __init__(self, folder):
        self.folder = folder

    def __enter__(self):
        self.p = subprocess.Popen([BIN, "server", "--data", str(self.folder), "sql"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        return self

    def execute(self, sql, values=()):
        """The rows, each of them a list."""
        return self.ask(sql, values)["rows"]

    def add(self, sql, values=()):
        """The number of the new row."""
        return self.ask(sql, values)["id"]

    def ask(self, sql, values):
        try:
            self.p.stdin.write(json.dumps([sql, *values]) + "\n")
            self.p.stdin.flush()
            return json.loads(self.p.stdout.readline())
        except (ValueError, OSError):
            raise RuntimeError(self.p.communicate()[1].strip()) from None

    def __exit__(self, kind, *_):
        if kind:
            self.p.kill()
            self.p.wait(20)
            return
        self.p.stdin.close()
        err = self.p.stderr.read()
        if self.p.wait(20):
            raise RuntimeError(err)


def signature(secret, day, region, service, text):
    key = f"AWS4{secret}".encode()
    for part in (day, region, service, "aws4_request"):
        key = hmac.new(key, part.encode(), hashlib.sha256).digest()
    return hmac.new(key, text.encode(), hashlib.sha256).hexdigest()


def files(c, method, bucket, name="", data=b"", **query):
    """What a program does with a key for storage. Gives back the status and what came."""
    path = urllib.parse.quote(f"/{bucket}" + (f"/{name}" if name else ""))
    q = "&".join(f"{k.replace('_', '-')}={urllib.parse.quote(v, safe='-_.~')}" for k, v in sorted(query.items()))
    host, date, body = c["endpoint"].split("//")[1], datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ"), hashlib.sha256(data).hexdigest()
    names = "host;x-amz-content-sha256;x-amz-date"
    text = f"{method}\n{path}\n{q}\nhost:{host}\nx-amz-content-sha256:{body}\nx-amz-date:{date}\n\n{names}\n{body}"
    scope = f"{date[:8]}/{c['region']}/s3/aws4_request"
    sig = signature(c["password"], date[:8], c["region"], "s3", f"AWS4-HMAC-SHA256\n{date}\n{scope}\n{hashlib.sha256(text.encode()).hexdigest()}")
    r = urllib.request.Request(f"{c['endpoint']}{path}" + (f"?{q}" if q else ""), data or None, {"x-amz-date": date, "x-amz-content-sha256": body, "authorization": f"AWS4-HMAC-SHA256 Credential={c['access_key']}/{scope}, SignedHeaders={names}, Signature={sig}"}, method=method)
    try:
        with urllib.request.urlopen(r, timeout=20) as x:
            return x.status, x.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


doors = set()


def let_containers_reach(port):
    """A tunnel only listens on 127.0.0.1. On a Mac, containers get there anyway. On Linux, something has to pass it on."""
    if not LINUX or port in doors:
        return
    doors.add(port)
    gateway = docker("network", "inspect", "bridge", "-f", "{{(index .IPAM.Config 0).Gateway}}").stdout.strip()
    door = socket.create_server((gateway, port))

    def copy(a, b):
        try:
            while data := a.recv(65536):
                b.sendall(data)
        except OSError:
            pass
        # Whoever hangs up does it for both, like without anyone in between.
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def serve():
        while True:
            a, _ = door.accept()
            try:
                b = socket.create_connection(("127.0.0.1", port), 5)
            except OSError:
                a.close()
                continue
            b.settimeout(None)
            for x, y in ((a, b), (b, a)):
                threading.Thread(target=copy, args=(x, y), daemon=True).start()

    threading.Thread(target=serve, daemon=True).start()


def cleanup():
    for p in started:
        stop(p)
    if containers:
        docker("rm", "-f", *containers, check=False)
    shutil.rmtree(TMP, ignore_errors=True)


def totp(secret, shift=0):
    key = base64.b32decode(secret)
    h = hmac.new(key, struct.pack(">q", int(time.time()) // 30 + shift), hashlib.sha1).digest()
    o = h[19] & 15
    return f"{(struct.unpack('>I', h[o:o + 4])[0] & 0x7FFFFFFF) % 1_000_000:06d}"


class Http:
    """One browser."""

    def __init__(self, base):
        self.base, self.cookie, self.secret = base, None, None

    def call(self, method, path, body=None, otp=None, headers=None, bearer=None):
        h = {"content-type": "application/json", "sec-fetch-site": "same-origin", **(headers or {})}
        if self.cookie:
            h["cookie"] = self.cookie
        if bearer:
            h["authorization"] = f"Bearer {bearer}"
        if otp:
            h["x-pintu-otp"] = otp
        data = body if isinstance(body, bytes) else (None if body is None else json.dumps(body).encode())
        r = urllib.request.Request(self.base + path, method=method, data=data, headers={k: v for k, v in h.items() if v is not None})
        try:
            with urllib.request.urlopen(r, timeout=40) as x:
                status, raw, got = x.status, x.read(), x.headers
        except urllib.error.HTTPError as e:
            status, raw, got = e.code, e.read(), e.headers
        c = got.get("set-cookie")
        if c:
            self.cookie = c.split(";")[0]
        self.headers = got
        try:
            return status, json.loads(raw)
        except ValueError:
            return status, raw.decode(errors="replace")

    def get(self, path, **kw):
        return self.call("GET", "/api" + path, **kw)

    def post(self, path, body=None, **kw):
        return self.call("POST", "/api" + path, body or {}, **kw)

    def put(self, path, body, **kw):
        return self.call("PUT", "/api" + path, body, **kw)

    def delete(self, path, **kw):
        return self.call("DELETE", "/api" + path, **kw)

    def enroll(self):
        _, e = self.post("/auth/2fa")
        self.secret = e["secret"]
        s, r = self.post("/auth/2fa/confirm", {"ticket": e["ticket"], "otp": totp(self.secret)})
        assert s == 200, r
        self.recovery = r["recovery"]


def cli(home, *args, env=None, input=None, timeout=60):
    return subprocess.run([BIN, *map(str, args)], capture_output=True, text=True, input=input, timeout=timeout, env={**os.environ, "PINTU_HOME": str(home), "PINTU_NO_BROWSER": "1", **(env or {})})


def done():
    print(f"\n{len(passed)} passed, {len(failed)} failed")
    if failed:
        for f in sorted(TMP.glob("*.log")):
            print(f"\n--- {f.name}\n" + "\n".join(f.read_text(errors="replace").splitlines()[-25:]))
    cleanup()
    sys.exit(1 if failed else 0)
