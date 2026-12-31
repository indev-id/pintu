// pintu: workspaces. What belongs together, who works on it, and what new people get on their first day.
import { html, raw, $, $$, on, api, post, put, del, toast, confirmDialog, busy, ago, dateOnly, avatar, ic, field, opt } from './lib.js';
import { menu, dialog, info } from './ui.js';
import { live, changed } from './live.js';
import { finder } from './list.js';
import {
  S, user, isAdmin, seesAll, mayGive, staying, space, showSpace, go, page, head, bigHead, secHead, empty, table, adminButton, moreButton, kindIcon, kindName, letterPic, iconPic, faces, logos, person, who, minutes, plural, people, remove, STAGES, stageTag,
} from './common.js';
import { pickList, pills, mailBox, mountMails, nameOf, each, byUser, byResource, byProvider } from './pick.js';
import { requestList } from './requests.js';
import { firstSteps } from './connect.js';
import { resourceCard, cardButtons } from './resources.js';
import { inviteDialog, confirmPerson, notConfirmed } from './team.js';
import { giveAccess } from './access.js';

/** What someone gets right away: read, for 1 day. */
const starter = (x) => (x.minutes == null ? `${x.level}, for as long as they are in it` : `${x.level}, for ${minutes(x.minutes)}`);

// ------------------------------------------------------------------ switching between them, in the team view
const ALL = html`<span class="pic gray">${ic('folder')}</span>`;
/** So many next to each other. The rest is in the menu at the end. */
const SHOWN = 3;
/** On the start page, above everything that it changes. Nobody sees it before there is a workspace to switch to. */
export function spaceBar() {
  const all = S.me.spaces || [], now = space(), first = all.slice(0, SHOWN);
  if (!all.length) return '';
  // The one that is chosen is always in sight.
  if (now && !first.includes(now)) first[SHOWN - 1] = now;
  const one = (id, name, pic, on, end = '') => html`<button type="button" class="${on ? 'on' : ''}" data-space="${id}" aria-pressed="${on}">${pic}<b>${name}</b>${end}</button>`;
  const rest = all.length - first.length;
  return html`<div class="spaces-b" role="group" aria-label="Workspace">${one(0, 'All workspaces', ALL, !now)}${first.map((w) => one(w.id, w.name, letterPic(w), w === now, stageTag(w)))}
    <button type="button" class="more" id="space" aria-haspopup="menu" aria-expanded="false" aria-label="All workspaces, as a list">${rest ? `${rest} more` : ''}${ic(rest ? 'updown' : 'more')}</button></div>`;
}
export function spaceMenu(b) {
  const now = space()?.id ?? 0;
  menu(b, [{ label: 'All workspaces', pic: ALL, on: !now, act: () => showSpace(0) }, '-',
    ...S.me.spaces.map((w) => ({ label: w.name, pic: letterPic(w), end: stageTag(w), on: w.id === now, act: () => showSpace(w.id) })), '-',
    { label: 'Who and what is in them', icon: 'list', act: () => go('/workspaces') },
  ], { cls: 'spaces' });
}

