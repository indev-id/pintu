<p align="center">
  <a href="https://github.com/indev-id/pintu"><img src="assets/brand/banner.png" alt="pintu by Indev. Access that ends by itself. From Developer to Developer." width="100%"></a>
</p>

# pintu

<p>
  <a href="https://github.com/indev-id/pintu/actions/workflows/ci.yml"><img src="https://github.com/indev-id/pintu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/indev-id/pintu/releases"><img src="https://img.shields.io/github/v/release/indev-id/pintu?label=release" alt="Release"></a>
  <a href="https://hub.docker.com/r/indevid/pintu"><img src="https://img.shields.io/docker/pulls/indevid/pintu?label=docker%20pulls" alt="Docker pulls"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/built%20with-rust-93450a?logo=rust&logoColor=white" alt="Built with Rust"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
  <a href="CONTRIBUTING.md"><img src="https://img.shields.io/badge/contributions-welcome-brightgreen" alt="Contributions welcome"></a>
</p>

**Access to servers, clusters, databases and files that ends by itself.**

*Pintu* is Indonesian for "door". Someone asks for a database, a server or a bucket of files, the right people say yes, and
pintu makes an account for just that person and just that time. Afterwards the account is gone.

<p align="center">
  <img src="assets/how-it-works.gif" alt="A request in six steps. 1: Budi asks to read orders-db for one hour. 2: Cici gets an email with who asks, for what, why, and a code. 3: Cici agrees, and gives Budi the code in a chat. 4: Budi enters the code, which counts as Cici's yes. 5: 'pintu connect orders-db' opens the database with the account pintu_budi_read_263. 6: Budi is done, and the audit log says that the account is gone." width="820">
</p>

<p align="center"><sub>The real app, a real email and a real PostgreSQL. The waiting is cut, and the chat is drawn.</sub></p>

- **Nobody keeps a password**: every use gets its own account, with a name that says who it is, like `pintu_budi_read_263`
- **The right people say yes**: one person or several, with "or" and "and", in up to five levels
- **Approve from anywhere**: approvers get a code by Slack or email and tell it to the person who asked. They never have
  to open pintu
- **A stolen laptop opens nothing**: every use asks for a code from the person's phone, unless you turn that off
- **Your tools stay the same**: connect with DBeaver, TablePlus, Compass, Cyberduck, `psql` or whatever you already use
- **At home on a private network**: nothing has to come in from the internet, not even for Slack
- **Your database passwords stay with you**: an agent next to your databases keeps them. The pintu server never gets them
- **You can look back**: an audit log that notices when someone changes it, and a history of every command on your
  Linux servers
- **Encrypted at rest**: the whole database of pintu, not only the secrets in it
- **Easy to run**: one program for the server, the agent and the command line. No database to run next to it

## How it works

1. **Ask.** On the web page, in the command line or in Slack: what, for how long, and why.
2. **Say yes.** Whoever the rule names gets a message with a code. They pass it on, or press **Approve**.
3. **Connect.** pintu makes the account and opens it on your own computer.
4. **End.** When the time is over, or you are done, connections are cut and the account is removed. That also works
   while the agent can't reach the server.
5. **Look back.** Who asked, who said yes, when it was used and when it ended, all in one place.

```
  your computer               pintu server                your network
┌────────────────┐   https   ┌──────────────┐   https   ┌─────────────┐      ┌───────────┐
│ pintu connect  ├──────────►│ people,      │◄──────────┤ agent       ├─────►│ databases │
│ DBeaver, psql, │           │ rules and    │ calls out │ makes and   │      │ servers   │
│ ssh …          │           │ the web page │           │ removes     │      │ logs      │
└────────────────┘           └──────────────┘           │ accounts    │      └───────────┘
                                                        └─────────────┘
```

The agent calls out to pintu, so your databases need no open port. It names the accounts itself and only removes the
ones it made. [What pintu protects against, and what not](SECURITY.md)

## What it opens

