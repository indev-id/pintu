# Work on pintu

You need Rust, Python 3, Docker, and a C compiler with `make` and Perl for the encrypted database.

```bash
cargo run -- server --data ./data --dev-assets web    # the web page is read from the folder, so reload to see a change
cargo test --workspace
cargo build && python3 tests/people.py                # messages, codes, rules, sign-ins. No Docker
cargo build && python3 tests/mcp.py                   # MCP and its tokens. No Docker
cargo build && python3 tests/record.py                # recordings, with a real sshd. No Docker
cargo build && python3 tests/storage.py               # keys for files, against demo/cloud.py. No Docker
cargo build && python3 tests/minio.py                 # the same with a real MinIO and Silo
cargo build && python3 tests/through.py               # files through the agent, against a real Silo
cargo build && python3 tests/e2e.py                   # real databases and a real sshd
cargo build && ACCEPT_EULA=Y python3 tests/mssql.py    # a real SQL Server, once you have accepted its license. Not on GitHub
cargo build && python3 tests/tls.py                   # encrypted connections to databases
cargo build && python3 tests/kube.py                  # a real Kubernetes (k3s in Docker). Needs kubectl, and leaves your own clusters alone
python3 tests/install.py PINTU_FOR_LINUX               # the installer, on a Debian with systemd. Needs a static build
```

| | |
| --- | --- |
| `src/server` | People, rules, requests, and the tunnel between a client and an agent |
| `src/agent` | One file for each kind of system. A new one needs `create`, `remove` and `check` |
| `src/cli.rs` | The command line |
| `crates/client` | What the command line is built on: sign in, ask, connect |
| `crates/core` | What server, agent and client say to each other |
| `web` | The web page. Plain JavaScript, no build step |

The database is encrypted, so `sqlite3` can't open it. `echo '["SELECT …"]' | pintu server --data ./data sql` can.

Whatever you add: write an account down before you make it, and make sure that it goes away when everything else fails.
