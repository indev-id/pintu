# Changelog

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