| | What people can ask for | How |
| --- | --- | --- |
| <img src="src/server/mail/ssh.png" alt="" width="22" height="22" align="texttop"> **Linux servers** | The users you choose, like `deploy` | A certificate for one user and one time |
| <img src="src/server/mail/kubernetes.png" alt="" width="22" height="22" align="texttop"> **Kubernetes** | `view`, `edit`, `admin` in the namespaces you choose | A service account that is deleted afterwards |
| <img src="src/server/mail/postgres.png" alt="" width="22" height="22" align="texttop"> **PostgreSQL** | `read`, `write`, `schema` | A role that is dropped afterwards |
| <img src="src/server/mail/mysql.png" alt="" width="22" height="22" align="texttop"> **MySQL**<br><img src="src/server/mail/mariadb.png" alt="" width="22" height="22" align="texttop"> **MariaDB** | `read`, `write`, `schema` | A user that is dropped afterwards |
| <img src="src/server/mail/mssql.png" alt="" width="22" height="22" align="texttop"> **SQL Server** | `read`, `write`, `schema` | A login that is dropped afterwards |
| <img src="src/server/mail/mongodb.png" alt="" width="22" height="22" align="texttop"> **MongoDB** | `read`, `write`, `schema` | A user that is dropped afterwards |
| <img src="src/server/mail/redis.png" alt="" width="22" height="22" align="texttop"> **Redis**<br><img src="src/server/mail/valkey.png" alt="" width="22" height="22" align="texttop"> **Valkey** | `read`, `write` | An ACL user that is dropped afterwards |
| <img src="src/server/mail/s3.png" alt="" width="22" height="22" align="texttop"> **Amazon S3**<br><img src="src/server/mail/r2.png" alt="" width="22" height="22" align="texttop"> **Cloudflare R2**<br><img src="src/server/mail/b2.png" alt="" width="22" height="22" align="texttop"> **Backblaze B2**<br><img src="src/server/mail/spaces.png" alt="" width="22" height="22" align="texttop"> **DigitalOcean Spaces**<br><img src="src/server/mail/linode.png" alt="" width="22" height="22" align="texttop"> **Linode**<br><img src="src/server/mail/minio.png" alt="" width="22" height="22" align="texttop"> **MinIO**<br><img src="src/server/mail/silo.png" alt="" width="22" height="22" align="texttop"> **Silo** | `read`, `write` | A key for one bucket that is deleted afterwards |
| <img src="src/server/mail/hetzner.png" alt="" width="22" height="22" align="texttop"> **Hetzner**<br><img src="src/server/mail/gcs.png" alt="" width="22" height="22" align="texttop"> **Google Cloud Storage** | `read`, `write` | A key for one bucket that only works through the agent |
| <img src="src/server/mail/logs.png" alt="" width="22" height="22" align="texttop"> **Log files** | `read` | Read and follow, without a login on that server |
| <img src="src/server/mail/tcp.png" alt="" width="22" height="22" align="texttop"> **Any other port** | `connect` | A tunnel, for Grafana, an admin page or another database |

[How to set up each one, and the rights it needs](docs/agent.md)

## Try it first

A small shop with databases, a server and logs, already filled with people and requests. You need this repository and
Docker, nothing else:

```bash
git clone https://github.com/indev-id/pintu && cd pintu
docker compose -f demo/docker-compose.yml up --build -d --wait
```

The first start takes 5 to 15 minutes, because it builds pintu. Then open the guide at http://localhost:3927. It has a
link to an example of everything, and tells you who can sign in. [More about the demo](demo/README.md)

## Install

You need a Linux server, and a domain that points to it.

### 1. The server

With Docker, including https:

```bash
curl -fsSLO https://raw.githubusercontent.com/indev-id/pintu/main/deploy/docker-compose.yml
PINTU_DOMAIN=pintu.example.com docker compose up -d
docker compose exec pintu pintu server setup-link
```

