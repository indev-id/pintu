#!/usr/bin/env python3
"""Files that people reach through the agent, as at Hetzner and Google, against a real server for S3 in Docker.
It stands in for both of them: neither can be tried without an account."""
import base64, http.client, re, traceback, zlib
from lib import *

SILO = "pgsty/silo:RELEASE.2026-12-26T00-00-00Z"
URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW, KEY, SECRET = "a long enough password", "the-real-key", "the-real-secret-of-the-agent"
DATA, STATE, CONF, HOME = TMP / "data", TMP / "agent", TMP / "agent.toml", TMP / "budi"
EMPTY = hashlib.sha256(b"").hexdigest()


def mc(*a, text=None):
    r = docker("exec", "-i", box, "mc", *a, input=text, check=False)
    return r.returncode == 0, r.stdout + r.stderr


def there(path):
    """What is really in the bucket, seen past pintu."""
    good, text = mc("cat", f"it/{path}")
    return text if good else None


def agentcmd(*a, **kw):
    return subprocess.run([BIN, "agent", "--config", str(CONF), "--state", str(STATE), *map(str, a)], capture_output=True, text=True, **kw)


def agent():
    n = (TMP / "agent.log").read_text().count("connected to") if (TMP / "agent.log").exists() else 0
    p = spawn([BIN, "agent", "--config", CONF, "--state", STATE, "run"], "agent")
    assert wait(lambda: (TMP / "agent.log").read_text().count("connected to") > n, 40), "the agent does not connect"
    return p


