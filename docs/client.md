# The command line

```bash
pintu login https://pintu.example.com
```

It shows a code that you confirm in the browser. The sign-in lasts a week and is kept in `~/.config/pintu`, where only
you can read it.

## Ask

```bash
pintu list
pintu request orders-db write --for 2h --reason "Order 4711 has the wrong amount" --wait
pintu code 42 12345678         # an approver told you their code
```

The reason is optional. `--wait` stays until someone decided. `pintu requests` shows yours, and the ones that wait for you.

## Databases and ports

```bash
pintu connect orders-db
```

opens the database on `127.0.0.1` and shows the port, user and password. The port is the usual one plus 10000, so
PostgreSQL is 15432. It stays the same, so you can save it in DBeaver, TablePlus or Compass and only paste the new
password. Everything ends when you press Ctrl-C.

To start a program with it:

```bash
pintu connect orders-db -- psql
pintu connect shop-db -- mysql -h 127.0.0.1 -P {port} -u {user} {database}
pintu connect cache -- redis-cli -p {port} --user {user}
pintu connect billing-db -- sqlcmd -C                         # SQL Server. -C trusts the certificate behind the tunnel
```

These find the password in their environment. `{url}` and `{password}` work too, but then everyone on the same computer
can see the password while the program runs. Any other program finds `PINTU_URL`, `PINTU_PORT`, `PINTU_USER`, `PINTU_PASSWORD` and
`PINTU_DATABASE` in its environment.

### Kubernetes

```bash
pintu connect shop-cluster -- kubectl get pods
pintu connect shop-cluster -- k9s
pintu connect shop-cluster                       # shows a line to paste into another terminal
```

pintu writes a kubeconfig of its own for this one time, and removes it at the end. Your `~/.kube/config` is never touched. Two at the same time each have their own. The third one shows a line with
`export KUBECONFIG=…`, for every program that you start in that terminal, or to choose as a file in Lens. The first namespace that you may see is chosen already.

If you may have more than one level, say which: `pintu connect shop-cluster --level edit -- kubectl rollout restart deployment/web`.

### Files

```bash
pintu connect invoices
pintu connect invoices -- aws s3 ls {url}
pintu connect invoices -- aws s3 cp report.pdf {url}
```

For a bucket, this shows an access key, a secret key, the endpoint, the region and the bucket, for Cyberduck, rclone or any other program
that knows S3. There is no tunnel: you reach the provider directly. The key is deleted when you press Ctrl-C.

Buckets at Hetzner and Google are different: they open at an address on your own computer, like a database, and the key only works there while
the command runs. `--port` chooses the port. If your program asks, choose path style.

A program that you start this way finds the key where the aws command looks for it (`AWS_ACCESS_KEY_ID` and so on), and `PINTU_URL`,
`PINTU_BUCKET` and `PINTU_FOLDER`. `{url}` is the bucket with its folder, like `s3://acme-invoices/2026/`.

### Without a terminal

Files, and some databases, can be reached without the tunnel. For those, the web page has it all: choose **Connect**, then **Make an account
now** or **Make a key now**, and paste what it shows into your program. It is shown once, and deleted when its time is
over, or when you end it on the start page.

Whoever runs the agent turns this on for a database with [`direct`](agent.md#more-settings).

## Servers

```bash
pintu ssh deploy@web-1
pintu ssh deploy@web-1 uptime
pintu ssh deploy@web-1 --tunnel     # for scp, sftp or another program
```

The key is made for this one time, on your computer, and deleted afterwards.

Some servers are [recorded](recordings.md). You see that when you ask and when you connect, and you find your own recordings
on the web page.

## Logs

```bash
pintu logs nginx-logs                    # which files there are, or the only one
pintu logs nginx-logs access.log -f
```

## In scripts

`pintu connect NAME --json` prints one line of JSON and keeps the tunnel open. `PINTU_OTP` gives the one-time code, and
`PINTU_HOME` is another folder for the sign-in. Let programs that run all the time keep their own account: pintu is for people.
