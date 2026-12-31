#!/usr/bin/env python3
"""Access to a cluster, against a real one: k3s in Docker, without a node, because only its API is needed. Also needs kubectl."""
import re, ssl, traceback
from lib import *

K3S = "rancher/k3s:v1.36.8-k3s1"
URL = f"http://127.0.0.1:{(PORT := free_port())}"
PW = "a long enough password"
DATA, STATE, CONF, HOME, CA = TMP / "data", TMP / "agent", TMP / "agent.toml", TMP / "budi", TMP / "ca.crt"
FILE = HOME / "kube" / "shop.yaml"
# Never the clusters of whoever runs this.
os.environ.update(HOME=str(TMP), KUBECONFIG=str(TMP / "nothing"))


def admin(*a, text=None):
    r = docker("exec", "-i", box, "kubectl", *a, input=text, check=False)
    return r.returncode == 0, (r.stdout + r.stderr).strip()


def must(*a, text=None):
    good, out = admin(*a, text=text)
    assert good, out
    return out


def agentcmd(*a, **kw):
    return subprocess.run([BIN, "agent", "--config", str(CONF), "--state", str(STATE), *map(str, a)], capture_output=True, text=True, **kw)


def agent(**env):
    n = (TMP / "agent.log").read_text().count("connected to") if (TMP / "agent.log").exists() else 0
    p = spawn([BIN, "agent", "--config", CONF, "--state", STATE, "run"], "agent", env)
    assert wait(lambda: (TMP / "agent.log").read_text().count("connected to") > n, 40), "the agent does not connect"
    return p


def there():
    """Every account and every right that pintu left in the cluster."""
    return must("get", "serviceaccounts,rolebindings,clusterrolebindings", "-A", "-l", "app.kubernetes.io/managed-by=pintu", "-o", "name").splitlines()


def pasted():
    """What an admin pastes, exactly as the page Agents shows it."""
    return re.search(r"const clusterBase = `(.*?)`;", (ROOT / "web/agents.js").read_text(), re.S)[1]


