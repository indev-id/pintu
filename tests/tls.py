#!/usr/bin/env python3
"""The agent signs in to databases with TLS, and only to the right ones."""
import traceback
from concurrent.futures import ThreadPoolExecutor
from lib import *

C = TMP / "certs"
C.mkdir()


def openssl(*a):
    subprocess.run(["openssl", *map(str, a)], check=True, capture_output=True, cwd=C)


def cert(name, host):
    (C / f"{name}.ext").write_text(f"subjectAltName=IP:{host}\nbasicConstraints=CA:FALSE\n")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", f"{name}.key", "-out", f"{name}.csr", "-subj", f"/CN={name}")
    openssl("x509", "-req", "-in", f"{name}.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "2", "-extfile", f"{name}.ext", "-out", f"{name}.pem")
    (C / f"{name}.both").write_text((C / f"{name}.key").read_text() + (C / f"{name}.pem").read_text())


def check(kind, url, tls="verify", ca=True):
    conf = TMP / f"{kind}.toml"
    conf.write_text(f'server = "http://127.0.0.1:1"\nid = 1\nname = "x"\n[[resource]]\nname = "db"\nkind = "{kind}"\nurl = "{url}"\nlevels = ["read"]\ntls = "{tls}"\n' + (f'tls_ca = "{C / "ca.pem"}"\n' if ca else ""))
    conf.chmod(0o600)
    r = subprocess.run([BIN, "agent", "--config", str(conf), "--state", str(TMP / "state"), "check"], capture_output=True, text=True, timeout=60)
    return r.returncode == 0 and "ok " in r.stdout, r.stdout + r.stderr


try:
    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2", "-subj", "/CN=test-ca", "-addext", "basicConstraints=critical,CA:TRUE")
    cert("good", "127.0.0.1")
    cert("other", "10.9.9.9")
    vol = ["-v", f"{C}:/certs:ro"]
    own = "cp /certs/{0}.* /tmp/ && chmod 600 /tmp/{0}.* && chown {1} /tmp/{0}.* && exec docker-entrypoint.sh "
    pg = lambda n: container(f"pg-{n}", "postgres:17-alpine", 5432, *vol, "--entrypoint", "sh", env=["POSTGRES_PASSWORD=root"], cmd=["-c", own.format(n, "postgres") + f"postgres -c ssl=on -c ssl_cert_file=/tmp/{n}.pem -c ssl_key_file=/tmp/{n}.key"])
    with ThreadPoolExecutor() as ex:
        f = {"postgres": ex.submit(pg, "good"), "other": ex.submit(pg, "other"),
             "mysql": ex.submit(container, "my", "mysql:8.4", 3306, *vol, "--entrypoint", "sh", env=["MYSQL_ROOT_PASSWORD=root"], cmd=["-c", own.format("good", "mysql") + "mysqld --ssl-cert=/tmp/good.pem --ssl-key=/tmp/good.key --ssl-ca=/certs/ca.pem --require-secure-transport=ON"]),
             "mongodb": ex.submit(container, "mongo", "mongo:7", 27017, *vol, "--entrypoint", "sh", env=["MONGO_INITDB_ROOT_USERNAME=root", "MONGO_INITDB_ROOT_PASSWORD=root"], cmd=["-c", own.format("good", "mongodb") + "mongod --tlsMode requireTLS --tlsCertificateKeyFile /tmp/good.both --tlsCAFile /certs/ca.pem --tlsAllowConnectionsWithoutCertificates"]),
             "redis": ex.submit(container, "redis", "redis:7-alpine", 6379, *vol, "--entrypoint", "sh", cmd=["-c", own.format("good", "redis") + "redis-server --requirepass root --port 0 --tls-port 6379 --tls-cert-file /tmp/good.pem --tls-key-file /tmp/good.key --tls-ca-cert-file /certs/ca.pem --tls-auth-clients no"])}
        port = {k: v.result()[1] for k, v in f.items()}
    url = {"postgres": "postgres://postgres:root@127.0.0.1:{}/postgres", "mysql": "mysql://root:root@127.0.0.1:{}/mysql", "mongodb": "mongodb://root:root@127.0.0.1:{}/shop?authSource=admin&tls=true", "redis": "rediss://default:root@127.0.0.1:{}"}
    for k, u in url.items():
        u = u.format(port[k])
        last = [None]
        good = wait(lambda: (last.__setitem__(0, check(k, u)), last[0][0])[1], 120, 1)  # a database may start slowly, that is not what this is about
        ok(f"{k}: a certificate of the named authority", good, last[0])
        ok(f"{k}: not one of an unknown authority", not (r := check(k, u, ca=False))[0] and ("ertificate" in r[1] or "encrypted" in r[1] or "issuer" in r[1].lower()), r)
    r = check("postgres", url["postgres"].format(port["other"]))
    ok("not one for another address", not r[0] and "ertificate" in r[1], r)
except Exception:
    ok("the test runs through", False, traceback.format_exc())
finally:
    done()
