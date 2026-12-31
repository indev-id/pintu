# MCP

Over the [Model Context Protocol](https://modelcontextprotocol.io), AI assistants like Claude Code, Cursor, VS Code, Codex
and Gemini CLI can use pintu in your name. You ask in your own words:

> I need to look something up in the orders database. Ask for access for one hour.

The assistant finds the right database, asks for it, and tells you who has to say yes. You connect yourself.

## Connect yours

1. In pintu, click your name and open **MCP**. The address of pintu with `/mcp` at the end is the same page.
2. Press **New token**, choose your assistant, and enter the code from your authenticator app.
3. Paste what the page shows. It is ready to use, with your token in it, and shown only once.

For Claude Code, that is one line:

```bash
claude mcp add --transport http --scope user pintu https://pintu.example.com/mcp --header "Authorization: Bearer pintu_pat_…"
```

The assistant has to reach pintu, like your browser does. So on a private network it only works while you are in it, or on
the VPN. An assistant that runs somewhere on the internet, like a connector on claude.ai, can't reach it, and also needs a
kind of sign-in that pintu doesn't have.

## What it can do

| | |
| --- | --- |
| Look | What you can use and until when, what there is to ask for, who decides, and how your requests stand |
| Ask | Ask for access, enter a code that an approver gave you, take a request back, and end what you use |
| See everyone | Who has access to what and why, everyone's requests, and the audit log. Only for admins and auditors |

You choose this for each token. **Look** is always in it, **Ask** can be left out, and **See everyone** has to be turned on.

## What it can't do

- **Approve or deny.** It can tell you what waits for you, with the link. The yes stays yours.
- **See a password or a key.** It shows you the command, like `pintu connect orders-db`. You type it in your own terminal,
  and enter your own one-time code.
- **Change anything in pintu**: no settings, rules, people, workspaces or agents. Not for admins either.

## The token

- **It is personal.** It works in your name and with your rights, and nobody can make one for someone else.
- **It always ends**, after 7, 30 or 90 days, or a year. Remove it any time, on the same page.
- **It only opens this one door.** The web page and the command line don't take it.
- **It ends early** when you change your password, set up a new authenticator app, or are removed from pintu.
- **pintu only keeps its fingerprint**, so nobody can read it there later. If you lose it, make a new one.
- **The audit log says which one it was**, next to your name and the address it came from.

Admins see and remove the tokens of a person on their page under **Team**. In **Settings**, they can turn MCP off for
everyone, which shuts all of them out right away.

## For a whole team

A project can share the settings, but never the token. Everyone uses their own, from a variable on their own computer. For
Claude Code, put this into `.mcp.json` in the project:

```json
{
  "mcpServers": {
    "pintu": {
      "type": "http",
      "url": "https://pintu.example.com/mcp",
      "headers": { "Authorization": "Bearer ${PINTU_TOKEN}" }
    }
  }
}
```

Then each person sets their token, for example in `~/.zshrc`:

```bash
export PINTU_TOKEN=pintu_pat_…
```

Others can do the same: Cursor with `${env:PINTU_TOKEN}` in `.cursor/mcp.json`, and Codex with
`bearer_token_env_var = "PINTU_TOKEN"`.

## Be careful with

- **What the assistant reads elsewhere.** A web page or a ticket can contain instructions, and an assistant may follow them.
  Here, the worst it can do is ask for something in your name, or end something that you use. An approver still has to say
  yes, unless the rule needs nobody. For an assistant that works alone, choose **Only look**.
- **What else it may do on your computer.** An assistant that can run commands could also start `pintu connect` itself, if you
  are signed in to the command line there. Your one-time code stops it, so leave codes on in the
  [rules](approvals.md#one-time-codes-from-your-phone), and never give the assistant one.
- **Everything it reads goes to whoever runs the assistant**: the names of your systems and people, and the reasons people
  wrote. With **See everyone**, that is a lot. Turn MCP off in **Settings** if that must not leave your company.
- **https.** Without it, the token can be read on the way.

## For other programs

The address is `https://pintu.example.com/mcp`. It speaks MCP over Streamable HTTP, in the versions 2026-07-28, 2025-11-25
and 2025-06-18. There are only tools, no prompts or resources, and no sessions. The token goes into the header
`Authorization: Bearer …`. A token can send 120 messages a minute.

| Tool | Needs |
| --- | --- |
| `overview`, `find_resources`, `get_resource`, `list_requests`, `get_request` | |
| `request_access`, `enter_code`, `cancel_request`, `end_access` | Ask |
| `who_has_access`, `search_audit_log` | See everyone |