class Open:
    """pintu connect, in a terminal that stays open."""

    def __init__(self, name, level):
        self.p = subprocess.Popen([BIN, "connect", name, "--level", level, "--json"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
        line = self.p.stdout.readline()
        assert line, self.p.stderr.read()
        self.v = json.loads(line)
        self.copy = TMP / f"{self.v['access']}.yaml"
        shutil.copy(self.v["kubeconfig"], self.copy)

    def __call__(self, *a, text=None):
        r = subprocess.run(["kubectl", "--kubeconfig", str(self.copy), "--request-timeout=10s", *a], input=text, capture_output=True, text=True, timeout=40)
        return r.returncode == 0, (r.stdout + r.stderr).strip()

    def close(self):
        self.p.send_signal(2)
        self.p.wait(20)


def adding():
    def add(name, namespaces, levels="view,edit,admin", token=TOKEN, ca=CA, url=None):
        return agentcmd("add", "--kind", "kubernetes", "--name", name, "--levels", levels, "--namespaces", namespaces, "--url", url or AT, "--ca", ca, env={**os.environ, "PINTU_STORAGE_SECRET": token})

    r = add("shop", "shop")
    ok("adds a namespace", r.returncode == 0 and "Kubernetes v1." in r.stdout, r)
    r = add("whole", "*", "view")
    said = re.search(r"kubectl (create clusterrolebinding .*)", r.stderr + r.stdout)
    ok("says which command is missing for a look at the whole cluster", r.returncode != 0 and said and '"whole"' not in CONF.read_text(), r)
    must(*said[1].split())
    r = add("whole", "*", "view")
    ok("and that command is all it takes", r.returncode == 0, r)
    r = add("staging", "shop,staging")
    said = re.search(r"kubectl (create rolebinding .*)", r.stderr + r.stdout)
    ok("the same for a namespace that isn't open to it", r.returncode != 0 and said and "-n staging" in said[1], r)
    must(*said[1].split())
    r = add("staging", "shop,staging", "view,edit")
    ok("several namespaces can be one thing", r.returncode == 0, r)
    for what, a, says in (
        ("a namespace that isn't there", ("wrong", "nothing"), "if there is such a namespace"), ("more than a look at the whole cluster", ("wrong", "*"), "only have the level view"),
        ("more than a look at the heart of the cluster", ("wrong", "kube-system", "edit"), "only have the level view"), ("more than a look at its own accounts", ("wrong", "pintu", "view,admin"), "only have the level view"),
        ("a level that doesn't exist", ("wrong", "shop", "cluster-admin"), "cluster-admin"), ("a wrong token", ("wrong", "shop", "view", TOKEN[:-9] + "AAAAAAAAA"), "doesn't accept the token"),
        ("another cluster in its place", ("wrong", "shop", "view", TOKEN, OTHER), "can't reach the cluster"), ("an address without https", ("wrong", "shop", "view", TOKEN, CA, AT.replace("https", "http")), "https://"),
    ):
        r = add(*a)
        ok(f"notices {what}", r.returncode != 0 and says in r.stdout + r.stderr and '"wrong"' not in CONF.read_text() and TOKEN not in r.stdout + r.stderr, r)
    ok("trying it leaves nothing behind", not there(), there())
    ok("the file with the token is only for the agent", CONF.stat().st_mode & 0o77 == 0, oct(CONF.stat().st_mode))


def may(verb, what, *more, who="system:serviceaccount:pintu:pintu-agent"):
    return admin("auth", "can-i", verb, what, f"--as={who}", *more)[1].splitlines()[-1] == "yes"


def the_agent_itself():
    ok("the agent can't look at anything", not any(may(v, w, "-n", "shop") for v, w in (("list", "pods"), ("get", "secrets"), ("list", "serviceaccounts"), ("create", "deployments"))))
    ok("or take over accounts that are in use there", not may("create", "serviceaccounts/token", "-n", "shop") and not may("create", "serviceaccounts/token", "-n", "kube-system"))
    bad = {"apiVersion": "rbac.authorization.k8s.io/v1", "kind": "RoleBinding", "metadata": {"name": "bad", "namespace": "shop"}, "roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole", "name": "cluster-admin"},
        "subjects": [{"kind": "ServiceAccount", "name": "pintu-agent", "namespace": "pintu"}]}
    me = "--as=system:serviceaccount:pintu:pintu-agent"
    tries = {
        "cluster-admin": admin("create", me, "-f", "-", text=json.dumps(bad)),
        "edit everywhere": admin("create", me, "clusterrolebinding", "bad", "--clusterrole=edit", "--serviceaccount=pintu:pintu-agent"),
        "edit in kube-system": admin("create", me, "rolebinding", "bad", "-n", "kube-system", "--clusterrole=edit", "--serviceaccount=pintu:pintu-agent"),
    }
    ok("or give anyone more than these roles in these namespaces", all(not good and "forbidden" in out.lower() for good, out in tries.values()), tries)


APP = json.dumps({"apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": "web"}, "spec": {"selector": {"matchLabels": {"a": "b"}}, "template": {"metadata": {"labels": {"a": "b"}}, "spec": {"containers": [{"name": "c", "image": "x"}]}}}})


