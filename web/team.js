// pintu: people. Who can sign in, what they do here, and which teams they are in.
import { html, raw, $, on, api, post, put, del, confirmDialog, toast, busy, ago, dateOnly, avatar, ic, field, opt, cap, hue } from './lib.js';
import { menu, dialog, info } from './ui.js';
import { live, changed } from './live.js';
import { finder } from './list.js';
import {
  isAdmin, staying, note, page, head, bigHead, secHead, empty, table, tabs, adminButton, moreButton, copyLine, kindIcon, kindName, letterPic, iconPic, faces, who, thing, people, minutes, remove,
} from './common.js';
import { tokenCards, dropToken } from './mcp.js';
import { each, tiles, pickList, workspaceChoice, mailBox, mountMails, nameOf } from './pick.js';
import { inUse, accessNow, useRow, grantTable } from './access.js';
import { requestList } from './requests.js';
import { tz, activityFacts, usedChart, topResources } from './metrics.js';

const ROLES = [
  ['member', 'Member', 'Asks for access, and approves where a rule says so', iconPic('user', 'h0')],
  ['auditor', 'Auditor', 'Also sees everything, but changes nothing', iconPic('eye', 'h1')],
  ['admin', 'Admin', 'Sets up everything', iconPic('shield', 'h6')],
];
const roleTiles = (value) => tiles('role', 'What they do here', ROLES, value);

// ------------------------------------------------------------------ inviting
const sentRow = (x) => html`<div>${avatar(nameOf(x.email), x.email, 'sm')}<span><b>${x.email}</b><small class="${x.sent ? 'good' : 'warn'}">${x.sent ? 'Message sent' : 'Not sent'}</small></span><button type="button" class="btn sm" data-cp="${x.link}">${ic('copy')}Copy link</button></div>`;
const hereRow = (email) => html`<div><span class="avatar sm none">${ic('check')}</span><span><b>${email}</b><small>Is already here</small></span></div>`;
/** What happened with each address, and the links for those that no message could be sent to. */
function invited({ invited: list, here }) {
  const sent = list.filter((x) => x.sent).length;
  const how = sent === list.length ? 'Each got a message with a link.' : sent ? `${sent} got a message. Send the others their link yourself.` : 'No message could be sent. Send each of them their link yourself.';
  info({
    pic: iconPic('mail', 'h5'), title: list.length === 1 ? `${list[0].email} is invited` : `${people(list.length)} ${list.length === 1 ? 'is' : 'are'} invited`,
    sub: list.length ? `${how} It works once, for three days.` : 'Everyone in your list is already here.',
    body: html`<div class="sent">${list.map(sentRow)}${here.map(hereRow)}</div>`,
    foot: list.length > 1 ? html`<button type="button" class="btn" data-cp="${list.map((x) => `${x.email}  ${x.link}`).join('\n')}">${ic('copy')}Copy all links</button>` : '',
  });
}
/** What new people get in a workspace, or at least what they see there. */
const startsWith = (p) => {
  const now = p.resources.filter((r) => r.level && !r.gone), list = (now.length ? now : p.resources).slice(0, 6);
  const what = (r) => (now.length ? `${r.level}, ${r.minutes == null ? 'while in the workspace' : `for ${minutes(r.minutes)}`}` : kindName(r));
  return html`<div class="gets"><b>${now.length ? 'They get right away' : 'They see these, and ask for what they need'}</b><ul>${list.map((r) => html`<li>${kindIcon(r)}<span>${r.name}</span><small>${what(r)}</small></li>`)}</ul></div>`;
};
/** Invite people, as many as you like. `workspace` is the one they start in. */
export async function inviteDialog(workspace = 0) {
  const workspaces = await staying(api('/workspaces'));
  if (!workspaces) return;
  const m = dialog({
    title: 'Invite people', sub: 'Each gets a link of their own to choose a password.', pic: iconPic('userPlus', 'h0'), cls: 'asking', act: 'Invite', foot: html`<small data-n></small>`,
    body: html`${field('Email addresses', mailBox(), 'Press Enter after each one, or paste a whole list.')}
      <div class="field"><span class="lbl">What will they do here?</span>${roleTiles('member')}</div>
      ${workspaces.length ? field(opt('Starts in a workspace'), html`<select name="workspace"><option value="">No workspace yet</option>${workspaces.map((p) => workspaceChoice(p, p.id === workspace))}</select>`) : ''}<div data-gets></div>`,
    send: async (d) => {
      const emails = box.get();
      if (!emails.length) throw new Error('Enter at least one email address');
      const r = await post('/invites', { emails, role: d.role, workspace: d.workspace ? +d.workspace : null });
      return () => invited(r);
    },
  });
  const b = $('.btn.primary', m.el);
  const box = mountMails($('[data-emails]', m.el), (good, bad) => {
    b.textContent = good.length > 1 ? `Invite ${people(good.length)}` : 'Invite'; b.disabled = !!bad.length;
    $('[data-n]', m.el).textContent = bad.length ? `${bad[0]} is not an email address` : '';
  });
  const paint = () => {
    const p = workspaces.find((x) => x.id === +$('[name=workspace]', m.el)?.value);
    $('[data-gets]', m.el).innerHTML = String(p?.resources.length ? startsWith(p) : '');
  };
  paint();
  on(m.el, 'change', '[name=workspace]', paint);
}

