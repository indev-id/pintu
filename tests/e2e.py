#!/usr/bin/env python3
"""The whole way: ask, approve, connect to real databases and a real sshd, and see that nothing is left behind."""
import concurrent.futures, getpass, json, os, re, signal, subprocess, sys, threading, time, traceback
from lib import *

URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW = "a long enough password"
DATA, STATE, CONF = TMP / "data", TMP / "agent", TMP / "agent.toml"


def server():
    p = spawn([BIN, "server", "--data", DATA, "--listen", f"127.0.0.1:{PORT}"], "server")
    assert wait(lambda: urllib.request.urlopen(URL + "/health").status == 200), "the server does not start"
    return p


def agent():
    return spawn([BIN, "agent", "--config", CONF, "--state", STATE, "run"], "agent")


def agentcmd(*a, **kw):
    return subprocess.run([BIN, "agent", "--config", str(CONF), "--state", str(STATE), *map(str, a)], capture_output=True, text=True, **kw)


def ready(name, *probe):
    # Twice in a row: these images start once to set up, and once more for real.
    good = lambda: docker("exec", name, *probe, check=False).returncode == 0
    return wait(lambda: good() and (time.sleep(0.7) or good()), 90, 0.4)


class Tunnel:
    def __init__(self, home, name, *more):
        self.p = subprocess.Popen([BIN, "connect", name, "--json", *more], stdout=subprocess.PIPE, stderr=open(TMP / "connect.log", "ab"), text=True, env={**os.environ, "PINTU_HOME": str(home)})
        started.append(self.p)
        line = self.p.stdout.readline()
        assert line, f"no access to {name}: " + (TMP / "connect.log").read_text()[-300:]
        self.__dict__.update(json.loads(line))
        let_containers_reach(self.port)

    def close(self):
        self.p.send_signal(signal.SIGINT)
        self.p.wait(15)


