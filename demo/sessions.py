"""What people did on web-1, so that there are recordings: typed by a program, with the pauses that people make."""
import concurrent.futures, fcntl, os, pathlib, pty, random, select, shlex, signal, struct, subprocess, tempfile, termios, time
from lib import wait


class Keyboard:
    """Someone who types in a terminal."""

    def __init__(self, person, where, cols=100, rows=26):
        env = person.env(PINTU_OTP=person.otp(), TERM="xterm-256color")
        self.pid, self.fd = pty.fork()
        if not self.pid:
            os.execvpe("pintu", ["pintu", "ssh", where], env)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        assert "$ " in self.read(30, "$ "), "web-1 didn't answer"

    def read(self, seconds, until=None):
        text, end = "", time.time() + seconds
        while time.time() < end and not (until and until in text):
            if select.select([self.fd], [], [], 0.1)[0]:
                try:
                    text += os.read(self.fd, 65536).decode(errors="replace")
                except OSError:
                    break
        return text

    def type(self, text, enter=True):
        for c in text:
            os.write(self.fd, c.encode())
            self.read(random.uniform(0.03, 0.12))
        if enter:
            os.write(self.fd, b"\r")

    def close(self):
        self.type("exit")
        self.read(15)
        os.waitpid(self.pid, 0)


def certificate(budi):
    k = Keyboard(budi, "deploy@web-1")
    for line, look in (("uptime", 1.5), ("df -h /", 2), ("cd /srv/shop && ls -l", 2), ("tail -n 4 /var/log/shop/app.log", 3)):
        k.type(line)
        k.read(look)
    k.type("./renew-certificate")
    assert "certificate: " in k.read(30, "certificate: "), "Nobody asked for the password"
    k.read(1)
    k.type("a password that nobody should see")
    k.read(4)
    k.type("vi shop.conf")
    k.read(1.5)
    k.type("Go# New certificate, good for 90 days", enter=False)
    k.read(1)
    k.type("\x1b:wq")
    k.read(1)
    k.type("./restart")
    k.read(5.5)
    k.type("tail -n 2 /var/log/shop/app.log")
    k.read(2)
    k.close()


def cut_off(budi):
    """Follows a log, and presses "End" on the web page while that still runs."""
    p = subprocess.Popen(["pintu", "ssh", "deploy@web-1", "tail -f /var/log/shop/app.log"], env=budi.env(PINTU_OTP=budi.otp()), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    p.stdout.readline()
    time.sleep(9)
    now = next(a["id"] for a in budi.do("GET", "/access?scope=now") if a["resource"]["name"] == "web-1")
    budi.do("POST", f"/access/{now}/end")
    p.wait(30)


def updates(hadi):
    for command in ("free -m; df -h /; ps -o user,pid,comm | head -n 12", "/etc/init.d/shop status"):
        subprocess.run(["pintu", "ssh", "ops@web-1", command], env=hadi.env(PINTU_OTP=hadi.otp()), stdin=subprocess.DEVNULL, capture_output=True)
    copy(hadi)


def copy(hadi):
    p = subprocess.Popen(["pintu", "ssh", "ops@web-1", "--tunnel", "--port", "2200"], env=hadi.env(PINTU_OTP=hadi.otp()), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    options = shlex.split(next(line for line in iter(p.stdout.readline, "") if line.strip().startswith("ssh -p")))[3:-1]
    with tempfile.TemporaryDirectory() as t:
        new = pathlib.Path(t) / "shop-2.4.tar"
        new.write_bytes(random.randbytes(400_000))
        steps = f"cd /srv/shop/releases\nput {new} shop-2.4.tar.part\nrename shop-2.4.tar.part shop-2.4.tar\nchmod 640 shop-2.4.tar\nget shop-2.3.tar {t}/before.tar\n-rm shop-2.1.tar\nrm shop-2.2.tar\n"
        r = subprocess.run(["sftp", "-F", "none", "-P", "2200", *options, "-b", "-", "ops@127.0.0.1"], input=steps, capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
    p.send_signal(signal.SIGINT)
    p.wait(30)


def start(budi, hadi):
    """Both at the same time, while the seeder goes on. Neither of them may do anything else until it is `done`."""
    def two():
        certificate(budi)
        cut_off(budi)

    ex = concurrent.futures.ThreadPoolExecutor()
    return [ex.submit(two), ex.submit(updates, hadi)]


def done(doing, anna):
    """Waits until all of it came in, and says which is which."""
    for d in doing:
        d.result()
    found = wait(lambda: (r := anna.do("GET", "/recordings")) and len(r) == 5 and r, 60)
    assert found, f"The recordings of web-1 didn't come in: {anna.do('GET', '/recordings')}"
    return {r["kind"] if r["kind"] != "command" else {0: "command", None: "cut"}.get(r["exit"], "failed"): r["id"] for r in found}