// ------------------------------------------------------------------ all of them
const STAGE_PILLS = [['', 'Nothing special'], ...Object.entries(STAGES).map(([k, [name]]) => [k, name])];
const editWorkspace = (p) => dialog({
  title: p ? 'Change the workspace' : 'New workspace', sub: 'What belongs together, and who works on it.', pic: p ? letterPic(p) : iconPic('folder', 'h1'), act: p ? 'Save' : 'Make the workspace',
  body: html`${field('Name', html`<input type="text" name="name" value="${p?.name || ''}" maxlength="60" placeholder="For example: Webshop" required autofocus>`)}
    ${field(opt('What is it about?'), html`<input type="text" name="note" value="${p?.note || ''}" maxlength="200" placeholder="For example: checkout, payments and orders">`)}
    <div class="field"><span class="lbl">What is it for?</span>${pills('stage', 'What it is for', STAGE_PILLS, p?.stage || '')}<span class="hint">People see this wherever the workspace shows up. Production stands out.</span></div>
    ${p ? '' : html`<p class="hint">Next you choose what belongs to it and who works on it.</p>`}`,
  send: async (d) => {
    if (p) { await put(`/workspaces/${p.id}`, d); return 'Saved'; }
    const { id } = await post('/workspaces', d);
    return () => go(`/workspaces/${id}`);
  },
});
const workspaceCard = (p) => html`<article class="card"><header>${letterPic(p)}<div><h3><a class="cover" href="/workspaces/${p.id}">${p.name}</a></h3><p>${people(p.members.length)}, ${plural(p.resources.length, 'resource')}</p></div>${stageTag(p)}</header>
  <p class="txt">${p.note}</p><div class="tags">${p.resources.length ? logos(p.resources) : html`<span class="faint">Nothing in it yet</span>`}</div>
  <footer>${p.members.length ? faces(p.members) : html`<span>Nobody yet</span>`}<span class="spacer"></span>${p.waiting ? html`<span class="chip identified">${p.waiting} waiting</span>` : ''}</footer></article>`;
const byStage = { name: 'stage', label: 'Any purpose', options: (l) => each(l, (p) => p.stage, (p) => STAGES[p.stage]?.[0]), test: (p, v) => p.stage === v };
export async function viewWorkspaces({ root }) {
  on(root, 'click', '[data-new]', () => editWorkspace(null));
  const find = finder(root, {
    word: ['workspace', 'workspaces'], search: 'Search by name, person or resource', filters: [byStage, byUser((p) => p.members), byResource((p) => p.resources), byProvider((p) => p.resources)],
    text: (p) => `${p.name} ${STAGES[p.stage]?.[0] || ''} ${p.note} ${p.members.map((m) => m.name).join(' ')} ${p.resources.map((r) => `${r.name} ${kindName(r)}`).join(' ')}`,
    none: empty('folder', 'No workspace yet', isAdmin() ? 'Put together what belongs together, and who works on it. New people then have what they need on their first day.' : 'Once someone adds you to a workspace, you see what is in it here.', adminButton('New workspace', 'data-new')),
  });
  return live(root, () => api('/workspaces'), (list) => page(html`${head('Workspaces', 'What belongs together, and who works on it.')}${find(list, (l) => html`<div class="cards">${l.map(workspaceCard)}</div>`)}`, [],
    list.length ? adminButton('New workspace', 'data-new') : ''));
}

// ------------------------------------------------------------------ changing one
const TIMES = [480, 1440, 4320, 10080, 20160, 43200, 129600];
const times = (now) => html`<option value="" ${raw(now == null ? 'selected' : '')}>While in the workspace</option>
  ${[...new Set([...TIMES, now ?? TIMES[0]])].sort((a, b) => a - b).map((m) => html`<option value="${m}" ${raw(m === now ? 'selected' : '')}>${minutes(m)}</option>`)}`;