def using():
    v = Open("shop", "view")
    name = v.v["username"]
    ok("people get a kubeconfig of their own", re.fullmatch(r"pintu-budi-view-\d+", name) and v.v["namespace"] == "shop" and FILE.stat().st_mode & 0o77 == 0, v.v)
    ok("the cluster knows who that is", v("auth", "whoami", "-o", "json")[1].count(f"system:serviceaccount:pintu:{name}") == 1, v("auth", "whoami"))
    info = json.loads(must("get", "serviceaccount", name, "-n", "pintu", "-o", "json"))["metadata"]
    ok("and an admin sees it too", info["annotations"]["pintu/for"] == "budi@example.com", info)
    ok("with view, people look around", v("get", "pods,deployments,configmaps")[0], v("get", "pods"))
    ok("but not at secrets", not v("get", "secrets")[0] and not v("get", "secret", "card-key")[0])
    ok("and change nothing", not v("apply", "-f", "-", text=APP)[0] and not v("delete", "configmap", "greeting")[0])
    ok("no other namespace opens", not v("get", "pods", "-n", "staging")[0] and not v("get", "pods", "-A")[0] and not v("get", "nodes")[0])
    ok("the way there is encrypted up to the cluster itself", "certificate-authority-data" in v.copy.read_text() and "insecure" not in v.copy.read_text())
    e = Open("shop", "edit")
    ok("with edit, they change things", e("apply", "-f", "-", text=APP)[0] and e("scale", "deployment", "web", "--replicas=0")[0] and e("get", "secret", "card-key")[0], e("apply", "-f", "-", text=APP))
    ok("but not who may do what", not e("create", "rolebinding", "more", "--clusterrole=admin", f"--serviceaccount=pintu:{e.v['username']}")[0])
    ok("nobody gets hold of the accounts of others", not e("create", "token", name, "-n", "pintu")[0] and not e("get", "serviceaccounts", "-n", "pintu")[0] and not e("create", "token", "pintu-agent", "-n", "pintu")[0])
    a = Open("shop", "admin")
    ok("with admin, they decide who may do what in there", a("create", "rolebinding", "helper", "--clusterrole=view", "--user=someone")[0])
    ok("but can't rule the cluster", not a("create", "clusterrolebinding", "all", "--clusterrole=cluster-admin", f"--serviceaccount=pintu:{a.v['username']}")[0] and not a("create", "rolebinding", "all", "--clusterrole=cluster-admin", "--user=someone")[0])
    w = Open("whole", "view")
    ok("the whole cluster can be looked at", w("get", "pods", "-A")[0] and w("get", "configmaps", "-n", "kube-system")[0] and not w("get", "secrets", "-A")[0] and not w("delete", "configmap", "greeting", "-n", "shop")[0], w("get", "pods", "-A"))
    b = Open("staging", "edit")
    ok("several namespaces open together", b("get", "pods", "-n", "shop")[0] and b("get", "pods", "-n", "staging")[0] and not b("get", "pods", "-n", "kube-system")[0])
    ok("everyone has an account of their own", len({x.v["username"] for x in (v, e, a, w, b)}) == 5)
    token = re.search(r'token: "(.*)"', v.copy.read_text())[1]
    claims = json.loads(base64.urlsafe_b64decode(token.split(".")[1] + "=="))
    ok("the token ends by itself, too", abs(claims["exp"] - v.v["expires_at"] / 1000) < 15, (claims["exp"], v.v["expires_at"]))
    for x in (v, e, a, w, b):
        x.close()
    ok("once they stop, nothing is left", wait(lambda: not there(), 15), there())
    ok("also not on their computer", not list((HOME / "kube").iterdir()), list((HOME / "kube").iterdir()))

    def asks():
        c = ssl.create_default_context(cafile=CA)
        r = urllib.request.Request(f"{AT}/api/v1/namespaces/shop/pods", headers={"authorization": f"Bearer {token}"})
        try:
            return urllib.request.urlopen(r, context=c, timeout=10).status
        except urllib.error.HTTPError as x:
            return x.code

    # The cluster remembers for some seconds that a token was good.
    ok("and the token opens nothing anymore, also not directly", wait(lambda: asks() == 401, 30), asks())
    r = cli(HOME, "connect", "shop", "--level", "view", "--", "kubectl", "get", "configmap", "greeting", "-o", "jsonpath={.data.say}")
    ok("one command works too", r.returncode == 0 and r.stdout == "hello", r)
    r = cli(HOME, "connect", "shop", "--level", "view", "--", "kubectl", "get", "secrets")
    ok("and gives back how it ended", r.returncode == 1 and "forbidden" in r.stderr.lower(), r)
    p = subprocess.Popen([BIN, "connect", "shop", "--level", "view"], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME)})
    text = "".join(iter(lambda: p.stdout.readline(), "Leave this open while you work. Ctrl-C ends the access.\n"))
    ok("in a terminal it says what to do", f'export KUBECONFIG="{FILE}"' in text and token not in text and "kubectl get pods" in text, text)
    p.send_signal(2)
    p.wait(20)


