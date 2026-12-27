// pintu: projects. What belongs together, who works on it, and what new people get on their first day.
import { html, raw, $, $$, on, api, post, put, del, toast, confirmDialog, busy, ago, dateOnly, avatar, ic, field, opt } from './lib.js';
import { menu, dialog } from './ui.js';
import { live, changed } from './live.js';
import { finder } from './list.js';
import {
  user, isAdmin, seesAll, go, page, head, bigHead, secHead, empty, table, adminButton, moreButton, kindIcon, kindName, letterPic, iconPic, faces, logos, person, who, minutes, plural, people, remove,
} from './common.js';
import { pickList, byUser, byResource, byProvider } from './pick.js';
import { requestList } from './requests.js';
import { firstSteps } from './connect.js';
import { resourceCard, cardButtons } from './resources.js';
import { inviteDialog } from './team.js';

/** What someone gets right away: read, for 1 day. */
const starter = (x) => (x.minutes == null ? `${x.level}, for as long as they are in it` : `${x.level}, for ${minutes(x.minutes)}`);

// ------------------------------------------------------------------ all of them
const editProject = (p) => dialog({
  title: p ? 'Change the project' : 'New project', sub: 'What belongs together, and who works on it.', pic: p ? letterPic(p) : iconPic('folder', 'h1'), act: p ? 'Save' : 'Make the project',
  body: html`${field('Name', html`<input type="text" name="name" value="${p?.name || ''}" maxlength="60" placeholder="For example: Webshop" required autofocus>`)}
    ${field(opt('What is it about?'), html`<input type="text" name="note" value="${p?.note || ''}" maxlength="200" placeholder="For example: checkout, payments and orders">`)}
    ${p ? '' : html`<p class="hint">Next you choose what belongs to it and who works on it.</p>`}`,
  send: async (d) => {
    if (p) { await put(`/projects/${p.id}`, d); return 'Saved'; }
    const { id } = await post('/projects', d);
    return () => go(`/projects/${id}`);
  },
});
const projectCard = (p) => html`<article class="card"><header>${letterPic(p)}<div><h3><a class="cover" href="/projects/${p.id}">${p.name}</a></h3><p>${people(p.members.length)}, ${plural(p.resources.length, 'resource')}</p></div></header>
  <p class="txt">${p.note}</p><div class="tags">${p.resources.length ? logos(p.resources) : html`<span class="faint">Nothing in it yet</span>`}</div>
  <footer>${p.members.length ? faces(p.members) : html`<span>Nobody yet</span>`}<span class="spacer"></span>${p.waiting ? html`<span class="chip identified">${p.waiting} waiting</span>` : ''}</footer></article>`;
export async function viewProjects({ root }) {
  on(root, 'click', '[data-new]', () => editProject(null));
  const find = finder(root, {
    word: ['project', 'projects'], search: 'Search by name, person or resource', filters: [byUser((p) => p.members), byResource((p) => p.resources), byProvider((p) => p.resources)],
    text: (p) => `${p.name} ${p.note} ${p.members.map((m) => m.name).join(' ')} ${p.resources.map((r) => `${r.name} ${kindName(r)}`).join(' ')}`,
    none: empty('folder', 'No project yet', isAdmin() ? 'Put together what belongs together, and who works on it. New people then have what they need on their first day.' : 'Once someone adds you to a project, you see what is in it here.', adminButton('New project', 'data-new')),
  });
  return live(root, () => api('/projects'), (list) => page(html`${head('Projects', 'What belongs together, and who works on it.')}${find(list, (l) => html`<div class="cards">${l.map(projectCard)}</div>`)}`, [],
    list.length ? adminButton('New project', 'data-new') : ''));
}

// ------------------------------------------------------------------ changing one
const TIMES = [480, 1440, 4320, 10080, 20160, 43200, 129600];
const times = (now) => html`<option value="" ${raw(now == null ? 'selected' : '')}>While in the project</option>
  ${[...new Set([...TIMES, now ?? TIMES[0]])].sort((a, b) => a - b).map((m) => html`<option value="${m}" ${raw(m === now ? 'selected' : '')}>${minutes(m)}</option>`)}`;