Or as a service, with [your own https in front](docs/install.md#the-server) ([read the script](install.sh)):

```bash
curl -fsSL https://raw.githubusercontent.com/indev-id/pintu/main/install.sh | sudo PINTU_URL=https://pintu.example.com sh -s -- server
```

Both print a link. Open it to become the first admin.

> [!IMPORTANT]
> **Close the old doors too.** pintu can't help if everyone still knows the old password. Once it works, change the
> passwords people had, and keep one emergency account for each system that doesn't depend on pintu.

### 2. An agent, next to what it guards

On the web page, open **Agents**, press **Add an agent**, and run the line it shows. Then choose what to guard. The page
has the exact steps for each kind of database, server and log, and notices by itself when the agent is there.

Without the page, this asks the same questions, and tries everything before it adds it:

```bash
sudo pintu agent add
```

### 3. The command line, on your own computer

macOS and Linux:

```bash
curl -fsSL https://pintu.example.com/install.sh | sh
pintu login https://pintu.example.com
```

On Windows, download `pintu-windows-amd64.exe` from the [releases](https://github.com/indev-id/pintu/releases).

## Every day

```bash
pintu list                              # what there is, and what you have
pintu request orders-db read --for 1h   # ask
pintu code 42 38098631                  # enter the code that an approver told you
pintu connect orders-db                 # open a database for any program
pintu connect orders-db -- psql         # or start one with it
pintu ssh deploy@web-1                  # sign in to a server
pintu connect shop-cluster -- kubectl get pods
pintu logs nginx-logs -f                # follow a log
pintu approve 42                        # say yes to someone else
```

The port stays the same each time, so you can save it in your database program and only paste the new password.
[All about the command line](docs/client.md)

## With an AI assistant, over MCP

Claude Code, Cursor, VS Code, Codex and Gemini CLI can look things up and ask for access in your name. Under
**MCP**, make a personal token, and paste the line it shows. Then just say what you need:

> I need to look something up in the orders database. Ask for access for one hour.

It never approves anything and never sees a password. You still connect yourself, with your own code.
[What it can and can't do](docs/mcp.md)

## Who has to say yes

Reading can be easy and writing hard. Build a rule level by level, and choose it for a whole resource or only for one
kind of access. Everyone sees who decides before they ask.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/rule-light.png">
    <img src="assets/rule-dark.png" alt="A rule drawn as a way from left to right. Someone asks. Level 1, or: someone from Backend, or Dewi Putri. Level 2, and: Cici Lestari, and one of the admins. Then they get access for up to 4 hours." width="820">
  </picture>
</p>

Nobody approves their own request, and one "no" ends it. [Rules, codes and one-time codes](docs/approvals.md)

## Your dashboard

It starts with what is easily forgotten: an agent that is off, a request that waits for hours, or access that nobody uses
anymore. This is the admin panel, for setting up and looking back.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/dashboard-light.png">
    <img src="assets/dashboard-dark.png" alt="The start page of an admin: 7 requests wait for a yes or no, 4 things are in use, and 24 have been given. Below: an agent that is not connected, two requests that still wait, the requests of the last 14 days, and what is used the most." width="820">
  </picture>
</p>

Asking, approving and giving access is done in the **team view**, a simpler page that everyone has: what they used last, what they have, what they can
request, and a search (⌘K) that opens it. Admins switch between the two, so nobody gives access by accident while they change a setting.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/team-light.png">
    <img src="assets/team-dark.png" alt="The team view of Budi: a search on top, buttons for the workspaces Catalog, Webshop (production) and Webshop testing (development), the four things used last, and cards of everything Budi has access to, each with the time left and a button to connect." width="820">
  </picture>
</p>

[Metrics and history](docs/metrics.md) show what is used, by whom, and how long people wait for a yes.

## See what was done on a server

Turn on recordings for a Linux server, and you get every command with what came back, once the person is done. Nobody
watches live, and people see that it is recorded before they ask.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/history-light.png">
    <img src="assets/history-dark.png" alt="What Budi did on web-1 as the user deploy: each command with the time and its output, and a field to search in them." width="820">
  </picture>
</p>

Recordings are small text: ten people who work two hours a day take about 200 MB in 90 days. After that they are deleted.
[What is kept, and who sees it](docs/recordings.md)

## Slack and email

- **Ask in Slack** with `/pintu request orders-db read 2h checkout is slow`
- **Approvers get their code** in a direct message, by email, or both
- **A channel can read along**: it hears about requests, but never gets a code
- **Tell other programs** with a signed webhook

[How to set them up](docs/messages.md)

## On a private network

pintu is made to stay inside. People who ask and connect need to reach it, over your VPN for example. The ones who
approve don't: a code by Slack or email is all they need. The server only has to reach your mail server or `slack.com`
itself. [Step by step, also https without the internet](docs/install.md#on-a-private-network)

<details>
<summary><b>Workspaces: a team for each, someone's first day, and their last</b></summary>

<br>

Put what belongs together into a **workspace**: databases, a server, its logs and the people. Make one for testing and one for
production, or one for each product. Invite someone to it, and they start with exactly what you chose. Take them out, and all of it ends.

Each workspace can have **managers**, who look after its people themselves. [Workspaces](docs/workspaces.md)

</details>

<details>
<summary><b>Who may do what</b></summary>

<br>

| | Member | Auditor | Admin |
| --- | :-: | :-: | :-: |
| Ask for access and use it | ✓ | ✓ | ✓ |
| Say yes, where a rule names them | ✓ | ✓ | ✓ |
| See all requests, recordings and the audit log | | ✓ | ✓ |
| Give access, and change rules, people, workspaces and settings | | | ✓ |

A **manager** of a workspace also brings people into it, takes them out, and gives them access where the rule accepts their yes.
[What managers can and can't do](docs/workspaces.md#who-looks-after-it)

</details>

<details>
<summary><b>Forgot your password, or lost your phone?</b></summary>

<br>

For a lost phone, sign in with one of your recovery codes. For everything else, an admin can reset your sign-in under
**Team**. If no admin can sign in, someone on the server can:

```bash
sudo pintu server reset-password you@example.com
```

With Docker: `docker compose exec pintu pintu server reset-password you@example.com`

</details>

<details>
<summary><b>Backup and upgrades</b></summary>

<br>

```bash
sudo pintu server backup /root/pintu-backup.db
```

The backup is encrypted. Keep `pintu.key` too, in another place: without it, nobody can open the backup. To upgrade, run the install command again, first for the server and then for the
agents. [More about running it](docs/install.md#backup)

</details>

## Is it right for you?

**Yes, if** a team needs to get into your servers and databases now and then, and you don't want everyone to have a
password that works forever.

pintu is for people. Programs that run all the time should keep their own accounts.

For some jobs, another tool fits better:

| You need | Use |
| --- | --- |
| Windows servers, or sign-in with your company's accounts | [Teleport](https://github.com/gravitational/teleport) |
| To watch sessions while they are going on | [Warpgate](https://github.com/warp-tech/warpgate) |
| Temporary passwords for programs | [OpenBao](https://github.com/openbao/openbao) or [Vault](https://developer.hashicorp.com/vault) |

pintu is at 0.x and young. It is [tested against real databases and servers](CONTRIBUTING.md), but nobody outside has
audited its security yet, and the program for Windows is built but not tried out. The keys for files were tested against
programs that stand in for the four providers, not yet with real accounts there, and Kubernetes only on k3s. So start with something less important,
and read [what it protects against, and what not](SECURITY.md).

## Read more

[Install and run it](docs/install.md) ·
[Servers, clusters, databases, files and logs](docs/agent.md) ·
[Rules and codes](docs/approvals.md) ·
[Workspaces](docs/workspaces.md) ·
[Command line](docs/client.md) ·
[MCP](docs/mcp.md) ·
[Slack, email and webhooks](docs/messages.md) ·
[Recordings](docs/recordings.md) ·
[Metrics and history](docs/metrics.md) ·
[Security](SECURITY.md) ·
[Changes](CHANGELOG.md)

## Join in

Have a question or an idea? [Start a discussion](https://github.com/indev-id/pintu/discussions). Found a bug, or miss a
database? [Open an issue](https://github.com/indev-id/pintu/issues). Want to help? Start with
[Contributing](CONTRIBUTING.md). Found a security problem? [Report it privately](SECURITY.md). And if pintu is useful to
you, a star helps others find it.

pintu is free software under the [MIT license](LICENSE). The logos of databases and systems belong to their owners and
only show which one is meant ([where they come from](web/logos/LICENSE.txt)). Recordings are read with
[xterm.js](web/xterm/LICENSE.txt), which is MIT too.

## Made by Indev

<a href="https://indev.id/en"><img src="assets/brand/indev-mark.svg" alt="Indev" width="40"></a>

Made by [Indev](https://indev.id/en), a digital product studio in Indonesia.
From Developer to Developer. Also try [nadi](https://github.com/indev-id/nadi), which tells you when your sites and
services are down, [Pulih](https://github.com/indev-id/pulih), which backs up your databases and brings them back,
[Ronda](https://github.com/indev-id/ronda), which tells you which vulnerabilities your software has, and
[awas](https://github.com/indev-id/awas), which tells you when your server is attacked.
