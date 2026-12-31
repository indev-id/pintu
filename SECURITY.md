# Security

Please report problems in private, through **Security → Report a vulnerability** on GitHub. Not in a public issue.

pintu is young, and nobody outside has audited it yet. Try it on something less important first, and keep one emergency
account for each system that doesn't depend on pintu.

## What it is built on

- **The server has no database passwords**, and nothing that makes keys for your files. They stay with the agent, on your side.
- **The agent doesn't trust the server blindly.** Which systems, levels and times are possible is in its own settings.
  It names accounts itself and removes only accounts that it made.
- **Accounts are written down before they are made**, so a crash can't leave one that nobody knows about.
- **The end is enforced where the account is**: by the agent, also without a connection, and by PostgreSQL, sshd, Amazon S3,
  Cloudflare R2, Backblaze B2, MinIO, Silo and Kubernetes themselves.
- **At Hetzner and Google nobody but the agent has a key.** People go through it, and it lets only through what it knows to be harmless: files
  in this bucket and folder, and only to read when that is all they may.
- **Ending means ending.** Open connections are cut and running queries stopped.
- **Accounts only work through the tunnel** in MySQL and MongoDB, unless you set `direct`.
- **A code from the phone** at every use and every approval, and no code works twice.
- **A code to pass on is a secret between two people.** Someone who reads an approver's mail can take it from there, but only
  the person who asked can use it, and the approver hears about it. For the most delicate systems, turn codes off in the rule.
- **The whole database is encrypted** with AES-256 (SQLCipher), and so are backups. Inside of it, passwords are stored with Argon2id, tokens
  only as hashes, and secrets are sealed once more with XChaCha20-Poly1305. The key is outside the database.
- **A manager has a workspace, not pintu.** They [look after the people](docs/workspaces.md#who-looks-after-it) in it, can't get around a rule, and never see the
  link of an invitation. Their yes doesn't count for people they invited, until an admin confirms that those are real. An AI assistant can do none of it for them.
- **Giving access has a page of its own.** The admin panel can't do it, so nobody does it by accident while they change something else.
- Every line of the audit log is chained to the one before with a key, and a sealed mark says which one is the last.
  `pintu server verify-audit` shows a line that was changed or taken out, also at the end.
- **Signing out ends everything**: the open tunnels of that computer close too. The same goes for a new password and for
  someone who is removed.
- **An AI assistant has less than the person it works for.** Its [token](docs/mcp.md) can look and ask, but never approve, connect
  or change a setting, it opens nothing but one address, and it always ends.
- **Guessing is slow.** Wrong passwords and codes are counted per person and per address, and they are in the audit log.

## What it doesn't do

- **Whoever controls the pintu server controls the access**, within the limits in the agents' settings. Traffic in
  tunnels is unwrapped there, so use TLS inside for the most delicate data. ssh is
  encrypted all the way to the agent, or to sshd itself on a server that isn't recorded.
- **One admin alone can get in, but not quietly.** They can't approve their own request or give themselves access. But they
  can loosen a rule, change who is in a workspace, or reset a colleague's sign-in and use the link themselves when no
  mail server is set up. The other admins get a message about a changed rule, a reset, a new admin and changed settings, the colleague hears
  about the reset, and it is all in the audit log. So have few admins, set up email, and send the webhook somewhere they can't change.
- **Behind a proxy, name it** in `PINTU_PROXY` unless it runs on the same machine. Otherwise everyone behind it counts as one address.
- **Someone with the key and the database** can read all of it, and write a new, matching audit log. By itself the key is a file next to the
  database, so the encryption helps with a lost backup, not with someone who is root there. `PINTU_KEY` can come from a secret store instead. Send the webhook elsewhere to have a copy.
- **What makes keys for files is worth a lot.** At Amazon a boundary keeps it to your bucket, and in MinIO and Silo the user of the
  agent does, as long as it is no admin. The token for Cloudflare and the key for
  Backblaze can make others with any right in that account, because the providers have nothing smaller. The token for Linode reaches every bucket of the account, and the key from Hetzner every one of its project. Keep that agent on a machine
  that few people reach, and allow the token for Cloudflare only from its address.
- **A key for files works from everywhere** until its end, for whoever has it, because people reach the provider directly (not at Hetzner and Google). pintu knows
  who had a key and when, but not which files they opened. The logs of your provider show that, with the name of the key.
- **pintu doesn't watch what people do** in a database. It knows who, when, what and how much. Use the audit log of your
  database for queries: the user name tells who it was.
- **A recording shows what was on the screen, not everything that happened.** On a [recorded](docs/recordings.md) Linux server you
  see what someone typed and what came back. You don't see what a script does without a word, what goes on in the background after they
  left, or what someone with `sudo` does to the agent itself. It makes honest work easy to follow, but it doesn't stop someone who is
  determined to hide.
- **Recordings can hold secrets**, like a file with passwords that someone opened. They are sealed like other secrets, only admins,
  auditors and the person themselves can see them, and every look at someone else's is in the audit log.
- **What an AI assistant reads leaves pintu**, and goes to whoever runs that assistant. An admin can turn MCP off for everyone.
- **`write` can do harm**, and a Linux user with `sudo` can build a lasting way in. Choose levels with care.
- **What someone starts in Kubernetes stays.** With `edit` they can leave a program running, read the secrets of that namespace and use other
  service accounts in it. With `admin` they can give lasting rights there. pintu ends the account, not what was done with it.
- **An agent that shows the whole cluster** can also remove other cluster-wide role bindings, because Kubernetes can't limit that by name. Leave out
  the role `pintu-agent-view` if you don't need `*`.
- **If a thing is in two workspaces, a manager of either can decide** about it, when its rule asks for managers. Keep production in a workspace of its own.
- **ssh sessions through the tunnel end on time.** If your sshd can be reached directly, a certificate can't end a session
  that is already open. By itself, a certificate only works from the address of the agent.