try:
    print("Starting databases")
    with concurrent.futures.ThreadPoolExecutor() as ex:
        jobs = {
            "pg": ex.submit(container, "pg", "postgres:17-alpine", 5432, env=["POSTGRES_PASSWORD=root", "POSTGRES_DB=orders"]),
            "my": ex.submit(container, "my", "mysql:8.4", 3306, env=["MYSQL_ROOT_PASSWORD=root", "MYSQL_DATABASE=shop_eu"]),
            "maria": ex.submit(container, "maria", "mariadb:11", 3306, env=["MARIADB_ROOT_PASSWORD=root", "MARIADB_DATABASE=shop"]),
            "mongo": ex.submit(container, "mongo", "mongo:8", 27017, env=["MONGO_INITDB_ROOT_USERNAME=root", "MONGO_INITDB_ROOT_PASSWORD=root"]),
            "redis": ex.submit(container, "redis", "redis:7-alpine", 6379, cmd=["redis-server", "--requirepass", "root"]),
            "valkey": ex.submit(container, "valkey", "valkey/valkey:8-alpine", 6379, cmd=["valkey-server", "--requirepass", "root"]),
        }
        db = {k: j.result() for k, j in jobs.items()}
        up = {
            "pg": ex.submit(ready, db["pg"][0], "pg_isready", "-h", "127.0.0.1", "-U", "postgres"),
            "my": ex.submit(ready, db["my"][0], "mysql", "-h127.0.0.1", "-uroot", "-proot", "-e", "select 1", "shop_eu"),
            "maria": ex.submit(ready, db["maria"][0], "mariadb", "-h127.0.0.1", "-uroot", "-proot", "-e", "select 1", "shop"),
            "mongo": ex.submit(ready, db["mongo"][0], "mongosh", "-u", "root", "-p", "root", "--quiet", "--eval", "1"),
            "redis": ex.submit(ready, db["redis"][0], "redis-cli", "-a", "root", "ping"),
            "valkey": ex.submit(ready, db["valkey"][0], "valkey-cli", "-a", "root", "ping"),
        }
        for k, j in up.items():
            assert j.result(), f"{k} does not start"

    def psql(sql, user="postgres", pw="root", host="127.0.0.1", port=5432, base="orders"):
        r = docker("exec", "-e", f"PGPASSWORD={pw}", db["pg"][0], "psql", "-h", host, "-p", port, "-U", user, "-d", base, "-v", "ON_ERROR_STOP=1", "-tAc", sql, check=False, timeout=30)
        return r.returncode == 0, (r.stdout + r.stderr).strip()

    def mysql(which, sql, user="root", pw="root", host="127.0.0.1", port=3306, base=""):
        r = docker("exec", db[which][0], "mysql" if which == "my" else "mariadb", f"-h{host}", f"-P{port}", f"-u{user}", f"-p{pw}", "-Ne", sql, *([base] if base else []), check=False)
        return r.returncode == 0, (r.stdout + re.sub(r"mysql: \[Warning\].*", "", r.stderr)).strip()

    def mongo(js, user="root", pw="root", host="127.0.0.1", port=27017, base="shop", auth="admin"):
        r = docker("exec", db["mongo"][0], "mongosh", f"mongodb://{user}:{pw}@{host}:{port}/{base}?authSource={auth}&directConnection=true", "--quiet", "--eval", js, check=False)
        return r.returncode == 0, (r.stdout + r.stderr).strip()

    def rediscli(which, *cmd, user="default", pw="root", host="127.0.0.1", port=6379):
        r = docker("exec", db[which][0], "redis-cli" if which == "redis" else "valkey-cli", "-h", host, "-p", port, "--user", user, "--pass", pw, "--no-auth-warning", *cmd, check=False)
        out = (r.stdout + r.stderr).strip()
        return r.returncode == 0 and not re.search(r"NOPERM|NOAUTH|WRONGPASS|AUTH failed|ERR", out), out

    # An ordinary role owns the tables, and the agent signs in as one that is no superuser.
    for q in ["CREATE ROLE app NOLOGIN", "CREATE ROLE pintu_admin LOGIN CREATEROLE PASSWORD 'pw'", "GRANT app TO pintu_admin WITH ADMIN OPTION", "ALTER DATABASE orders OWNER TO app", "ALTER SCHEMA public OWNER TO app",
              "SET ROLE app; CREATE TABLE orders(id serial primary key, item text); INSERT INTO orders(item) VALUES('tea'); GRANT ALL ON ALL TABLES IN SCHEMA public TO pintu_admin WITH GRANT OPTION; GRANT ALL ON ALL SEQUENCES IN SCHEMA public TO pintu_admin WITH GRANT OPTION; GRANT ALL ON SCHEMA public TO pintu_admin WITH GRANT OPTION; GRANT CONNECT ON DATABASE orders TO pintu_admin WITH GRANT OPTION",
              "GRANT pg_signal_backend TO pintu_admin", "ALTER DEFAULT PRIVILEGES FOR ROLE app IN SCHEMA public GRANT ALL ON TABLES TO pintu_admin WITH GRANT OPTION",
              # The agent has no right on these two, and that must not be in the way of the rest.
              "CREATE TABLE of_someone_else(id int); CREATE SCHEMA closed; CREATE TABLE closed.t(id int)"]:
        good, out = psql(q)
        assert good, out
    for w, base in (("my", "shop_eu"), ("maria", "shop")):
        assert mysql(w, "CREATE TABLE t(id int primary key, v text); INSERT INTO t VALUES(1,'tea'); CREATE DATABASE shopXeu; CREATE TABLE shopXeu.secret(v text)", base=base)[0]
    # The rights that docs/agent.md asks for, and no more.
    for w, base, end in (("my", "shop_eu", "CONNECTION_ADMIN"), ("maria", "shop", "CONNECTION ADMIN")):
        good, out = mysql(w, f"CREATE USER pintu_admin IDENTIFIED BY 'pw'; GRANT CREATE USER, PROCESS ON *.* TO pintu_admin; GRANT SELECT ON mysql.user TO pintu_admin; GRANT ALL ON {base}.* TO pintu_admin WITH GRANT OPTION; GRANT {end} ON *.* TO pintu_admin")
        assert good, out
    good, out = mongo('db.getSiblingDB("admin").createUser({user:"pintu_admin",pwd:"pw",roles:["userAdminAnyDatabase","hostManager"]})')
    assert good, out
    assert mongo("db.t.insertOne({v:'tea'}); db.getSiblingDB('other').t.insertOne({v:'secret'})")[0]
    for w in ("redis", "valkey"):
        assert rediscli(w, "set", "cache:a", "tea")[0] and rediscli(w, "set", "secret", "x")[0]

    print("\nThe first admin")
    srv = server()
    anna, budi, cici = Http(URL), Http(URL), Http(URL)
    s, r = anna.post("/auth/setup", {"code": "0" * 32, "email": "anna@example.com", "name": "Anna", "password": PW})
    ok("a stranger can't be the first admin", s == 403, r)
    link = subprocess.run([BIN, "server", "--data", str(DATA), "--listen", f"127.0.0.1:{PORT}", "setup-link"], capture_output=True, text=True).stdout.strip()
    s, r = anna.post("/auth/setup", {"code": link.split("#")[1], "email": "anna@example.com", "name": "Anna", "password": "short"})
    ok("short passwords are refused", s == 400, r)
    s, r = anna.post("/auth/setup", {"code": link.split("#")[1], "email": "anna@example.com", "name": "Anna", "password": PW, "url": URL})
    ok("the setup link makes the first admin", s == 200, r)
    s, r = Http(URL).post("/auth/setup", {"code": link.split("#")[1], "email": "eve@example.com", "name": "Eve", "password": PW})
    ok("and works once", s == 403, r)
    s, r = anna.get("/users")
    ok("nothing works before the authenticator app is set up", s == 403 and r["code"] == "enroll", r)
    anna.enroll()
    ok("afterwards it does", anna.get("/users")[0] == 200)
    s, r = anna.call("POST", "/api/teams", {"name": "x"}, headers={"sec-fetch-site": "cross-site"})
    ok("another website can't act for a signed-in person", s == 403, r)

    def join(who, name, role="member"):
        s, r = anna.post("/invites", {"emails": [f"{name.lower()}@example.com"], "role": role})
        assert s == 200, r
        tok = r["invited"][0]["link"].split("#")[1]
        s, r = who.post("/auth/join", {"token": tok, "name": name, "password": PW})
        assert s == 200, r
        who.enroll()
        return tok

    tok = join(budi, "Budi")
    ok("an invitation works once", Http(URL).post("/auth/join", {"token": tok, "name": "Eve", "password": PW})[0] == 400)
    join(cici, "Cici")
    ids = {u["name"]: u["id"] for u in anna.get("/users")[1]}
    ok("members can't see or change what admins do", {budi.get("/users")[0], budi.get("/audit")[0], budi.get("/settings")[0], budi.post("/rules", {})[0], budi.post("/agents/token")[0]} <= {403, 422})

    print("\nThe agent")
    s, t = anna.post("/agents/token")
    r = agentcmd("join", URL, "--name", "prod-1", input=t["token"] + "\n")
    ok("an agent joins with a token", r.returncode == 0, r.stderr)
    r = subprocess.run([BIN, "agent", "--config", str(TMP / "x.toml"), "--state", str(TMP / "x"), "join", URL, "--name", "evil", "--token", t["token"]], capture_output=True, text=True)
    ok("the token works once", r.returncode != 0 and "already used" in r.stderr, r.stderr)
    ok("its settings are private", oct(CONF.stat().st_mode)[-3:] == "600" and oct((STATE / "agent.key").stat().st_mode)[-3:] == "600")

    me = getpass.getuser()
    sshport = free_port()
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(TMP / "hostkey")], check=True)
    log = TMP / "app.log"
    log.write_text("".join(f"line {i}\n" for i in range(1, 501)))
    adds = [
        ("orders-db", ["--kind", "postgres", "--url", f"postgres://pintu_admin:pw@127.0.0.1:{db['pg'][1]}/orders", "--levels", "read,write,schema"]),
        ("shop-my", ["--kind", "mysql", "--url", f"mysql://pintu_admin:pw@127.0.0.1:{db['my'][1]}/shop_eu", "--levels", "read,write,schema"]),
        ("shop-maria", ["--kind", "mysql", "--url", f"mysql://pintu_admin:pw@127.0.0.1:{db['maria'][1]}/shop", "--levels", "read,write"]),
        ("shop-mongo", ["--kind", "mongodb", "--url", f"mongodb://pintu_admin:pw@127.0.0.1:{db['mongo'][1]}/shop?authSource=admin", "--levels", "read,write"]),
        ("cache", ["--kind", "redis", "--url", f"redis://default:root@127.0.0.1:{db['redis'][1]}", "--levels", "read,write"]),
        ("cache-vk", ["--kind", "redis", "--url", f"redis://default:root@127.0.0.1:{db['valkey'][1]}", "--levels", "read,write"]),
        ("app-log", ["--kind", "logs", "--files", str(log)]),
        ("web-port", ["--kind", "tcp", "--address", f"127.0.0.1:{PORT}"]),
        ("web-1", ["--kind", "ssh", "--address", f"127.0.0.1:{sshport}", "--levels", me, "--force"]),
    ]
    for n, a in adds:
        r = agentcmd("add", "--name", n, *a)
        ok(f"adds {n}", r.returncode == 0, r.stderr + r.stdout)
    r = agentcmd("add", "--name", "wrong", "--kind", "postgres", "--levels", "read", input=f"postgres://pintu_admin:nope@127.0.0.1:{db['pg'][1]}/orders\n")
    ok("a wrong password is noticed before anything is added", r.returncode != 0 and "wrong" not in CONF.read_text(), r.stderr)

    (TMP / "ca.pub").write_text(agentcmd("trust-ssh", "--print").stdout)
    (TMP / "sshd_config").write_text(f"Port {sshport}\nListenAddress 127.0.0.1\nHostKey {TMP}/hostkey\nPidFile none\nTrustedUserCAKeys {TMP}/ca.pub\nAuthorizedKeysFile none\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nLogLevel VERBOSE\n")
    spawn(["/usr/sbin/sshd", "-D", "-e", "-f", TMP / "sshd_config"], "sshd")
    text = CONF.read_text()
    hostkey = " ".join((TMP / "hostkey.pub").read_text().split()[:2])
    text = text.replace('name = "web-1"', f'name = "web-1"\nhost_keys = ["{hostkey}"]').replace('name = "cache"\n', 'name = "cache"\nkeys = ["cache:*"]\n').replace('name = "app-log"', 'name = "app-log"\nmax_minutes = 30')
    CONF.write_text(text)
    ok("everything it guards works", wait(lambda: agentcmd("check").returncode == 0, 10), agentcmd("check").stdout)
    ok("the check names what stays closed", "without closed and 2 more" in (out := agentcmd("check").stdout), out)
    psql("CREATE DATABASE billing OWNER app")
    ok("no level schema when its role would open another database", "also has things in billing" in (out := agentcmd("check").stdout), out)
    psql("DROP DATABASE billing")
    ag = agent()
    ok("two agents can't share one list of accounts", wait(lambda: "guarding" in (TMP / "agent.log").read_text(), 15) and "already runs" in agentcmd("run", timeout=10).stderr)
    res = wait(lambda: (x := {r["name"]: r for r in budi.get("/resources")[1]}) and len(x) == 9 and all(r["online"] for r in x.values()) and x, 15)
    ok("people see what it guards", bool(res), budi.get("/resources"))
    ok("MariaDB and Valkey are told apart from MySQL and Redis", [res[n]["brand"] for n in ("shop-maria", "cache-vk")] == ["mariadb", "valkey"] and all(res[n]["brand"] == res[n]["kind"] for n in res if n not in ("shop-maria", "cache-vk")), {n: r["brand"] for n, r in res.items()})
    ok("but never its passwords", "pw@" not in json.dumps(anna.get("/resources")[1]) + (DATA / "pintu.db").read_bytes().decode("latin1") and "root:root" not in (DATA / "pintu.db").read_bytes().decode("latin1"))

    print("\nSigning in on the command line")
    HOME = TMP / "budi"
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    s, r = budi.post("/cli/look", {"code": code.lower()})
    ok("the browser shows which computer asks", s == 200 and r["name"], r)
    s, r = budi.post("/cli/confirm", {"code": code})
    ok("confirming it there signs the computer in", s == 200 and login.wait(15) == 0 and "budi@example.com" in cli(HOME, "whoami").stdout, r)
    ok("the sign-in is private", oct((HOME / "login.json").stat().st_mode)[-3:] == "600")
    tokenb = json.loads((HOME / "login.json").read_text())["token"]
    ok("a token can't sign in another computer", budi.call("POST", "/api/cli/confirm", {"code": "X"}, bearer=tokenb, headers={"cookie": None})[0] == 403)

    print("\nRules")
    simple = {"max_minutes": 240, "permanent": True, "otp_use": False, "otp_approve": False, "codes": False}
    s, r = anna.post("/rules", {"name": "Quick", "steps": [], **simple, "is_default": True})
    ok("an admin makes a rule without approval", s == 200, r)
    two = [{"mode": "any", "who": [{"kind": "user", "id": ids["Cici"]}, {"kind": "admins"}]}, {"mode": "any", "who": [{"kind": "user", "id": ids["Anna"]}]}]
    s, r = anna.post("/rules", {"name": "Two levels", "steps": two, "max_minutes": 120, "permanent": False, "otp_use": True, "otp_approve": True, "codes": True})
    ok("and one with two levels", s == 200, r)
    rules = {r["name"]: r["id"] for r in anna.get("/rules")[1]}
    s, r = anna.put(f"/resources/{res['orders-db']['id']}", {"rules": {"write": rules["Two levels"]}, "teams": []})
    ok("writing to orders-db needs the second", s == 200, r)

    r = cli(HOME, "request", "orders-db", "write", "--for", "3h", "--reason", "x")
    ok("the longest time counts", r.returncode != 0 and "2 hours" in r.stderr, r.stderr)
    r = cli(HOME, "request", "orders-db", "write", "--permanent", "--reason", "x")
    ok("and no access without an end where the rule forbids it", r.returncode != 0, r.stderr)
    r = cli(HOME, "request", "orders-db", "write", "--for", "1h", "--reason", "Fix the import")
    ok("Budi asks for access", r.returncode == 0 and "waits for" in r.stdout, r.stderr + r.stdout)
    rid = budi.get("/requests?scope=mine")[1][0]["id"]
    ok("and can't connect yet", cli(HOME, "connect", "orders-db", "--level", "write").returncode != 0)
    s, r = budi.post(f"/requests/{rid}/approve")
    ok("nobody approves their own request", s == 403, r)
    s, r = anna.post(f"/requests/{rid}/approve")
    ok("Anna can't use up her yes at the first level", s == 403 and "later level" in r["error"], r)
    s, r = cici.post(f"/requests/{rid}/approve", {"note": "fine"})
    ok("Cici approves the first level", s == 200 and r["status"] == "pending", r)
    s, r = anna.post(f"/requests/{rid}/approve")
    ok("Anna approves the second, and that is enough", s == 200 and r["status"] == "approved", r)
    ok("an outsider can't see the request", (dodi := Http(URL)).get(f"/requests/{rid}")[0] == 401)

    print("\nPostgreSQL")
    r = cli(HOME, "connect", "orders-db", input="\n")
    ok("using it needs a one-time code", r.returncode != 0 and "code" in r.stderr.lower(), r.stderr)
    r = cli(HOME, "connect", "orders-db", env={"PINTU_OTP": "000000"})
    ok("a wrong code is refused", r.returncode != 0 and "not right" in r.stderr, r.stderr)
    os.environ["PINTU_OTP"] = totp(budi.secret, 1)
    t = Tunnel(HOME, "orders-db")
    ok("the account says whose it is", re.fullmatch(r"pintu_budi_write_\d+", t.username), t.username)
    ok("the same code doesn't work twice", (x := cli(HOME, "connect", "orders-db")).returncode != 0 and "already used" in x.stderr, x.stderr)
    via = dict(user=t.username, pw=t.password, host=HOST, port=t.port)
    good, out = psql("INSERT INTO orders(item) VALUES('coffee'); SELECT count(*) FROM orders", **via)
    ok("reads and writes through the tunnel", good and out.endswith("2"), out)
    ok("but can't change tables", not psql("DROP TABLE orders", **via)[0])
    ok("or make accounts", not psql("CREATE ROLE evil", **via)[0])
    ok("the password isn't kept in the server", t.password not in (DATA / "pintu.db").read_bytes().decode("latin1") + "".join(f.read_text(errors="replace") for f in DATA.glob("*wal*")) + (TMP / "server.log").read_text() + (TMP / "agent.log").read_text())
    sleeper = subprocess.Popen(["docker", "exec", "-e", f"PGPASSWORD={t.password}", db["pg"][0], "psql", "-h", HOST, "-p", str(t.port), "-U", t.username, "-d", "orders", "-c", "select pg_sleep(60)"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ok("a query is running", wait(lambda: psql(f"SELECT count(*) FROM pg_stat_activity WHERE usename='{t.username}' AND state='active'")[1] == "1", 8))
    acc = [a for a in anna.get("/access?scope=now")[1] if a["id"] == t.access]
    ok("admins see who is using what", acc and acc[0]["open"] >= 1 and acc[0]["user"]["name"] == "Budi", acc)
    gid = budi.get("/grants")[1][0]["id"]
    s, r = cici.post(f"/grants/{gid}/revoke")
    ok("whoever approved can take it back", s == 200, r)
    ok("the running query ends at once", wait(lambda: sleeper.poll() is not None, 6))
    ok("the account is gone", wait(lambda: psql(f"SELECT count(*) FROM pg_roles WHERE rolname='{t.username}'")[1] == "0", 8))
    ok("and the client notices", wait(lambda: t.p.poll() is not None, 15))
    del os.environ["PINTU_OTP"]

    def ask(name, level, time="1h"):
        r = cli(HOME, "request", name, level, *(["--permanent"] if time is None else ["--for", time]), "--reason", "test")
        assert r.returncode == 0 and "You have access" in r.stdout, r.stderr + r.stdout

    ask("orders-db", "read", None)
    t = Tunnel(HOME, "orders-db", "--level", "read")
    via = dict(user=t.username, pw=t.password, host=HOST, port=t.port)
    ok("read reads", psql("SELECT item FROM orders LIMIT 1", **via)[1] == "tea")
    ok("but not what the agent has no right on", not psql("SELECT * FROM of_someone_else", **via)[0] and not psql("SELECT * FROM closed.t", **via)[0])
    ok("read can't write", not psql("SET default_transaction_read_only=off; INSERT INTO orders(item) VALUES('x')", **via)[0])
    ok("access without an end still has an account that ends", t.expires_at < time.time() * 1000 + 481 * 60000 and psql(f"SELECT rolvaliduntil > now() AND rolvaliduntil < now() + interval '481 min' FROM pg_roles WHERE rolname='{t.username}'")[1] == "t")
    t.close()
    ok("Ctrl-C removes the account", wait(lambda: psql(f"SELECT count(*) FROM pg_roles WHERE rolname='{t.username}'")[1] == "0", 8))

    ask("orders-db", "schema")
    t = Tunnel(HOME, "orders-db", "--level", "schema")
    via = dict(user=t.username, pw=t.password, host=HOST, port=t.port)
    good, out = psql("CREATE TABLE added(id int); ALTER TABLE orders ADD COLUMN note text", **via)
    ok("schema changes tables", good, out)
    ok("what it makes belongs to the owner", psql("SELECT tableowner FROM pg_tables WHERE tablename='added'")[1] == "app")
    good, out = psql("RESET ROLE; SET role = none; CREATE TEMP TABLE mine(id int); CREATE FUNCTION left_behind() RETURNS int LANGUAGE sql AS 'select 1'", **via)
    ok("someone leaves a function behind", good, out)
    t.close()
    ok("the account goes all the same", wait(lambda: psql(f"SELECT count(*) FROM pg_roles WHERE rolname='{t.username}'")[1] == "0", 8), (TMP / "agent.log").read_text()[-600:])

    ok("the function stays, with a role that may do nothing", psql("SELECT pg_get_userbyid(proowner), has_schema_privilege('pintu_leftovers', 'public', 'CREATE') FROM pg_proc WHERE proname='left_behind'")[1] in ("pintu_leftovers|f", "pintu_leftovers|t" if psql("SELECT has_schema_privilege('public', 'public', 'CREATE')")[1] == "t" else ""))
    ask("orders-db", "read")
    t = Tunnel(HOME, "orders-db", "--level", "read")
    ok("tables that came later can be read too", (x := psql("SELECT count(*) FROM added", user=t.username, pw=t.password, host=HOST, port=t.port))[0], x)
    t.close()

    print("\nMySQL and MariaDB")
    for w, name, base in (("my", "shop-my", "shop_eu"), ("maria", "shop-maria", "shop")):
        ask(name, "write")
        t = Tunnel(HOME, name)
        via = dict(user=t.username, pw=t.password, host=HOST, port=t.port, base=base)
        good, out = mysql(w, "INSERT INTO t VALUES(2,'x'); SELECT count(*) FROM t", **via)
        ok(f"{name}: reads and writes", good and out.endswith("2"), out)
        ok(f"{name}: can't change tables, or see a database with a similar name", not mysql(w, "DROP TABLE t", **via)[0] and not mysql(w, "SELECT * FROM shopXeu.secret", **via)[0])
        ok(f"{name}: only works through the tunnel", not mysql(w, "SELECT 1", user=t.username, pw=t.password)[0] and "%" not in mysql(w, f"SELECT Host FROM mysql.user WHERE User='{t.username}'")[1])
        sl = subprocess.Popen(["docker", "exec", db[w][0], "mysql" if w == "my" else "mariadb", f"-h{HOST}", f"-P{t.port}", f"-u{t.username}", f"-p{t.password}", "-e", "select sleep(60)"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        wait(lambda: t.username in mysql(w, "SHOW PROCESSLIST")[1], 5)
        t.close()
        ok(f"{name}: the account and its queries are gone", wait(lambda: mysql(w, f"SELECT count(*) FROM mysql.user WHERE User='{t.username}'")[1].endswith("0") and t.username not in mysql(w, "SHOW PROCESSLIST")[1], 8) and wait(lambda: sl.poll() is not None, 5))
    ask("shop-my", "schema")
    t = Tunnel(HOME, "shop-my", "--level", "schema")
    ok("shop-my: schema changes tables", mysql("my", "ALTER TABLE t ADD COLUMN w int", user=t.username, pw=t.password, host=HOST, port=t.port, base="shop_eu")[0])
    ok("shop-my: but makes no views, which would keep the account alive", not mysql("my", "CREATE VIEW v AS SELECT 1", user=t.username, pw=t.password, host=HOST, port=t.port, base="shop_eu")[0])
    t.close()

    print("\nMongoDB")
    ask("shop-mongo", "read")
    t = Tunnel(HOME, "shop-mongo")
    via = dict(user=t.username, pw=t.password, host=HOST, port=t.port, auth="shop")
    good, out = mongo("db.t.countDocuments()", **via)
    ok("reads", good and out.endswith("1"), out)
    ok("can't write, or read another database", not mongo("db.t.insertOne({a:1})", **via)[0] and not mongo("db.getSiblingDB('other').t.findOne()", **via)[0])
    ok("only works through the tunnel", not mongo("db.t.findOne()", user=t.username, pw=t.password, auth="shop")[0])
    t.close()
    ok("the account is gone", wait(lambda: mongo(f"db.getUser('{t.username}')")[1] == "null", 8))

    print("\nRedis and Valkey")
    for w, name in (("redis", "cache"), ("valkey", "cache-vk")):
        ask(name, "write")
        t = Tunnel(HOME, name)
        via = dict(user=t.username, pw=t.password, host=HOST, port=t.port)
        ok(f"{name}: reads and writes", rediscli(w, "set", "cache:b", "1", **via)[0] and rediscli(w, "get", "cache:a", **via)[1] == "tea", rediscli(w, "get", "cache:a", **via))
        ok(f"{name}: nothing dangerous", not any(rediscli(w, *c, **via)[0] for c in (["flushall"], ["config", "get", "*"], ["acl", "list"], ["keys", "*"], ["eval", "return 1", "0"])))
        if w == "redis":
            ok("cache: only the keys that the agent allows, and no names of others", not any(rediscli(w, *c, **via)[0] for c in (["get", "secret"], ["scan", "0"], ["randomkey"])))
        t.close()
        ok(f"{name}: the account is gone", wait(lambda: t.username not in rediscli(w, "acl", "list")[1], 8))

    print("\nServers, logs and ports")
    ask("web-1", me)
    r = cli(HOME, "ssh", "web-1", "echo", "hello from $USER")
    ok("ssh runs a command", r.returncode == 0 and f"hello from {me}" in r.stdout, r.stderr)
    ok("its exit code comes back", cli(HOME, "ssh", "web-1", "exit 7").returncode == 7)
    ok("sshd writes down who it was", "pintu:budi@example.com:" in (TMP / "sshd.log").read_text())
    ok("the key is gone afterwards", not list((HOME / "ssh").glob("*")))
    ok("and the server refuses ssh without pintu", subprocess.run(["ssh", "-F", "none", "-p", str(sshport), "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "127.0.0.1", "true"], capture_output=True).returncode != 0)
    ask("app-log", "read", "20m")
    r = cli(HOME, "logs", "app-log", "-n", "3")
    ok("the last lines of a log", r.stdout == "line 498\nline 499\nline 500\n", r.stdout + r.stderr)
    f = subprocess.Popen([BIN, "logs", "app-log", "-n", "1", "-f"], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
    first = f.stdout.readline()
    with log.open("a") as x:
        x.write("a new line\n")
    ok("and new ones as they come", first == "line 500\n" and f.stdout.readline() == "a new line\n")
    # Written, renamed and started again, all before the agent looks: nothing of it gets lost.
    with log.open("a") as x:
        x.write("the last of the old file\n")
    log.rename(TMP / "app.log.1")
    log.write_text("the first of the new one\n")
    ok("also when the log is renamed", [f.stdout.readline(), f.stdout.readline()] == ["the last of the old file\n", "the first of the new one\n"])
    f.send_signal(signal.SIGINT)
    ok("only the files that the agent names", "There is no file" in cli(HOME, "logs", "app-log", "/etc/passwd").stdout)
    ask("web-port", "connect")
    t = Tunnel(HOME, "web-port")
    ok("any port", urllib.request.urlopen(f"http://127.0.0.1:{t.port}/health").read() == b"ok")
    t.close()
    r = cli(HOME, "connect", "orders-db", "--level", "read", "--", "sh", "-c", 'echo "$PGUSER {port}"; exit 3')
    ok("starts a program with the access", r.returncode == 3 and re.match(r"pintu_budi_read_\d+ \d+", r.stdout), r.stdout + r.stderr)

    ask("shop-my", "read")
    ask("cache", "read")
    for n, var in (("shop-my", "MYSQL_PWD"), ("cache", "REDISCLI_AUTH")):
        r = cli(HOME, "connect", n, "--level", "read", "--", "sh", "-c", f'test -n "${var}" && test "${var}" = "$PINTU_PASSWORD" && echo same')
        ok(f"and hands the password over out of sight ({var})", r.stdout.strip() == "same", r.stdout + r.stderr)

    def accounts():
        return psql("SELECT count(*) FROM pg_roles WHERE rolname LIKE 'pintu\\_budi\\_%'")[1]

    def with_program(sig, script):
        """Like a terminal does it: the signal goes to pintu and to the program that it started."""
        p = subprocess.Popen([BIN, "connect", "orders-db", "--level", "read", "--", "sh", "-c", script], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)}, start_new_session=True)
        started.append(p)
        first = p.stdout.readline()
        os.killpg(p.pid, sig)
        return first + p.stdout.read(), p.wait(15)

    out = with_program(signal.SIGINT, 'trap "echo stopped a query" INT; echo ready; sleep 1; echo and goes on; exit 4')
    ok("Ctrl-C is for the program, not for the access", out == ("ready\nstopped a query\nand goes on\n", 4), out)
    out = with_program(signal.SIGHUP, "echo ready; exec sleep 30")
    ok("closing the terminal removes the account", wait(lambda: accounts() == "0", 8), (out, accounts()))

    print("\nWhen something goes away")
    # Taken out of the settings while someone uses it.
    t, before = Tunnel(HOME, "cache-vk"), CONF.read_text()
    CONF.write_text("[[resource]]".join(x for x in before.split("[[resource]]") if 'name = "cache-vk"' not in x))
    ok("what is no longer guarded loses its accounts first", wait(lambda: t.username not in rediscli("valkey", "acl", "list")[1], 12), (TMP / "agent.log").read_text()[-400:])
    ok("and whoever used it is told", wait(lambda: t.p.poll() is not None, 15))
    CONF.write_text(before)
    ok("it comes back with the settings", wait(lambda: any(r["name"] == "cache-vk" and r["online"] for r in budi.get("/resources")[1]), 12))
    t = Tunnel(HOME, "orders-db", "--level", "read")
    stop(ag)
    ok("an agent that is gone is shown", wait(lambda: not any(r["online"] for r in budi.get("/resources")[1]), 8))
    s, r = budi.post(f"/access/{t.access}/end")
    ok("access can still be ended", s == 200 and any(a["id"] == t.access and a["status"] == "ending" for a in budi.get("/access")[1]))
    stop(srv)
    ag = agent()
    time.sleep(1)
    srv = server()
    gone = wait(lambda: psql(f"SELECT count(*) FROM pg_roles WHERE rolname='{t.username}'")[1] == "0", 15)
    ok("when both are back, the account goes", gone, "" if gone else psql("SELECT pid,usename,state,wait_event_type,wait_event,pg_blocking_pids(pid),left(query,150) FROM pg_stat_activity WHERE backend_type='client backend'")[1] + "\n" + agentcmd("check").stdout)
    ok("and the server knows", wait(lambda: not budi.get("/access")[1], 10), budi.get("/access"))
    wait(lambda: t.p.poll() is not None, 15)

    # The agent alone must end what is over, with no server to tell it.
    t = wait(lambda: Tunnel(HOME, "orders-db", "--level", "read"), 15)
    stop(srv)
    journal = STATE / "accounts.json"
    stop(ag)
    j = json.loads(journal.read_text())
    ok("the agent wrote the account down", [e["account"] for e in j] == [t.username], j)
    j[0]["expires_at"] = int(time.time() * 1000) + 1500
    journal.write_text(json.dumps(j))
    ag = agent()
    ok("it ends by itself without the server", wait(lambda: psql(f"SELECT count(*) FROM pg_roles WHERE rolname='{t.username}'")[1] == "0", 10))
    srv = server()
    ok("nothing is left in the journal", wait(lambda: json.loads(journal.read_text()) == [], 5))
    wait(lambda: not budi.get("/access")[1], 15)
    last, every = budi.get("/access?scope=recent")[1], budi.get("/access?scope=all")[1]
    newest = sorted({(a["resource"]["name"], a["level"]): a["id"] for a in reversed(every) if a["status"] != "failed"}.values(), reverse=True)[:20]
    ok("what someone used last is there once for each thing and level, the newest first", last and [a["id"] for a in last] == newest and all(a["mine"] for a in last + anna.get("/access?scope=recent")[1]), (len(last), newest))

    docker("pause", db["valkey"][0])
    wait(lambda: any(r["online"] for r in budi.get("/resources")[1]), 15)
    r = cli(HOME, "connect", "cache-vk")
    ok("a database that hangs gives a clear answer", r.returncode != 0 and "Could not make the access" in r.stderr, r.stderr)
    docker("unpause", db["valkey"][0])
    ok("and leaves nothing behind", wait(lambda: json.loads(journal.read_text()) == [] and "pintu_" not in rediscli("valkey", "acl", "list")[1], 40, 0.5), journal.read_text())

    print("\nPeople who leave")
    ask("shop-maria", "read")
    t = Tunnel(HOME, "shop-maria", "--level", "read")
    s, r = anna.delete(f"/users/{ids['Budi']}")
    ok("removing someone ends everything they have", s == 200 and wait(lambda: mysql("maria", f"SELECT count(*) FROM mysql.user WHERE User='{t.username}'")[1].endswith("0"), 8), r)
    ok("and signs them out", budi.get("/resources")[0] == 401 and cli(HOME, "list").returncode != 0)
    s, r = anna.delete(f"/users/{ids['Anna']}")
    ok("the last admin can't leave", s == 409, r)

    print("\nThe audit log")
    lines = anna.get("/audit")[1]
    ok("it has the whole story", {"access.start", "access.gone", "user.remove", "access.connect"} <= {l["action"] for l in lines}, {l["action"] for l in lines})
    ok("and nobody touched it", anna.get("/audit/verify")[1]["ok"])
    try:
        with Database(DATA) as db:
            db.execute("DELETE FROM audit WHERE id=3")
        ok("the database refuses to change it", False)
    except RuntimeError as e:
        ok("the database refuses to change it", "only grows" in str(e), e)
    with Database(DATA) as db:
        db.execute("DROP TRIGGER audit_no_update")
        db.execute("UPDATE audit SET text='nothing happened' WHERE id=5")
    ok("and someone who forces it is noticed", anna.get("/audit/verify")[1] == {"ok": False, "line": 5}, anna.get("/audit/verify"))
except Exception:
    ok("the test ran to its end", False, traceback.format_exc())
done()