const choose = (p, r) => {
  const c = p.resources.find((x) => x.id === r.id), others = r.projects.filter((x) => x.id !== p.id).map((x) => x.name);
  return html`<div class="thing" data-id="${r.id}" data-text="${`${r.name} ${kindName(r)} ${r.note}`.toLowerCase()}"><label><input type="checkbox" ${raw(c ? 'checked' : '')}>${kindIcon(r)}<span><b>${r.name}</b><small>${kindName(r)}${others.length ? `, also in ${others.join(', ')}` : ''}</small></span></label>
    <div class="pair" ${raw(c ? '' : 'hidden')}><select name="level" aria-label="Starter access to ${r.name}"><option value="">They ask for it</option>${r.levels.map((l) => html`<option value="${l.name}" ${raw(c?.level === l.name ? 'selected' : '')}>Starts with ${l.name}</option>`)}</select>
      <span data-time ${raw(c?.level ? '' : 'hidden')}><select name="time" aria-label="For how long">${times(c?.level ? c.minutes : null)}</select></span></div></div>`;
};
/** What is in it, and what new people get of it right away. */
async function editThings(p) {
  const all = (await api('/resources')).filter((r) => !r.gone);
  if (!all.length) return toast('There is nothing to add yet. Add an agent first.', 'err');
  const m = dialog({
    title: `What belongs to ${p.name}?`, sub: 'Only people in the project can see these and ask for them.', pic: letterPic(p), cls: 'wide', act: 'Save',
    foot: html`<small>New starter access counts for people you add from now on. What you take out ends right away.</small>`,
    body: html`<div class="picklist"><label class="searchbox">${ic('search')}<input type="search" data-filter placeholder="Search by name or provider" aria-label="Search" autocomplete="off"></label>
      <div class="things">${all.map((r) => choose(p, r))}<p class="none" hidden>Nothing fits</p></div></div>`,
    send: async () => {
      const chosen = $$('.thing', m.el).filter((t) => $('input', t).checked).map((t) => {
        const level = $('[name=level]', t).value, time = $('[name=time]', t).value;
        return { id: +t.dataset.id, level, minutes: level && time ? +time : null };
      });
      // What the agent stopped guarding isn't shown here, and stays as it was.
      const gone = p.resources.filter((r) => r.gone).map((r) => ({ id: r.id, level: r.level, minutes: r.minutes }));
      await put(`/projects/${p.id}/resources`, { resources: [...chosen, ...gone] });
      return 'Saved';
    },
  });
  on(m.el, 'change', '.thing input', (_, i) => { $('.pair', i.closest('.thing')).hidden = !i.checked; });
  on(m.el, 'change', '[name=level]', (_, s) => { $('[data-time]', s.closest('.pair')).hidden = !s.value; });
}
async function addPeople(p) {
  const others = (await api('/users')).filter((u) => !p.members.some((m) => m.id === u.id)), starts = p.resources.filter((r) => r.level && !r.gone);
  const list = others.map((u) => ({ id: u.id, label: u.name, note: u.email, icon: avatar(u.name, u.id, 'sm') }));
  const m = dialog({
    title: `Add people to ${p.name}`, pic: letterPic(p), act: 'Add',
    body: html`${list.length ? pickList('users', list, [], { search: 'Search by name or email' }) : html`<p class="muted">Everyone who is here is already in it.</p>`}
      ${starts.length ? html`<div class="gets"><b>They get right away</b><ul>${starts.map((r) => html`<li>${kindIcon(r)}<span>${r.name}</span><small>${starter(r)}</small></li>`)}</ul></div>` : html`<p class="hint">They see what is in the project, and ask for what they need. To give something right away, choose starter access under Resources.</p>`}
      <p class="hint">Not here yet? <button type="button" class="linkish" data-new-one>Invite someone new</button> and they start in this project.</p>`,
    send: async ({ users }) => {
      if (!users?.length) throw new Error('Choose at least one person');
      await post(`/projects/${p.id}/members`, { users });
      return users.length === 1 ? 'Added' : `${users.length} people added`;
    },
  });
  $('[data-new-one]', m.el).onclick = () => { m.close(); inviteDialog(p.id); };
}
function projectMenu(b, p, list) {
  // Without the project, nothing limits who sees these.
  const open = list.filter((r) => r.projects.length === 1 && !r.teams?.length).map((r) => r.name);
  const body = `Access that came with the project ends right away. Access that someone approved stays.${open.length ? ` After that, everyone can see and ask for ${open.join(', ')}, because nothing else limits who may.` : ''}`;
  menu(b, [{ label: 'Change name', icon: 'edit', act: () => editProject(p) }, { label: 'Choose resources', icon: 'database', act: () => editThings(p) }, '-',
    { label: 'Remove project', icon: 'trash', danger: true, act: async () => { if (await remove(`/projects/${p.id}`, { title: `Remove ${p.name}?`, body, confirm: 'Remove project' })) go('/projects'); } }]);
}
async function takeOut(p, m) {
  const also = html`<label class="switch"><input type="checkbox" checked><span class="track"></span><span class="sw-t"><b>Also end their other access to things in it</b><small>What they asked for and got, or what an admin gave them.</small></span></label>`;
  const yes = await confirmDialog({ title: `Take ${m.name} out of ${p.name}?`, body: 'Access that came with the project ends right away, and open connections close.', confirm: 'Take out', extra: also });
  if (!yes) return;
  await del(`/projects/${p.id}/members/${m.id}?all=${yes.on}`); toast(`${m.name} is out of the project`); changed();
}
function memberMenu(b, p, m) {
  const starts = p.resources.some((r) => r.level && !r.gone);
  const again = async () => { await post(`/projects/${p.id}/members`, { users: [m.id] }); toast('They have what new people get'); changed(); };
  menu(b, [{ label: 'See this person', icon: 'user', href: `/team/${m.id}` }, starts && m.id !== user().id ? { label: 'Give starter access again', icon: 'key', act: again } : null, '-',
    { label: 'Take out of the project', icon: 'x', danger: true, act: () => takeOut(p, m) }]);
}

