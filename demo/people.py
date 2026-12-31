"""The people of the demo, the way they would use pintu themselves: in a browser, or with the command line."""
import json, os, pathlib, re, signal, subprocess, time, urllib.request
from lib import Http, totp, wait

URL, PASSWORD, SHARED = "http://pintu:3010", "pintu demo password", pathlib.Path("/shared")


class Person(Http):
    """Someone with a browser and an authenticator app."""

    def __init__(self, key):
        super().__init__(URL)
        self.key, self.email, self.step = key, f"{key}@example.com", 0

    def enroll(self):
        super().enroll()
        self.step = int(time.time()) // 30

    def otp(self):
        """A code that was not used yet. Each works once."""
        while True:
            now = int(time.time()) // 30
            for ahead in (0, 1):
                if now + ahead > self.step:
                    self.step = now + ahead
                    return totp(self.secret, ahead)
            time.sleep(0.5)

    def do(self, method, path, body=None, expect=200):
        body = None if method == "GET" else body or {}
        status, answer = self.call(method, "/api" + path, body)
        if status == 403 and isinstance(answer, dict) and answer.get("code") == "otp":
            status, answer = self.call(method, "/api" + path, body, otp=self.otp())
        assert status == expect, (self.key, method, path, status, answer)
        return answer

    def ask(self, resource, level, minutes, reason=""):
        return self.do("POST", "/requests", {"resource": resource, "level": level, "minutes": minutes, "permanent": minutes is None, "reason": reason})["id"]

    def approve(self, request):
        self.do("POST", f"/requests/{request}/approve")

    def deny(self, request, note=""):
        self.do("POST", f"/requests/{request}/deny", {"note": note})

    def give(self, who, resource, level, minutes=None, note=""):
        """The number of a request, if the rule wants others to say yes too."""
        return self.do("POST", "/grants", {"user_id": who, "resource": resource, "level": level, "minutes": minutes, "permanent": minutes is None, "note": note})["request"]

    # An AI assistant

    def assistant(self, name, app, days=30, ask=True, everyone=False):
        """A personal token for one."""
        return self.do("POST", "/tokens", {"name": name, "app": app, "days": days, "ask": ask, "all": everyone})["token"]

    def tell(self, token, tool, **what):
        """What the assistant with this token does. It is a program, so it has no cookie."""
        call = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": what}}
        status, answer = Http(URL).call("POST", "/mcp", call, bearer=token)
        assert status == 200 and not answer["result"]["isError"], (self.key, tool, status, answer)
        return answer["result"]["structuredContent"]

    # The command line

    def env(self, **more):
        return {**os.environ, "PINTU_HOME": str(SHARED / "home" / self.key), "PINTU_NO_BROWSER": "1", **more}

    def connect_computer(self):
        p = subprocess.Popen(["pintu", "login", URL, "--insecure"], stdout=subprocess.PIPE, text=True, env=self.env())
        code = next(line.split()[1] for line in iter(p.stdout.readline, "") if line.startswith("Enter"))
        self.do("POST", "/cli/confirm", {"code": code})
        assert p.wait(20) == 0, f"{self.key} could not sign in on the command line"

    def open(self, resource, level, otp=False):
        return Tunnel(self.env(**({"PINTU_OTP": self.otp()} if otp else {})), resource, level)


class Tunnel:
    """`pintu connect`, until it is closed."""

    def __init__(self, env, resource, level):
        self.process = subprocess.Popen(["pintu", "connect", resource, "--level", level, "--json"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        text = ""
        for line in iter(self.process.stdout.readline, ""):
            text += line
            try:
                self.told = json.loads(text)
                return
            except ValueError:
                pass
        raise RuntimeError(self.process.stderr.read().strip())

    def close(self):
        self.process.send_signal(signal.SIGINT)
        self.process.wait(30)


def mailed(who, *words):
    """What stands in the last mail to someone, for each of these patterns."""

    def look():
        box = json.load(urllib.request.urlopen("http://mail:8025/api/v1/messages?limit=200"))["messages"]
        for m in box:
            if m["To"][0]["Address"] == f"{who}@example.com":
                text = json.load(urllib.request.urlopen(f"http://mail:8025/api/v1/message/{m['ID']}"))["Text"]
                found = [re.search(w, text) for w in words]
                if all(found):
                    return [f[0] for f in found]

    found = wait(look, 30)
    assert found, f"{who} got no mail with {words}"
    return found


def code_for(approver, request):
    """The code that someone got by mail, for a request to pass on."""
    return mailed(approver, r"\b\d{4} \d{4}\b", rf"Request {request}\b")[0].replace(" ", "")


def speak(where, *command):
    """One command to Redis or Valkey, over an open socket. Enough for a demo."""
    where.sendall(f"*{len(command)}\r\n".encode() + b"".join(f"${len(str(x).encode())}\r\n{x}\r\n".encode() for x in command))
    return where.recv(4096)
