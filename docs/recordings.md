# Recordings

On a Linux server, pintu can keep what people do, so that you can look at it afterwards. Nobody watches along: the agent writes
it down on the server, and pintu gets it once the person is done. What you see then is a history: each command, when it was typed,
and what came back.

Turn it on for each server, with `--record` or `record = true` in `agent.toml` ([how](agent.md#record-what-people-do)). Everyone
sees **Recorded** on that server, before they ask and before they connect.

## What is kept

| | |
| --- | --- |
| **In a terminal** | Each command and its output, to read and search. For what took over the whole screen, like an editor, there is a replay |
| **A single command** (`pintu ssh deploy@web-1 uptime`) | The command, what was sent to it, what came back, and whether it worked |
| **Files** (`sftp`, `scp`) | Which files were uploaded, downloaded, renamed or deleted. Not what is in them |

- **Passwords that someone types in a terminal are not kept.** pintu keeps what the screen shows, and a password isn't shown. One that
  is written into a command is kept, like in the history of the shell. So is one that is typed before anything asks for it, because
  then the terminal shows it.
- **Files in between** are only noted, not kept: anything that isn't text shows as its size.
- **A flood is cut short.** When a session prints more than 4 MB, the recording says how much was left out.

## Who sees it

Admins and auditors see all of them under **Recordings**. Everyone else sees only their own. When someone looks at what another
person did, that is in the audit log.

The audit log also has the fingerprint of each recording from the moment it came in. A download is
an [asciicast](https://docs.asciinema.org/manual/asciicast/v2/) file, which other players can open too.

## How long

90 days, then they are deleted. Change it in **Settings → Recordings**; 0 keeps them forever.

## How much space

Little, because it is text, and packed. The settings show how much it is right now.

| | On disk |
| --- | --- |
| An hour of typing without a break | about 150 KB |
| An hour of `top` | about 60 KB |
| An hour of a log with five lines a second | about 120 KB |
| Copying a file, however large | under 1 KB: only its name is kept |
| Ten people, two hours a day each, for 90 days | about 200 MB |

One session can't fill the disk either: after the first 4 MB, at most 1 KB a second is kept. Recordings are in `pintu.db`, encrypted like
everything in it, so they are part of your backup.

## When something goes wrong

- **The agent can't reach pintu:** it keeps the recording, and hands it over when it is back.
- **The agent stops in the middle:** what was written until then is handed over, and marked as **Cut off**.
- **The disk is full:** nobody gets in without a recording. The person sees why.

A recording shows what was on the screen, not everything that happened. [What it can't show](../SECURITY.md#what-it-doesnt-do).
