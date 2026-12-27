#!/usr/bin/env python3
"""The authenticator app of the demo people. A real one is on their phone."""
import base64, hashlib, hmac, json, struct, time


def codes():
    now, out = int(time.time()), {}
    for name, secret in json.load(open("/shared/people.json")).items():
        h = hmac.new(base64.b32decode(secret), struct.pack(">q", now // 30), hashlib.sha1).digest()
        o = h[19] & 15
        out[name] = f"{(struct.unpack('>I', h[o:o + 4])[0] & 0x7FFFFFFF) % 1_000_000:06d}"
    return {"codes": out, "left": 30 - now % 30}


if __name__ == "__main__":
    told = codes()
    for name, code in told["codes"].items():
        print(f"  {name:<6}{code}")
    print(f"\nGood for {told['left']} more seconds. Each works once, so for the next step wait for new ones.")
