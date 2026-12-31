#!/usr/bin/env python3
"""A stand-in for AWS, Cloudflare, Backblaze, DigitalOcean and Linode, for the demo and the tests. It makes and deletes keys like
they do, and serves files only to whoever signs right and may have them. Everything is forgotten when it stops."""
import fnmatch, hashlib, hmac, json, re, secrets, sys, threading, time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, quote, unquote, urlsplit
from xml.sax.saxutils import escape

ACCOUNT = "0123456789abcdef0123456789abcdef"  # at Cloudflare
AWS = "123456789012"
BOUNDARY = f"arn:aws:iam::{AWS}:policy/pintu-invoices"
FILES_ACTIONS = ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject", "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"]
POLICIES = {BOUNDARY: {"Statement": [{"Effect": "Allow", "Action": FILES_ACTIONS, "Resource": ["arn:aws:s3:::invoices", "arn:aws:s3:::invoices/*"]}]}}
USERS = f"arn:aws:iam::{AWS}:user/pintu"
# The same as in docs/agent.md.
AGENT = {"Statement": [
    {"Effect": "Allow", "Action": ["iam:CreateUser", "iam:PutUserPolicy"], "Resource": f"{USERS}/*", "Condition": {"StringEquals": {"iam:PermissionsBoundary": BOUNDARY}}},
    {"Effect": "Allow", "Action": ["iam:CreateAccessKey", "iam:DeleteAccessKey", "iam:DeleteUserPolicy", "iam:DeleteUser"], "Resource": f"{USERS}/*"},
    {"Effect": "Allow", "Action": "iam:ListAccessKeys", "Resource": f"{USERS}*"},
]}
# What the agent signs in with. Not secrets: they open nothing but this.
MAKERS = {"aws": ("demo-aws-agent", "demo-aws-secret"), "b2": ("003demo", "demo-b2-secret"), "r2": "demo-cloudflare-token", "do": "demo-digitalocean-token", "linode": "demo-linode-token"}

lock = threading.RLock()
users, keys = {}, {}  # AWS users by name, and every key that opens files, by its id
buckets = {
    "invoices": ("aws", "eu-central-1", {"2026/north/0001.txt": b"Tea, 12 boxes\n", "2026/north/0002.txt": b"Coffee, 4 bags\n", "2026/south/0001.txt": b"Sugar, 9 bags\n", "readme.txt": b"One folder for each year.\n"}),
    "media": ("r2", "auto", {"logo.txt": b"A picture, one day\n", "press/kit.txt": b"For the press\n"}),
    "backups": ("b2", "eu-central-003", {"orders/monday.txt": b"All of monday\n", "orders/tuesday.txt": b"All of tuesday\n"}),
    "assets": ("do", "fra1", {"site.css": b"body { margin: 0 }\n"}),
    "uploads": ("linode", "nl-ams-1", {"form.txt": b"Filled in on monday\n"}),
    "private": ("aws", "eu-central-1", {"salaries.txt": b"Nobody may read this\n"}),
}
# For tests: new keys need a while, nothing answers, nothing can be deleted, and so many lists still miss what is new.
mood = {"lag": 0.0, "down": False, "keep": False, "blind": 0}


def blind():
    mood["blind"] -= (now := mood["blind"] > 0)
    return now


def many(x):
    return x if isinstance(x, list) else [x]


def fits(pattern, text):
    return re.fullmatch("".join(".*" if c == "*" else "." if c == "?" else re.escape(c) for c in pattern), text) is not None


def allows(policy, action, resource, about):
    """The part of the rules of AWS that is needed here. A condition that it doesn't know never fits."""
    for s in policy["Statement"]:
        if not any(fits(a, action) for a in many(s["Action"])) or not any(fits(r, resource) for r in many(s["Resource"])):
            continue
        good = True
        for how, what in s.get("Condition", {}).items():
            for name, want in what.items():
                have = about.get(name)
                good &= have is not None and {"DateLessThan": lambda: have < want, "StringLike": lambda: any(fits(w, have) for w in many(want)), "StringEquals": lambda: have in many(want)}.get(how, lambda: False)()
        if good:
            return True
    return False