class Open:
    """`pintu connect` in a terminal of its own."""

    def __init__(self, name, level="read", *more):
        self.p = subprocess.Popen([BIN, "connect", name, "--level", level, "--json", *more], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
        started.append(self.p)
        line = self.p.stdout.readline()
        try:
            self.j = json.loads(line)
        except ValueError:
            raise AssertionError(line + self.p.stdout.read()) from None
        self.c = {"access_key": self.j["access_key"], "password": self.j["secret_key"], "endpoint": self.j["endpoint"], "region": self.j["region"]}

    def close(self):
        self.p.send_signal(2)
        return self.p.wait(15)


def ask(c, method, path, query="", body=b"", headers=None, content=None, date=None, sign=None, raw=None):
    """One request, signed like S3 wants it. `raw` is sent instead of the path that was signed."""
    host, date = c["endpoint"].split("//")[1], date or datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    h = {**{k.lower(): v for k, v in (headers or {}).items()}, "host": host, "x-amz-date": date, "x-amz-content-sha256": content or hashlib.sha256(body).hexdigest()}
    names = ";".join(sorted(h if sign is None else sign))
    q = "&".join(sorted(p if "=" in p else p + "=" for p in query.split("&") if p))
    text = f"{method}\n{path}\n{q}\n" + "".join(f"{n}:{' '.join(str(h[n]).split())}\n" for n in names.split(";")) + f"\n{names}\n{h['x-amz-content-sha256']}"
    scope = f"{date[:8]}/{c['region']}/s3/aws4_request"
    sig = signature(c["password"], date[:8], c["region"], "s3", f"AWS4-HMAC-SHA256\n{date}\n{scope}\n{hashlib.sha256(text.encode()).hexdigest()}")
    h["authorization"] = f"AWS4-HMAC-SHA256 Credential={c['access_key']}/{scope}, SignedHeaders={names}, Signature={sig}"
    if callable(body):
        body = body(sig, date, scope)
    return plain(host, method, (raw or path) + (f"?{query}" if query else ""), h, body)


def plain(host, method, at, headers, body=b""):
    con = http.client.HTTPConnection(host, timeout=30)
    try:
        con.putrequest(method, at, skip_host=True, skip_accept_encoding=True)
        for k, v in headers.items():
            con.putheader(k, v)
        if "content-length" not in headers and (body or method in ("PUT", "POST")):
            con.putheader("content-length", str(len(body)))
        con.endheaders()
        try:
            con.send(body)
        except OSError:
            pass  # It may say no before all of it is there.
        r = con.getresponse()
        return r.status, r.read(), dict((k.lower(), v) for k, v in r.getheaders())
    finally:
        con.close()


def chunks(c, data, size=65536, sign=True, trailer=None, spoil=None):
    """An upload in pieces, the way most programs send files."""
    def make(before, date, scope):
        out, parts = b"", [data[i:i + size] for i in range(0, len(data), size)] + [b""]
        for i, part in enumerate(parts):
            text = f"AWS4-HMAC-SHA256-PAYLOAD\n{date}\n{scope}\n{before}\n{EMPTY}\n{hashlib.sha256(part).hexdigest()}"
            before = signature(c["password"], date[:8], c["region"], "s3", text)
            mine = "0" * 64 if spoil == i else before
            out += f"{len(part):x}{f';chunk-signature={mine}' if sign else ''}\r\n".encode() + (part + b"\r\n" if part else b"")
        return out + (f"{trailer}\r\n" if trailer else "").encode() + b"\r\n"
    return make


def upload(c, path, data, sign=True, trailer=None, says=None, **kw):
    word = ("STREAMING-AWS4-HMAC-SHA256-PAYLOAD" if sign else "STREAMING-UNSIGNED-PAYLOAD") + ("-TRAILER" if trailer else "")
    h = {"content-encoding": "aws-chunked", "x-amz-decoded-content-length": str(len(data) if says is None else says)}
    return ask(c, "PUT", path, body=chunks(c, data, sign=sign, trailer=trailer, **kw), headers=h | ({"x-amz-trailer": trailer.split(":")[0]} if trailer else {}), content=word)


def adding():
    def add(name, kind="hetzner", key=KEY, secret=SECRET, bucket="photos", more=("--region", "fsn1"), near=("--tls", "off")):
        return agentcmd("add", "--kind", kind, "--name", name, "--levels", "read,write", "--bucket", bucket, "--key", key, "--endpoint", AT, *near, *more, env={**os.environ, "PINTU_STORAGE_SECRET": secret})

    for name, kw in (("photos", {}), ("north", {"more": ("--region", "fsn1", "--folder", "2026/north/")}), ("reports", {"kind": "gcs", "bucket": "reports", "more": ()})):
        r = add(name, **kw)
        ok(f"adds {name}", r.returncode == 0 and "opens the bucket" in r.stdout + r.stderr, r)
    for what, kw, says in (
        ("a wrong secret", {"secret": "nope"}, "can't open the bucket"), ("a bucket that isn't there", {"bucket": "nothing"}, "no bucket called nothing"), ("a missing location", {"more": ()}, "Location: fsn1, nbg1 or hel1"),
        ("plain http without saying so", {"near": ()}, "https"), ("a folder with a way out", {"more": ("--region", "fsn1", "--folder", "2026/../")}, "can't have . or .."), ("a place for making keys", {"more": ("--region", "fsn1", "--api", AT)}, "leave api out"),
    ):
        r = add("wrong", **kw)
        ok(f"notices {what}", r.returncode != 0 and says in r.stdout + r.stderr and '"wrong"' not in CONF.read_text() and SECRET not in r.stdout + r.stderr, r)


def reading():
    a = Open("photos")
    c = a.c
    ok("connect opens an address on this computer", re.fullmatch(r"http://127\.0\.0\.1:\d+", c["endpoint"]) and re.fullmatch(r"pintu_budi_read_\d+", c["access_key"]) and re.fullmatch("[0-9a-f]{64}", c["password"]) and a.j["bucket"] == "photos", a.j)
    s, b, h = ask(c, "GET", "/photos", "list-type=2&prefix=2026%2F")
    ok("with read, people list", s == 200 and b.count(b"<Key>") == 3 and b"2026/north/a.txt" in b, (s, b))
    s, b, h = ask(c, "GET", "/photos/2026/north/a.txt")
    ok("and download", (s, b) == (200, b"tea") and h.get("etag") and h["content-length"] == "3", (s, b, h))
    s, b, h = ask(c, "HEAD", "/photos/2026/north/a.txt")
    ok("and look how large a file is", s == 200 and b == b"" and h["content-length"] == "3", (s, b, h))
    s, b, h = ask(c, "GET", "/photos/2026/north/a.txt", headers={"range": "bytes=1-2"})
    ok("and get a part of it", (s, b) == (206, b"ea") and "content-range" in h, (s, b, h))
    s, b, h = ask(c, "GET", "/photos/2026/north/a.txt", headers={"if-none-match": h["etag"]})
    ok("and aren't sent what they have already", (s, b) == (304, b""), (s, b, h))
    ok("a file that isn't there is not found", ask(c, "GET", "/photos/none.txt")[0] == 404 and ask(c, "HEAD", "/photos/none.txt")[0] == 404)
    s, b, h = ask(c, "GET", "/")
    ok("they see this bucket and no other", s == 200 and re.findall(b"<Name>(.*?)</Name>", b) == [b"photos"], b)
    ok("programs find out where it is", ask(c, "GET", "/photos", "location")[:2] == (200, b'<?xml version="1.0" encoding="UTF-8"?>\n<LocationConstraint xmlns="http://s3.amazonaws.com/doc/2006-03-01/">fsn1</LocationConstraint>') and ask(c, "HEAD", "/photos")[0] == 200)
    no = {"put": ("PUT", "/photos/x.txt", "", b"x"), "delete": ("DELETE", "/photos/2026/north/a.txt"), "many": ("POST", "/photos", "delete", b"<Delete><Object><Key>2026/north/a.txt</Key></Object></Delete>"), "begin": ("POST", "/photos/x.txt", "uploads"), "uploads": ("GET", "/photos", "uploads"), "abort": ("DELETE", "/photos/x.txt", "uploadId=x")}
    got = {k: ask(c, *v)[0] for k, v in no.items()}
    ok("but can't upload or delete", set(got.values()) == {403} and there("photos/2026/north/a.txt") == "tea", got)
    ok("other buckets of the same key stay closed", {ask(c, "GET", p, q)[0] for p, q in (("/private/b.txt", ""), ("/private", "list-type=2"), ("/reports", "list-type=2"), ("/reports/b.txt", ""))} == {403})
    ok("Ctrl-C ends it", a.close() == 0, a.p)


def writing():
    a = Open("photos", "write")
    c = a.c
    for name in ("new.txt", "with space + plus & more=1?.txt", "straße/ü.txt", "a//b", "percent%2Fthing", "'quotes\" <x>.txt", "~tilde*(1)!.txt"):
        path = "/photos/" + urllib.parse.quote(name, safe="/-_.~")
        s = [ask(c, "PUT", path, body=name.encode())[0], ask(c, "GET", path)[1], ask(c, "GET", "/photos", f"list-type=2&prefix={urllib.parse.quote(name, safe='-_.~')}")[1].count(b"<Key>"), ask(c, "DELETE", path)[0], ask(c, "GET", path)[0]]
        if name == "a//b":  # This server doesn't take such a name at all.
            ok("what the server refuses comes back as its own answer", s[0] in (200, 400), s)
            continue
        ok(f"writes, reads and deletes {name}", s == [200, name.encode(), 1, 204, 404], s)
    s, b, h = ask(c, "PUT", "/photos/meta.txt", body=b"x", headers={"content-type": "text/x-tea", "x-amz-meta-from": "budi", "cache-control": "no-store", "x-amz-acl": "private", "x-amz-storage-class": "STANDARD"})
    g = ask(c, "GET", "/photos/meta.txt")[2]
    ok("keeps what a program says about a file", s == 200 and (g.get("content-type"), g.get("x-amz-meta-from"), g.get("cache-control")) == ("text/x-tea", "budi", "no-store"), (s, b, g))
    big = os.urandom(3_000_000)
    crc = "x-amz-checksum-crc32:" + base64.b64encode(struct.pack(">I", __import__("zlib").crc32(big))).decode()
    for what, kw in (("signed pieces", {}), ("signed pieces and a sum", {"trailer": crc}), ("pieces and a sum, as new programs do", {"sign": False, "trailer": crc})):
        s, b, h = upload(c, "/photos/big.bin", big, **kw)
        g = ask(c, "GET", "/photos/big.bin")
        ok(f"takes a file in {what}", s == 200 and g[1] == big and "aws-chunked" not in g[2].get("content-encoding", ""), (s, b, g[0], len(g[1]), g[2]))
    before = ask(c, "HEAD", "/photos/big.bin")[2]["etag"]
    bad = {"a wrong signature in the middle": {"spoil": 5}, "more than it said": {"says": 1000}, "less than it said": {"says": len(big) + 5}}
    got = {k: upload(c, "/photos/big.bin", big[:-1], **kw)[0] for k, kw in bad.items()}
    ok("an upload that doesn't add up changes nothing", set(got.values()) == {400} and ask(c, "HEAD", "/photos/big.bin")[2]["etag"] == before, got)
    ok("a body that was changed on the way isn't taken", ask(c, "PUT", "/photos/big.bin", body=b"abc", content=hashlib.sha256(b"abd").hexdigest())[0] in (400, 403) and ask(c, "HEAD", "/photos/big.bin")[2]["etag"] == before)
    s, b, h = ask(c, "POST", "/photos/parts.bin", "uploads")
    up = re.search(b"<UploadId>(.*?)</UploadId>", b)[1].decode()
    id = urllib.parse.quote(up, safe="-_.~")
    one, two = os.urandom(5 << 20), b"the end"
    tags = [ask(c, "PUT", "/photos/parts.bin", f"partNumber={i + 1}&uploadId={id}", body=x)[2]["etag"] for i, x in enumerate((one, two))]
    s, b, h = ask(c, "GET", "/photos/parts.bin", f"uploadId={id}")
    ok("lists the parts of an upload", s == 200 and b.count(b"<Part>") == 2 and ask(c, "GET", "/photos", "uploads")[0] == 200, b)
    done_ = "<CompleteMultipartUpload>" + "".join(f"<Part><PartNumber>{i + 1}</PartNumber><ETag>{t}</ETag></Part>" for i, t in enumerate(tags)) + "</CompleteMultipartUpload>"
    s, b, h = ask(c, "POST", "/photos/parts.bin", f"uploadId={id}", body=done_.encode())
    ok("and puts them together", s == 200 and ask(c, "GET", "/photos/parts.bin")[1] == one + two, (s, b))
    s, b, h = ask(c, "POST", "/photos/left.bin", "uploads")
    id = urllib.parse.quote(re.search(b"<UploadId>(.*?)</UploadId>", b)[1].decode(), safe="-_.~")
    ok("or throws them away", ask(c, "DELETE", "/photos/left.bin", f"uploadId={id}")[0] == 204)
    s, b, h = ask(c, "PUT", "/photos/copy.bin", headers={"x-amz-copy-source": "/photos/parts.bin"})
    ok("copies inside of the bucket", s == 200 and ask(c, "HEAD", "/photos/copy.bin")[2]["content-length"] == str(len(one + two)), (s, b))
    s, b, h = ask(c, "GET", "/photos/copy.bin", "tagging")
    ok("tells the tags of a file, which the aws command wants to know before it copies", s == 200 and b"<TagSet" in b and not ask(c, "PUT", "/photos/copy.bin", "tagging", body=b"<Tagging><TagSet/></Tagging>")[0] == 200, (s, b))
    got = {x: ask(c, "PUT", "/photos/stolen.txt", headers={"x-amz-copy-source": x})[0] for x in ("/private/b.txt", "private/b.txt", "/photos/../private/b.txt", "/photos/%2e%2e/private/b.txt", "%2Fprivate%2Fb.txt")}
    ok("but not out of another one", set(got.values()) <= {400, 403} and there("photos/stolen.txt") is None, got)
    keys = "".join(f"<Object><Key>{k}</Key></Object>" for k in ("copy.bin", "parts.bin", "meta.txt", "never.txt", "x &amp; y"))
    s, b, h = ask(c, "POST", "/photos", "delete", body=f'<Delete xmlns="http://s3.amazonaws.com/doc/2006-03-01/">{keys}</Delete>'.encode())
    ok("deletes many at once", s == 200 and b.count(b"<Deleted>") == 5 and ask(c, "GET", "/photos/copy.bin")[0] == 404, b)
    s, b, h = ask(c, "POST", "/photos", "delete", body=b"<Delete><Object><Key>big&nbsp;.bin</Key></Object></Delete>")
    ok("and nothing when it can't read a name", s == 400 and ask(c, "HEAD", "/photos/big.bin")[0] == 200, b)
    got = {k: ask(c, "PUT", "/photos/big.bin", body=b"abc", headers={"x-amz-checksum-crc32": v}, content="UNSIGNED-PAYLOAD")[0] for k, v in {"wrong": "AAAAAA==", "unreadable": "?"}.items()}
    got["at the end"], got["missing"] = upload(c, "/photos/big.bin", big[:-1], sign=False, trailer="x-amz-checksum-crc32:AAAAAA==")[0], upload(c, "/photos/big.bin", big[:-1], trailer="x-amz-checksum-sha256:")[0]
    ok("a file with a wrong checksum changes nothing", set(got.values()) == {400} and ask(c, "HEAD", "/photos/big.bin")[2]["etag"] == before, got)
    sums = {"crc32": base64.b64encode(zlib.crc32(b"abc").to_bytes(4, "big")).decode(), "sha256": base64.b64encode(hashlib.sha256(b"abc").digest()).decode()}
    got = [ask(c, "PUT", "/photos/sum.txt", body=b"abc", headers={f"x-amz-checksum-{k}": v}, content="UNSIGNED-PAYLOAD")[0] for k, v in sums.items()] + [upload(c, "/photos/sum.txt", b"abc", sign=s, trailer=f"x-amz-checksum-{k}:{v}")[0] for k, v in sums.items() for s in (True, False)]
    ok("and with a right one it arrives", set(got) == {200} and there("photos/sum.txt") == "abc", got)
    ok("a large piece without a signature goes through", ask(c, "PUT", "/photos/one.bin", body=chunks(c, huge := os.urandom(20 << 20), size=len(huge), sign=False), headers={"content-encoding": "aws-chunked", "x-amz-decoded-content-length": str(len(huge))}, content="STREAMING-UNSIGNED-PAYLOAD-TRAILER")[0] == 200 and ask(c, "GET", "/photos/one.bin")[1] == huge)
    s = ask(c, "PUT", "/photos/sum.txt", body=b"new", headers={"if-none-match": "*"})[0], ask(c, "PUT", "/photos/sum.txt", body=b"new", headers={"if-match": '"other"'})[0]
    ok("doesn't overwrite when someone says not to", s == (412, 412) and there("photos/sum.txt") == "abc", s)
    s, b, h = ask(c, "POST", "/photos/sum.txt", "uploads")
    id = urllib.parse.quote(re.search(b"<UploadId>(.*?)</UploadId>", b)[1].decode(), safe="-_.~")
    t = ask(c, "PUT", "/photos/sum.txt", f"partNumber=1&uploadId={id}", body=b"new")[2]["etag"]
    s, b, h = ask(c, "POST", "/photos/sum.txt", f"uploadId={id}", body=f"<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>{t}</ETag></Part></CompleteMultipartUpload>".encode(), headers={"if-none-match": "*"})
    ok("nor when it comes in parts", s == 412 and there("photos/sum.txt") == "abc", (s, b))
    s, b, h = ask(c, "POST", "/photos", "delete", body=b"<Delete><Object><Key>sum.txt</Key><ETag>other</ETag></Object><Object><VersionId >1</VersionId ><Key>sum.txt</Key></Object></Delete>")
    ok("nor deletes when there is a condition it can't keep", b.count(b"NotImplemented") == 2 and there("photos/sum.txt") == "abc", b)
    g = Open("reports", "write")
    tag = ask(g.c, "HEAD", "/reports/b.txt")[2]["etag"]
    s = [ask(g.c, "PUT", "/reports/b.txt", body=b"new", headers={"if-none-match": "*"})[0], ask(g.c, "PUT", "/reports/none.txt", body=b"new", headers={"if-match": "*"})[0], ask(g.c, "DELETE", "/reports/b.txt", headers={"if-match": '"other"'})[0]]
    ok("also at Google, which would ignore it", s == [412] * 3 and there("reports/b.txt") == "b" and there("reports/none.txt") is None, s)
    s = [ask(g.c, "PUT", "/reports/c.txt", body=b"c", headers={"if-none-match": "*"})[0], ask(g.c, "PUT", "/reports/b.txt", body=b"b", headers={"if-match": tag})[0]]
    ok("and writes when the condition holds", s == [200] * 2 and there("reports/c.txt") == "c", s)
    g.close()
    a.close()


def breaking():
    """Someone tries to get more than they were given."""
    a, w = Open("photos"), Open("north", "write")
    c, n, host = a.c, w.c, a.c["endpoint"].split("//")[1]
    ok("nobody gets in without the key", plain(host, "GET", "/photos?list-type=2", {"host": host})[0] == 403)
    ok("nor with a wrong one", ask({**c, "password": "x" * 64}, "GET", "/photos")[0] == 403)
    ok("nor with the one of another access", ask({**n, "endpoint": c["endpoint"]}, "GET", "/photos")[0] == 403)
    ok("nor with the real one", ask({**c, "access_key": KEY, "password": SECRET}, "GET", "/photos")[0] == 403)
    ok("nor with an old request", b"RequestTimeTooSkewed" in ask(c, "GET", "/photos", date="20260101T000000Z")[1])
    ok("nor when the host isn't signed", ask(c, "GET", "/photos", sign=["x-amz-date", "x-amz-content-sha256"])[0] == 403)
    s, b, h = ask(w.c, "PUT", "/photos/2026/north/c.txt", body=b"c", headers={"x-amz-copy-source": "/photos/2026/north/a.txt"}, sign=["host", "x-amz-content-sha256", "x-amz-date"])
    ok("nor by adding something that wasn't signed", s == 403 and b"signed too" in b, (s, b))
    day = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")

    def bomb(n):
        try:
            return plain(host, "GET", "/photos", {"host": host, "x-amz-date": day, "x-amz-content-sha256": EMPTY, "x": "a" * n, "authorization": f"AWS4-HMAC-SHA256 Credential={c['access_key']}/{day[:8]}/r/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date;{'x;' * (n // 2)}, Signature=0"})[0]
        except ConnectionError:
            return 431  # It hangs up before all of it is there, and on Linux that can be all one sees.

    got, t = [bomb(20_000), bomb(150_000)], time.time()
    ok("nor can a small request fill the memory", got[0] == 403 and got[1] == 431 and ask(c, "HEAD", "/photos")[0] == 200 and time.time() - t < 5, got)
    ok("nor by asking for something else than was signed", ask(c, "GET", "/photos/2026/north/a.txt", raw="/photos/2026/south/a.txt")[0] == 403)
    links = plain(host, "GET", f"/photos/2026/north/a.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={c['access_key']}&X-Amz-Signature=00", {"host": host})
    ok("links to share are refused", links[0] == 403 and b"links to share" in links[1], links)
    ok("a folder opens", ask(n, "GET", "/photos", "list-type=2&prefix=2026%2Fnorth%2F")[0] == 200 and ask(n, "GET", "/photos/2026/north/a.txt")[1] == b"tea" and ask(n, "PUT", "/photos/2026/north/c.txt", body=b"c")[0] == 200)
    out = {
        "read": ("GET", "/photos/2026/south/a.txt"), "write": ("PUT", "/photos/d.txt", "", b"x"), "delete": ("DELETE", "/photos/2026/south/a.txt"), "all": ("GET", "/photos", "list-type=2"), "near": ("GET", "/photos", "list-type=2&prefix=2026%2Fnort"), "old list": ("GET", "/photos", "prefix="),
        "dots": ("GET", "/photos/2026/north/../south/a.txt"), "dots%": ("GET", "/photos/2026/north/%2E%2E/south/a.txt"), "twice": ("GET", "/photos", "list-type=2&prefix=2026%2Fnorth%2F&prefix="), "uploads": ("GET", "/photos", "uploads="),
        "no folder": ("GET", "/photos/2026/north"),
    }
    got = {k: ask(n, *v)[0] for k, v in out.items()}
    ok("and nothing outside of it", set(got.values()) <= {400, 403} and there("photos/2026/south/a.txt") == "salt" and there("photos/d.txt") is None, got)
    s, b, h = ask(n, "PUT", "/photos/2026/north/s.txt", headers={"x-amz-copy-source": "/photos/2026/south/a.txt"})
    ok("also not by copying", s == 403, b)
    s, b, h = ask(n, "POST", "/photos", "delete", body=b"<Delete><Object><Key>2026/south/a.txt</Key></Object><Object><Key>2026/north/c.txt</Key></Object></Delete>")
    ok("or deleting many", b.count(b"<Error>") == 1 and b.count(b"<Deleted>") == 1 and there("photos/2026/south/a.txt") == "salt" and there("photos/2026/north/c.txt") is None, b)
    everyone = json.dumps({"Version": "2012-10-17", "Statement": [{"Effect": "Allow", "Principal": "*", "Action": "s3:GetObject", "Resource": "arn:aws:s3:::photos/*"}]}).encode()
    full = Open("photos", "write")
    more = {
        "open the bucket to everyone": ("PUT", "/photos", "policy", everyone), "read its policy": ("GET", "/photos", "policy"), "delete the bucket": ("DELETE", "/photos"), "make a bucket": ("PUT", "/another"), "keep old versions": ("PUT", "/photos", "versioning", b"<x/>"),
        "see old versions": ("GET", "/photos", "versions"), "delete a version": ("DELETE", "/photos/2026/north/a.txt", "versionId=null"), "read the rights of a file": ("GET", "/photos/2026/north/a.txt", "acl"), "change them": ("PUT", "/photos/2026/north/a.txt", "acl", b"<x/>"),
        "set rules for the bucket": ("PUT", "/photos", "lifecycle", b"<x/>"), "copy it elsewhere": ("PUT", "/photos", "replication", b"<x/>"), "be told of changes": ("PUT", "/photos", "notification", b"<x/>"), "tag a file": ("PUT", "/photos/2026/north/a.txt", "tagging", b"<x/>"), "lock a file": ("PUT", "/photos/2026/north/a.txt", "retention", b"<x/>"),
        "use the console": ("GET", "/minio/admin/v3/info"), "make keys": ("POST", "/", "", b"Action=AssumeRole&Version=2011-06-15"),
    }
    got = {k: ask(full.c, *v)[0] for k, v in more.items()}
    ok("with write, nobody can change the bucket itself", set(got.values()) <= {400, 403}, {k: v for k, v in got.items() if v not in (400, 403)})
    got = {k: ask(full.c, "PUT", "/photos/open.txt", body=b"x", headers={k: v})[0] for k, v in {"x-amz-acl": "public-read", "x-amz-grant-read": "uri=http://acs.amazonaws.com/groups/global/AllUsers", "x-amz-tagging": "a=b", "x-amz-object-lock-mode": "GOVERNANCE", "x-amz-website-redirect-location": "https://example.com", "x-goog-acl": "public-read"}.items()}
    ok("or show a file to the world", all(v == 403 for k, v in got.items() if k != "x-goog-acl"), got)
    s = plain(host, "GET", "/photos", {"host": host, "authorization": "AWS4-HMAC-SHA256 Credential=/////, SignedHeaders=;;, Signature="})[0], plain(host, "GET", "/%ff%fe", {"host": host})[0], plain(host, "BREW", "/photos/x", {"host": host})[0]
    ok("nonsense gets a plain no", set(s) <= {400, 403}, s)
    for x in (a, w, full):
        x.close()


def ending(ag):
    a = Open("photos", "write")
    c, id = a.c, a.j["access"]
    # Slow to read, so it is still on its way when the access ends.
    ask(c, "PUT", "/photos/long.bin", body=os.urandom(60 << 20))
    s = socket.create_connection(("127.0.0.1", int(c["endpoint"].rsplit(":", 1)[1])), 10)
    host, date = c["endpoint"].split("//")[1], datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    scope, names = f"{date[:8]}/{c['region']}/s3/aws4_request", "host;x-amz-content-sha256;x-amz-date"
    text = f"GET\n/photos/long.bin\n\nhost:{host}\nx-amz-content-sha256:{EMPTY}\nx-amz-date:{date}\n\n{names}\n{EMPTY}"
    sig = signature(c["password"], date[:8], c["region"], "s3", f"AWS4-HMAC-SHA256\n{date}\n{scope}\n{hashlib.sha256(text.encode()).hexdigest()}")
    s.sendall(f"GET /photos/long.bin HTTP/1.1\r\nhost: {host}\r\nx-amz-date: {date}\r\nx-amz-content-sha256: {EMPTY}\r\nauthorization: AWS4-HMAC-SHA256 Credential={c['access_key']}/{scope}, SignedHeaders={names}, Signature={sig}\r\n\r\n".encode())
    seen = len(s.recv(65536))
    stop(ag)
    ag = agent()
    b = ask(c, "GET", "/photos/2026/north/a.txt")
    ok("the key goes on working when the agent was started again", b[:2] == (200, b"tea"), b)
    s.close()
    s = socket.create_connection(("127.0.0.1", int(c["endpoint"].rsplit(":", 1)[1])), 10)
    s.sendall(f"GET /photos/long.bin HTTP/1.1\r\nhost: {host}\r\nx-amz-date: {date}\r\nx-amz-content-sha256: {EMPTY}\r\nauthorization: AWS4-HMAC-SHA256 Credential={c['access_key']}/{scope}, SignedHeaders={names}, Signature={sig}\r\n\r\n".encode())
    seen = len(s.recv(65536))
    budi.post(f"/access/{id}/end")
    time.sleep(2)
    s.settimeout(10)
    try:
        while x := s.recv(1 << 20):
            seen += len(x)
    except OSError:
        pass
    ok("ending it cuts a download off", 0 < seen < 60 << 20, seen)
    try:
        after = ask(c, "GET", "/photos/2026/north/a.txt")
    except OSError as e:
        after = (0, e)
    ok("and the key opens nothing afterwards", after[0] in (0, 403), after)
    ok("the terminal says so", a.p.wait(20) != 0 and "ended" in a.p.stdout.read())
    n = Open("north", "write")
    ok("another folder is open", ask(n.c, "GET", "/photos/2026/north/a.txt")[0] == 200)
    old = CONF.read_text()
    CONF.write_text(old.replace('folder = "2026/north/"', 'folder = "2026/south/"'))
    ok("changing the folder ends it, instead of opening the new one", n.p.wait(30) != 0 and "ended" in n.p.stdout.read())
    ok("and leaves nothing behind", wait(lambda: n.c["access_key"] not in (STATE / "accounts.json").read_text(), 10))
    CONF.write_text(old)
    docker("pause", box)
    s, r = budi.post("/access", {"grant_id": grants["photos", "read"]["id"]})
    docker("unpause", box)
    ok("when the provider doesn't answer, that is a clear error", s == 409 and "Hetzner" in json.dumps(r) and "reach" in json.dumps(r) and SECRET not in json.dumps(r), r)
    a = Open("photos")
    secret = a.c["password"]
    ask(a.c, "GET", "/photos/2026/north/a.txt")
    log = "".join(f.read_text(errors="replace") for f in TMP.glob("*.log"))
    ok("the log of the agent says who did what", re.search(r'pintu_budi_write_\d+ wrote "long.bin" in photos', log) and re.search(r'pintu_budi_read_\d+ read "2026/north/a.txt" in photos', log), log[-800:])
    log += json.dumps(anna.get("/audit")[1]) + json.dumps(anna.get("/resources")[1])
    ok("nobody writes a secret down", all(x not in log for x in (secret, SECRET, KEY)) and all(secret not in f.read_text(errors="replace") for f in STATE.rglob("*") if f.is_file()))
    a.close()


def programs():
    a = Open("reports", "write")
    port = a.c["endpoint"].rsplit(":", 1)[1]
    let_containers_reach(int(port))
    ok("mc accepts the key", mc("alias", "set", "budi", f"http://{HOST}:{port}", a.c["access_key"], a.c["password"], "--path", "on")[0])
    docker("exec", box, "sh", "-c", "head -c 40000000 /dev/urandom > /tmp/40mb; echo tea > /tmp/tea.txt")
    got = {}
    for name, cmd in {"ls": ("ls", "budi/reports"), "cp": ("cp", "/tmp/tea.txt", "budi/reports/tea.txt"), "large": ("cp", "/tmp/40mb", "budi/reports/40mb"), "cat": ("cat", "budi/reports/tea.txt"), "back": ("cp", "budi/reports/40mb", "/tmp/back"), "stat": ("stat", "budi/reports/40mb"), "mirror": ("mirror", "/tmp/dir", "budi/reports/dir"), "rm": ("rm", "--recursive", "--force", "budi/reports/dir")}.items():
        if name == "mirror":
            docker("exec", box, "sh", "-c", "mkdir -p /tmp/dir; for i in 1 2 3 4 5; do echo $i > /tmp/dir/$i; done")
        got[name] = mc(*cmd)
    ok("the command mc works with it", all(g for g, _ in got.values()) and got["cat"][1].strip() == "tea" and "b.txt" in got["ls"][1], got)
    for f in ("40mb", "back"):
        docker("cp", f"{box}:/tmp/{f}", TMP / f)
    ok("and large files arrive whole", (TMP / "40mb").stat().st_size == 40000000 and (TMP / "40mb").read_bytes() == (TMP / "back").read_bytes() and there("reports/dir/3") is None)
    ok("it can't open the bucket to everyone", not mc("anonymous", "set", "download", "budi/reports")[0])
    t = time.time()
    s, b, h = ask(a.c, "GET", "/reports/40mb")
    took = time.time() - t
    print(f"  --      40 MB came back at {40 / took:.0f} MB per second")
    s, b, h = ask(a.c, "GET", "/reports/40mb", "tagging")
    ok("at Google a file has no tags", s == 200 and b.endswith(b"<TagSet></TagSet></Tagging>"), (s, b[:200]))
    a.close()
    if tool := shutil.which("aws") or os.environ.get("PINTU_TEST_AWS"):
        run = lambda level, *x: cli(HOME, "connect", "photos", "--level", level, "--", tool, *x, env={"AWS_PAGER": "", "AWS_EC2_METADATA_DISABLED": "true"})
        (TMP / "up.bin").write_bytes(os.urandom(20 << 20))
        (TMP / "one.txt").write_text("from the aws command\n")
        (TMP / "three").mkdir()
        for i in range(3):
            (TMP / "three" / f"{i}.txt").write_text(str(i))
        r = [run("read", "s3", "ls", "s3://photos/"), run("write", "s3", "cp", TMP / "one.txt", "s3://photos/one.txt"), run("read", "s3", "cp", "s3://photos/one.txt", "-"), run("write", "s3", "cp", TMP / "up.bin", "s3://photos/up.bin"), run("read", "s3", "cp", "s3://photos/up.bin", TMP / "down.bin"),
             run("write", "s3", "sync", TMP / "three", "s3://photos/three"), run("write", "s3", "mv", "s3://photos/one.txt", "s3://photos/two.txt"), run("write", "s3", "mv", "s3://photos/up.bin", "s3://photos/moved.bin"), run("write", "s3", "rm", "--recursive", "s3://photos/three"), run("write", "s3api", "delete-objects", "--bucket", "photos", "--delete", "Objects=[{Key=two.txt},{Key=moved.bin}]")]
        ok("the aws command works with it", all(x.returncode == 0 for x in r) and "from the aws command" in r[2].stdout and (TMP / "up.bin").read_bytes() == (TMP / "down.bin").read_bytes(), [x for x in r if x.returncode])
        r = run("read", "s3", "rm", "s3://photos/2026/north/a.txt")
        ok("and hears a no", r.returncode != 0 and "AccessDenied" in r.stderr, r)
    else:
        print("  --      the aws command is not here, so it isn't tried")
    r = cli(HOME, "connect", "photos", "--level", "read", "--port", str(p := free_port()), "--", "sh", "-c", 'echo "$AWS_ENDPOINT_URL_S3 {endpoint}"')
    ok("the port can be chosen", r.stdout.split() == [f"http://127.0.0.1:{p}"] * 2, r)
    p = subprocess.Popen([BIN, "connect", "photos", "--level", "read"], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
    started.append(p)
    text = ""
    while "Ctrl-C" not in text and (line := p.stdout.readline()):
        text += line
    ok("without --json it is there to read", all(x in text for x in ("Access key", "Endpoint", "http://127.0.0.1:", "path style")), text)
    p.send_signal(2)
    p.wait(15)


try:
    print("== through the agent")
    box, port = container("silo", SILO, 9000, env=(f"MINIO_ROOT_USER={KEY}", f"MINIO_ROOT_PASSWORD={SECRET}"), cmd=("server", "/data"))
    AT = f"http://127.0.0.1:{port}"
    assert wait(lambda: mc("alias", "set", "it", "http://127.0.0.1:9000", KEY, SECRET)[0], 40), "it does not start"
    mc("mb", "it/photos", "it/reports", "it/private")
    for path, text in (("photos/2026/north/a.txt", "tea"), ("photos/2026/south/a.txt", "salt"), ("photos/2026/b.txt", "b"), ("reports/b.txt", "b"), ("private/b.txt", "b")):
        assert mc("pipe", f"it/{path}", text=text)[0]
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
    ok("people see them, with the right logo", res and {n: r["brand"] for n, r in res.items()} == {"photos": "hetzner", "north": "hetzner", "reports": "gcs"}, res)
    uid = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Budi")
    for r in res.values():
        for level in ("read", "write"):
            s, x = anna.post("/grants", {"user_id": uid, "resource": r["id"], "level": level, "minutes": 60})
            assert s == 200, x
    grants = {(g["resource"]["name"], g["level"]): g for g in budi.get("/grants")[1]}
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    budi.post("/cli/look", {"code": code})
    assert budi.post("/cli/confirm", {"code": code})[0] == 200 and login.wait(15) == 0
    for part in (reading, writing, breaking, programs):
        print(f"\n{part.__name__.capitalize()}")
        part()
    print("\nEnding")
    ending(found)
except Exception as e:
    ok("the test runs through", False, traceback.format_exc() + str(getattr(e, "stderr", None) or ""))
finally:
    done()
