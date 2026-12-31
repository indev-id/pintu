#!/usr/bin/env python3
"""SQL Server, against the real one in Docker. Microsoft wants everyone who runs it to accept its license first, so this only
starts when you say that you do: ACCEPT_EULA=Y tests/mssql.py. It needs 2 GB of memory. https://go.microsoft.com/fwlink/?linkid=857698"""
import re, traceback
from lib import *

if os.environ.get("ACCEPT_EULA") != "Y":
    sys.exit("Read the license of SQL Server, and set ACCEPT_EULA=Y if you accept it: https://go.microsoft.com/fwlink/?linkid=857698")
IMAGE = "mcr.microsoft.com/mssql/server:2022-latest"
URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW, SA, ADMIN = "a long enough password", "The-0wner-of-it-all", "The-0ne-that-makes-logins"
DATA, STATE, CONF, HOME, CERTS = TMP / "data", TMP / "agent", TMP / "agent.toml", TMP / "budi", TMP / "certs"


def sql(text, user="sa", password=SA, db="shop", at="127.0.0.1"):
    """Everything that sqlcmd says, and whether it worked."""
    r = docker("exec", "-i", box, "/opt/mssql-tools18/bin/sqlcmd", "-C", "-b", "-l", "10", "-h", "-1", "-W", "-S", at, "-U", user, "-P", password, "-d", db, input=text + "\nGO\n", check=False)
    return r.returncode == 0, (r.stdout + r.stderr).strip()


def left():
    return sql("SET NOCOUNT ON; SELECT name FROM sys.server_principals WHERE name LIKE 'pintu[_]%[_]%[_]%' UNION SELECT name FROM sys.database_principals WHERE name LIKE 'pintu[_]%[_]%[_]%'")[1]


def agentcmd(*a, **kw):
    return subprocess.run([BIN, "agent", "--config", str(CONF), "--state", str(STATE), *map(str, a)], capture_output=True, text=True, **kw)


