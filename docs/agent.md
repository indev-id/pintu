# Guard servers, clusters, databases, files and logs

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

## SQL Server

Make a login for the agent. Run this as an admin of the server, in `sqlcmd` or Management Studio. `billing` is the database to open:

```sql
USE master;
CREATE LOGIN pintu_admin WITH PASSWORD = 'something long';
GRANT ALTER ANY LOGIN TO pintu_admin;
GRANT ALTER ANY CONNECTION, VIEW SERVER STATE TO pintu_admin;     -- to end open connections
GO
USE billing;
CREATE USER pintu_admin FOR LOGIN pintu_admin;
GRANT ALTER ANY USER TO pintu_admin;
GRANT SELECT, INSERT, UPDATE, DELETE TO pintu_admin WITH GRANT OPTION;
-- only for the level "schema":
GRANT REFERENCES, CREATE TABLE, CREATE VIEW TO pintu_admin WITH GRANT OPTION;
GRANT ALTER ON SCHEMA::dbo TO pintu_admin WITH GRANT OPTION;     -- and the same for each other schema
GO
```

```bash
sudo pintu agent add --kind mssql --name billing-db --levels read,write     # asks for mssql://pintu_admin:…@db.internal/billing
```

- Tested with SQL Server 2022. If another version gives you trouble, please [tell us](https://github.com/indev-id/pintu/issues).
- Each use gets a login, and a user for it in this one database. SQL Server has no end date for logins, so here the agent alone takes care
  of it.
- With `schema`, people change tables in the schemas that you listed there, and can't make new schemas. Their tables stay when the account goes.
- **`schema` is close to owning the server.** People can change triggers and procedures. Those stay after their access, and run with the rights of
  whoever uses that table next. If that is an admin of the server, they could make a lasting login that way. So give it only to people you
  would trust with the whole server, and don't let programs sign in as `sa`.
- The server has to accept SQL logins, and not only those of Windows. Azure SQL Database can't be guarded yet.
- People turn on "Trust server certificate" in their program, because they reach the server through an address on their own computer.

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

## Kubernetes

Each use gets a service account of its own, with one of the roles that every cluster has, only in the namespaces that you choose. It is
removed afterwards, and its token ends by itself too.

| | |
| --- | --- |
| `view` | See what runs and read logs, but no secrets |
| `edit` | Also change and restart things, and read secrets |
| `admin` | Also decide who else may do what in the namespace |

The easiest way is an agent inside the cluster. **Agents → Add an agent → In Kubernetes** makes the whole thing to paste: a namespace `pintu`,
the rights, and the agent. It joins by itself. Then open namespaces for it, as an admin of the cluster:

```bash
kubectl create rolebinding pintu-agent -n shop --clusterrole=pintu-agent --serviceaccount=pintu:pintu-agent
kubectl -n pintu exec -it deploy/pintu-agent -- pintu agent add --kind kubernetes --name shop-cluster --levels view,edit --namespaces shop
```

- The agent can give nobody more than these three roles, and only in the namespaces that you opened with the first line. Without that line it
  can do nothing there, whatever the server asks for. `pintu agent check` says which line is missing.
- `--namespaces shop,shop-jobs` takes several. `'*'` is the whole cluster, only with `view`, and wants the role `pintu-agent-view` instead. The
  page shows the line for it.
- `kube-system`, the namespace of the agent and the one with its accounts can only be looked at. Whoever changes things in there could take over the cluster, or the accounts of others.
- When you take a namespace out of `namespaces`, the accounts that are open there end, also if the agent was off at that moment.
- Offer the same cluster several times to have separate rules, like `shop-dev` and `shop-prod`.
- The traffic is encrypted from the person's computer to the cluster itself, so pintu can't read along.

**What stays behind:** what someone starts with `edit` keeps running after their access ends, like a deployment does. With `edit` they can also read
the secrets of that namespace, and start something in the name of another service account there. With `admin` they can give lasting rights in it. So treat `edit` and
`admin` like `write` on a production database, and keep them for namespaces where that is fine. The audit log of your cluster has the name of each account, like `pintu-budi-edit-42`.

### An agent outside of the cluster

An agent on another machine works too. **Guard something → Kubernetes** has the lines that make its rights and a token for it:

```bash
sudo pintu agent add --kind kubernetes --name shop-cluster --levels view,edit --namespaces shop \
  --url https://10.0.0.5:6443 --ca /etc/pintu/shop-ca.crt        # it asks for the token
```

That token doesn't end, so keep the machine as safe as the cluster. With `direct`, people get a kubeconfig that works without the tunnel, for
clusters that they reach anyway.

This was tested on a real k3s. The managed ones of Amazon, Google and Azure have the same roles and should work, but nobody has tried yet.
Please [tell us](https://github.com/indev-id/pintu/issues) what you find.

## Files in S3, R2, Google, Hetzner and others

Each use gets a key of its own for one bucket, made with the API of the provider and deleted afterwards. People paste it into
Cyberduck, rclone or the aws command and reach the provider directly, so there is no tunnel. `read` lists and downloads.
`write` also uploads, replaces and deletes. Hetzner and Google can't make such keys, or need minutes for it, so there
[people go through the agent](#hetzner-and-google-cloud-storage).

This is new. MinIO and Silo were tested for real, all others only against programs that stand in for them. Try it with a
bucket that doesn't matter first, and please [tell us](https://github.com/indev-id/pintu/issues) what you find.

One agent is enough for all buckets, and it can run on the same machine as pintu. What makes the keys stays with the agent.

| | `--kind` | What makes the keys | Only a folder | Ends by itself |
| --- | --- | --- | --- | --- |
| Amazon S3 | `s3` | A user that may only manage users under `/pintu/` | Yes | Yes |
| Cloudflare R2 | `r2` | A token that may make tokens | No | Yes |
| Backblaze B2 | `b2` | A key that may make keys | Yes | Yes |
| DigitalOcean Spaces | `spaces` | A token that may make Spaces keys | No | No |
| Linode | `linode` | A token that may make keys | No | No |
| MinIO, Silo | `minio`, `silo` | A user that may only open this bucket | Yes | Yes |
| Hetzner, Google | `hetzner`, `gcs` | The agent itself, for the way through it | Yes | Yes |

"Ends by itself" means that the provider turns the key away after its time, even when the agent is gone. A key of Spaces or Linode
only goes away when the agent removes it.

### Amazon S3

Run this as an admin, for example in CloudShell. `acme-invoices` is the bucket and `123456789012` your AWS account:

```bash
aws iam create-policy --policy-name pintu-acme-invoices --policy-document '{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject",
      "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
    "Resource": ["arn:aws:s3:::acme-invoices", "arn:aws:s3:::acme-invoices/*"]
  }]
}'
aws iam create-user --user-name agent-acme-invoices
aws iam put-user-policy --user-name agent-acme-invoices --policy-name pintu --policy-document '{
  "Version": "2012-10-17",
  "Statement": [
    { "Effect": "Allow", "Action": ["iam:CreateUser", "iam:PutUserPolicy"], "Resource": "arn:aws:iam::123456789012:user/pintu/*",
      "Condition": { "StringEquals": { "iam:PermissionsBoundary": "arn:aws:iam::123456789012:policy/pintu-acme-invoices" } } },
    { "Effect": "Allow", "Action": ["iam:CreateAccessKey", "iam:DeleteAccessKey", "iam:DeleteUserPolicy", "iam:DeleteUser"], "Resource": "arn:aws:iam::123456789012:user/pintu/*" },
    { "Effect": "Allow", "Action": "iam:ListAccessKeys", "Resource": "arn:aws:iam::123456789012:user/pintu*" }
  ]
}'
aws iam create-access-key --user-name agent-acme-invoices
```

```bash
sudo pintu agent add --kind s3 --name invoices --levels read,write --bucket acme-invoices --region eu-central-1 \
  --boundary arn:aws:iam::123456789012:policy/pintu-acme-invoices
```

- The first policy is a boundary. Whatever the agent does, no key of it opens more than this. Without it, someone who finds
  the key of the agent can give themselves every right in your AWS account.
- For more buckets, add them to the boundary and use the same user again.
- AWS spreads news slowly. The agent hands out a key once it works, which can take some seconds, and a deleted key can also
  work for some seconds longer.
- If you changed `prefix` in `agent.toml`, use your own word instead of `pintu` in the line with `ListAccessKeys`, next to the
  one that is there.
- A bucket that is encrypted with a KMS key of your own also needs `kms:Decrypt` and `kms:GenerateDataKey`. pintu doesn't give those.

### Cloudflare R2

In the dashboard, open **Manage account → Account API tokens** and create a custom token with the permission
**Account API Tokens, Edit**. Such a token can make others with any right in the account, so under **Client IP address
filtering** allow only the address of the agent.

```bash
sudo pintu agent add --kind r2 --name media --levels read,write --bucket acme-media --account 0123456789abcdef0123456789abcdef
```

If the bucket was made for a jurisdiction, add `--jurisdiction eu`, `us` or `fedramp`.

### Backblaze B2

```bash
b2 key create pintu-agent listKeys,writeKeys,deleteKeys,listBuckets      # signed in with your master key
sudo pintu agent add --kind b2 --name backups --levels read,write --bucket acme-backups
```

This key can make others with any right in the account too, and Backblaze can't limit it. With `write`, a deleted file is only
hidden or removed by version, as your bucket is set up.

### DigitalOcean Spaces

Under **API → Tokens**, generate a token with custom scopes: only `spaces_key`, with `read`, `create`, `create_credentials` and
`delete`.

```bash
sudo pintu agent add --kind spaces --name assets --levels read,write --bucket acme-assets --region fra1
```

### Linode

In Cloud Manager, open your name, **API Tokens**, and create a personal access token with Read/Write for **Object Storage** and No Access for
everything else.

```bash
sudo pintu agent add --kind linode --name uploads --levels read,write --bucket acme-uploads --region nl-ams
```

- The region is the one that Cloud Manager shows for the bucket.
- Linode keeps a key to its bucket with a policy that it puts on the bucket itself. If your bucket has a policy of your own, that one is
  replaced, so don't use this there.
- Linode lets every key make new buckets and see the names of the ones you have, also a key of pintu. It can't open those.

### Hetzner and Google Cloud Storage

Hetzner has no API for keys, and at Google new keys can take minutes to work, and to stop. So the agent keeps one key and lets people through:
`pintu connect` opens an address on their own computer, and shows a key that works only there. Each request goes to the agent, which
looks at whose it is, which bucket and folder it is for, and whether it only reads. It then signs it with its own key.

**Hetzner**: in the console, open the project, then **Security → S3 credentials**, and generate credentials.

```bash
sudo pintu agent add --kind hetzner --name backups --levels read,write --bucket acme-backups --region fsn1
```

**Google**: run this in Cloud Shell, in the project of the bucket. The last line shows the key once:

```bash
AGENT=pintu-agent@$(gcloud config get-value project).iam.gserviceaccount.com
gcloud iam service-accounts create pintu-agent
gcloud storage buckets add-iam-policy-binding gs://acme-reports \
  --member "serviceAccount:$AGENT" --role roles/storage.objectAdmin
gcloud storage hmac create "$AGENT"
```

```bash
sudo pintu agent add --kind gcs --name reports --levels read,write --bucket acme-reports
```

- Access ends the moment it is over, and a download that is still running is cut off.
- The log of the agent says who read, wrote or deleted which file.
- The agent checks the checksums that programs send, and a damaged upload doesn't replace a good file. If a program says to write only when a file is
  still the same, that holds too. Google doesn't know this for writing, so there the agent looks just before.
- All files pass through the agent and pintu, so put the agent on a machine with a good line.
- If you change the folder or the bucket in the settings, whoever is using it is cut off.
- People can list, read, write, copy and delete files. Everything else stays closed: old versions, changing tags, links to share, and the settings of the
  bucket.
- The key from Hetzner opens every bucket of its project. Nobody but the agent has it, but put important buckets into a project of
  their own.
- This works through `pintu connect` only, so there is no **Make a key now** on the web page.

### MinIO and Silo

Sign in where the `mc` command works, for example inside of the container of MinIO. It asks for the password of your admin:

```bash
mc alias set files https://files.example.com:9000 YOUR-ADMIN
```

Then make a user for the agent. `acme-invoices` is the bucket. The last line shows the password once:

```bash
cat > agent-acme-invoices.json <<'END'
{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject",
      "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
    "Resource": ["arn:aws:s3:::acme-invoices", "arn:aws:s3:::acme-invoices/*"]
  }]
}
END
mc admin policy create files agent-acme-invoices agent-acme-invoices.json
PASSWORD=$(head -c 24 /dev/urandom | base64 | tr -d '+/')
echo "$PASSWORD" | mc admin user add files agent-acme-invoices
mc admin policy attach files agent-acme-invoices --user agent-acme-invoices
echo "User: agent-acme-invoices   Password: $PASSWORD"
```

```bash
sudo pintu agent add --kind minio --name invoices --levels read,write --bucket acme-invoices \
  --endpoint https://files.example.com:9000        # it asks for the name and the password of that user
```

- The user needs no other rights. In MinIO everyone may make keys for themselves, and such a key never opens more than its user
  does. So don't give the agent an admin: `add` warns you if you do.
- `--endpoint` is the address that people use. If the agent reaches it at another one, like `http://minio:9000` inside of Docker,
  add that as `--api`. Without https, both also need `--tls off`.
- For more buckets, add them to the policy and use the same user again.
- In the console and with `mc admin accesskey ls`, each key shows the name of its person, like `pintu_budi_read_42`.
- The open-source MinIO is no longer maintained, and its images and downloads are gone.
  [Silo](https://github.com/pgsty/silo) carries it on, and works the same way with `--kind silo`.

### Others

Something else that speaks S3, like Wasabi, Scaleway or RustFS, may work as `hetzner` with its own `--endpoint` and `--region`: that needs nothing but a key.
Something that copies the IAM API of AWS may work as `s3` with `api` and `endpoint`. Nobody has tried either so far.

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
| `bucket`, `folder`, `region`, `account`, `jurisdiction`, `boundary` | Files: the same as the options of `pintu agent add` |
| `key`, `secret` | Files: what makes the keys. `${NAME}` is replaced here too. Kubernetes: `secret` is the token of an agent outside of the cluster |
| `namespaces` | Kubernetes: which ones people get into. `["*"]` is all of them, only with `view` |
| `home` | Kubernetes: the namespace for the accounts. By itself the one of the agent, or `pintu` |
| `api`, `endpoint` | Files: where keys are made and where the files are, when it is not the usual place |
| `record` | ssh: write down what people do, to look at afterwards |
| `host_keys` | ssh to another machine: its public keys. With `record` it has to be the `ssh-ed25519` one |

Above all resources, `prefix = "shop"` changes the first word of every account name, which is `pintu` by itself. If two pintu servers
guard the same database server, or use the same account at a provider of files, give each a word of its own. Otherwise they could
remove each other's accounts.

If you change where a resource leads, or take it out, whoever is using it is cut off and their account is removed first.

## When the agent is not there

If the agent loses its connection, it still removes every account on time. If the agent itself stops, PostgreSQL, sshd, Amazon S3,
Cloudflare R2 and Backblaze B2 turn people away after the end by themselves. The agent removes the rest as soon as it is back. The page
Access shows what is still waiting.

## In Docker

[agent-compose.yml](../deploy/agent-compose.yml) runs the agent in the network of your databases.

## Joining without a hand

An agent that doesn't belong to a pintu yet joins by itself when it starts with these, which is how it works in Kubernetes:

| | |
| --- | --- |
| `PINTU_JOIN_URL` | The address of pintu, as the agent reaches it |
| `PINTU_JOIN_TOKEN` | The token from **Add an agent**. It works once, for an hour |
| `PINTU_NAME` | What the agent is called |
| `PINTU_INSECURE` | `1` allows an address without https. Only for a trial |

Keep the folder `/data` when the container is replaced. Without it, it is a new agent, and needs a new token.