def two_at_once():
    a, b = Open("shop", "view"), Open("shop", "edit")
    mine = [pathlib.Path(x.v["kubeconfig"]) for x in (a, b)]
    ok("two terminals with one cluster don't get in each other's way", mine[0] == FILE and mine[1] != FILE and a.copy.read_text() == mine[0].read_text() and a.v["username"] in b_name(mine[0]) and b.v["username"] in b_name(mine[1]), mine)
    r = cli(HOME, "connect", "shop", "--level", "view", "--", "sh", "-c", 'echo "$KUBECONFIG"')
    ok("one command never finds the access of another one", r.stdout.strip() not in map(str, [*mine, ""]) and mine[0].exists(), r)
    b.close()
    ok("closing one leaves the other", mine[0].exists() and not mine[1].exists() and a("get", "pods")[0])
    a.close()


def b_name(f):
    """Who the token in this file is for."""
    return base64.urlsafe_b64decode(re.search(r'token: "(.*)"', f.read_text())[1].split(".")[1] + "==").decode()


def changes(ag):
    s, a = budi.post("/access", {"grant_id": grants["staging", "edit"]["id"]})
    assert s == 200 and len(there()) == 3, (a, there())
    stop(ag)
    before = CONF.read_text()
    assert '"staging"]' in before.replace("\n", "").replace(",]", "]").replace(" ", ""), before
    CONF.write_text(re.sub(r'(\[\s*"shop"),\s*"staging",?\s*\]', r"\1]", before))
    ag = agent()
    ok("a namespace that was taken away while the agent was off closes for everyone", wait(lambda: not there(), 20), (there(), CONF.read_text() != before))
    s, a = budi.post("/access", {"grant_id": grants["staging", "edit"]["id"]})
    n = len(there())
    CONF.write_text(before)
    time.sleep(4)
    budi.post(f"/access/{a['id']}/end")
    ok("one that is added doesn't get in the way of cleaning up", s == 200 and n == 2 and wait(lambda: not there(), 15), (s, n, there()))
    s, a = budi.post("/access", {"grant_id": grants["shop", "view"]["id"]})
    budi.post(f"/access/{a['id']}/end")
    name = f"pintu-budi-view-{a['id'] + 1}"
    must("create", "serviceaccount", name, "-n", "pintu")
    s, r = budi.post("/access", {"grant_id": grants["shop", "view"]["id"]})
    ok("an account of someone else with the same name stays theirs", s == 409 and "already is an account" in json.dumps(r) and admin("get", "serviceaccount", name, "-n", "pintu")[0], (s, r))
    must("delete", "serviceaccount", name, "-n", "pintu")
    return ag


def trouble(ag):
    def use():
        s, r = budi.post("/access", {"grant_id": grants["shop", "view"]["id"]})
        assert s == 200, r
        return r

    now = lambda: anna.get("/access?scope=now")[1]
    a = use()
    must("delete", "serviceaccount", a["credentials"]["username"], "-n", "pintu")
    budi.post(f"/access/{a['id']}/end")
    ok("an account that someone else removed is no trouble", wait(lambda: not now() and not there(), 10), (now(), there()))
    a = use()
    ag.kill()
    ag.wait()
    budi.post(f"/access/{a['id']}/end")
    ok("without the agent, the account stays for now", len(there()) == 2, there())
    ag = agent()
    ok("when it is back, it removes it", wait(lambda: not there(), 30), there())
    a = use()
    docker("pause", box)
    budi.post(f"/access/{a['id']}/end")
    said = wait(lambda: next((x["error"] for x in now() if x["error"]), None), 25)
    s, r = budi.post("/access", {"grant_id": grants["shop", "view"]["id"]})
    docker("unpause", box)
    ok("when the cluster doesn't answer, that is a clear error", said and "cluster" in said and s == 409 and "cluster" in json.dumps(r), (said, s, r))
    ok("and the account goes once it does", wait(lambda: not there(), 90, 1), there())
    log = "".join(f.read_text(errors="replace") for f in TMP.glob("*.log")) + json.dumps(anna.get("/audit")[1]) + json.dumps(anna.get("/resources")[1])
    ok("nobody writes a token down", all(x not in log for x in (TOKEN, a["credentials"]["password"])) and all(a["credentials"]["password"] not in f.read_text(errors="replace") for f in STATE.rglob("*") if f.is_file()))