class Open:
    def __init__(self, level):
        self.p = subprocess.Popen([BIN, "connect", "shop", "--level", level, "--json"], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
        started.append(self.p)
        self.j = json.loads(self.p.stdout.readline())
        let_containers_reach(self.j["port"])

    def sql(self, text, db="shop"):
        return sql(text, self.j["username"], self.j["password"], db, f"{HOST},{self.j['port']}")

    def close(self):
        self.p.send_signal(2)
        self.p.wait(20)


def check(url, level="read", tls="verify", ca=True):
    """What the agent says about one database, without a server of pintu."""
    conf = TMP / "check.toml"
    conf.write_text(f'server = "http://127.0.0.1:1"\nid = 1\nname = "x"\n[[resource]]\nname = "db"\nkind = "mssql"\nurl = "{url}"\nlevels = ["{level}"]\ntls = "{tls}"\n' + (f'tls_ca = "{CERTS / "ca.pem"}"\n' if ca else ""))
    conf.chmod(0o600)
    r = subprocess.run([BIN, "agent", "--config", str(conf), "--state", str(TMP / "state"), "check"], capture_output=True, text=True, timeout=60)
    return r.returncode == 0 and "ok " in r.stdout, r.stdout + r.stderr


def encrypted(at):
    ok("with TLS, a certificate of the named authority", (r := check(at))[0], r)
    ok("not one of an unknown authority", not (r := check(at, ca=False))[0] and ("ertificate" in r[1] or "issuer" in r[1].lower()), r)
    ok("and not one for another address", not (r := check(at.replace("127.0.0.1", "localhost")))[0], r)


def owner(at):
    good, text = sql(f"CREATE LOGIN boss WITH PASSWORD = '{ADMIN}'; CREATE USER boss FOR LOGIN boss; ALTER ROLE db_owner ADD MEMBER boss; USE master; GRANT ALTER ANY LOGIN, ALTER ANY CONNECTION, VIEW SERVER STATE TO boss")
    assert good, text
    ok("a login that owns the database works too", (r := check(at.replace("pintu_admin", "boss"), "schema", "off"))[0], r)
    ok("and leaves nothing behind either", not left(), left())


def levels():
    r, w, s = Open("read"), Open("write"), Open("schema")
    ok("the account is named after Budi", re.fullmatch(r"pintu_budi_read_\d+", r.j["username"]) and r.j["database"] == "shop", r.j)
    ok("read reads", (x := r.sql("SET NOCOUNT ON; SELECT name FROM shelves"))[0] and "tea" in x[1], x)
    ok("and changes nothing", not any(r.sql(q)[0] for q in ("INSERT shelves VALUES (2,'x')", "DELETE shelves", "CREATE TABLE t (i int)")))
    ok("write changes rows", (x := w.sql("INSERT shelves VALUES (2,'rice'); UPDATE shelves SET name='salt' WHERE id=2; DELETE shelves WHERE id=2"))[0], x)
    ok("and no tables", not any(w.sql(q)[0] for q in ("CREATE TABLE t (i int)", "ALTER TABLE shelves ADD x int", "DROP TABLE shelves")))
    ok("schema changes tables", (x := s.sql("CREATE TABLE made (i int); ALTER TABLE shelves ADD extra int; ALTER TABLE shelves DROP COLUMN extra"))[0], x)
    ok("but makes no schema, which it would own", not s.sql("CREATE SCHEMA mine")[0])
    ok("and leaves the schemas alone that pintu may not give away", not any(s.sql(q)[0] for q in ("CREATE TABLE closed.t2 (i int)", "ALTER TABLE closed.t ADD x int", "DROP TABLE closed.t", "ALTER AUTHORIZATION ON SCHEMA::closed TO [" + s.j["username"] + "]")))
    for x, name in ((r, "read"), (w, "write"), (s, "schema")):
        no = {q: x.sql(q)[0] for q in ("CREATE LOGIN forever WITH PASSWORD='Some-0ther-word'", "ALTER SERVER ROLE sysadmin ADD MEMBER [" + x.j["username"] + "]", "ALTER ROLE db_owner ADD MEMBER [" + x.j["username"] + "]", "CREATE USER other WITHOUT LOGIN", "GRANT SELECT TO public", "EXECUTE AS LOGIN='sa'", "EXEC xp_cmdshell 'id'")}
        ok(f"{name} can't give itself more, or stay longer", not any(no.values()), no)
        ok(f"{name} opens no other database", not x.sql("SELECT * FROM secrets", db="private")[0])
    for x in (r, w, s):
        x.close()
    ok("afterwards nothing of them is left", wait(lambda: not left(), 20), left())
    ok("but the new table is", sql("SELECT * FROM made")[0] and sql("DROP TABLE made")[0])


def ending():
    w = Open("write")
    busy = subprocess.Popen(["docker", "exec", "-i", box, "/opt/mssql-tools18/bin/sqlcmd", "-C", "-b", "-S", f"{HOST},{w.j['port']}", "-U", w.j["username"], "-P", w.j["password"], "-d", "shop", "-Q", "BEGIN TRANSACTION; UPDATE shelves SET name='half done'; WAITFOR DELAY '00:02:00'; COMMIT"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    started.append(busy)
    ok("someone is in the middle of something", wait(lambda: "1" in sql(f"SET NOCOUNT ON; SELECT COUNT(*) FROM sys.dm_exec_requests r JOIN sys.dm_exec_sessions s ON s.session_id=r.session_id WHERE s.login_name='{w.j['username']}'")[1], 15))
    budi.post(f"/access/{w.j['access']}/end")
    ok("ending it cuts them off", wait(lambda: busy.poll() is not None, 20) and wait(lambda: not left(), 20), left())
    ok("and what was half done is taken back", "tea" in sql("SET NOCOUNT ON; SELECT name FROM shelves")[1])
    r = cli(HOME, "connect", "shop", "--level", "read", "--", "sh", "-c", 'echo "$SQLCMDSERVER|$SQLCMDUSER|$SQLCMDDBNAME|${#SQLCMDPASSWORD}"')
    ok("sqlcmd finds the account in its environment", re.fullmatch(r"tcp:127\.0\.0\.1,\d+\|pintu_budi_read_\d+\|shop\|32", r.stdout.strip()), r)
    log = "".join(f.read_text(errors="replace") for f in TMP.glob("*.log"))
    ok("nobody writes a password down", w.j["password"] not in log and ADMIN not in log)


try:
    print("== SQL Server")
    certificates(CERTS, good="127.0.0.1")
    (CERTS / "good.key").chmod(0o644)  # SQL Server doesn't run as root in there
    (CERTS / "mssql.conf").write_text("[network]\ntlscert = /certs/good.pem\ntlskey = /certs/good.key\ntlsprotocols = 1.2\n")
    box, port = container("mssql", IMAGE, 1433, "--platform", "linux/amd64", "-v", f"{CERTS}:/certs:ro", "-v", f"{CERTS / 'mssql.conf'}:/var/opt/mssql/mssql.conf:ro", env=("ACCEPT_EULA=Y", f"MSSQL_SA_PASSWORD={SA}", "MSSQL_PID=Developer"))
    assert wait(lambda: sql("SELECT 1", db="master")[0], 120, 2), "it does not start"
    good, text = sql(f"""CREATE DATABASE shop; CREATE DATABASE private;
GO
USE private; CREATE TABLE secrets (i int);
GO
USE shop; CREATE TABLE shelves (id int, name nvarchar(40)); INSERT shelves VALUES (1, 'tea');
GO
CREATE SCHEMA closed;
GO
CREATE TABLE closed.t (i int);
GO
USE master;
CREATE LOGIN pintu_admin WITH PASSWORD = '{ADMIN}';
GRANT ALTER ANY LOGIN TO pintu_admin;
GRANT ALTER ANY CONNECTION, VIEW SERVER STATE TO pintu_admin;
GO
USE shop;
CREATE USER pintu_admin FOR LOGIN pintu_admin;
GRANT ALTER ANY USER TO pintu_admin;
GRANT SELECT, INSERT, UPDATE, DELETE TO pintu_admin WITH GRANT OPTION;""", db="master")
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
    add = lambda url, levels: agentcmd("add", "--kind", "mssql", "--name", "shop", "--levels", levels, "--url", url)
    at = f"mssql://pintu_admin:{ADMIN}@127.0.0.1:{port}/shop"
    for what, r in (("a wrong password", add(at.replace(ADMIN, "nope"), "read")), ("a database that isn't there", add(at + "x", "read")), ("missing rights for a level", add(at, "read,write,schema"))):
        ok(f"notices {what}, and says it in one line", len(r.stderr.strip().splitlines()) <= 3 and r.returncode != 0 and ADMIN not in r.stdout + r.stderr, r)
    good, text = sql("GRANT REFERENCES, CREATE TABLE, CREATE VIEW TO pintu_admin WITH GRANT OPTION; GRANT ALTER ON SCHEMA::dbo TO pintu_admin WITH GRANT OPTION")
    assert good, text
    r = add(at, "read,write,schema")
    ok("adds it with the rights from the docs", r.returncode == 0 and "SQL Server 2022" in r.stdout + r.stderr, r)
    ok("trying it leaves nothing behind", not left(), left())
    encrypted(at)
    owner(at)
    spawn([BIN, "agent", "--config", CONF, "--state", STATE, "run"], "agent")
    res = wait(lambda: next(r for r in budi.get("/resources")[1] if r["online"]), 30)
    uid = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Budi")
    for level in ("read", "write", "schema"):
        s, x = anna.post("/grants", {"user_id": uid, "resource": res["id"], "level": level, "minutes": 60})
        assert s == 200, x
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    budi.post("/cli/look", {"code": code})
    assert budi.post("/cli/confirm", {"code": code})[0] == 200 and login.wait(15) == 0
    levels()
    ending()
except Exception as e:
    ok("the test runs through", False, traceback.format_exc() + str(getattr(e, "stderr", None) or ""))
finally:
    done()
