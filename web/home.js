// pintu: the start page. The team view shows what someone has and can ask for, the admin panel how it goes.
import { html, on, api, ago, ic, busy } from './lib.js';
import { slides } from './ui.js';
import { live } from './live.js';
import { finder } from './list.js';
import { user, isAdmin, mayGive, space, showSpace, inSpace, firstName, page, head, secHead, empty, kindIcon, kindName, levelTag, left, people, tabs } from './common.js';
import { byProvider, byResource } from './pick.js';
import { requestList, askFor } from './requests.js';
import { firstSteps } from './connect.js';
import { giveAccess } from './access.js';
import { resourceCards, cardButtons } from './resources.js';
import { spaceBar, spaceMenu } from './workspaces.js';
import { tz, facts, fact, endings, askedFact, waitFact, notices, askedChart, topResources } from './metrics.js';

// ------------------------------------------------------------------ the admin panel
const teamView = (label, cls = 'btn') => html`<button type="button" class="${cls}" data-look="team" data-to="/#requests">${label}</button>`;
const numbers = (todo, m) => facts([
  fact('Open requests', m.now.pending, todo.length ? `${todo.length} of them for you` : 'None for you', '/requests?status=pending'),
  fact('In use now', m.now.in_use, m.now.in_use ? `By ${people(m.now.people)}` : 'No account anywhere', '/access'),
  fact('Access given', m.now.grants, endings(m), '/access#has'), askedFact(m), waitFact(m),
]);
const needsLook = (list) => (list.length ? html`${secHead('Needs a look', '', list.length > 3 ? html`<a class="btn sm" href="/metrics">Show all ${list.length}</a>` : '')}${notices(list.slice(0, 3))}` : '');
/** Whoever sets things up decides somewhere else, so nobody gets access by a slip in here. */
const forYou = (n) => (n ? html`<div class="note lead look">${ic('inbox')}<span><b>${n === 1 ? 'One request waits' : `${n} requests wait`} for your yes or no.</b> You decide in the team view.</span>${teamView('Decide', 'btn sm primary')}</div>` : '');
export async function viewHome({ root }) {
  const load = async () => {
    const [todo, resources, metrics] = await Promise.all([api('/requests?scope=todo'), api('/resources'), api(`/metrics?days=14&${tz()}`)]);
    return { todo, resources, metrics };
  };
  return live(root, load, ({ todo, resources, metrics: m }) => {
    if (!resources.length) return page(html`${head(`Hello, ${firstName(user())}`, 'This is the admin panel, where you set up pintu and look after it.')}${isAdmin() ? empty('server', 'Start with an agent', 'It sits next to your servers and databases, and tells pintu what people can ask for.', html`<a class="btn primary" href="/agents/new">Add an agent</a>`) : empty('server', 'Nothing here yet', 'An admin still has to add an agent.')}`);
    return page(html`${head(`Hello, ${firstName(user())}`, html`How pintu is doing. To ask for something, give access or connect, ${teamView('go to the team view', 'linkish')}.`)}
      ${forYou(todo.length)}${numbers(todo, m)}${needsLook(m.attention)}
      <div class="cols even"><section>${secHead('Requests', 'Last 14 days.', html`<a class="btn sm" href="/metrics">Metrics</a>`)}${askedChart(m)}</section><section>${secHead('Most used')}${topResources(m.resources.slice(0, 5))}</section></div>`);
  }, { every: 30000 });
}

// ------------------------------------------------------------------ the team view
/** What they opened last. What is still open comes first, and one click opens the rest again. */
const quick = (r, level, line, button) => html`<article class="card quick"><header>${kindIcon(r)}<div><h3>${r.name}</h3><p>${kindName(r)}</p></div>${levelTag(level)}</header>${line}<footer class="acts">${button}</footer></article>`;
const using = (a) => quick(a.resource, a.level, html`<p class="line good">${ic('plug')}<span>In use now</span><small>${left(a.expires_at)}</small></p>`, html`<button type="button" class="btn" data-end="${a.id}">End</button>`);
const can = (r, level) => r.grants.some((g) => g.level === level);
const used = (r, { level, started_at }, open) => quick(r, level, html`<p class="line">${ic('clock')}<span>${ago(started_at)}</span></p>`,
  can(r, level) ? html`<button type="button" class="btn primary" data-use="${r.id}" data-level="${level}">${ic('plug')}Connect</button>` : open ? html`<a class="btn" href="/requests/${open.id}">Open request</a>` : html`<button type="button" class="btn" data-again="${r.id}" data-level="${level}">Request again</button>`);
const RECENT = 20;
function recentUse({ now, recent, resources, waiting }) {
  // An account that is being removed is over for this person. If that takes long, it is the admins who hear about it.
  const active = now.filter((a) => a.status !== 'ending'), same = (a) => (b) => a.resource.id === b.resource.id && a.level === b.level;
  const before = recent.filter((a) => !active.some(same(a))).map((a) => [resources.find((r) => r.id === a.resource.id), a]).filter(([r, a]) => r && (can(r, a.level) || (r.ask && r.levels.some((l) => l.name === a.level))));
  return slides('recent', 'Recent use', [...active.map(using), ...before.map(([r, a]) => used(r, a, waiting.find((q) => q.resource.id === r.id && q.level === a.level)))].slice(0, Math.max(RECENT, active.length)));
}