// ------------------------------------------------------------------ people and teams
async function resetLink(u) {
  const body = 'They get a link to choose a new password and set up their authenticator app again. Until they use it, nothing changes. The other admins hear about it.';
  if (!await confirmDialog({ title: `Reset the sign-in of ${u.name}?`, body, confirm: 'Make a link', danger: false })) return;
  const r = await post(`/users/${u.id}/reset`);
  changed();
  if (r.sent) return info({ title: 'The link is on its way', body: html`<p class="muted">It went to ${r.email}, and only there. It works once, for three days.</p>` });
  info({ title: 'Pass this on', body: html`<p class="muted">No message could be sent. Give this only to ${u.name}: whoever has it can act as them. It works once, for three days.</p>${copyLine(r.link, { what: 'the link' })}` });
}
export const notConfirmed = html`<span class="chip identified" title="A manager invited them. An admin still has to confirm that they are a real person.">Not confirmed</span>`;
/** Someone that a manager invited could be that manager under another name, until an admin says that they aren't. */
export async function confirmPerson(u) {
  const by = u.brought_by || 'A manager';
  if (!await confirmDialog({ title: `Is ${u.name} a real person?`, body: `${by} invited ${u.email}. Confirm them if you know them. From then on, the yes of whoever invited them counts for them too, and they can become a manager.`, confirm: 'Yes, confirm', danger: false })) return;
  await post(`/users/${u.id}/confirm`); toast(`${u.name} is confirmed`); changed();
}
const personMenu = (b, u) => menu(b, [
  u.brought_by ? { label: 'Confirm this person', icon: 'check', act: () => confirmPerson(u) } : null,
  { label: 'Change role', icon: 'shield', act: () => dialog({ title: `What does ${u.name} do here?`, sub: u.email, pic: avatar(u.name, u.id), body: roleTiles(u.role), act: 'Save', send: async (d) => { await put(`/users/${u.id}`, d); return 'Saved'; } }) },
  { label: 'New password link', icon: 'key', act: () => resetLink(u) },
  { label: 'Remove', icon: 'trash', danger: true, act: () => remove(`/users/${u.id}`, { title: `Remove ${u.name}?`, body: 'All their access ends right away, and they are signed out everywhere.' }) },
]);
const editTeam = (t, everyone) => dialog({
  title: t ? 'Change the team' : 'New team', sub: 'Use a team in rules, or to show a resource only to some.', pic: t ? letterPic(t) : iconPic('users', 'h2'), act: t ? 'Save' : 'Make the team',
  body: html`${field('Name', html`<input type="text" name="name" value="${t?.name || ''}" maxlength="60" placeholder="For example: Backend" required ${raw(t ? '' : 'autofocus')}>`)}
    <div class="field"><span class="lbl">Who is in it</span>${pickList('members', everyone.map((u) => ({ id: u.id, label: u.name, note: u.email, icon: avatar(u.name, u.id, 'sm') })), t?.members || [], { search: 'Search by name or email' })}</div>`,
  send: async (d) => { await (t ? put(`/teams/${t.id}`, d) : post('/teams', d)); return 'Saved'; },
});

