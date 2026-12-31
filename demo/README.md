# Try pintu

A small shop with a few things to get access to, all in Docker. You only need Docker, version 25 or newer.

```bash
docker compose -f demo/docker-compose.yml up --build -d --wait
```

The first time takes 5 to 15 minutes, because it builds pintu. After that it takes a minute. It builds four things at once, so it
fits in a small Docker. With a lot of memory, put `JOBS=12` in front. Then open:

- **http://localhost:3927**: the guide. A link to an example of everything, who can sign in, and their one-time codes
- **http://localhost:3910**: pintu
- **http://localhost:3926**: the mail of everyone, with the codes that approvers get

## Who is there

The password of all of them is `pintu demo password`.

| | | |
| --- | --- | --- |
| `anna@example.com` | Admin | Sees and sets up everything |
| `hadi@example.com` | Admin | The second admin, who can approve what Anna asks for |
| `dewi@example.com` | Auditor | Sees everything and changes nothing. Owns databases too |
| `budi@example.com` | Member | Asks a lot: an example of nearly every answer |
| `cici@example.com` | Member | Looks after the workspace Webshop, asks, and approves for others |
| `eko@example.com` | Member | Looks after the workspace Webshop testing, and is reading a log right now |
| `gita@example.com` | Member | Finance. Is using the cache right now |
| `indah@example.com` | Member | Never signed in: starts with the authenticator app |

The guide shows their current codes. Without the guide, this prints them:

```bash
docker compose -f demo/docker-compose.yml exec web-1 codes
```

Each person has an address of their own, like http://budi.localhost:3910, so you can be several people at once, each in a tab.

## What there is

| | | Who approves |
| --- | --- | --- |
| `orders-db` | PostgreSQL | `read`: Cici or Anna. `write`: a database owner, then an admin. `schema`: two levels, with "or" and "and" |
| `billing-db` | MySQL | `read`: Cici and an admin, both. `schema`: five levels. Only for Finance and the workspace Billing |
| `shop-db` | MariaDB | A database owner, also without an end. Reachable without the tunnel |
| `catalog` | MongoDB | Cici or Anna |
| `sessions` | Redis | Cici and an admin, both |
| `cache` | Valkey | Nobody has to |
| `invoices` | Amazon S3, only the folder `2026/` | `read`: Cici or Anna. `write`: a database owner, then an admin |
| `media` | Cloudflare R2 | Cici or Anna |
| `backups` | Backblaze B2 | Cici and an admin, both. Only for Backend and Finance |
| `assets` | DigitalOcean Spaces | Nobody has to |
| `uploads` | Linode | Cici or Anna |
| `archive` | Hetzner, through the agent | Cici and an admin, both |
| `analytics` | Google Cloud Storage, through the agent | `read`: nobody has to. `write`: Cici or Anna |
| `photos` | Silo | `read`: nobody has to. `write`: Cici or Anna |
| `web-1` | Linux server, recorded | `deploy`: an admin. `ops`: Cici and an admin |
| `shop-dev` | Kubernetes, to try things | A manager of the workspace, which is Eko |
| `shop-prod` | Kubernetes, production | `view`: a manager, which is Cici. `edit`: a manager, then an admin |
| `shop-logs` | Log files | Nobody has to |
| `mailbox` | Any port | An admin |
| `reports-db`, `crm-db`, `office-logs` | PostgreSQL, SQL Server and logs. Not connected: the machine in the office is off | |
| `legacy-db` | Its password was changed, so an account stays behind | |
| `old-cache` | Not guarded anymore | |

## What to try

1. Open the [guide](http://localhost:3927) and go down the list. It remembers what you ticked.
2. As Budi, open the request that waits for the first of two levels. Look in the [mail](http://localhost:3926) for the code that Cici
   got, and enter it. Then an admin gets one too.
3. Connect DBeaver, or another program you like. As Budi, choose **Connect** on `shop-db` and then **Make an account now**. It shows
   an address, a user and a password to paste. `shop-db` can do this because its agent has a `direct` address for it.
4. Do the same through pintu, which works for every database. This uses the program from this repository:

   ```bash
   cargo build
   target/debug/pintu login http://budi.localhost:3910 --insecure
   target/debug/pintu connect orders-db
   ```

   Look at the user name it shows. Order 4711 is the one with the wrong amount. `--insecure` is only for this demo.
5. Press Ctrl-C, and see under **Access** as Anna that the account is gone.
6. As Budi, run `target/debug/pintu ssh deploy@web-1`, look around and type `exit`. Then read what you did as Anna, under **Recordings**.
7. As Budi, choose **Connect** on `photos`, then **Make a key now**. Paste it into Cyberduck or another program for S3, or open
   **For the AWS command line** and paste that into a terminal. `photos` is in a real
   [Silo](https://github.com/pgsty/silo), which carries on MinIO, at http://localhost:3929.
   `archive` and `analytics` are in there too, and stand for buckets at Hetzner and Google. Those open with `pintu connect`.
   The other five are made up: [cloud.py](cloud.py) stands in for Amazon, Cloudflare, Backblaze, DigitalOcean and Linode at
   http://localhost:3928, and forgets everything when it stops.
8. With `kubectl` on your computer, run `target/debug/pintu connect shop-dev --level edit -- kubectl get deployments,pods` as Budi. Your own kubeconfig
   stays as it is. It is a real Kubernetes, but without a machine, so the pods wait forever.
9. As Cici, open the workspace **Webshop** and look after its people. Then go home and switch to another workspace.
10. Use Claude Code, or another assistant you have. As Budi, click the name and open **MCP**, make a token, and paste the line
   into a terminal. Then ask it: *What can I use in pintu right now?* `claude mcp remove pintu` takes it out again.

The past weeks are made up, so there is something to see in **Metrics** and **History**. The audit log and the recordings are real, so they only start today.

## Stop

```bash
docker compose -f demo/docker-compose.yml down
```

Add `-v` to forget everything, and start fresh the next time.
