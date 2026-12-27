# Guard servers, databases and logs

An agent makes the temporary accounts and removes them. Put one on each server you want to open with ssh, or one on a
machine that reaches several databases. It only calls out to pintu, so it needs no open port.

The page **Agents** in pintu has all of this as steps: **Add an agent** installs one, and **Guard something** fills in the
commands below with your own names. This is the same, to read up on.

```bash
sudo pintu agent add      # asks what to guard, tries it, and adds it
sudo pintu agent check    # tries everything again and says what is wrong
```

The settings are in `/etc/pintu/agent.toml`. The agent notices a change by itself. Passwords in there never leave
the machine. You can also keep them out of the file: `${ORDERS_PASSWORD}` is replaced by an environment variable.

## PostgreSQL

Make a user for the agent. It needs no superuser. Run this as a superuser, in the database that you want to open:

```sql
CREATE ROLE pintu_admin LOGIN CREATEROLE PASSWORD 'something long';
GRANT CONNECT ON DATABASE orders TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL TABLES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL SEQUENCES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT pg_signal_backend TO pintu_admin;           -- to end open connections

-- "app" is the role that makes your tables. This is for the ones that it makes later:
ALTER DEFAULT PRIVILEGES FOR ROLE app IN SCHEMA public GRANT ALL ON TABLES TO pintu_admin WITH GRANT OPTION;
ALTER DEFAULT PRIVILEGES FOR ROLE app IN SCHEMA public GRANT ALL ON SEQUENCES TO pintu_admin WITH GRANT OPTION;

GRANT app TO pintu_admin WITH ADMIN OPTION;       -- only for the level "schema"
```

```bash
sudo pintu agent add --kind postgres --name orders-db --levels read,write
```

- With more schemas than `public`, repeat the lines with `SCHEMA` for each. What `pintu_admin` has no rights on stays
  closed, and `pintu agent check` names it.
- With `schema`, people work as the role that owns the tables. New tables belong to that role and stay when the account
  goes. A role counts for the whole server, so pintu refuses this level when the same role also has something in another
  database.
- Whatever else an account leaves behind goes to a role called `pintu_leftovers`. Nothing is deleted.
- PostgreSQL gives everybody some rights by itself (`PUBLIC`). pintu doesn't change those.

## MySQL and MariaDB

```sql
CREATE USER pintu_admin IDENTIFIED BY 'something long';
GRANT CREATE USER, PROCESS ON *.* TO pintu_admin;
GRANT SELECT ON mysql.user TO pintu_admin;
GRANT ALL ON shop.* TO pintu_admin WITH GRANT OPTION;
GRANT CONNECTION_ADMIN ON *.* TO pintu_admin;     -- to end open connections. MariaDB: CONNECTION ADMIN, with a space
```

Accounts can't make triggers, events, procedures or views. Those work in the name of whoever made them, so they would keep
going after the account is gone, or stop working for everyone.

## MongoDB

```js
use admin
db.createUser({ user: "pintu_admin", pwd: "something long", roles: ["userAdminAnyDatabase", "hostManager"] })
```

The database to open is the one in the url: `mongodb://pintu_admin:…@127.0.0.1/catalog?authSource=admin`. People sign in
to that database too, not to `admin`. MongoDB has no end date for users, so here the agent alone takes care of it.

## Redis and Valkey

Redis 6 or newer, with a password. The agent needs `+acl`, which the user `default` has. To open only some keys, add
`keys = ["cache:*"]` in `agent.toml`. People then can't list the names of keys either, because Redis would show all of
them. If Redis restarts, the accounts are gone right away.

## Linux servers

Put an agent on the server and let its sshd accept the certificates of pintu:

```bash
sudo pintu agent add --kind ssh --name web-1 --levels deploy,ubuntu
sudo pintu agent trust-ssh
```

The levels are Linux users that exist there. No keys are copied, and nothing is left behind: a certificate is good for
one user, one key and one time. Think twice before you offer `root` or a user with `sudo`: with those, someone can give
themselves a lasting way in.

### Record what people do

```bash
sudo pintu agent add --kind ssh --name web-1 --levels deploy,ubuntu --record
```

Or put `record = true` under the server in `agent.toml`. The agent then stands between people and sshd and writes down what
happens. pintu gets the recording once someone is done, never while they are at it. See [Recordings](recordings.md) for what
is kept and who sees it.

People sign in to the agent, and the agent to sshd, so your sshd only ever sees the agent. That is why `record` doesn't go
together with `direct`, and why a server on another machine needs its key in `host_keys` (`ssh-keyscan -t ed25519 ADDRESS`).
If a recording can't be written, for example because the disk is full, nothing is started.

### A server without an agent

For a server without an agent, take one that reaches it: `--address 10.0.0.5:22`, and set up the line that
`pintu agent trust-ssh --print` shows as `TrustedUserCAKeys` over there.

## Log files

```bash
sudo pintu agent add --kind logs --name nginx-logs --files '/var/log/nginx/*.log'
```

`*` works in the last part of the path. Links are skipped. The agent must be able to read the files. On Debian and Ubuntu
it is in the group `adm`, which is enough for most of `/var/log`. Elsewhere: `sudo setfacl -m u:pintu-agent:r FILE`.

## Any other port

```bash
sudo pintu agent add --kind tcp --name grafana --address 127.0.0.1:3000
```

pintu opens the way there. Who may do what behind it is up to that program.

## More settings

For each `[[resource]]` in `agent.toml`:

| | |
| --- | --- |
| `max_minutes` | Never longer than this, whatever the rules in pintu say. By itself: 480, the longest that one use lasts |
| `levels` | Never more than these, whatever the server asks for |
| `tls` | `verify` or `off`. By itself: off on the same machine, verify everywhere else. MongoDB also wants `tls=true` in the url, and Redis `rediss://` |
| `tls_ca` | The authority of your database's certificate, as a PEM file |
| `direct` | An address like `db.internal:5432` where people may connect without the tunnel. Their account then works from everywhere that reaches the database |
| `owner` | PostgreSQL, for `schema`: the role that owns the tables |
| `keys` | Redis: which keys |
| `record` | ssh: write down what people do, to look at afterwards |
| `host_keys` | ssh to another machine: its public keys. With `record` it has to be the `ssh-ed25519` one |

If you change where a resource leads, or take it out, whoever is using it is cut off and their account is removed first.

## When the agent is not there

If the agent loses its connection, it still removes every account on time. If the agent itself stops, PostgreSQL
and sshd turn away new sign-ins after the end by themselves. The agent removes the rest as soon as it is back. The page
Access shows what is still waiting.

## In Docker

[agent-compose.yml](../deploy/agent-compose.yml) runs the agent in the network of your databases.
