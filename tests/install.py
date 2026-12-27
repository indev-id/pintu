#!/usr/bin/env python3
"""The installer on a real Debian with systemd and sshd, in a throwaway container.

    python3 tests/install.py path/to/pintu-for-linux        a static build, for the processor of this machine
"""
import hashlib, platform, re, shutil, subprocess, sys, traceback
from lib import *

ARCH = {"arm64": "arm64", "aarch64": "arm64"}.get(platform.machine(), "amd64")
NAME, IMAGE = f"pintu-test-{os.getpid()}-systemd", "pintu-test-systemd"
dl = TMP / "dl"
dl.mkdir()
shutil.copy(sys.argv[1], dl / f"pintu-linux-{ARCH}")
(dl / f"pintu-linux-{ARCH}.sha256").write_text(hashlib.sha256((dl / f"pintu-linux-{ARCH}").read_bytes()).hexdigest() + "  pintu\n")
shutil.copy(ROOT / "install.sh", dl / "install.sh")
(TMP / "Dockerfile").write_text("""FROM debian:trixie-slim
RUN apt-get update -qq && apt-get install -y -qq systemd systemd-sysv openssh-server curl ca-certificates sudo >/dev/null && useradd -m -s /bin/bash deploy
CMD ["sh", "-c", "mount -o remount,rw /sys/fs/cgroup && exec /sbin/init"]
""")


def sh(script, user="root", input=None):
    r = subprocess.run(["docker", "exec", "-i", "-u", user, NAME, "sh", "-c", script], capture_output=True, text=True, input=input, timeout=90)
    return r.returncode, r.stdout + r.stderr


