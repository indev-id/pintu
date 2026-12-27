// pintu: the start page. Members see what they have and what they can ask for, admins also how it goes.
import { html, on, api, dt, ic, busy } from './lib.js';
import { menu } from './ui.js';
import { live } from './live.js';
import { finder } from './list.js';
import { user, isAdmin, firstName, page, head, secHead, empty, moreButton, kindIcon, kindName, levelTag, left, soonOver, plural, people } from './common.js';
import { byProvider, byProject } from './pick.js';
import { requestList } from './requests.js';
import { connectHelp, giveBack, firstSteps } from './connect.js';
import { accessNow } from './access.js';
import { resourceCards, cardButtons } from './resources.js';
import { tz, facts, fact, endings, askedFact, waitFact, notices, askedChart, topResources } from './metrics.js';

const mine = async () => {
  const [grants, now, todo, asked, steps, resources] = await Promise.all([api('/grants'), api('/access?scope=mine'), api('/requests?scope=todo'), api('/requests?scope=mine'), api('/progress'), api('/resources')]);
  return { grants: grants.filter((g) => g.status === 'active'), now, todo, waiting: asked.filter((r) => r.status === 'pending'), steps, resources };
};
const connecting = (root, get) => on(root, 'click', '[data-connect]', (_, b) => connectHelp(get().grants.find((g) => g.id === +b.dataset.connect)));
const waitsForYou = (list) => (list.length ? html`${secHead('Waiting for you', 'Someone needs your yes or no.')}${requestList(list)}` : '');
const inUseNow = (list) => (list.length ? html`${secHead('In use now', 'Each has an account of its own that is removed afterwards.')}${accessNow(list)}` : '');

// ------------------------------------------------------------------ admins and auditors
const grantRow = (g) => html`<div class="irow res">${kindIcon(g.resource)}<div><h3><a href="/resources/${g.resource.id}">${g.resource.name}</a> ${levelTag(g.level)}</h3>
    <div class="meta"><span>${kindName(g.resource)}</span><span class="${soonOver(g.expires_at) ? 'warn' : ''}">${left(g.expires_at)}</span>${g.otp ? html`<span>Asks for a code</span>` : ''}${g.online ? '' : html`<span class="warn">Agent not connected</span>`}</div></div>
  <div class="right"><div class="row"><button type="button" class="btn primary" data-connect="${g.id}">Connect</button>${moreButton(`data-more="${g.id}"`, g.resource.name)}</div></div></div>`;
const numbers = (todo, m) => facts([
  fact('Waiting for you', todo.length, m.now.pending ? `${plural(m.now.pending, 'request')} open in all` : 'No request is open', '/requests#todo'),
  fact('In use now', m.now.in_use, m.now.in_use ? `By ${people(m.now.people)}` : 'No account anywhere', '/access'),
  fact('Access given', m.now.grants, endings(m), '/access#has'), askedFact(m), waitFact(m),
]);
const needsLook = (list) => (list.length ? html`${secHead('Needs a look', '', list.length > 3 ? html`<a class="btn sm" href="/metrics">Show all ${list.length}</a>` : '')}${notices(list.slice(0, 3))}` : '');
const yours = ({ grants, resources }) => {
  if (grants.length) return html`<div class="ilist">${grants.map(grantRow)}</div>`;
  if (!resources.length && isAdmin()) return empty('server', 'Start with an agent', 'It sits next to your servers and databases, and tells pintu what people can ask for.', html`<a class="btn primary" href="/agents/new">Add an agent</a>`);
  return html`<p class="muted pad">None right now. <a class="link" href="/resources">See what there is</a></p>`;
};
export async function viewHome({ root }) {
  const load = async () => { const [d, metrics] = await Promise.all([mine(), api(`/metrics?days=14&${tz()}`)]); return { ...d, metrics }; };
  connecting(root, () => stop.data());
  on(root, 'click', '[data-more]', (_, b) => menu(b, [{ label: 'Give it back', icon: 'x', danger: true, act: () => giveBack(b.dataset.more) }]));
  const stop = await live(root, load, (d) => {
    const { metrics: m, grants, todo, now, waiting } = d, any = d.resources.length > 0;
    return page(html`${head(`Hello, ${firstName(user())}`, grants.length ? `You have access to ${plural(grants.length, 'thing')}.` : 'What you can use, and what waits for you.')}
      ${any ? html`${numbers(todo, m)}${firstSteps(d.steps, true)}` : ''}${needsLook(m.attention)}${waitsForYou(todo)}
      ${any ? html`<div class="cols even"><section>${secHead('Requests', 'Last 14 days.', html`<a class="btn sm" href="/metrics">Metrics</a>`)}${askedChart(m)}</section><section>${secHead('Most used')}${topResources(m.resources.slice(0, 5))}</section></div>` : ''}
      ${secHead('Your access')}${yours(d)}${inUseNow(now)}${waiting.length ? html`${secHead('You asked for')}${requestList(waiting)}` : ''}`);
  }, { every: 30000 });
  return stop;
}

// ------------------------------------------------------------------ members
const have = (g) => html`<article class="card have"><header>${kindIcon(g.resource)}<div><h3>${g.resource.name}</h3><p>${kindName(g.resource)}</p></div>${levelTag(g.level)}</header>
  <p class="until ${soonOver(g.expires_at) ? 'warn' : ''}">${ic('clock')}${g.expires_at ? html`${left(g.expires_at)}<small>until ${dt(g.expires_at)}</small>` : 'No end'}</p>${g.online ? '' : html`<p class="txt warn">The agent is not connected, so it can't be opened now.</p>`}
  <footer><button type="button" class="btn sm ghost" data-back="${g.id}">Give back</button><span class="spacer"></span><button type="button" class="btn sm primary" data-connect="${g.id}">${ic('plug')}Connect</button></footer></article>`;
/** What they can use now, and everything they can ask for. */
export async function viewMine({ root }) {
  connecting(root, () => stop.data());
  on(root, 'click', '[data-back]', (_, b) => busy(b, () => giveBack(b.dataset.back)));
  cardButtons(root, (id) => stop.data().resources.find((r) => r.id === id));
  const find = finder(root, {
    word: ['thing', 'things'], search: 'Search by name, kind or project', text: (r) => `${r.name} ${kindName(r)} ${r.note} ${r.projects.map((p) => p.name).join(' ')}`,
    filters: [byProvider((r) => r), byProject((r) => r.projects)], none: empty('database', 'Nothing to ask for yet', 'Whoever runs pintu still has to add you to a project, or add a server or database.'),
  });
  const stop = await live(root, mine, ({ grants, now, todo, waiting, steps, resources }) => page(html`${head(`Hello, ${firstName(user())}`, 'Open what you have, or ask for something new.')}
    ${resources.length ? firstSteps(steps) : ''}${waitsForYou(todo)}
    ${grants.length ? html`${secHead('You have access to')}<div class="cards">${grants.map(have)}</div>` : ''}${inUseNow(now)}
    ${waiting.length ? html`${secHead('You asked for', 'Got a code from someone? Open the request and enter it.')}${requestList(waiting)}` : ''}
    ${secHead('Ask for access', resources.length ? 'Choose what you need. You see who decides before you ask.' : '')}${find(resources, resourceCards)}`), { every: 30000 });
  return stop;
}
