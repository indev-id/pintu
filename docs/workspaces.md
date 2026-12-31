# Workspaces

A workspace puts together what belongs together: a few databases, the server, its logs, and the people who work on them. Make one
for each product, for each customer, or one for testing and one for production. It is the quickest way to get someone started, and
to be sure that nothing stays behind when they leave.

Say what a workspace is for: development, testing, staging or production. Its name then has a mark everywhere, and production
stands out, so nobody mistakes it for a place to try things.

People who are in several switch between them at the top of the start page. Then they only see what is in that one: what they have, what they
can request, and the requests.

## Who looks after it

Admins make workspaces and decide what is in them. The rest can be up to its **managers**: people in the workspace who look
after the others in it. An admin names the first one, on the page of the workspace.

| | Member | Manager | Admin |
| --- | :-: | :-: | :-: |
| See what is in it and who else is, and ask for access | ✓ | ✓ | ✓ |
| Bring people in, and take them out | | ✓ | ✓ |
| See their email address, how far they are and what they have there | | ✓ | ✓ |
| Give access, where the rule accepts their yes | | ✓ | ✓ |
| Make others managers | | ✓ | ✓ |
| Confirm that someone a manager invited is real | | | ✓ |
| Change what is in it, its starter access and its name, or remove it | | | ✓ |

All of this ends at the edge of the workspace. Elsewhere, a manager is a member like everyone else.

- **A manager can't get around a rule.** They give access by themselves only where the [rule](approvals.md#levels-or-and-and) would accept
  their yes, and for no longer than it allows. If others have to say yes too, it becomes a request, and those are asked. Nobody gives access to themselves.
- **New people come in as members**, and only by email. A manager never sees the link of an invitation. With it, they could join as someone
  who doesn't exist, and then say yes to their own requests. Without a mail server in the settings, only admins invite.
- **An admin confirms new people.** Someone could invite themselves under a second name and then say yes to that one. So the yes of a manager
  doesn't count for people they invited, and those can't become managers, until an admin has confirmed them under **Team**. The admins get a message
  when someone joins. Until then, another manager or an admin can still decide. Starter access comes right away.
- **What an admin took away stays away.** Taking someone out and bringing them in again gives no starter access that they had before. An admin can
  give it again, on the page of the workspace.
- **The admins hear about it** when a manager invites someone or names another manager. All of it is in the audit log.
- Under **Settings → Workspaces**, admins can turn off that managers invite. Then they only bring in people who are in pintu already.

## What is in it

**Choose resources** shows everything that pintu guards. What you add can only be seen, and asked for, by the people in the workspace.
Something can be in several workspaces. It can also be for a team at the same time: then people in either can ask for it.

What is in no workspace and for no team can be seen and asked for by everyone.

## Starter access

For each resource you choose what new people get:

- **They ask for it**: they see it, and ask like always
- **Starts with `read`**, or another level: they have it right away, for as long as they are in the workspace or for a time that you choose

Nobody has to approve starter access, also not when a manager brings someone in. So keep it to what everybody in the workspace may
have. Each use still has its own temporary account, and asks for a code when the rule says so. Admins and managers never give
starter access to themselves.

## Someone's first day

Bring in people by their address, or paste a whole list. Who is in pintu already is added, and the others get an invitation with a
link of their own. If the one who invited them is no admin or manager anymore by then, the link stops working.

The new person sees three steps on their start page: set up the authenticator app, connect the computer, open something. On
the page of the workspace you see how far everyone is.

## When someone leaves

**Take out of the workspace** ends everything that came with it, closes open connections and takes back requests that still wait.
It also ends their other access to what is in the workspace, unless you switch that off. What came with another workspace that they are still in stays.

Removing someone from pintu under **Team** ends all of their access everywhere.

Taking a resource out of a workspace, or removing the workspace, ends the starter access too. If nothing else limits who sees a
resource, everyone can then ask for it. pintu says so before you do it.