const choose = (p, r) => {
  const c = p.resources.find((x) => x.id === r.id), others = r.workspaces.filter((x) => x.id !== p.id).map((x) => x.name);
  return html`<div class="thing" data-id="${r.id}" data-text="${`${r.name} ${kindName(r)} ${r.note}`.toLowerCase()}"><label><input type="checkbox" ${raw(c ? 'checked' : '')}>${kindIcon(r)}<span><b>${r.name}</b><small>${kindName(r)}${others.length ? `, also in ${others.join(', ')}` : ''}</small></span></label>
    <div class="pair" ${raw(c ? '' : 'hidden')}><select name="level" aria-label="Starter access to ${r.name}"><option value="">They ask for it</option>${c?.level && !r.levels.some((l) => l.name === c.level) ? html`<option value="${c.level}" selected>Starts with ${c.level}, not offered anymore</option>` : ''}${r.levels.map((l) => html`<option value="${l.name}" ${raw(c?.level === l.name ? 'selected' : '')}>Starts with ${l.name}</option>`)}</select>
      <span data-time ${raw(c?.level ? '' : 'hidden')}><select name="time" aria-label="For how long">${times(c?.level ? c.minutes : null)}</select></span></div></div>`;
};
/** What is in it, and what new people get of it right away. */
async function editThings(p) {
  const got = await staying(api('/resources'));
  if (!got) return;
  const all = got.filter((r) => !r.gone), plain = (r) => ({ id: r.id, level: r.level, minutes: r.minutes });
  if (!all.length) return toast('There is nothing to add yet. Add an agent first.', 'err');
  const m = dialog({
    title: `What belongs to ${p.name}?`, sub: 'Only people in the workspace can see these and ask for them.', pic: letterPic(p), cls: 'wide', act: 'Save',
    foot: html`<small>New starter access counts for people you add from now on. What you take out ends right away.</small>`,
    body: html`<div class="picklist"><label class="searchbox">${ic('search')}<input type="search" data-filter placeholder="Search by name or provider" aria-label="Search" autocomplete="off"></label>
      <div class="things">${all.map((r) => choose(p, r))}<p class="none" hidden>Nothing fits</p></div></div>`,
    send: async () => {
      const chosen = $$('.thing', m.el).filter((t) => $('input', t).checked).map((t) => {
        const level = $('[name=level]', t).value, time = $('[name=time]', t).value;
        return { id: +t.dataset.id, level, minutes: level && time ? +time : null };
      });
      // What the agent stopped guarding isn't shown here, and stays as it was.
      const gone = p.resources.filter((r) => r.gone).map(plain);
      await put(`/workspaces/${p.id}/resources`, { resources: [...chosen, ...gone], was: p.resources.map(plain) });
      return 'Saved';
    },
  });
  on(m.el, 'change', '.thing input', (_, i) => { $('.pair', i.closest('.thing')).hidden = !i.checked; });
  on(m.el, 'change', '[name=level]', (_, s) => { $('[data-time]', s.closest('.pair')).hidden = !s.value; });
}
async function addPeople(p) {
  const got = await staying(api('/users'));
  if (!got) return;
  const others = got.filter((u) => !p.members.some((m) => m.id === u.id)), starts = p.resources.filter((r) => r.level && !r.gone);
  const list = others.map((u) => ({ id: u.id, label: u.name, note: u.email, icon: avatar(u.name, u.id, 'sm') }));
  const m = dialog({
    title: `Add people to ${p.name}`, pic: letterPic(p), act: 'Add',
    body: html`${list.length ? pickList('users', list, [], { search: 'Search by name or email' }) : html`<p class="muted">Everyone who is here is already in it.</p>`}
      ${starts.length ? html`<div class="gets"><b>They get right away</b><ul>${starts.map((r) => html`<li>${kindIcon(r)}<span>${r.name}</span><small>${starter(r)}</small></li>`)}</ul></div>` : html`<p class="hint">They see what is in the workspace, and ask for what they need. To give something right away, choose starter access under Resources.</p>`}
      <p class="hint">Not here yet? <button type="button" class="linkish" data-new-one>Invite someone new</button> and they start in this workspace.</p>`,
    send: async ({ users }) => {
      if (!users?.length) throw new Error('Choose at least one person');
      await post(`/workspaces/${p.id}/members`, { users });
      return users.length === 1 ? 'Added' : `${users.length} people added`;
    },
  });
  $('[data-new-one]', m.el).onclick = () => { m.close(); inviteDialog(p.id); };
}
function workspaceMenu(b, p, list) {
  // Without the workspace, nothing limits who sees these.
  const open = list.filter((r) => r.workspaces.length === 1 && !r.teams?.length).map((r) => r.name);
  const body = `Access that came with the workspace ends right away. Access that someone approved stays.${open.length ? ` After that, everyone can see and ask for ${open.join(', ')}, because nothing else limits who may.` : ''}`;
  menu(b, [{ label: 'Change name or purpose', icon: 'edit', act: () => editWorkspace(p) }, { label: 'Choose resources', icon: 'database', act: () => editThings(p) }, '-',
    { label: 'Remove workspace', icon: 'trash', danger: true, act: async () => { if (await remove(`/workspaces/${p.id}`, { title: `Remove ${p.name}?`, body, confirm: 'Remove workspace' })) go('/workspaces'); } }]);
}
async function takeOut(p, m) {
  const also = html`<label class="switch"><input type="checkbox" checked><span class="track"></span><span class="sw-t"><b>Also end their other access to things in it</b><small>What they asked for and got, or what an admin gave them.</small></span></label>`;
  const yes = await confirmDialog({ title: m.me ? `Leave ${p.name}?` : `Take ${m.name} out of ${p.name}?`, body: 'Access that came with the workspace ends right away, and open connections close.', confirm: m.me ? 'Leave' : 'Take out', extra: also });
  if (!yes) return;
  await del(`/workspaces/${p.id}/members/${m.id}?all=${yes.on}`); toast(m.me ? 'You left the workspace' : `${m.name} is out of the workspace`);
  if (m.me && !seesAll()) go('/'); else changed();
}
async function setManager(p, m, manager) {
  const what = manager ? { title: `Make ${m.name} a manager of ${p.name}?`, body: 'Managers bring people in and take them out, give access here as far as the rules allow, and see what everyone here has. They decide about requests where a rule says so.', confirm: 'Make a manager', danger: false }
    : { title: m.me ? `Stop managing ${p.name}?` : `Should ${m.name} no longer manage ${p.name}?`, body: m.me ? 'You stay in the workspace. Another manager or an admin can make you a manager again.' : 'They stay in the workspace, with the access that they have.', confirm: m.me ? 'Stop managing' : 'Not a manager anymore' };
  if (!await confirmDialog(what)) return;
  await put(`/workspaces/${p.id}/members/${m.id}`, { manager }); toast('Saved'); changed();
}
function memberMenu(b, p, m) {
  const starts = p.resources.some((r) => r.level && !r.gone);
  const again = async () => { await post(`/workspaces/${p.id}/members`, { users: [m.id] }); toast('They have what new people get'); changed(); };
  menu(b, [seesAll() ? { label: 'See this person', icon: 'user', href: `/team/${m.id}` } : null,
    !m.me && mayGive() ? { label: 'Give access', icon: 'key', act: () => giveAccess(null, m.id) } : null,
    m.unconfirmed && user().role === 'admin' ? { label: 'Confirm this person', icon: 'check', act: () => confirmPerson(m) } : null,
    isAdmin() && starts && !m.me ? { label: 'Give starter access again', icon: 'key', act: again } : null,
    m.manager ? { label: m.me ? 'Stop managing' : 'Not a manager anymore', icon: 'shield', act: () => setManager(p, m, false) } : m.unconfirmed && user().role !== 'admin' ? null : { label: 'Make a manager', icon: 'shield', act: () => setManager(p, m, true) }, '-',
    { label: m.me ? 'Leave the workspace' : 'Take out of the workspace', icon: 'x', danger: true, act: () => takeOut(p, m) }]);
}

