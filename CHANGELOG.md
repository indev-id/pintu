# Changelog

## 0.4.0

SQL Server, and files at Linode, Hetzner and Google.

**Upgrade the server before the agents**: a server of 0.3.0 doesn't know SQL Server, and an agent that guards one can't connect to it. For buckets at Hetzner and Google, people need the new command line too.

- SQL Server: each use gets a login of its own for one database, with `read`, `write` or `schema`. Give `schema` only to people you trust with the whole server: the [docs](https://github.com/indev-id/pintu/blob/main/docs/agent.md#sql-server) say why
- Files in Linode Object Storage, with a key for one bucket that is deleted afterwards
- Files at Hetzner and in Google Cloud Storage. People go through the agent, which keeps the key: `pintu connect` opens an address on their computer. It ends at once, also in the middle of a download, and the log of the agent says who touched which file

SQL Server was tested with a real one, version 2022. **Linode, Hetzner and Google were not tried with a real account yet**, only with programs that stand in for them. Start with a bucket that doesn't matter.

## 0.3.0

Workspaces, Kubernetes, AI assistants over MCP, a new look for members, and an encrypted database.

**Before you upgrade, make a backup.** pintu encrypts its database at the first start. 0.2.0 can't open it afterwards. Upgrade the server before the agents: an agent that guards a cluster can't connect to a server of 0.2.0.

- Kubernetes: people get a service account of their own for one use, with `view`, `edit` or `admin` in the namespaces you choose. `pintu connect NAME -- kubectl …` works right away, without touching your own kubeconfig. The agent can run inside of the cluster and joins by itself
- The whole database is encrypted, with everything in it, and so are backups. Before, only the secrets were
- Projects are now workspaces. Say whether one is for development, testing, staging or production, and switch between yours at the top of the start page
- Workspaces can have managers. They bring people in, take them out, and give access where the rule accepts their yes. Rules can ask for "the workspace managers"
- An admin confirms people that a manager invited. Until then, that manager can't approve anything for them
- Two looks: the team view, where everyone asks, approves and gives access, and the admin panel, for setting up and looking back
- Giving access follows the rule too, also for admins: if others have to say yes, it becomes a request
- 50 pictures to choose from instead of initials. Everyone starts with one that fits their email address
- Lines that install an agent show the address of pintu, and you can change it on the page, for example for a private network. It says when an address can't work from another machine
- MCP: AI assistants like Claude Code, Cursor, VS Code, Codex and Gemini CLI can look things up in pintu and ask for access
- Everyone makes personal tokens for them, under **MCP**. A token always ends, and only works there
- An assistant never approves, never sees a password or a key, and changes no settings
- Admins see and remove the tokens of everyone, and can turn MCP off
- A new start page for members: the last 20 things they used, one click to open one again, and tabs for what they have, what they can request, and their requests
- A search for members on top of every page, also with ⌘K, Ctrl+K or `/`. It finds servers, databases, files, requests and projects, and connects or asks right there
- Cards of servers and databases always have the same lines: what it is, the levels, the time left or who approves, and the buttons
- Fixed: a change that was already on its way still went through after someone lost their rights

**Kubernetes was tested on k3s only**, not yet on the clusters of Amazon, Google or Azure. Try it with a namespace that doesn't matter first.

## 0.2.0

Temporary keys for files, next to the accounts for databases and servers.

- People can ask for a bucket in Amazon S3, Cloudflare R2, Backblaze B2, DigitalOcean Spaces, MinIO or Silo. pintu makes a real key there for each use and deletes it afterwards
- They paste it into Cyberduck, rclone or the `aws` command, and reach the files directly. What makes the keys stays with the agent
- Steps for each of the six under **Agents**, and buckets in the demo to try it
- Recordings: when a lot of output comes at once, as much of it is kept as fits. Before, a large piece was left out as a whole

**Try a bucket that doesn't matter first.** MinIO and Silo were tested for real, the other four only against programs that stand in for them.

**Update the server before the agents.** Agents of 0.1.0 keep working with the new server. But an agent that guards a bucket can't connect to a server of 0.1.0, and then nothing it guards can be reached.

## 0.1.0

The first version: a server with a web page, an agent and a command line.

- Temporary accounts for PostgreSQL, MySQL, MariaDB, MongoDB, Redis and Valkey, certificates for ssh, log files and any port
- Rules with levels, "or" and "and", codes to pass on, and one-time codes at every use
- Approvers can say yes with a code from Slack or email, without reaching pintu
- Requests from the web, the command line and Slack, and messages by Slack, email and webhook
- Emails that show who asks for what, with the code large enough to read out from a phone, in light and dark
- Rules drawn as a picture, and who decides shown before you ask
- A simple page for members: what they have, and what they can ask for
- Recordings of what people do on a Linux server, handed over once they are done: a history of commands and output that you can search, and the files they copied
- Projects: what belongs together, who works on it, and what new people get on their first day
- Steps for each kind of database, server and log, that wait with you until the agent is there
- Metrics, a history of all requests that you can search and download, and a page for every resource and person
- A demo in Docker with an example of everything: nine kinds of systems, every rule, request and state, and a guide with a link to each
