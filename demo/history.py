"""Six weeks of made-up history, so that the metrics have something to show. Written straight into the database, because
nobody can ask for something last month. The audit log is left alone: it can't be made up, and that is the point of it."""
import json, random, time
from lib import Database

MIN, DAY = 60_000, 86_400_000
REASONS = {
    "orders-db": ["Monthly numbers for finance", "A customer was charged twice. Ticket SHOP-{n}", "Check why order {n} is stuck", "Correct the address on order {n}", "Compare the totals with the bank"],
    "billing-db": ["Invoice {n} has the wrong name", "Payment {n} came in twice", "Numbers for the tax office"],
    "shop-db": ["Count the shelves", "The grinder is on the wrong shelf"],
    "catalog": ["New prices for the sale", "Product {n} shows the wrong picture", "Stock of the grinder is off", "Find products without a description"],
    "sessions": ["Someone can't sign out. Ticket SHOP-{n}", "Count who is signed in"],
    "cache": ["Clear the page of product {n}", ""],
    "web-1": ["Restart the shop after the update", "The disk is almost full", "Renew the certificate", "Look at the load since this morning"],
    "invoices": ["Send the invoice of order {n} again", "All invoices of last month for the tax office"],
    "media": ["New pictures for the sale", "The press needs the logo"],
    "backups": ["Check that last night is there"],
    "assets": ["Upload the new styles", ""],
    "uploads": ["The form of customer {n} is missing a page"],
    "archive": ["Contract with the roastery", "Papers for the tax office"],
    "analytics": ["Visitors of last month", "Numbers for the board"],
    "photos": ["Pictures of the party", "A better picture of product {n}"],
    "shop-logs": ["Checkout is slow", "Errors after the update", "Find the payment of order {n}", ""],
    "reports-db": ["Orders of last month", "Numbers for the board"],
    "mailbox": ["Look for the mail of a customer"],
}
LIKELY = {"orders-db": 9, "shop-logs": 7, "web-1": 5, "catalog": 5, "billing-db": 4, "shop-db": 3, "cache": 3, "invoices": 3, "media": 2, "assets": 2, "photos": 2, "uploads": 1, "archive": 1, "analytics": 2, "backups": 1, "reports-db": 2, "sessions": 2, "mailbox": 1}
ASKERS = {"budi": 6, "eko": 4, "cici": 3, "gita": 3, "joko": 2, "hadi": 1}


def chain(rule, asker, teams, admins, rnd):
    """Who says yes, level by level. Like pintu: nobody decides about their own request, and nobody counts twice."""
    slots = []
    for level, step in enumerate(rule["steps"]):
        groups = [[w["id"]] if w["kind"] == "user" else admins if w["kind"] == "admins" else teams.get(w["id"], []) for w in step["who"]]
        slots += [(level, g) for g in groups] if step["mode"] == "all" else [(level, [p for g in groups for p in g])]

    def fill(i, taken):
        if i == len(slots):
            return []
        level, who = slots[i]
        for p in rnd.sample(who, len(who)):
            if p != asker and p not in taken and (rest := fill(i + 1, taken | {p})) is not None:
                return [(level, p)] + rest

    return fill(0, set())