// ------------------------------------------------------------------ bringing people in
const come = (pic, title, text, cls = '') => html`<div>${pic}<span><b>${title}</b><small class="${cls}">${text}</small></span></div>`;
function came(p, r) {
  const n = r.added.length + r.invited.length;
  info({
    pic: letterPic(p), title: n ? `${people(n)} for ${p.name}` : 'Nobody was added', cls: 'wide',
    body: html`<div class="sent">${r.added.map((x) => come(avatar(x.name, x.id, 'sm'), x.name, 'Is in the workspace now', 'good'))}
      ${r.invited.map((x) => come(avatar(nameOf(x.email), x.email, 'sm'), x.email, x.sent ? 'Invited. They start here once they join' : html`Invited, but no message could be sent. Send them this link yourself: <button type="button" class="linkish" data-cp="${x.link}">copy it</button>`, x.sent ? 'good' : 'warn'))}
      ${r.refused.map((x) => come(html`<span class="avatar sm none">${ic('x')}</span>`, x.email, `This address ${x.why}`, 'warn'))}</div>`,
  });
}
const whoComes = () => {
  if (user().role === 'admin') return S.me.mail ? 'Whoever is not in pintu yet gets an invitation.' : 'Whoever is not in pintu yet gets a link, which you pass on. This pintu can\'t send email.';
  if (!S.me.managers_invite) return 'They have to be in pintu already.';
  return S.me.mail ? 'Whoever is not in pintu yet gets an invitation.' : 'They have to be in pintu already, because this pintu can\'t send email.';
};
/** By address, so a manager doesn't need a list of everyone who is here. */
function bringIn(p) {
  const starts = p.resources.filter((r) => r.level && !r.gone);
  const m = dialog({
    title: `Bring people into ${p.name}`, sub: whoComes(), pic: letterPic(p), cls: 'asking', act: 'Bring them in', foot: html`<small data-n></small>`,
    body: html`${field('Email addresses', mailBox(), 'Press Enter after each one, or paste a whole list.')}
      ${starts.length ? html`<div class="gets"><b>They get right away</b><ul>${starts.map((r) => html`<li>${kindIcon(r)}<span>${r.name}</span><small>${starter(r)}</small></li>`)}</ul></div>` : html`<p class="hint">They see what is in the workspace, and ask for what they need.</p>`}`,
    send: async () => {
      const emails = box.get();
      if (!emails.length) throw new Error('Enter at least one email address');
      const r = await post(`/workspaces/${p.id}/people`, { emails });
      return () => came(p, r);
    },
  });
  const b = $('.btn.primary', m.el), box = mountMails($('[data-emails]', m.el), (good, bad) => {
    b.disabled = !!bad.length; $('[data-n]', m.el).textContent = bad.length ? `${bad[0]} is not an email address` : '';
  });
}