try:
    assert shutil.which("kubectl"), "this test needs kubectl"
    box, port = container("k3s", K3S, 6443, "--tmpfs", "/run", cmd=("server", "--disable-agent", "--disable", "traefik,metrics-server,servicelb,local-storage,coredns", "--disable-helm-controller", "--tls-san", "127.0.0.1"))
    AT = f"https://127.0.0.1:{port}"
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

    assert wait(lambda: admin("get", "clusterrole", "view")[0] and admin("get", "serviceaccount", "default")[0], 60, 1), "the cluster does not start"
    print("Setting it up")
    for n in ("shop", "staging"):
        must("create", "namespace", n)
    must("create", "configmap", "greeting", "-n", "shop", "--from-literal=say=hello")
    must("create", "secret", "generic", "card-key", "-n", "shop", "--from-literal=key=1234")
    must("apply", "-f", "-", text=pasted())
    must("create", "rolebinding", "pintu-agent", "-n", "shop", "--clusterrole=pintu-agent", "--serviceaccount=pintu:pintu-agent")
    TOKEN = must("create", "token", "pintu-agent", "-n", "pintu", "--duration=24h")
    CA.write_text(docker("exec", box, "cat", "/var/lib/rancher/k3s/server/tls/server-ca.crt").stdout)
    (OTHER := TMP / "other.crt").write_text(docker("exec", box, "cat", "/var/lib/rancher/k3s/server/tls/client-ca.crt").stdout)
    s, t = anna.post("/agents/token")
    found = agent(PINTU_JOIN_URL=URL, PINTU_JOIN_TOKEN=t["token"], PINTU_NAME="cluster-1")
    ok("an agent joins by itself when it starts for the first time", anna.get("/agents")[1][0]["name"] == "cluster-1" and t["token"] not in (TMP / "agent.log").read_text() + CONF.read_text(), anna.get("/agents"))
    stop(found)
    found = agent(PINTU_JOIN_URL=URL, PINTU_JOIN_TOKEN=t["token"], PINTU_NAME="cluster-1")
    ok("and only then", len(anna.get("/agents")[1]) == 1, anna.get("/agents"))
    adding()
    the_agent_itself()
    res = wait(lambda: (x := {r["name"]: r for r in budi.get("/resources")[1]}) and len(x) == 3 and all(r["online"] for r in x.values()) and x, 15)
    ok("people see them", res and {r["kind"] for r in res.values()} == {"kubernetes"} and [l["name"] for l in res["shop"]["levels"]] == ["view", "edit", "admin"], res)
    uid = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Budi")
    for r in res.values():
        for level in r["levels"]:
            s, x = anna.post("/grants", {"user_id": uid, "resource": r["id"], "level": level["name"], "minutes": 60})
            assert s == 200, x
    grants = {(g["resource"]["name"], g["level"]): g for g in budi.get("/grants")[1]}
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    s, r = budi.post("/cli/confirm", {"code": code})
    assert s == 200 and login.wait(15) == 0, r
    print("\nUsing it")
    using()
    two_at_once()
    found = changes(found)
    print("\nWhen things go wrong")
    trouble(found)
except Exception as e:
    ok("the test runs through", False, traceback.format_exc() + str(getattr(e, "stderr", None) or ""))
finally:
    done()