def now(form="%Y-%m-%dT%H:%M:%SZ"):
    return datetime.now(timezone.utc).strftime(form)


def may(k, action, bucket, name, prefix):
    """May this key do that? `action` is list, get, put, delete, where or buckets."""
    if k["from"] == "aws":
        u = users.get(k["user"])
        act = {"list": "s3:ListBucket", "get": "s3:GetObject", "put": "s3:PutObject", "delete": "s3:DeleteObject", "where": "s3:GetBucketLocation", "buckets": "s3:ListAllMyBuckets"}[action]
        arn, about = f"arn:aws:s3:::{bucket}" + (f"/{name}" if name else ""), {"aws:CurrentTime": now()}
        if prefix is not None:
            about["s3:prefix"] = prefix
        return bool(u and u["policy"] and allows(u["policy"], act, arn, about) and (not u["boundary"] or allows(POLICIES.get(u["boundary"], {"Statement": []}), act, arn, about)))
    if k["ends"] and k["ends"] <= time.time():
        return False
    if k["from"] == "b2":
        need = {"list": "listFiles", "get": "readFiles", "put": "writeFiles", "delete": "deleteFiles", "where": "listBuckets", "buckets": "listAllBucketNames"}[action]
        inside = name.startswith(k["prefix"]) if name else action != "list" or (prefix or "").startswith(k["prefix"])
        return need in k["can"] and (action == "buckets" or (bucket == k["bucket"] and inside))
    return action != "buckets" and bucket == k["bucket"] and (k["write"] or action in ("list", "get", "where"))


def signature(secret, day, region, service, text):
    key = b"AWS4" + secret.encode()
    for part in (day, region, service, "aws4_request", text):
        key = hmac.new(key, part.encode(), hashlib.sha256).digest()
    return key.hex()


class No(Exception):
    def __init__(self, status, code, text):
        self.status, self.code, self.text = status, code, text