// ------------------------------------------------------------------ the page of one
const step = (yes, what) => html`<span class="step ${yes ? 'yes' : ''}" title="${what}: ${yes ? 'done' : 'not yet'}">${yes ? ic('check') : ''}${what}</span>`;
const isReady = (m) => m.progress.two_factor && m.progress.computer && m.progress.used;
const manages = html`<span class="tag h7">Manager</span>`;
const memberRow = (p) => (m) => html`<tr><td><span class="row">${who(m, m.me ? `${m.email} (you)` : m.email)}${m.manager ? manages : ''}${m.unconfirmed ? notConfirmed : ''}</span></td><td><span class="stepline">${step(m.progress.two_factor, 'App')}${step(m.progress.computer, 'Computer')}${step(m.progress.used, 'First use')}</span></td>
  <td>${m.access ? plural(m.access, 'right') : html`<span class="faint">None yet</span>`}</td><td>${ago(m.added_at)}</td><td class="actions">${p.manage ? moreButton(`data-m="${m.id}"`, m.name) : ''}</td></tr>`;
const inviteRow = (p) => (i) => html`<tr><td><span class="who-c"><span class="avatar sm none">${ic('mail')}</span><span><b>${i.email}</b><small>Invited as ${i.role}</small></span></span></td>
  <td colspan="3"><span class="faint">Starts here once they join, until ${dateOnly(i.expires_at)}</span></td><td class="actions">${isAdmin() || (p.manage && i.role === 'member') ? html`<button type="button" class="btn sm" data-un="${i.id}">Take back</button>` : ''}</td></tr>`;
