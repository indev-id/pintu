# Install and run pintu

## The server

pintu needs a Linux machine with a domain. It is one program with one folder of data.

**With Docker**: [docker-compose.yml](../deploy/docker-compose.yml) starts pintu and Caddy, which gets the certificate.

**As a service**:

```bash
curl -fsSL https://raw.githubusercontent.com/indev-id/pintu/main/install.sh | sudo PINTU_URL=https://pintu.example.com sh -s -- server
```

This makes a user `pintu`, a service `pintu` and the settings `/etc/pintu/pintu.env`. pintu then listens on
`127.0.0.1:3010`, so put https in front. With Caddy, this is all of `/etc/caddy/Caddyfile`:

```
pintu.example.com {
  reverse_proxy 127.0.0.1:3010
}
```

With nginx, pass WebSockets on, and don't buffer or cut long connections:

```nginx
location / {
  proxy_pass http://127.0.0.1:3010;
  proxy_http_version 1.1;
  proxy_set_header Host $host;
  proxy_set_header X-Forwarded-For $remote_addr;
  proxy_set_header Upgrade $http_upgrade;
  proxy_set_header Connection "upgrade";
  proxy_buffering off;
  proxy_read_timeout 1h;
}
```

If the proxy runs on another machine or in another container, name its address in `PINTU_PROXY`. pintu counts wrong passwords
and codes per address, and only from a proxy that it knows does it believe who is behind it.

## On a private network

pintu doesn't have to be on the internet. People need to reach it to ask and to connect, over your VPN for example. The ones
who approve don't: they get a [code by Slack or email](approvals.md#codes-to-pass-on). The server itself has to reach your mail server
or `slack.com`.

For https without the internet, Caddy can get a certificate through your DNS provider (the
[DNS challenge](https://caddyserver.com/docs/automatic-https#dns-challenge)), or make its own with `tls internal`. For the second one, every computer and agent
has to trust Caddy's authority in its system. pintu uses the certificates of the system.

### The address that people use

pintu puts its address into the lines that you copy, like the one that installs an agent. By itself that is `PINTU_URL`, or what is under
**Settings → General**. On a private network, an agent often has to take another way, like an internal name or an IP address. So every page with
such a line shows the address in it, and you can change it right there, for that line only. The page also says when an address
won't work from another machine, like `localhost`, or when it has no https.

## The first admin

Whoever has the setup link becomes the first admin. Only someone on the server can print it:

```bash
sudo pintu server setup-link
```

## Settings

| | |
| --- | --- |
| `PINTU_URL` | How people and agents reach it, like `https://pintu.example.com` |
| `PINTU_LISTEN` | Default `127.0.0.1:3010` |
| `PINTU_DATA` | The folder with `pintu.db` and `pintu.key` |
| `PINTU_PROXY` | The proxy in front, when it isn't on this machine: addresses or networks, like `10.0.0.5, 172.16.0.0/12` |
| `PINTU_KEY` | The key itself, 64 hex characters, if you would rather keep it in a secret store than in `pintu.key` |
| `PINTU_LOG` | More in the log, like `pintu=debug` |

Everything else is on the page Settings.

## Backup

```bash
sudo pintu server backup /root/pintu-backup.db
```

This works while pintu runs. The backup is encrypted, just like the database. **Keep `pintu.key` too, in another place.** Without it, nobody
can read any of it, not even you, and everything has to be set up again.

## Everything is encrypted

The whole database is encrypted with AES-256 ([SQLCipher](https://www.zetetic.net/sqlcipher/)): people, requests, the audit log, recordings
and settings. Without the key it is only noise. Passwords, tokens and secrets are hashed or sealed once more inside of it.

- The key is in `pintu.key`, next to the database, and only the user of pintu can read it. This protects a copy of the database, like a
  backup that got lost. It doesn't protect against someone who has both files. If you have a secret store, give pintu the key from there
  as `PINTU_KEY`, and it isn't on the disk at all.
- Up to 0.2.0 the file was a plain one, with only the secrets sealed. pintu encrypts it by itself at the first start. It needs about as much free
  space as the database is large. Older versions can't open it afterwards, so make a backup before you upgrade. If the
  key doesn't fit or the disk is full, it stops and leaves the file as it was.
- What was once written to a disk can stay in its free space for a while. If that matters to you, encrypt the disk too, and delete old backups
  that are still plain.

## Upgrade and remove

Run the install command again to upgrade. Upgrade the server first, then the agents: an older server doesn't know the new kinds of a newer
agent, and up to 0.2.0 it then turns the whole agent away. To remove:

```bash
curl -fsSL https://raw.githubusercontent.com/indev-id/pintu/main/install.sh | sudo sh -s -- uninstall
```

The data stays, and it says where.

## When something is wrong

| | |
| --- | --- |
| Nobody can sign in | `sudo pintu server reset-password anna@example.com` prints a link |
| Why does it not start? | `sudo journalctl -u pintu`, or `docker compose logs pintu` |
| Did someone change the audit log? | `sudo pintu server verify-audit` |
| "One agent can guard up to 200 things" | Use a second agent for the rest, also on the same machine with its own `--config` and `--state` |