const openLink = (i) => html`<tr><td><span class="who-c"><span class="avatar sm none">${ic(i.reset ? 'key' : 'mail')}</span><span><b>${i.email}</b><small>${i.reset ? `Can choose a new password until ${dateOnly(i.expires_at)}` : `Invited, until ${dateOnly(i.expires_at)}`}${i.by ? `, by ${i.by}` : ''}${i.workspace ? `. Starts in ${i.workspace}` : ''}</small></span></span></td>
  <td>${i.reset ? '' : cap(i.role)}</td><td class="actions" colspan="5"><button type="button" class="btn sm" data-un="${i.id}">Take back</button></td></tr>`;
const personRow = (u) => html`<tr><td>${u.brought_by ? html`<span class="row">${who(u)}${notConfirmed}</span>` : who(u)}</td><td>${cap(u.role)}</td><td>${u.in.map((t) => html`<span class="tag h${hue(t.name)}">${t.name}</span> `)}</td><td>${u.two_factor ? 'Yes' : html`<span class="warn">Not yet</span>`}</td>
  <td>${u.grants || ''}</td><td>${ago(u.last_login_at)}</td><td class="actions">${isAdmin() ? moreButton(`data-um="${u.id}"`, u.name) : ''}</td></tr>`;
const teamCard = (t) => html`<article class="card"><header>${letterPic(t)}<div><h3>${t.name}</h3><p>${people(t.who.length)}</p></div>${isAdmin() ? moreButton(`data-tm="${t.id}"`, t.name) : ''}</header>
  <p class="txt">${t.who.map((u) => u.name).join(', ') || 'Nobody yet'}</p><footer>${t.who.length ? faces(t.who, 6) : html`<span></span>`}</footer></article>`;
const PERSON = {
  app: ['Has an authenticator app', (u) => u.two_factor], noapp: ['No authenticator app yet', (u) => !u.open && !u.two_factor],
  access: ['Has access now', (u) => u.grants > 0], open: ['Has an open link', (u) => u.open], real: ['Not confirmed', (u) => u.brought_by],
};

export async function viewTeam({ root }) {
  const tab = tabs(root, { people: '', teams: 'teams' });
  const load = async () => {
    const [everyone, teams, links] = await Promise.all([api('/users'), api('/teams'), isAdmin() ? api('/invites') : []]);
    return {
      everyone, teams: teams.map((t) => ({ ...t, who: everyone.filter((u) => t.members.includes(u.id)) })),
      rows: [...links.map((i) => ({ ...i, open: true, name: i.email, in: [] })), ...everyone.map((u) => ({ ...u, in: teams.filter((t) => t.members.includes(u.id)) }))],
    };
  };
  on(root, 'click', '[data-invite]', (_, b) => busy(b, () => inviteDialog()));
  on(root, 'click', '[data-team]', () => editTeam(null, stop.data().everyone));
  on(root, 'click', '[data-un]', (_, b) => busy(b, async () => { await del(`/invites/${b.dataset.un}`); changed(); }));
  on(root, 'click', '[data-um]', (_, b) => personMenu(b, stop.data().everyone.find((u) => u.id === +b.dataset.um)));
  on(root, 'click', '[data-tm]', (_, b) => {
    const { teams, everyone } = stop.data(), t = teams.find((x) => x.id === +b.dataset.tm);
    menu(b, [{ label: 'Change', icon: 'edit', act: () => editTeam(t, everyone) },
      { label: 'Remove', icon: 'trash', danger: true, act: () => remove(`/teams/${t.id}`, { title: `Remove the team ${t.name}?`, body: 'The people stay.' }) }]);
  });
  const find = finder(root, {
    word: ['person', 'people'], search: 'Search by name, email or team', text: (u) => `${u.name} ${u.email} ${u.role} ${u.in.map((t) => t.name).join(' ')}`,
    filters: [
      { name: 'role', label: 'Any role', options: (l) => each(l, (u) => u.role, (u) => cap(u.role)), test: (u, v) => u.role === v },
      { name: 'team', label: 'Any team', options: (l) => each(l, (u) => u.in.map((t) => t.id), (u) => u.in.map((t) => t.name), (u) => u.in.map((t) => ({ pic: letterPic(t) }))), test: (u, v) => u.in.some((t) => t.id === +v) },
      { name: 'state', label: 'Any state', options: (l) => Object.entries(PERSON).filter(([k, [, is]]) => !['open', 'real'].includes(k) || l.some(is)).map(([k, [label]]) => [k, label]), test: (u, v) => PERSON[v][1](u) },
    ],
  });
  const findTeam = finder(root, {
    key: 'team-', word: ['team', 'teams'], search: 'Search teams and who is in them', text: (t) => `${t.name} ${t.who.map((u) => u.name).join(' ')}`,
    none: empty('users', 'No team yet', 'Use teams in rules, and to show a resource only to some.', adminButton('New team', 'data-team')),
  });
  const stop = await live(root, load, (d) => {
    const teams = tab.at() === 'teams';
    return page(html`${head('Team', 'Who can sign in here, and which teams they are in.')}${tab.draw([['people', 'People', d.everyone.length], ['teams', 'Teams', d.teams.length]])}
      ${teams ? findTeam(d.teams, (l) => html`<div class="cards">${l.map(teamCard)}</div>`)
    : find(d.rows, (l) => table(['Who', 'Role', 'Teams', 'Authenticator app', 'Access', 'Last sign-in', ''], l.map((u) => (u.open ? openLink(u) : personRow(u)))))}`, [],
    !teams ? adminButton('Invite', 'data-invite') : d.teams.length ? adminButton('New team', 'data-team') : '');
  });
  return stop;
}