const slim = (title, text, end) => html`<div class="empty slim"><h3>${title}</h3><p>${text}</p>${end}</div>`;
const addButton = (p, cls = 'primary') => (p.manage ? html`<button type="button" class="btn ${cls}" data-add>${ic('userPlus')}Add people</button>` : '');
const crew = (p) => {
  if (!p.members.length && !p.invites.length) return slim('Nobody in it yet', 'Add people who are here, or invite someone new.', addButton(p));
  if (!p.manage && !seesAll()) return html`<div class="crew">${p.members.map((m) => html`<div>${person(m, m.me ? 'You' : m.manager ? 'Manager' : '')}</div>`)}</div>`;
  return table(['Who', 'Getting started', 'Access here', 'Added', ''], html`${p.members.map(memberRow(p))}${p.invites.map(inviteRow(p))}`);
};
/** Who looks after it, in one line. */
const runBy = (p) => {
  const list = p.members.filter((m) => m.manager), names = list.map((m) => (m.me ? 'you' : m.name));
  if (list.length) return `Managed by ${names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names.at(-1)}` : names[0]}.`;
  return p.manage ? 'Nobody manages it yet, so only admins can bring people in.' : 'Admins look after it.';
};

export async function viewWorkspace({ root, params }) {
  const id = +params.id;
  const load = async () => {
    const [p, all, asks, steps] = await Promise.all([api(`/workspaces/${id}`), api('/resources'), api(`/requests/history?workspace=${id}&limit=7`), api('/progress')]);
    const list = p.resources.map((r) => ({ starter: r, ...all.find((x) => x.id === r.id) })).filter((r) => r.id);
    return { p, steps, list, asks: asks.list };
  };
  const things = finder(root, {
    word: ['resource', 'resources'], search: 'Search what is in it', text: (r) => `${r.name} ${kindName(r)} ${r.note}`, filters: [byProvider((r) => r)],
    none: slim('Nothing in it yet', isAdmin() ? 'Choose the servers, databases, files and logs that belong to this workspace.' : 'Whoever runs pintu still has to choose what belongs here.', adminButton('Choose resources', 'data-things')),
  });
  on(root, 'click', '[data-things]', (_, b) => busy(b, () => editThings(stop.data().p)));
  on(root, 'click', '[data-add]', (_, b) => busy(b, () => (isAdmin() ? addPeople : bringIn)(stop.data().p)));
  on(root, 'click', '[data-un]', (_, b) => busy(b, async () => { await del(`/workspaces/${id}/invites/${b.dataset.un}`); changed(); }));
  on(root, 'click', '[data-p]', (_, b) => workspaceMenu(b, stop.data().p, stop.data().list));
  on(root, 'click', '[data-m]', (_, b) => { const { p } = stop.data(); memberMenu(b, p, p.members.find((m) => m.id === +b.dataset.m)); });
  on(root, 'click', '[data-switch]', () => showSpace(id));
  cardButtons(root, (x) => stop.data().list.find((r) => r.id === x));
  const card = (r) => resourceCard({ ...r, workspaces: [] }, html`<p class="line">${ic('key')}<span>${r.starter.level ? `New people get ${starter(r.starter)}` : 'New people have to ask'}</span></p>`);
  const stop = await live(root, load, ({ p, list, asks, steps }) => {
    const mine = p.members.some((m) => m.me), ready = p.manage && p.members.length ? `${p.members.filter(isReady).length} of ${p.members.length} are all set.` : '';
    const crowd = html`${secHead('People', ready, p.manage && !seesAll() ? '' : addButton(p, 'sm'))}${crew(p)}`, first = p.manage && !seesAll();
    return page(html`${bigHead(letterPic(p), p.name, html`${p.note ? `${p.note.replace(/\.$/, '')}. ` : ''}${runBy(p)}`, html`${stageTag(p)}${faces(p.members, 6)}`)}${mine && !seesAll() ? firstSteps(steps) : ''}${first ? crowd : ''}
      ${secHead('Resources', list.length ? 'Only people in the workspace can see these and ask for them.' : '', list.length ? adminButton('Choose resources', 'data-things', { icon: 'edit', cls: 'sm' }) : '')}
      ${things(list, (l) => html`<div class="cards">${l.map(card)}</div>`)}
      ${first ? '' : crowd}
      ${secHead('Requests', '', asks.length > 6 ? html`<a class="btn sm" href="/requests/history?workspace=${id}">Show all</a>` : '')}${asks.length ? requestList(asks.slice(0, 6)) : html`<p class="muted pad">Nobody asked for anything here yet.</p>`}`, [p.name],
    html`${isAdmin() ? moreButton('data-p') : ''}${!seesAll() && space()?.id !== id ? html`<button type="button" class="btn" data-switch>${ic('swap')}Switch to it</button>` : ''}${addButton(p)}`);
  }, { every: 30000 });
  return stop;
}