const group = (title, list, sub = '') => (list.length ? html`<div class="dgrp"><h2>${title}</h2>${sub ? html`<span>${sub}</span>` : ''}<small>${list.length}</small></div>${requestList(list)}` : '');
/** What needs their yes, what they wait for, and what is over. */
const asked = (todo) => (list) => {
  const mine = list.filter((q) => !todo.includes(q)), open = mine.filter((q) => q.status === 'pending');
  return html`${group('Waiting for you', list.filter((q) => todo.includes(q)), 'Someone needs your yes or no.')}${group('Waiting for an answer', open, 'Got a code from someone? Open the request and enter it.')}
    ${group('Earlier', mine.filter((q) => q.status !== 'pending'))}<div class="more-row"><span></span><a class="btn" href="/requests/history">Search all earlier requests</a><span></span></div>`;
};

/** Who is here, in which workspace, and what they can do for others. */
function hello() {
  const w = space();
  return html`<header class="ph top-h"><div><h1>Hello, ${firstName(user())}</h1><p>${w ? html`You see only what is in <b>${w.name}</b>.` : 'Connect to what you have, or request something new.'}</p></div>
    <div class="end">${w ? html`<a class="btn" href="/workspaces/${w.id}">${ic('users')}${w.manage ? 'Manage people' : 'People'}</a>` : ''}${mayGive() ? html`<button type="button" class="btn" data-give>${ic('key')}Give access</button>` : ''}</div></header>${spaceBar()}`;
}
/** Someone who looks at one workspace still hears about a request from another one. */
const elsewhere = (n) => (n ? html`<div class="note lead look">${ic('inbox')}<span><b>${n === 1 ? 'One more request waits' : `${n} more requests wait`} for you</b> outside of this workspace.</span><button type="button" class="btn sm" data-space="0">Show everything</button></div>` : '');

/** What they used last, and then everything once: what they have, what they can ask for, and their requests. */
export async function viewMine({ root }) {
  const load = async () => {
    const [now, recent, todo, mine, steps, resources] = await Promise.all(['/access?scope=mine', '/access?scope=recent', '/requests?scope=todo', '/requests?scope=mine', '/progress', '/resources'].map((p) => api(p)));
    return { now, recent, todo, steps, resources: resources.filter((r) => !r.gone), mine: mine.filter((q) => !todo.some((t) => t.id === q.id)), waiting: mine.filter((q) => q.mine && q.status === 'pending') };
  };
  /** The part of it that is in the workspace. Everything is loaded already, so switching takes no time. */
  const inside = (d) => {
    const resources = d.resources.filter(inSpace), ids = new Set(resources.map((r) => r.id)), here = (x) => !space() || ids.has(x.resource.id), todo = d.todo.filter(here);
    return { ...d, resources, todo, others: d.todo.length - todo.length, now: d.now.filter(here), recent: d.recent.filter(here), mine: d.mine.filter(here), have: resources.filter((r) => r.grants.length), more: resources.filter((r) => !r.grants.length && r.ask) };
  };
  const thing = (id) => stop.data().resources.find((r) => r.id === +id);
  cardButtons(root, thing);
  on(root, 'click', '[data-give]', (_, b) => busy(b, () => giveAccess()));
  on(root, 'click', '[data-space]', (_, b) => showSpace(+b.dataset.space));
  on(root, 'click', '#space', (_, b) => spaceMenu(b));
  on(root, 'click', '[data-again]', (_, b) => busy(b, () => askFor(thing(b.dataset.again), b.dataset.level)));
  const tab = tabs(root, { have: 'access', more: 'request', asked: 'requests' });
  const things = finder(root, { word: ['thing', 'things'], text: (r) => r.name, filters: [byProvider((r) => r)] });
  const requests = finder(root, { key: 'asked-', word: ['request', 'requests'], text: (q) => q.reason, filters: [byResource((q) => q.resource)] });
  const NONE = {
    have: empty('key', space() ? 'You have no access here yet' : 'You have no access yet', 'Request what you need. It shows up here once someone approves it.', html`<button type="button" class="btn primary" data-tab="more">See what you can request</button>`),
    more: empty('database', 'Nothing more to request', 'Whoever runs pintu can add you to a workspace, or add a server or database.'),
    asked: empty('inbox', 'No requests yet', 'What you ask for shows up here, and what someone needs your approval for.'),
  };
  const start = (d) => tab.first(d.todo.length ? 'asked' : d.have.length ? 'have' : 'more');
  let started = false;
  const stop = await live(root, load, (all) => {
    const d = inside(all);
    if (!started) { start(d); started = true; }
    const at = tab.at();
    const lead = tab.draw([['have', 'You have access', d.have.length], ['more', 'You can request', d.more.length], ['asked', 'Requests', d.todo.length || d.mine.filter((q) => q.status === 'pending').length, d.todo.length ? 'badge' : '']]);
    const list = at === 'asked' ? requests([...d.todo, ...d.mine], asked(d.todo), { lead, blank: NONE.asked }) : things(d[at], (l) => resourceCards(l, d.waiting), { lead, blank: NONE[at] });
    return page(html`${hello()}${elsewhere(d.others)}${d.resources.length ? firstSteps(d.steps) : ''}${recentUse(d)}${list}`);
  }, { every: 30000 });
  return stop;
}