// ------------------------------------------------------------------ the page of one person
export async function viewPerson({ root, params }) {
  const id = +params.id;
  const load = async () => {
    const [activity, grants, uses, asks, teams, bots] = await Promise.all([
      api(`/activity?user=${id}&days=30&${tz()}`), api(`/grants?scope=all&user=${id}`), api(`/access?scope=all&user=${id}`), api(`/requests/history?user=${id}&limit=7`), api('/teams'), isAdmin() ? api(`/tokens?user=${id}`) : { tokens: [] },
    ]);
    return { activity, grants: grants.filter((g) => g.status === 'active'), now: uses.filter(inUse), old: uses.filter((a) => !inUse(a)), asks: asks.list, teams: teams.filter((t) => t.members.includes(id)), tokens: bots.tokens };
  };
  on(root, 'click', '[data-drop]', (_, b) => dropToken(b));
  on(root, 'click', '[data-real]', (_, b) => busy(b, () => confirmPerson(stop.data().activity.user)));
  const stop = await live(root, load, ({ activity, grants, now, old, asks, teams, tokens }) => {
    const u = activity.user;
    const chips = html`<span class="chip">${u.removed ? 'Has left' : cap(u.role)}</span>${teams.map((t) => html`<span class="tag h${hue(t.name)}">${t.name}</span>`)}${u.two_factor || u.removed ? '' : html`<span class="chip identified">No authenticator app</span>`}`;
    return page(html`${bigHead(avatar(u.name, u.id, 'lg'), u.name, u.email, chips)}
      ${u.brought_by ? note('alert', html`<b>${u.brought_by} invited ${u.name}.</b> Until an admin confirms that this is a real person, ${u.brought_by} can't approve anything for them.${isAdmin() ? html` <button type="button" class="btn sm" data-real>Confirm</button>` : ''}`, 'lead') : ''}${activityFacts(activity, false)}
      <div class="cols even"><section>${secHead('Times used', 'Last 30 days.')}${usedChart(activity)}</section>
        <section>${secHead('Uses the most')}${topResources(activity.resources.slice(0, 5))}<p class="hint since">Here since ${dateOnly(u.created_at)}. Last sign-in ${u.last_login_at ? ago(u.last_login_at) : 'never'}.</p></section></div>
      ${now.length ? html`${secHead('In use now')}${accessNow(now)}` : ''}
      ${secHead('Has access to')}${grants.length ? grantTable(grants, 'What', (g) => thing(g.resource)) : html`<p class="muted pad">Nothing right now.</p>`}
      ${secHead('Asked for', '', asks.length ? html`<a class="btn sm" href="/requests/history?user=${id}">Show all</a>` : '')}${asks.length ? requestList(asks.slice(0, 6)) : html`<p class="muted pad">Nothing yet.</p>`}
      ${tokens.length ? html`${secHead('MCP tokens', 'AI assistants with one of these work in the name of this person.')}${tokenCards(tokens)}` : ''}
      ${old.length ? html`${secHead('Used before')}<div class="ilist">${old.slice(0, 8).map(useRow((a) => a.resource.name))}</div>` : ''}`, [u.name]);
  }, { every: 30000 });
  return stop;
}
