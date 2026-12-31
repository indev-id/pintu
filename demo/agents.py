"""The agents of the demo. web-1 works, office-1 was switched off, and staging-1 never started.

`first` connects them and says what web-1 guards. `later` waits for the seeder, which first uses something and then lets
it break, the way it happens in real life: a machine is off, a password was changed, a cache was thrown away."""
import json, os, pathlib, subprocess, sys, time, tomllib
import cloud

SHARED, DATA = pathlib.Path("/shared"), pathlib.Path("/data")
PG = "postgres://pintu_admin:{}@orders-db/{}"


def wait(name):
    while not (SHARED / name).exists():
        time.sleep(0.5)


def place(agent):
    return ["--config", str(DATA / agent / "agent.toml"), "--state", str(DATA / agent / "state")]


def join(agent):
    wait(f"token-{agent}")
    (DATA / agent).mkdir(exist_ok=True)
    token = (SHARED / f"token-{agent}").read_text()
    subprocess.run(["pintu", "agent", *place(agent), "join", "http://pintu:3010", "--name", agent, "--insecure"], input=token, text=True, check=True)


def guard(agent, resources):
    """The same file that `pintu agent add` writes. Everything at once, because some of it changes along the way."""
    path = DATA / agent / "agent.toml"
    told = {k: v for k, v in tomllib.loads(path.read_text()).items() if k != "resource"}
    lines = [f"{k} = {json.dumps(v)}" for k, v in told.items()]
    for r in resources:
        lines += ["", "[[resource]]"] + [f"{k} = {json.dumps(v)}" for k, v in r.items()]
    new = path.with_suffix(".new")
    new.write_text("\n".join(lines) + "\n")
    new.chmod(0o600)
    new.replace(path)


def web(step):
    """1: how it starts. 2: a cache is told to be something else, and two things are taken out. 3: how it stays."""
    db, at = dict(tls="off"), "http://localhost:3928"
    cluster = dict(kind="kubernetes", url="https://cluster:6443", tls_ca="/shared/cluster-ca.crt", secret=(SHARED / "cluster-token").read_text().strip())
    files = dict(levels=["read", "write"], endpoint=at, tls="off")
    return [r for r in [
        dict(name="orders-db", kind="postgres", note="Orders and customers", levels=["read", "write", "schema"], url=PG.format("demo-pintu", "orders"), owner="shop_app", **db),
        dict(name="billing-db", kind="mysql", note="Invoices and payments", levels=["read", "write", "schema"], url="mysql://pintu_admin:demo-pintu@billing-db/billing", max_minutes=120, **db),
        dict(name="shop-db", kind="mariadb", note="What is on the shelves", levels=["read", "write"], url="mysql://pintu_admin:demo-pintu@shop-db/shop", direct="127.0.0.1:3913", **db),
        dict(name="catalog", kind="mongodb", note="Products of the shop", levels=["read", "write", "schema"], url="mongodb://pintu_admin:demo-pintu@catalog/catalog?authSource=admin", **db),
        dict(name="sessions", kind="redis", note="Who is signed in to the shop", levels=["read", "write"], url="redis://default:demo-root@sessions", **db),
        dict(name="cache", kind="valkey", note="Pages that were made before", levels=["read", "write"], url="redis://default:demo-root@cache", keys=["page:*"], **db),
        dict(name="invoices", kind="s3", note="Every invoice since January, as a file", bucket="invoices", folder="2026/", region="eu-central-1", key=cloud.MAKERS["aws"][0], secret=cloud.MAKERS["aws"][1], boundary=cloud.BOUNDARY, api=at, **files),
        dict(name="media", kind="r2", note="Pictures for the shop and the press", bucket="media", account=cloud.ACCOUNT, secret=cloud.MAKERS["r2"], api=f"{at}/client/v4", **files),
        dict(name="backups", kind="b2", note="Copies of the databases, one for each night", bucket="backups", region="eu-central-003", key=cloud.MAKERS["b2"][0], secret=cloud.MAKERS["b2"][1], api=at, **files),
        dict(name="assets", kind="spaces", note="Styles and scripts of the website", bucket="assets", region="fra1", secret=cloud.MAKERS["do"], api=at, **files),
        dict(name="uploads", kind="linode", note="Forms that customers sent", bucket="uploads", region="nl-ams", secret=cloud.MAKERS["linode"], api=at, **files),
        # These two stand for buckets at Hetzner and Google. People reach them through this agent, so its address is enough.
        dict(name="archive", kind="hetzner", note="Contracts and old papers", bucket="archive", region="fsn1", key="agent-files", secret="demo-pintu", **{**files, "endpoint": "http://photos:9000"}),
        dict(name="analytics", kind="gcs", note="Visitors and orders, day by day", bucket="analytics", key="agent-files", secret="demo-pintu", **{**files, "endpoint": "http://photos:9000"}),
        dict(name="photos", kind="silo", note="Pictures of the shop and the team", bucket="photos", key="agent-photos", secret="demo-pintu", api="http://photos:9000", **{**files, "endpoint": "http://localhost:3929"}),
        dict(name="shop-logs", kind="logs", note="What the shop is doing", levels=["read"], files=["/var/log/shop/*.log"]),
        dict(name="web-1", kind="ssh", note="The server of the shop", levels=["deploy", "ops"], address="127.0.0.1:22", record=True),
        dict(name="shop-dev", note="The shop to try things", levels=["view", "edit", "admin"], namespaces=["shop-dev"], **cluster),
        dict(name="shop-prod", note="The shop that customers see", levels=["view", "edit"], namespaces=["shop-prod"], **cluster),
        dict(name="mailbox", kind="tcp", note="The mail of this demo, as a web page", levels=["connect"], address="mail:8025") if step != 2 else None,
        # Someone changed the password of the database, and forgot the agent.
        dict(name="legacy-db", kind="postgres", note="The shop from before 2020", levels=["read"], url=PG.format("demo-pintu" if step < 3 else "changed-by-someone", "legacy"), **db),
        dict(name="old-cache", kind="tcp" if step == 1 else "redis", note="Not needed anymore", levels=["connect" if step == 1 else "read"], **({"address": "sessions:6379"} if step == 1 else {"url": "redis://default:demo-root@sessions", **db})) if step < 3 else None,
        dict(name="try-out", kind="tcp", note="Only a test", levels=["connect"], address="mail:8025") if step == 1 else None,
    ] if r]


if sys.argv[1] == "first":
    join("web-1")
    guard("web-1", web(1))
else:
    join("office-1")
    guard("office-1", [
        dict(name="reports-db", kind="postgres", note="Monthly numbers", levels=["read"], url=PG.format("demo-pintu", "reports"), tls="off"),
        dict(name="crm-db", kind="mssql", note="Customers and calls", levels=["read", "write"], url="mssql://pintu_admin:demo-pintu@crm-db/crm", tls="off"),
        dict(name="office-logs", kind="logs", note="The door and the printer", levels=["read"], files=["/var/log/shop/*.log"]),
    ])
    office = subprocess.Popen(["pintu", "agent", *place("office-1"), "run"])
    join("staging-1")
    join("test-1")
    wait("office-off")
    office.kill()  # like a machine that loses its power
    office.wait()
    for step in (2, 3):
        wait(f"step-{step}")
        guard("web-1", web(step))