class Cloud(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    log_message = lambda *a: None

    def answer(self, status, body=b"", kind="application/xml", more=None):
        body = body.encode() if isinstance(body, str) else body
        self.send_response(status)
        for k, v in {"content-type": kind, "content-length": str(len(body)), **(more or {})}.items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def json(self, v, status=200):
        self.answer(status, json.dumps(v), "application/json")

    def handle_any(self):
        self.body = self.rfile.read(int(self.headers.get("content-length") or 0))
        self.at = urlsplit(self.path)
        path, self.q = unquote(self.at.path), dict(parse_qsl(self.at.query, keep_blank_values=True))
        way, no = self.files, lambda e: self.answer(e.status, f"<Error><Code>{e.code}</Code><Message>{escape(e.text)}</Message></Error>")
        if path.startswith("/client/v4/"):
            way, no = self.cloudflare, lambda e: self.json({"success": False, "errors": [{"code": e.code, "message": e.text}], "result": None}, e.status)
        elif path.startswith("/b2api/") or path.startswith("/v2/"):
            way, no = self.backblaze if path.startswith("/b2api/") else self.digitalocean, lambda e: self.json({"status": e.status, "code": e.code, "id": e.code, "message": e.text}, e.status)
        elif path.startswith("/v4/"):
            way, no = self.linode, lambda e: self.json({"errors": [{"reason": e.text}]}, e.status)
        elif path == "/" and self.command == "POST":
            way, no = self.iam, lambda e: self.answer(e.status, f"<ErrorResponse><Error><Type>Sender</Type><Code>{e.code}</Code><Message>{escape(e.text)}</Message></Error></ErrorResponse>")
        try:
            if path == "/_/state":
                with lock:
                    return self.json({"mood": mood, "users": list(users), "keys": {i: {"name": k["name"], "from": k["from"]} for i, k in keys.items()}, "policies": {n: u["policy"] for n, u in users.items()}, "ends": {k["name"]: k["ends"] for k in keys.values()}})
            if path == "/_/mood":
                mood.update(json.loads(self.body))
                return self.json(mood)
            if mood["down"]:
                raise No(503, "ServiceUnavailable", "Try again later")
            with lock:
                way(path)
        except No as e:
            no(e)

    do_GET = do_POST = do_PUT = do_DELETE = do_HEAD = handle_any

    # ---- who asks

    def signed(self, find, service, region):
        """Checks the signature of AWS, version 4, and gives back whose it is."""
        a = re.fullmatch(r"AWS4-HMAC-SHA256 Credential=([^/]+)/(\d{8})/([^/]+)/([^/]+)/aws4_request, ?SignedHeaders=([^,]+), ?Signature=([0-9a-f]{64})", self.headers.get("authorization", ""))
        if not a:
            raise No(403, "AccessDenied", "Anonymous access is forbidden")
        who, day, place, what, names, sent = a.groups()
        key = find(who)
        if not key:
            raise No(403, "InvalidAccessKeyId", "The AWS Access Key Id you provided does not exist in our records.")
        date = self.headers.get("x-amz-date", "")
        try:
            off = abs(datetime.strptime(date, "%Y%m%dT%H%M%SZ").replace(tzinfo=timezone.utc).timestamp() - time.time())
        except ValueError:
            off = 1e9
        if off > 900 or not date.startswith(day):
            raise No(403, "RequestTimeTooSkewed", "The difference between the request time and the current time is too large.")
        if what != service or place not in region:
            raise No(400, "AuthorizationHeaderMalformed", f"The authorization header is malformed; the region '{place}' is wrong; expecting '{region[0]}'")
        if "host" not in names.split(";") or "x-amz-date" not in names.split(";"):
            raise No(403, "SignatureDoesNotMatch", "host and x-amz-date must be signed")
        body = self.headers.get("x-amz-content-sha256") or hashlib.sha256(self.body).hexdigest()
        if re.fullmatch("[0-9a-f]{64}", body) and body != hashlib.sha256(self.body).hexdigest():
            raise No(400, "XAmzContentSHA256Mismatch", "The provided 'x-amz-content-sha256' header does not match what was computed.")
        query = "&".join(sorted(f"{quote(unquote(k), safe='-_.~')}={quote(unquote(v), safe='-_.~')}" for k, _, v in (p.partition("=") for p in self.at.query.split("&") if p)))
        lines = "".join(f"{n}:{' '.join((self.headers.get(n) or '').split())}\n" for n in names.split(";"))
        request = f"{self.command}\n{self.at.path}\n{query}\n{lines}\n{names}\n{body}"
        text = f"AWS4-HMAC-SHA256\n{date}\n{day}/{place}/{what}/aws4_request\n{hashlib.sha256(request.encode()).hexdigest()}"
        if not hmac.compare_digest(signature(key["secret"], day, place, what, text), sent):
            raise No(403, "SignatureDoesNotMatch", "The request signature we calculated does not match the signature you provided.")
        return key

    def bearer(self, token):
        if self.headers.get("authorization") != f"Bearer {token}":
            raise No(401, "unauthorized", "Unable to authenticate you")

    @staticmethod
    def new(name, provider, id, secret, ends=None, **more):
        keys[id] = {"name": name, "from": provider, "secret": secret, "ends": ends, "since": time.time() + mood["lag"], **more}

    @staticmethod
    def drop(id):
        if mood["keep"]:
            raise No(500, "InternalError", "It can't be deleted right now")
        return keys.pop(id, None)

    # ---- AWS: users, and their keys

    def iam(self, _):
        maker = self.signed(lambda i: {"secret": MAKERS["aws"][1]} if i == MAKERS["aws"][0] else None, "iam", ["us-east-1"])
        assert maker
        f = dict(parse_qsl(self.body.decode(), keep_blank_values=True))
        act, name = f.get("Action", ""), f.get("UserName", "")
        u = users.get(name)
        # AWS doesn't know the path of someone who isn't there, and then says no instead of not found.
        path = f.get("Path", "/") if act == "CreateUser" else u["path"] if u else "/"
        about = {"iam:PermissionsBoundary": f.get("PermissionsBoundary") if act == "CreateUser" else u and u["boundary"]}
        arn = f"arn:aws:iam::{AWS}:user{path}{name}"
        if f.get("Version") != "2010-05-08" or not allows(AGENT, f"iam:{act}", arn, about):
            raise No(403, "AccessDenied", f"User: arn:aws:iam::{AWS}:user/agent-invoices is not authorized to perform: iam:{act} on resource: {arn}")
        if act == "CreateUser":
            if u:
                raise No(409, "EntityAlreadyExists", f"User with name {name} already exists.")
            if not re.fullmatch(r"[\w+=,.@-]{1,64}", name):
                raise No(400, "ValidationError", "The specified value for userName is invalid.")
            users[name] = {"path": path, "boundary": f.get("PermissionsBoundary"), "policy": None}
        elif not u or act == "ListAccessKeys" and blind():
            raise No(404, "NoSuchEntity", f"The user with name {name} cannot be found.")
        inner, mine = "", [i for i, k in keys.items() if k.get("user") == name]
        if act == "PutUserPolicy":
            u["policy"] = json.loads(f["PolicyDocument"])
            assert u["policy"]["Version"] == "2012-10-17" and len(f["PolicyDocument"]) <= 2048
        elif act == "CreateAccessKey":
            id, secret = "AKIA" + secrets.token_hex(8).upper(), secrets.token_urlsafe(30).replace("-", "/").replace("_", "+")
            self.new(name, "aws", id, secret, user=name)
            inner = f"<AccessKey><UserName>{name}</UserName><AccessKeyId>{id}</AccessKeyId><Status>Active</Status><SecretAccessKey>{secret}</SecretAccessKey></AccessKey>"
        elif act == "ListAccessKeys":
            inner = f"<UserName>{name}</UserName><AccessKeyMetadata>{''.join(f'<member><UserName>{name}</UserName><AccessKeyId>{i}</AccessKeyId><Status>Active</Status></member>' for i in mine)}</AccessKeyMetadata><IsTruncated>false</IsTruncated>"
        elif act == "DeleteAccessKey":
            if f["AccessKeyId"] not in mine:
                raise No(404, "NoSuchEntity", f"The Access Key with id {f['AccessKeyId']} cannot be found.")
            self.drop(f["AccessKeyId"])
        elif act == "DeleteUserPolicy":
            if not u["policy"]:
                raise No(404, "NoSuchEntity", "The user policy with name pintu cannot be found.")
            u["policy"] = None
        elif act == "DeleteUser":
            if mine or u["policy"]:
                raise No(409, "DeleteConflict", "Cannot delete entity, must delete access keys first.")
            del users[name]
        self.answer(200, f'<{act}Response xmlns="https://iam.amazonaws.com/doc/2010-05-08/"><{act}Result>{inner}</{act}Result><ResponseMetadata><RequestId>{secrets.token_hex(8)}</RequestId></ResponseMetadata></{act}Response>')

    # ---- Cloudflare: tokens

    GROUPS = {"6a018a9f2fc74eb6b293b0c548f38b39": "Workers R2 Storage Bucket Item Read", "2efd5506f9c8494dacb1fa10a3e7d5b6": "Workers R2 Storage Bucket Item Write", "0" * 32: "Workers R2 Storage Write"}

    def cloudflare(self, path):
        self.bearer(MAKERS["r2"])
        at = path.removeprefix(f"/client/v4/accounts/{ACCOUNT}/tokens")
        good = lambda result, **more: self.json({"success": True, "errors": [], "messages": [], "result": result, **more})
        if at == path:
            raise No(404, 7003, "Could not route to this account")
        if at == "/permission_groups" and self.command == "GET":
            return good([{"id": i, "name": n, "scopes": ["com.cloudflare.edge.r2.bucket"]} for i, n in self.GROUPS.items()])
        if at == "" and self.command == "GET":
            mine, page, size = [(i, k) for i, k in keys.items() if k["from"] == "r2"], int(self.q.get("page", 1)), int(self.q.get("per_page", 20))
            part = [{"id": "f" * 32, "name": "Not one of pintu", "status": "active"}] + [{"id": i, "name": k["name"], "status": "active"} for i, k in mine]
            if blind():
                part = part[:1]
            return good(part[(page - 1) * size:page * size], result_info={"page": page, "per_page": size, "count": len(part), "total_count": len(part)})
        if at == "" and self.command == "POST":
            b = json.loads(self.body)
            (p,), ends = b["policies"], datetime.strptime(b["expires_on"], "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp()
            (place, every), = p["resources"].items()
            bucket = place.removeprefix(f"com.cloudflare.edge.r2.bucket.{ACCOUNT}_default_")
            if every != "*" or p["effect"] != "allow" or bucket == place or [g["id"] for g in p["permission_groups"]][0] not in self.GROUPS:
                raise No(400, 1001, "Invalid policies")
            id, value = secrets.token_hex(16), secrets.token_urlsafe(30)
            self.new(b["name"], "r2", id, hashlib.sha256(value.encode()).hexdigest(), ends, bucket=bucket, write=self.GROUPS[p["permission_groups"][0]["id"]].endswith("Write"))
            return good({"id": id, "name": b["name"], "status": "active", "value": value})
        if self.command == "DELETE" and (k := keys.get(at[1:])) and k["from"] == "r2":
            self.drop(at[1:])
            return good({"id": at[1:]})
        raise No(404, 1003, "Token not found")

    # ---- Backblaze: application keys

    def backblaze(self, path):
        here, version, act = f"http://{self.headers['host']}", *path.split("/")[2:4]
        if act == "b2_authorize_account":
            import base64
            if self.headers.get("authorization") != "Basic " + base64.b64encode(":".join(MAKERS["b2"]).encode()).decode():
                raise No(401, "unauthorized", "The applicationKeyId or the applicationKey is wrong")
            return self.json({"accountId": "demo-account", "authorizationToken": "demo-b2-session", "apiInfo": {"storageApi": {"apiUrl": here, "s3ApiUrl": here}}})
        if self.headers.get("authorization") != "demo-b2-session" or version != "v3":
            raise No(401, "bad_auth_token", "The auth token is not valid")
        b = json.loads(self.body)
        shown = lambda i, k: {"applicationKeyId": i, "keyName": k["name"], "bucketId": f"id-{k['bucket']}", "expirationTimestamp": int(k["ends"] * 1000)}
        if act == "b2_list_buckets":
            return self.json({"buckets": [{"bucketId": f"id-{n}", "bucketName": n} for n, x in buckets.items() if x[0] == "b2" and n == b.get("bucketName", n)]})
        if act == "b2_create_key":
            if not re.fullmatch(r"[A-Za-z0-9-]{1,100}", b["keyName"]) or not 0 < b["validDurationInSeconds"] < 86400000:
                raise No(400, "bad_request", "keyName or validDurationInSeconds is not allowed")
            id, secret = "003" + secrets.token_hex(11), "K003" + secrets.token_urlsafe(20)
            self.new(b["keyName"], "b2", id, secret, time.time() + b["validDurationInSeconds"], bucket=b["bucketId"].removeprefix("id-"), can=b["capabilities"], prefix=b.get("namePrefix", ""))
            return self.json({**shown(id, keys[id]), "applicationKey": secret})
        if act == "b2_list_keys":
            return self.json({"keys": [shown(i, k) for i, k in keys.items() if k["from"] == "b2" and not blind()], "nextApplicationKeyId": None})
        if act == "b2_delete_key" and (k := keys.get(b["applicationKeyId"])) and k["from"] == "b2":
            self.drop(b["applicationKeyId"])
            return self.json(shown(b["applicationKeyId"], k))
        raise No(400, "bad_request", f"{act}: no such key")

    # ---- DigitalOcean: Spaces keys

    def digitalocean(self, path):
        self.bearer(MAKERS["do"])
        at = path.removeprefix("/v2/spaces/keys").removeprefix("/")
        shown = lambda i, k: {"name": k["name"], "access_key": i, "grants": [{"bucket": k["bucket"], "permission": "readwrite" if k["write"] else "read"}]}
        if self.command == "GET":
            mine = [shown(i, k) for i, k in keys.items() if k["from"] == "do" and k["name"] == self.q.get("name", k["name"]) and not blind()]
            return self.json({"keys": mine, "links": {}, "meta": {"total": len(mine)}})
        if self.command == "POST":
            b, id, secret = json.loads(self.body), "DO00" + secrets.token_hex(8).upper(), secrets.token_urlsafe(32)
            (g,) = b["grants"]
            if g["permission"] not in ("read", "readwrite") or g["bucket"] not in buckets:
                raise No(400, "bad_request", "invalid grant")
            self.new(b["name"], "do", id, secret, bucket=g["bucket"], write=g["permission"] == "readwrite")
            return self.json({"key": {**shown(id, keys[id]), "secret_key": secret}}, 201)
        if self.command == "DELETE" and at in keys and keys[at]["from"] == "do":
            self.drop(at)
            return self.answer(204)
        raise No(404, "not_found", "The resource you were accessing could not be found.")

    # ---- Linode: keys with a number

    def linode(self, path):
        self.bearer(MAKERS["linode"])
        what, _, rest = path.removeprefix("/v4/object-storage/").partition("/")
        shown = lambda i, k: {"id": k["number"], "label": k["name"], "access_key": i, "secret_key": "[REDACTED]", "limited": True, "bucket_access": [{"region": "nl-ams", "bucket_name": k["bucket"], "permissions": "read_write" if k["write"] else "read_only"}]}
        if what == "buckets" and self.command == "GET":
            region, _, name = rest.partition("/")
            if region != "nl-ams" or buckets.get(name, ("",))[0] != "linode":
                raise No(404, "not_found", "Not found")
            return self.json({"label": name, "region": region, "hostname": f"{name}.nl-ams-1.linodeobjects.com", "s3_endpoint": "nl-ams-1.linodeobjects.com", "endpoint_type": "E1"})
        mine = {str(k["number"]): i for i, k in keys.items() if k["from"] == "linode"}
        if what == "keys" and self.command == "GET":
            page, size = int(self.q.get("page", 1)), int(self.q.get("page_size", 100))
            if not 25 <= size <= 500:
                raise No(400, "bad_request", "Must be 25-500")
            part = [] if blind() else [shown(i, keys[i]) for i in mine.values()]
            return self.json({"data": part[(page - 1) * size:page * size], "page": page, "pages": max(1, -(-len(part) // size)), "results": len(part)})
        if what == "keys" and self.command == "POST":
            b, id, secret = json.loads(self.body), secrets.token_hex(10).upper(), secrets.token_urlsafe(30)
            (g,) = b["bucket_access"]
            if not re.fullmatch(r".{3,50}", b["label"]) or g["region"] != "nl-ams" or g["permissions"] not in ("read_only", "read_write") or buckets.get(g["bucket_name"], ("",))[0] != "linode":
                raise No(400, "bad_request", "bucket_access is not valid")
            self.new(b["label"], "linode", id, secret, bucket=g["bucket_name"], write=g["permissions"] == "read_write", number=secrets.randbelow(10**9))
            return self.json({**shown(id, keys[id]), "secret_key": secret})
        if what == "keys" and self.command == "DELETE" and rest in mine:
            self.drop(mine[rest])
            return self.json({})
        raise No(404, "not_found", "Not found")

    # ---- the files

    def files(self, path):
        bucket, _, name = path[1:].partition("/")
        known = buckets.get(bucket)
        k = self.signed(lambda i: (x := keys.get(i)) and x["since"] <= time.time() and x or None, "s3", [known[1], *(["us-east-1"] if known[0] == "r2" else [])] if known else ["eu-central-1", "auto", "eu-central-003", "fra1", "nl-ams-1", "us-east-1"])
        if bucket and (not known or known[0] != k["from"]):
            raise No(404, "NoSuchBucket", "The specified bucket does not exist")
        act = "buckets" if not bucket else "where" if "location" in self.q else {"GET": "get", "HEAD": "get", "PUT": "put", "DELETE": "delete"}.get(self.command, "other") if name else "list"
        if act == "other" or (name and {"uploads", "uploadId", "acl"} & set(self.q)):
            raise No(501, "NotImplemented", "This is only a demo, and can't do that")
        prefix = self.q.get("prefix", "") if act == "list" and self.command == "GET" else None
        if not may(k, act, bucket, name, prefix):
            raise No(403, "AccessDenied", "Access Denied")
        have = known[2] if known else {}
        if act == "buckets":
            return self.answer(200, f"<ListAllMyBucketsResult><Buckets>{''.join(f'<Bucket><Name>{n}</Name><CreationDate>2026-01-01T00:00:00.000Z</CreationDate></Bucket>' for n, x in buckets.items() if x[0] == k['from'])}</Buckets></ListAllMyBucketsResult>")
        if act == "where":
            return self.answer(200, f"<LocationConstraint>{known[1]}</LocationConstraint>")
        if act == "list":
            split, seen, rows = self.q.get("delimiter"), [], []
            for n in sorted(have):
                if n.startswith(prefix or ""):
                    rest = n[len(prefix or ""):]
                    if split and split in rest:
                        folder = (prefix or "") + rest.split(split)[0] + split
                        seen += [folder] if folder not in seen else []
                    else:
                        rows.append(f'<Contents><Key>{escape(n)}</Key><LastModified>2026-12-01T08:00:00.000Z</LastModified><ETag>"{hashlib.md5(have[n]).hexdigest()}"</ETag><Size>{len(have[n])}</Size><StorageClass>STANDARD</StorageClass></Contents>')
            return self.answer(200, f"<ListBucketResult><Name>{bucket}</Name><Prefix>{escape(prefix or '')}</Prefix><KeyCount>{len(rows) + len(seen)}</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated>{''.join(rows)}{''.join(f'<CommonPrefixes><Prefix>{escape(p)}</Prefix></CommonPrefixes>' for p in seen)}</ListBucketResult>")
        if act == "get":
            if name not in have:
                raise No(404, "NoSuchKey", "The specified key does not exist.")
            return self.answer(200, have[name], "binary/octet-stream", {"etag": f'"{hashlib.md5(have[name]).hexdigest()}"', "last-modified": "Tue, 01 Dec 2026 08:00:00 GMT"})
        if act == "put":
            data = self.body
            if self.headers.get("x-amz-content-sha256", "").startswith("STREAMING"):
                data, rest = b"", self.body
                while rest:
                    size, _, rest = rest.partition(b"\r\n")
                    n = int(size.split(b";")[0], 16)
                    if not n:
                        break
                    data, rest = data + rest[:n], rest[n + 2:]
            if len(data) > 10 << 20:
                raise No(400, "EntityTooLarge", "This is only a demo, and takes 10 MB at most")
            have[name] = data
            return self.answer(200, more={"etag": f'"{hashlib.md5(data).hexdigest()}"'})
        have.pop(name, None)
        self.answer(204)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 9000
    ThreadingHTTPServer.daemon_threads = True
    ThreadingHTTPServer((sys.argv[2] if len(sys.argv) > 2 else "127.0.0.1", port), Cloud).serve_forever()
