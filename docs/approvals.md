# Rules, codes and one-time codes

A rule says who has to say yes, and for how long at most. Choose a rule per resource, or per level: `read` can be easy
and `write` hard. Where you choose none, the default rule counts.

## Levels, "or" and "and"

A rule has up to five levels. The second is only asked once the first is done. In each level you name people, teams, the
admins or the workspace managers, and choose:

- **One is enough** ("or"): Cici or Dewi
- **All of them** ("and"): Cici and Dewi. From a team, one person is enough

An example for production data: *anyone from Database owners*, then *an admin*.

**Approval rules** shows each rule as a picture: "or" as ways next to each other, "and" as one way past everyone. The page of a
request has the same picture, with who already said yes.

**Workspace managers** are the ones who [look after a workspace](workspaces.md#who-looks-after-it) that the thing is in. One rule can so
count for everything, and each workspace still decides for itself. If something is in two workspaces, a manager of either can say yes.
Name them only for things that are in a workspace: elsewhere there is nobody to ask, and pintu says so.

- Nobody approves their own request, and nobody counts twice.
- One "no" ends the request.
- If nobody could ever approve, pintu says so right away.
- A request keeps the rule it started with. Nobody decides within a day? Then it is over.
- A rule without levels gives access at once. It still ends by itself and is written down.

## Before someone asks

**Request access** shows who will decide about it. Point at the faces to see everyone who can say yes, with their email address, so
people know whom to talk to. This is also shown to members, but only for what they may ask for.

The reason is optional. pintu suggests a few that fit, like "Run a migration" for `schema`. Whoever decides reads it, so it helps to say why.

## Codes to pass on

pintu is often only on your own network, and the person who has to say yes may only have a phone at hand. So a code is all
it takes, and nobody has to open a link:

1. Budi asks for `orders-db`.
2. Cici gets a mail or a Slack message: who asks, for what, how long and why, and a code like `4821 7730`.
3. Cici agrees, and tells Budi the code by phone or chat.
4. Budi enters it. That was Cici's yes.

If Cici doesn't agree, nothing has to be done: without the code there is no yes. Whoever can reach pintu can also press **Approve** or **Say no** there.

Budi can enter the code on the page of the request, with `pintu code 42 48217730`, or with `/pintu code 42 48217730` in Slack.

- Nobody else sees it, also not the person who asked. The channel in Slack only reads that there is a request.
- It works for one request and one approver, and the approver hears that it was used.
- After five wrong codes, no code works for that request anymore. Take it back and ask again.
- With "and", each approver has a code of their own, and all of them are needed. The next level gets its codes when it is its turn.
- Codes need Slack or email in the settings. Without them, approving only works in pintu.
- You can turn it off per rule.

## One-time codes from your phone

- **At every use**: whoever connects enters a code from their authenticator app. A sign-in that someone stole is not
  enough. Recovery codes don't count here.
- **To approve**: the same for approvers, once per ten minutes.
- Admins confirm in the same way before they change rules, people, agents or settings.

## Without asking

Admins can give access without a request, for a time or without an end, and managers can do it for people in their workspace. That counts as
their yes. If the rule wants more than that, the others are asked, and it becomes a request like any other. Only admins can give more time than the rule
allows. Nobody can give access to themselves.
Access without an end is only a standing yes: every use still makes an account that disappears.

## Ending it early

Whoever has access can give it back. Admins can take it away, and managers in their workspace. Open connections end at once.

## Two looks

Asking, approving and giving access is what everyone does, so it has a page of its own: the **team view**, simple and the same for everybody.
Members only have this one.

Admins and auditors also have the **admin panel**, with the menu at the side. That is for setting pintu up and looking back: agents, resources,
rules, people, the audit log. You can't give access in there. **Give access** leads over to the team view, and says so. The two
have a switch at the bottom of the menu and at the top of the page, so it is always clear which one you are in.
