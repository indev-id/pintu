// pintu: numbers. What is asked for, what is used, and what needs a look.
import { html, raw, on, api, dur, ago, dt, avatar, ic, seg, cap } from './lib.js';
import { live, reload } from './live.js';
import { seesAll, page, head, secHead, plural, people, bytes, kindIcon, who } from './common.js';

export const tz = () => `tz=${new Date().getTimezoneOffset()}`;
const sum = (list) => list.reduce((a, b) => a + b, 0);
// The server counts days since 1970, in the time zone of whoever looks.
const dayFormat = (o) => { const f = new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', ...o }); return (n) => f.format(n * 864e5); };
const longDay = dayFormat({ weekday: 'short', month: 'short', day: 'numeric' }), shortDay = dayFormat({ month: 'short', day: 'numeric' });

// ------------------------------------------------------------------ charts
/** Days, or weeks when there are too many days to tell apart. The last one always ends today. */
function buckets(d) {
  const size = d.days > 45 ? 7 : 1, out = [];
  for (let end = d.days; end > 0; end -= size) out.unshift([Math.max(0, end - size), end]);
  return out.map(([a, b]) => ({ name: size === 1 ? longDay(d.first + a) : `${shortDay(d.first + a)} to ${shortDay(d.first + b - 1)}`, of: (v) => sum(v.slice(a, b)) }));
}
/** Columns over time, stacked when there is more than one series: [label, class, values per day]. */
function columns(d, series, label) {
  const all = buckets(d), rows = all.map((b) => series.map(([, , v]) => b.of(v))), max = Math.max(1, ...rows.map(sum));
  const tip = (b, r) => [b.name, ...series.map(([l], i) => `${r[i]} ${l}`)].join('\n');
  const piece = (n, cls) => (n ? html`<u class="${cls}" style="height:${(n / max) * 84}%"></u>` : '');
  return html`<figure class="fig" role="img" aria-label="${label}: ${sum(rows.map(sum))} in ${d.days} days, at most ${max} in one ${all.length < d.days ? 'week' : 'day'}">
    <div class="plot"><span class="mx">${max}</span>${rows.map((r, n) => html`<i data-tip="${tip(all[n], r)}">${series.map(([, cls], i) => piece(r[i], cls)).reverse()}</i>`)}</div>
    <div class="axis"><span>${shortDay(d.first)}</span><span>Today</span></div>
    ${series.length > 1 ? html`<div class="legend">${series.map(([l, cls, v]) => html`<span><i class="${cls}"></i>${cap(l)} <b>${sum(v)}</b></span>`)}</div>` : ''}</figure>`;
}
export const askedChart = (d) => columns(d, [['approved', 'up', d.requests.approved], ['not decided', 'unknown', d.requests.open], ['denied', 'down', d.requests.denied]], 'Requests');
export const usedChart = (d) => columns(d, [['times used', 'use', d.uses]], 'Times used');

const WEEK = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const two = (n) => String(n).padStart(2, '0');
function heat(d) {
  const max = Math.max(1, ...d.hours), level = (n) => (n ? Math.max(1, Math.ceil((n / max) * 5)) : 0);
  const cell = (day) => (n, x) => html`<i class="l${level(n)}" data-tip="${day} ${two(x)}:00\n${plural(n, 'use')}"></i>`;
  return html`<div class="heat" role="img" aria-label="When things are used, by weekday and hour">${WEEK.map((day, y) => html`<span>${day}</span>${d.hours.slice(y * 24, y * 24 + 24).map(cell(day))}`)}
    <span></span>${Array.from({ length: 24 }, (_, x) => html`<small>${x % 6 ? '' : two(x)}</small>`)}</div>`;
}
function bars(list, href, name) {
  const max = Math.max(1, ...list.map((x) => x.uses));
  return html`<div class="hbars">${list.map((x) => html`<a href="${href(x)}"><span>${name(x)}</span><b>${plural(x.uses, 'use')}</b><i title="${plural(x.requests, 'request')}">${x.uses ? html`<u style="width:${(x.uses / max) * 100}%"></u>` : ''}</i></a>`)}</div>`;
}
export const topResources = (list) => (list.length ? bars(list, (r) => `/resources/${r.id}`, (r) => html`${kindIcon(r)}${r.name}`) : html`<p class="muted">Nothing was used in this time.</p>`);
export const topPeople = (list) => (list.length ? bars(list, (u) => `/team/${u.id}`, (u) => html`${avatar(u.name, u.id, 'sm')}${u.name}`) : html`<p class="muted">Nobody used anything in this time.</p>`);

// ------------------------------------------------------------------ single numbers
export const facts = (list) => html`<dl class="facts">${list}</dl>`;
export const fact = (label, value, note = '', href = '') => html`<div><dt>${label}</dt><dd>${href ? html`<a href="${href}">${value}</a>` : value}</dd><small>${note}</small></div>`;
const than = (now, before, days) => (now === before ? `Same as in the ${days} before` : `${Math.abs(now - before)} ${now > before ? 'more' : 'fewer'} than the ${days} before`);
const asked = (d) => sum(d.requests.approved) + sum(d.requests.denied) + sum(d.requests.open);
export const endings = (d) => {
  if (!d.now.grants) return 'None right now';
  return d.now.endless ? `${d.now.endless} without an end` : 'All of it ends by itself';
};
export const askedFact = (d) => fact(`Requests in ${d.days} days`, asked(d), than(asked(d), d.before.requests, d.days), seesAll() ? '/requests/history' : '');
export const waitFact = (d) => fact('Typical wait for a yes', d.wait == null ? 'None yet' : dur(d.wait), d.before.wait == null || d.wait == null ? 'From asking to access' : `It was ${dur(d.before.wait)} before`);
const usesFact = (d) => fact(`Times used in ${d.days} days`, sum(d.uses), than(sum(d.uses), d.before.uses, d.days));
/** For the page of one resource or one person. */
export const activityFacts = (d, wait) => facts([
  fact('Access now', d.now.grants, endings(d)), fact('In use now', d.now.in_use, d.now.pending ? `${plural(d.now.pending, 'request')} waiting` : 'No request waiting'),
  usesFact(d), wait ? waitFact(d) : fact('Data moved', bytes(d.bytes), `In ${d.days} days`),
]);

// ------------------------------------------------------------------ what needs a look
/** When there are too many of one kind to list. */
const MORE = {
  stuck: (n) => [`${plural(n, 'more account')} could not be removed`, 'The agents keep trying.', '/access', 'down'],
  agent: (n) => [`${plural(n, 'more agent')} ${n === 1 ? 'is' : 'are'} not connected`, 'See all of them under Agents.', '/agents', 'down'],
  waiting: (n) => [`${plural(n, 'more request')} ${n === 1 ? 'waits' : 'wait'} for hours`, 'See all of them under Requests.', '/requests', 'pending'],
  unused: (n) => [`Nobody uses ${n} more that ${n === 1 ? 'has' : 'have'} no end`, 'See everything that was given under Access.', '/access#has', 'pending'],
  no_app: (n) => [`${plural(n, 'more person', 'more people')} ${n === 1 ? 'has' : 'have'} no authenticator app`, 'See everyone under Team.', '/team', 'pending'],
};
/** What is wrong: [title, text, where to go, color]. */
const NOTICE = {
  stuck: (a) => [`${a.account ? `The account ${a.account}` : 'An account'} on ${a.resource} could not be removed`, a.error, '/access', 'down'],
  agent: (a) => [`The agent ${a.name} is not connected`, `${a.since ? `Gone since ${dt(a.since)}` : 'It never connected'}. ${a.resources ? `${plural(a.resources, 'resource')} can't be used.` : 'It guards nothing yet.'}`, '/agents', 'down'],
  waiting: (a) => [`${a.user} still waits for ${a.level} on ${a.resource}`, `Asked ${ago(a.since)}.`, `/requests/${a.id}`, 'pending'],
  unused: (a) => [`${a.user} has ${a.level} on ${a.resource} without an end, and doesn't use it`, `${a.used ? `Last used ${ago(a.used)}` : `Given ${ago(a.since)}, and never used`}. Take it away if it is no longer needed.`, `/team/${a.user_id}`, 'pending'],
  more: (a) => MORE[a.kind](a.count),
  no_app: (a) => [`${a.user} has no authenticator app`, 'Whoever learns the password can ask and connect in their name.', `/team/${a.user_id}`, 'pending'],
};
const notice = (a) => {
  const [title, text, href, dot] = NOTICE[a.what](a);
  return html`<a class="irow" href="${href}"><span class="dot ${dot}"></span><div><h3>${title}</h3><div class="meta">${text}</div></div><div class="right">${ic('chevron')}</div></a>`;
};
export const notices = (list) => html`<div class="ilist">${list.map(notice)}</div>`;

// ------------------------------------------------------------------ the page
const deciders = (list) => html`<table class="table slim"><thead><tr><th>Who</th><th class="n">Yes</th><th class="n">No</th><th class="n">Typical time</th></tr></thead>
  <tbody>${list.map((u) => html`<tr><td>${who(u, '')}</td><td class="n">${u.yes}</td><td class="n">${u.no}</td><td class="n">${dur(u.took)}</td></tr>`)}</tbody></table>`;
const numbers = (d) => html`<table class="table slim"><thead><tr><th>${d.days > 45 ? 'Week' : 'Day'}</th><th class="n">Approved</th><th class="n">Not decided</th><th class="n">Denied</th><th class="n">Times used</th></tr></thead>
  <tbody>${buckets(d).reverse().map((b) => html`<tr><td>${b.name}</td>${[d.requests.approved, d.requests.open, d.requests.denied, d.uses].map((v) => html`<td class="n">${b.of(v)}</td>`)}</tr>`)}</tbody></table>`;

export async function viewMetrics({ root }) {
  let days = 30, open = false;
  on(root, 'change', '[name=days]', (_, i) => { days = +i.value; reload(root); });
  root.addEventListener('toggle', (e) => { if (e.target.matches('.adv')) open = e.target.open; }, true);
  const share = (d) => (asked(d) ? `${Math.round((sum(d.requests.approved) / asked(d)) * 100)}%` : 'None yet');
  return live(root, () => api(`/metrics?days=${days}&${tz()}`), (d) => page(html`${head('Metrics', 'What is asked for, what is used, and what needs a look.')}
    ${facts([askedFact(d), fact('Approved', share(d), `${plural(sum(d.requests.denied), 'time')} denied`), waitFact(d), usesFact(d),
      fact('In use now', d.now.in_use, d.now.in_use ? `By ${people(d.now.people)}` : 'No account anywhere', '/access'), fact('Data moved', bytes(d.bytes), d.failed ? `${plural(d.failed, 'time')} it failed` : 'Through pintu')])}
    ${d.attention.length ? html`${secHead('Needs a look')}${notices(d.attention)}` : ''}
    <div class="cols even"><section>${secHead('Requests', d.days > 45 ? 'Per week.' : 'Per day.')}${askedChart(d)}</section><section>${secHead('Times used', 'Each has an account of its own.')}${usedChart(d)}</section></div>
    <div class="cols even"><section>${secHead('Most used')}${topResources(d.resources)}</section><section>${secHead('Who uses the most')}${topPeople(d.people)}</section></div>
    <div class="cols even"><section>${secHead('When it is used', 'In your time. Something at night may be worth a question.')}${heat(d)}</section>
      <section>${secHead('Who decides')}${d.deciders.length ? deciders(d.deciders) : html`<p class="muted">Nobody had to decide in this time.</p>`}</section></div>
    <div class="full-row"><details class="adv" ${raw(open ? 'open' : '')}><summary>${ic('chevron')}Show the numbers</summary><div class="body">${numbers(d)}</div></details></div>`,
  [], seg('days', 'How far back', [['7', '7 days'], ['30', '30 days'], ['91', '3 months']], String(days))));
}