// ------------------------------------------------------------------ the page of one
const step = (yes, what) => html`<span class="step ${yes ? 'yes' : ''}" title="${what}: ${yes ? 'done' : 'not yet'}">${yes ? ic('check') : ''}${what}</span>`;
const isReady = (m) => m.progress.two_factor && m.progress.computer && m.progress.used;
const memberRow = (m) => html`<tr><td>${who(m)}</td><td><span class="stepline">${step(m.progress.two_factor, 'App')}${step(m.progress.computer, 'Computer')}${step(m.progress.used, 'First use')}</span></td>
  <td>${m.access ? plural(m.access, 'right') : html`<span class="faint">None yet</span>`}</td><td>${ago(m.added_at)}</td><td class="actions">${isAdmin() ? moreButton(`data-m="${m.id}"`, m.name) : ''}</td></tr>`;
const inviteRow = (i) => html`<tr><td><span class="who-c"><span class="avatar sm none">${ic('mail')}</span><span><b>${i.email}</b><small>Invited as ${i.role}</small></span></span></td>
  <td colspan="3"><span class="faint">Starts here once they join, until ${dateOnly(i.expires_at)}</span></td><td class="actions">${isAdmin() ? html`<button type="button" class="btn sm" data-un="${i.id}">Take back</button>` : ''}</td></tr>`;
const slim = (title, text, end) => html`<div class="empty slim"><h3>${title}</h3><p>${text}</p>${end}</div>`;
const crew = (p) => {
  if (!p.members.length && !p.invites.length) return slim('Nobody in it yet', 'Add people who are here, or invite someone new.', adminButton('Add people', 'data-add', { icon: 'userPlus' }));
  if (!seesAll()) return html`<div class="crew">${p.members.map((m) => person(m, m.me ? 'You' : ''))}</div>`;
  return table(['Who', 'Getting started', 'Access here', 'Added', ''], html`${p.members.map(memberRow)}${p.invites.map(inviteRow)}`);
};

export async function viewProject({ root, params }) {
  const id = +params.id;
  const load = async () => {
    const [p, all, asks, steps] = await Promise.all([api(`/projects/${id}`), api('/resources'), api(`/requests/history?project=${id}&limit=7`), api('/progress')]);
    const list = p.resources.map((r) => ({ starter: r, ...all.find((x) => x.id === r.id) })).filter((r) => r.id);
    return { p, steps, list, asks: asks.list };
  };
  const things = finder(root, {
    word: ['resource', 'resources'], search: 'Search what is in it', text: (r) => `${r.name} ${kindName(r)} ${r.note}`, filters: [byProvider((r) => r)],
    none: slim('Nothing in it yet', isAdmin() ? 'Choose the servers, databases, files and logs that belong to this project.' : 'Whoever runs pintu still has to choose what belongs here.', adminButton('Choose resources', 'data-things')),
  });
  on(root, 'click', '[data-things]', (_, b) => busy(b, () => editThings(stop.data().p)));
  on(root, 'click', '[data-add]', (_, b) => busy(b, () => addPeople(stop.data().p)));
  on(root, 'click', '[data-un]', (_, b) => busy(b, async () => { await del(`/invites/${b.dataset.un}`); changed(); }));
  on(root, 'click', '[data-p]', (_, b) => projectMenu(b, stop.data().p, stop.data().list));
  on(root, 'click', '[data-m]', (_, b) => { const { p } = stop.data(); memberMenu(b, p, p.members.find((m) => m.id === +b.dataset.m)); });
  cardButtons(root, (x) => stop.data().list.find((r) => r.id === x));
  const card = (r) => resourceCard({ ...r, projects: [] }, r.starter.level ? html`<p class="starts">${ic('key')}New people start with ${starter(r.starter)}</p>` : '');
  const stop = await live(root, load, ({ p, list, asks, steps }) => {
    const mine = p.members.some((m) => m.me), ready = seesAll() && p.members.length ? `${p.members.filter(isReady).length} of ${p.members.length} are all set.` : '';
    return page(html`${bigHead(letterPic(p), p.name, p.note || `Since ${dateOnly(p.created_at)}`, faces(p.members, 6))}${mine ? firstSteps(steps, seesAll()) : ''}
      ${secHead('Resources', list.length ? 'Only people in the project can see these and ask for them.' : '', list.length ? adminButton('Choose resources', 'data-things', { icon: 'edit', cls: 'sm' }) : '')}
      ${things(list, (l) => html`<div class="cards">${l.map(card)}</div>`)}
      ${secHead('People', ready, adminButton('Add people', 'data-add', { icon: 'userPlus', cls: 'sm' }))}${crew(p)}
      ${secHead('Requests', '', asks.length > 6 ? html`<a class="btn sm" href="/requests/history?project=${id}">Show all</a>` : '')}${asks.length ? requestList(asks.slice(0, 6)) : html`<p class="muted pad">Nobody asked for anything here yet.</p>`}`, [p.name],
    isAdmin() ? html`${moreButton('data-p')}${adminButton('Add people', 'data-add', { icon: 'userPlus' })}` : '');
  }, { every: 30000 });
  return stop;
}