def moments(rnd, now, days):
    """When people ask: at work, now and then at night, and a little more every week."""
    for day in range(days, 0, -1):
        start = now - day * DAY
        weekend = time.gmtime(start / 1000).tm_wday >= 5
        for _ in range(rnd.choice([0, 0, 1, 2]) if weekend else rnd.choice([2, 3, 3, 4, 5, 6, 7]) + (days - day) // 12):
            hour = rnd.choice([22, 23, 1]) if rnd.random() < 0.05 else min(18, max(8, rnd.gauss(12.5, 2.6)))
            midnight = start - start % DAY - 7 * 60 * MIN  # Jakarta is where this shop is
            at = int(midnight + hour * 60 * MIN + rnd.random() * 60 * MIN)
            if at < now - DAY / 2:
                yield at


def write(folder, users, resources, rules, levels, teams, admins, days=42):
    """users and resources: name -> id. rules: (name, level) -> the rule as pintu keeps it. levels: name -> [level].
    teams: id -> [user id]. admins: [user id]."""
    rnd = random.Random(7)
    with Database(folder) as db:
        fill(db, users, resources, rules, levels, teams, admins, rnd, days)


def fill(db, users, resources, rules, levels, teams, admins, rnd, days):
    now = int(time.time() * 1000)
    account = {"web-1": "{level}", "shop-logs": "", "mailbox": ""}
    for at in sorted(moments(rnd, now, days)):
        name = rnd.choices(list(LIKELY), LIKELY.values())[0]
        who = rnd.choices(list(ASKERS), ASKERS.values())[0]
        all_levels = levels[name]
        level = rnd.choices(all_levels, [7, 3, 1][: len(all_levels)])[0]
        rule = rules[name, level]
        yes = chain(rule, users[who], teams, admins, rnd)
        if yes is None:  # nobody could ever approve this, so pintu would not take it
            continue
        minutes = min(rnd.choice([30, 60, 60, 120, 240]), rule["max_minutes"])
        luck = rnd.random()
        status = "approved" if not yes or luck < 0.82 else "denied" if luck < 0.91 else "expired" if luck < 0.955 else "cancelled"
        reason = rnd.choice(REASONS[name]).format(n=rnd.randint(3900, 4700))
        request = db.add(
            "INSERT INTO requests(user_id,resource_id,level,minutes,reason,status,rule,step,via,created_at,expires_at) VALUES(?,?,?,?,?,?,?,0,?,?,?)",
            (users[who], resources[name], level, minutes, reason, status, json.dumps(rule), rnd.choice(["web", "web", "cli", "cli", "slack"]), at, at + DAY),
        )
        t = at
        if status == "denied":
            yes = yes[: rnd.randint(1, len(yes))]
        if status in ("approved", "denied"):
            for i, (step, by) in enumerate(yes):
                t += int(rnd.lognormvariate(2.2, 0.9) * MIN)
                no = status == "denied" and i == len(yes) - 1
                db.execute("INSERT INTO approvals(request_id,step,user_id,decision,via,note,at) VALUES(?,?,?,?,?,?,?)",
                           (request, step, by, "no" if no else "yes", "web" if no else rnd.choice(["code", "code", "slack", "web"]), rnd.choice(["Please ask with a ticket", "Use reports-db for that", ""]) if no else "", t))
        end = {"expired": at + DAY, "cancelled": at + 20 * MIN}.get(status, t)
        db.execute("UPDATE requests SET decided_at=?, step=? WHERE id=?", (end, len(rule["steps"]) if status == "approved" else 0, request))
        if status != "approved" or t + minutes * MIN > now - 5 * MIN:
            continue
        # Now and then someone gives it back early, or an admin takes it away.
        until = t + int(minutes * MIN * (rnd.uniform(0.4, 0.9) if (early := rnd.random() < 0.07) else 1))
        grant = db.add(
            "INSERT INTO grants(user_id,resource_id,level,status,otp,request_id,note,created_at,expires_at,ended_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
            (users[who], resources[name], level, "revoked" if early else "expired", rule["otp_use"], request, reason, t, t + minutes * MIN, until))
        for _ in range(rnd.choice([1, 1, 1, 2, 3])):
            begin = t + int(rnd.random() * (until - t) * 0.6)
            stop = min(until, begin + int((2 + rnd.random() * minutes) * MIN))
            failed = rnd.random() < 0.03
            access = db.add(
                "INSERT INTO access(grant_id,user_id,resource_id,level,status,error,started_at,expires_at,ended_at) VALUES(?,?,?,?,?,?,?,?,?)",
                (grant, users[who], resources[name], level, "failed" if failed else "ended", "The database did not answer" if failed else "", begin, t + minutes * MIN, stop))
            if failed:
                continue
            db.execute("UPDATE access SET account=? WHERE id=?", (account.get(name, "pintu_{who}_{level}_{access}").format(who=who, level=level, access=access), access))
            for _ in range(rnd.choice([1, 1, 2, 4])):
                db.execute("INSERT INTO connections(access_id,ip,opened_at,closed_at,sent,received) VALUES(?,?,?,?,?,?)",
                           (access, f"10.0.0.{users[who] + 20}", begin, stop, rnd.randint(2_000, 90_000), int(rnd.lognormvariate(12, 1.6))))
    # The kind of thing that is easily forgotten.
    db.execute("INSERT INTO grants(user_id,resource_id,level,status,otp,given_by,note,created_at) VALUES(?,?,'write','active',1,?,'For the move to the new shop',?)",
               (users["eko"], resources["catalog"], users["anna"], now - 63 * DAY))


def age(folder, late, expired_request, expired_grant):
    """What only time can do: one request waits since this morning, one was never decided, and one access is over. The rest
    waits for a week instead of a day, so that there is time to look at it."""
    now = int(time.time() * 1000)
    with Database(folder) as db:
        db.execute("UPDATE requests SET expires_at=? WHERE status='pending'", (now + 7 * DAY,))
        db.execute("UPDATE requests SET created_at=? WHERE id=?", (now - 9 * 60 * MIN, late))
        db.execute("UPDATE requests SET expires_at=? WHERE id=?", (now, expired_request))
        db.execute("UPDATE grants SET expires_at=? WHERE id=?", (now, expired_grant))