FROM = "PINTU_DOWNLOAD_URL=file:///dl"
try:
    subprocess.run(["docker", "build", "-q", "-t", IMAGE, str(TMP)], check=True, capture_output=True)
    port = free_port()
    # systemd needs its own cgroups and mounts. The container shares nothing else with this machine.
    containers.append(NAME)
    subprocess.run(["docker", "run", "-d", "--name", NAME, "--cgroupns=private", "--cap-add", "SYS_ADMIN", "--security-opt", "seccomp=unconfined", "--security-opt", "apparmor=unconfined",
                    "--tmpfs", "/run", "--tmpfs", "/run/lock", "-v", f"{dl}:/dl:ro", "-p", f"127.0.0.1:{port}:3010", IMAGE], check=True, capture_output=True)
    ok("systemd is up", wait(lambda: sh("systemctl is-system-running")[1].strip() in ("running", "degraded"), 40), sh("systemctl is-system-running")[1])

    print("The server")
    URL = f"http://127.0.0.1:{port}"
    good, bad = (dl / f"pintu-linux-{ARCH}.sha256").read_text(), "0" * 64 + "  pintu\n"
    (dl / f"pintu-linux-{ARCH}.sha256").write_text(bad)
    c, o = sh(f"{FROM} sh /dl/install.sh server")
    ok("a download with a wrong checksum is refused", c != 0 and "checksum" in o and sh("test -e /usr/local/bin/pintu")[0] != 0, o)
    (dl / f"pintu-linux-{ARCH}.sha256").write_text(good)
    c, o = sh(f"{FROM} PINTU_LISTEN=0.0.0.0:3010 PINTU_URL={URL} sh /dl/install.sh server")
    link = re.search(r"http\S+/setup#\w+", o)
    ok("installs, starts and prints the setup link", c == 0 and link, o)
    ok("the service runs as its own user, without rights", "pintu" == sh("ps -o user= -C pintu 2>/dev/null || stat -c %U /proc/$(systemctl show -p MainPID --value pintu)")[1].strip() and "CapEff:\t0000000000000000" in sh("cat /proc/$(systemctl show -p MainPID --value pintu)/status")[1])
    ok("its data and settings are private", sh("stat -c %a /var/lib/pintu /etc/pintu/pintu.env /var/lib/pintu/pintu.key")[1].split() == ["700", "600", "600"], sh("ls -la /var/lib/pintu /etc/pintu")[1])
    ok("sudo pintu server setup-link finds the data", link and link[0] in sh("pintu server setup-link")[1], sh("pintu server setup-link")[1])
    anna = Http(URL)
    s, r = anna.post("/auth/setup", {"code": link[0].split("#")[1], "email": "anna@example.com", "name": "Anna", "password": "a long enough password"})
    ok("the link works", s == 200, r)
    anna.enroll()

    print("\nThe agent, from the server's own copy")
    tok = anna.post("/agents/token")[1]["token"]
    # Inside the container the server is on 3010, and the script has the address from outside.
    fix = f"curl -fsSL http://127.0.0.1:3010/install.sh | sed 's#{URL}#http://127.0.0.1:3010#'"
    c, o = sh(f"{fix} | sh -s -- agent wrong-token")
    ok("a wrong token is refused with a reason", c != 0 and "Downloaded and checked" in o and "token" in o, o)
    c, o = sh(f"{fix} | PINTU_NAME=box sh -s -- agent {tok}")
    ok("installs, connects and starts", c == 0 and "Connected" in o, o)
    ok("the agent is online", wait(lambda: any(a["name"] == "box" and a["online"] for a in anna.get("/agents")[1]), 10), anna.get("/agents")[1])
    ok("its settings belong to it alone", sh("stat -c '%U %a' /etc/pintu/agent.toml")[1].strip() == "pintu-agent 600")
    sh("echo 'hello from the log' > /var/log/app.log; chown root:adm /var/log/app.log; chmod 640 /var/log/app.log")
    c, o = sh("pintu agent add --kind logs --name app-log --files '/var/log/*.log' && pintu agent add --kind ssh --name box-ssh --levels deploy")
    ok("sudo pintu agent add works", c == 0, o)
    ok("and leaves the file to the agent", sh("stat -c '%U %a' /etc/pintu/agent.toml")[1].strip() == "pintu-agent 600")
    c, o = sh("systemctl start ssh; pintu agent trust-ssh")
    ok("sshd accepts pintu's certificates from now on", c == 0 and "pintu_authority.pub" in sh("sshd -T | grep -i trustedusercakeys")[1], o)
    res = wait(lambda: (lambda l: {x["name"]: x for x in l} if len(l) == 2 else None)(anna.get("/resources")[1]), 10)
    ok("the running agent noticed both", res and all(x["online"] for x in res.values()), res)

    print("\nUse it, as a normal person on another account")
    l = anna.post("/invites", {"emails": ["budi@example.com"], "role": "member"})[1]["invited"][0]["link"]
    budi = Http(URL)
    budi.post("/auth/join", {"token": l.split("#")[1], "name": "Budi", "password": "a long enough password"})
    budi.enroll()
    uid = next(u["id"] for u in anna.get("/users")[1] if u["name"] == "Budi")
    rule = anna.get("/rules")[1][0]
    anna.put(f"/rules/{rule['id']}", {**rule, "otp_use": False})  # tests/e2e.py covers the codes
    for n, lev in (("app-log", "read"), ("box-ssh", "deploy")):
        s, r = anna.post("/grants", {"user_id": uid, "resource": res[n]["id"], "level": lev, "minutes": 60})
        ok(f"access to {n}", s == 200, r)
    HOME = TMP / "home"
    login = subprocess.Popen([BIN, "login", URL], stdout=subprocess.PIPE, text=True, env={**os.environ, "PINTU_HOME": str(HOME), "PINTU_NO_BROWSER": "1"})
    code = next(l.split()[1] for l in iter(login.stdout.readline, "") if l.startswith("Enter"))
    ok("signs in", budi.post("/cli/confirm", {"code": code})[0] == 200 and login.wait(15) == 0)
    me = lambda *a: cli(HOME, *a)
    r = me("logs", "app-log", "app.log")
    ok("reads a log that only the group adm may read", "hello from the log" in r.stdout, r.stdout + r.stderr)
    r = me("ssh", "deploy@box-ssh", "whoami")
    ok("signs in with ssh, with no key on the server", r.stdout.strip() == "deploy" and sh("ls /home/deploy/.ssh")[0] != 0, r.stdout + r.stderr)

    print("\nUpgrade and remove")
    before = sh("cat /etc/pintu/pintu.env /etc/pintu/agent.toml")[1]
    c, o = sh(f"{FROM} sh /dl/install.sh server && {FROM} sh /dl/install.sh agent")
    ok("running it again upgrades and keeps everything", c == 0 and sh("cat /etc/pintu/pintu.env /etc/pintu/agent.toml")[1] == before and wait(lambda: any(a["online"] for a in anna.get("/agents")[1]), 15), o)
    c, o = sh(f"{FROM} sh /dl/install.sh client")
    ok("the client alone", c == 0 and "pintu login" in o, o)
    c, o = sh("sh /dl/install.sh uninstall")
    ok("uninstall stops everything and keeps the data", c == 0 and sh("systemctl is-active pintu pintu-agent; test -e /usr/local/bin/pintu")[0] != 0 and sh("test -f /var/lib/pintu/pintu.db && test -f /etc/pintu/agent.toml")[0] == 0, o)
    ok("sshd is as before", "pintu" not in sh("sshd -T | grep -i trustedusercakeys")[1], sh("sshd -T | grep -i trusted")[1])
except Exception:
    ok("the test runs through", False, traceback.format_exc() + sh("journalctl -u pintu -u pintu-agent --no-pager -n 15")[1])
finally:
    done()
