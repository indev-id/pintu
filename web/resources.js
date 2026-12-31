// pintu: what people can ask for.
import { html, raw, $, $$, on, api, put, busy, ic, ago, dt } from './lib.js';
import { menu, dialog, codeBlock } from './ui.js';
import { live } from './live.js';
import { finder } from './list.js';
import {
  user, isAdmin, seesAll, staying, mayGiveThis, page, head, bigHead, secHead, empty, note, moreButton, kindIcon, kindName, letterPic, iconPic, levelTag, who, left, soonOver, minutes, people, command, remove, recordedTag,
} from './common.js';
import { each, choice, byProvider, byWorkspace, tiles, pickList } from './pick.js';
import { chain } from './flow.js';
import { askFor, requestList } from './requests.js';
import { connectHelp, giveBack } from './connect.js';
import { inUse, accessNow, useRow, grantTable, giveAccess } from './access.js';
import { summary } from './rules.js';
import { tz, activityFacts, usedChart, topPeople } from './metrics.js';

// ------------------------------------------------------------------ one card for each
const ruleOf = (r) => {
  const names = [...new Set(r.levels.map((l) => (l.auto ? '' : l.rule)))];
  return names.length > 1 ? 'Rule depends on the level' : names[0] || 'Nobody has to approve';
};
const condition = (r) => {
  if (r.gone) return ['unknown', 'Not guarded anymore', "The agent doesn't guard this anymore."];
  return r.online ? ['up', 'Connected', ''] : ['down', 'Agent not connected', 'The agent is not connected, so nobody can open it now.'];
};
/** The line under the levels: until when they have it, that they wait, or who decides. */
function state(r, asked) {
  if (r.grants.length && !seesAll()) {
    const ends = r.grants.filter((g) => g.expires_at).sort((a, b) => a.expires_at - b.expires_at)[0], which = r.grants.length > 1 && ends ? `${ends.level}: ` : '';
    return html`<p class="line ${ends && soonOver(ends.expires_at) ? 'warn' : ''}">${ic('clock')}${ends ? html`<span>${which}${left(ends.expires_at)}</span><small>until ${dt(ends.expires_at)}</small>` : html`<span>No end</span>`}</p>`;
  }
  if (asked) return html`<p class="line">${ic('clock')}<span>You asked for ${asked.level}</span><small>${ago(asked.created_at)}</small></p>`;
  return html`<p class="line" title="${ruleOf(r)}">${ic('shield')}<span>${ruleOf(r)}</span></p>`;
}
/** "Request more" next to "Connect", or one button alone. */
function buttons(r, asked) {
  const have = r.grants.length > 0, free = r.levels.every((l) => l.auto);
  // The admin panel only says who can have it.
  if (seesAll()) return isAdmin() && !r.gone ? html`<footer class="acts"><button type="button" class="btn" data-rule="${r.id}">${ic('shield')}Who can have it</button></footer>` : '';
  const ask = asked ? html`<a class="btn" href="/requests/${asked.id}">Open request</a>`
    : r.ask ? html`<button type="button" class="btn" data-ask="${r.id}">${have ? 'Request more' : free ? 'Get access' : 'Request access'}</button>` : '';
  const open = have && !r.gone ? html`<button type="button" class="btn primary" data-use="${r.id}">${ic('plug')}Connect</button>` : '';
  return html`<footer class="acts">${ask}${open}${ask || open ? '' : html`<button type="button" class="btn" disabled>Not available</button>`}</footer>`;
}
const inWorkspace = ([p, ...more]) => (p ? html`<a class="chip" href="/workspaces/${p.id}" title="${[p, ...more].map((x) => x.name).join(', ')}">${ic('folder')}<span>${p.name}</span>${more.length ? ` +${more.length}` : ''}</a>` : '');
const FEW = 3;
/**
 * One thing that people can ask for. Every card has the same lines, whatever there is to say, so they all have the same
 * height: name, note, levels, state, buttons. `more` is one line for all of them, and `asked` the request that waits.
 */
export const resourceCard = (r, more = '', asked = null) => {
  const [dot, title, problem] = condition(r), have = r.grants.length > 0 && !seesAll(), levels = have ? r.grants.map((g) => g.level) : r.levels.map((l) => l.name);
  const menu = isAdmin() ? moreButton(`data-more="${r.id}"`, r.name) : have || mayGiveThis(r) ? moreButton(`data-own="${r.id}"`, r.name) : '';
  return html`<article class="card thing-c ${r.gone ? 'gone' : ''}"><header><span class="live ${dot}" title="${title}">${kindIcon(r)}</span><div><h3><a class="cover" href="/resources/${r.id}">${r.name}</a></h3><p>${kindName(r)}${seesAll() ? `, on ${r.agent}` : ''}</p></div>${menu}</header>
    <p class="txt" title="${problem || r.note}">${problem ? html`<span class="warn">${title}</span>` : r.note || html`<span class="faint">No description</span>`}</p>
    <div class="tags">${levels.slice(0, FEW).map(levelTag)}${levels.length > FEW ? html`<span class="tag gray" title="${levels.slice(FEW).join(', ')}">+${levels.length - FEW}</span>` : ''}${r.recorded ? html`<span class="tag h6 sq" role="img" aria-label="Recorded" title="What people do there is recorded">${ic('terminal')}</span>` : ''}${inWorkspace(r.workspaces)}</div>
    ${state(r, asked)}${more}${buttons(r, asked)}</article>`;
};
export const resourceCards = (list, asked = []) => html`<div class="cards">${list.map((r) => resourceCard(r, '', asked.find((q) => q.resource.id === r.id)))}</div>`;

/** Connect to something. With more than one level, choose which, unless the button says it. */
function use(b, r) {
  const start = (g) => connectHelp({ ...g, resource: r, direct: r.direct }), known = r.grants.find((g) => g.level === b.dataset.level);
  if (known) return start(known);
  if (r.grants.length === 1) return start(r.grants[0]);
  menu(b, r.grants.map((g) => ({ label: `${g.level}, ${left(g.expires_at).toLowerCase()}`, icon: 'key', act: () => start(g) })));
}
const resourceMenu = (b, r) => menu(b, [
  { label: 'Who can have it', icon: 'shield', act: () => editResource(r) },
  r.gone ? { label: 'Remove', icon: 'trash', danger: true, act: () => remove(`/resources/${r.id}`, { title: `Remove ${r.name}?`, body: 'Its requests and history go with it. The audit log stays.' }) } : null,
]);
const ownMenu = (b, r) => menu(b, [mayGiveThis(r) ? { label: 'Give someone access', icon: 'key', act: () => giveAccess(r) } : null,
  ...r.grants.map((g) => ({ label: `Give back ${g.level}`, icon: 'x', danger: true, act: () => giveBack(g.id) }))]);
/** The buttons on those cards. `get` finds the resource again. */
export function cardButtons(root, get) {
  on(root, 'click', '[data-ask]', (_, b) => busy(b, () => askFor(get(+b.dataset.ask))));
  on(root, 'click', '[data-use]', (_, b) => use(b, get(+b.dataset.use)));
  on(root, 'click', '[data-more]', (_, b) => resourceMenu(b, get(+b.dataset.more)));
  on(root, 'click', '[data-rule]', (_, b) => busy(b, () => editResource(get(+b.dataset.rule))));
  on(root, 'click', '[data-own]', (_, b) => ownMenu(b, get(+b.dataset.own)));
}

const STATE = { off: 'Not connected', gone: 'Not guarded anymore' };
const stateOf = (r) => [!r.gone && !r.online && 'off', r.gone && 'gone'].filter(Boolean);
export async function viewResources({ root }) {
  const filters = [byProvider((r) => r), byWorkspace((r) => r.workspaces)];
  if (seesAll()) filters.push({ name: 'agent', label: 'Every agent', options: (l) => each(l, (r) => r.agent), test: (r, v) => r.agent === v });
  filters.push({ name: 'state', label: 'Any state', options: (l) => each(l, stateOf, (r) => stateOf(r).map((k) => STATE[k])), test: (r, v) => stateOf(r).includes(v) });
  const find = finder(root, {
    word: ['resource', 'resources'], search: 'Search by name, note or workspace', filters,
    text: (r) => `${r.name} ${kindName(r)} ${r.note} ${r.agent} ${r.levels.map((l) => l.name).join(' ')} ${r.workspaces.map((p) => p.name).join(' ')}`,
    none: empty('database', 'Nothing here yet', 'An agent next to your servers and databases tells pintu what there is.', isAdmin() ? html`<a class="btn primary" href="/agents/new">Add an agent</a>` : ''),
  });
  const stop = await live(root, () => api('/resources'), (list) => page(html`${head('Resources', 'Servers, databases, files and logs that people can ask for.')}${find(list, (l) => resourceCards(l))}`, [],
    isAdmin() ? html`<a class="btn primary" href="/agents/guard">${ic('plus')}Add a resource</a>` : ''), { every: 60000 });
  cardButtons(root, (id) => stop.data().find((r) => r.id === id));
  return stop;
}

// ------------------------------------------------------------------ who can have it
async function editResource(r) {
  const got = await staying(Promise.all([api('/rules'), api('/teams')]));
  if (!got) return;
  const [rules, teams] = got, standard = rules.find((x) => x.is_default);
  const row = (key, label, none) => html`<div class="rule-r"><div class="lbl">${label}</div><div><select name="rule-${key}" aria-label="Rule for ${key === '*' ? 'every level' : key}"><option value="">${none}</option>
    ${rules.map((x) => choice(x.id, x.name, { pic: iconPic('shield', 'h7'), sub: summary(x), on: r.rules[key] === x.id }))}</select><div data-flow="${key}"></div></div></div>`;
  const several = r.levels.length > 1, inWorkspaces = r.workspaces.map((p, i) => html`${i ? ', ' : ''}<b>${p.name}</b>`);
  const WHO = [['all', 'Everyone', 'Whoever can sign in here', iconPic('globe')], ['teams', 'Only some teams', "Others don't know that it exists", iconPic('users')]];
  const m = dialog({
    title: `Who can have ${r.name}?`, sub: kindName(r), pic: kindIcon(r), cls: 'asking', act: 'Save',
    body: html`<div class="field"><span class="lbl">Who has to say yes</span><div class="rule-rs">${row('*', several ? 'Every level' : 'The rule', `The default: ${standard.name}`)}${several ? r.levels.map((l) => row(l.name, levelTag(l.name), 'The same as every level')) : ''}</div></div>
      <div class="field"><span class="lbl">Who may see and ask for it</span>${tiles('who', 'Who may see and ask for it', WHO, r.teams.length ? 'teams' : 'all')}</div>
      <div data-teams ${raw(r.teams.length ? '' : 'hidden')}>${teams.length ? pickList('teams', teams.map((t) => ({ id: t.id, label: t.name, note: people(t.members.length), icon: letterPic(t) })), r.teams, { search: 'Search teams' }) : html`<p class="muted">There is no team yet. Make one under Team.</p>`}</div>
      ${r.workspaces.length ? note('folder', html`It is in ${inWorkspaces}. So only people in there see it. Choose teams to let others see it too.`) : ''}`,
    send: async (d) => {
      const map = Object.fromEntries(Object.entries(d).filter(([k, v]) => k.startsWith('rule-') && v).map(([k, v]) => [k.slice(5), +v]));
      const some = d.who === 'teams';
      if (some && !d.teams?.length) throw new Error('Choose at least one team');
      await put(`/resources/${r.id}`, { rules: map, teams: some ? d.teams : [] });
      return 'Saved';
    },
  });
  const paint = () => $$('[data-flow]', m.el).forEach((x) => {
    const key = x.dataset.flow, v = +$(`[name="rule-${key}"]`, m.el).value, rule = v ? rules.find((y) => y.id === v) : key === '*' ? standard : null;
    x.innerHTML = String(!rule ? '' : rule.steps.length ? chain(rule.flow) : html`<p class="hint warn">${ic('zap')}Nobody has to say yes. They get it right away.</p>`);
  });
  paint();
  on(m.el, 'change', 'select', paint);
  on(m.el, 'change', '[name=who]', (_, i) => { $('[data-teams]', m.el).hidden = i.value !== 'teams'; });
}

// ------------------------------------------------------------------ the page of one
const levelRow = (steps) => (l) => html`<div class="lvrow">${levelTag(l.name)}<span>${l.auto ? 'Nobody has to approve' : l.rule}</span><small>${l.permanent ? 'Can be without an end' : `Up to ${minutes(l.max_minutes)}`}</small>${l.auto ? '' : chain(steps[l.name].steps)}</div>`;
const lower = (s) => s.charAt(0).toLowerCase() + s.slice(1);
export async function viewResource({ root, params }) {
  const id = +params.id, all = seesAll();
  const load = async () => {
    const [deciders, activity, list, grants, uses, asks] = await Promise.all([
      api(`/resources/${id}/deciders`), api(`/activity?resource=${id}&days=30&${tz()}`), api('/resources'), api(`/grants?scope=${all ? 'all' : 'mine'}&resource=${id}`),
      api(`/access?scope=all&resource=${id}`), api(`/requests/history?resource=${id}&limit=7`),
    ]);
    return { deciders, activity, r: list.find((x) => x.id === id), grants: grants.filter((g) => g.status === 'active'), now: uses.filter(inUse), old: uses.filter((a) => !inUse(a)), asks: asks.list };
  };
  on(root, 'click', '[data-asks]', (_, b) => busy(b, () => askFor(stop.data().r)));
  on(root, 'click', '[data-connect]', (_, b) => use(b, stop.data().r));
  on(root, 'click', '[data-menu-of]', (_, b) => (all ? resourceMenu : ownMenu)(b, stop.data().r));
  const actions = (r) => (all ? (isAdmin() ? moreButton('data-menu-of') : '') : html`${mayGiveThis(r) || r.grants.length ? moreButton('data-menu-of') : ''}${r.ask ? html`<button type="button" class="btn ${r.grants.length ? '' : 'primary'}" data-asks>${r.grants.length ? 'Request more' : 'Request access'}</button>` : ''}
    ${r.grants.length && !r.gone ? html`<button type="button" class="btn primary" data-connect>Connect</button>` : ''}`);
  const stop = await live(root, load, ({ deciders, activity, r, grants, now, old, asks }) => {
    const mine = grants.find((g) => g.user.id === user().id), [dot, state] = condition(r);
    const chip = html`${recordedTag(r)}<span class="chip ${{ up: 'ok', down: 'critical' }[dot] || ''}">${state}</span>`;
    return page(html`${bigHead(kindIcon(r), r.name, `${kindName(r)}${r.note ? `, ${lower(r.note)}` : ''}`, chip)}${activityFacts(activity, true)}
      <div class="cols even"><section>${secHead(all ? 'Times used' : 'How often you used it', 'Last 30 days.')}${usedChart(activity)}</section>
        <section>${all && activity.people?.length ? html`${secHead('Who uses it')}${topPeople(activity.people.slice(0, 5))}` : ''}${secHead('What there is to ask for')}<div class="lvrows">${r.levels.map(levelRow(deciders))}</div>
          ${mine && !all ? html`${secHead('Connect')}${codeBlock(command(r, mine.level), 'bash', { title: 'On your computer' })}` : ''}</section></div>
      ${now.length ? html`${secHead('In use now')}${accessNow(now)}` : ''}
      ${secHead(all ? 'Who has access' : 'Your access')}${grants.length ? grantTable(grants, 'Who', (g) => who(g.user)) : html`<p class="muted pad">${all ? 'Nobody right now.' : 'None right now.'}</p>`}
      ${secHead(asks.every((q) => q.mine) && !all ? 'Your requests' : 'Requests', '', asks.length ? html`<a class="btn sm" href="/requests/history?resource=${id}">Show all</a>` : '')}${asks.length ? requestList(asks.slice(0, 6)) : html`<p class="muted pad">Nobody asked for it yet.</p>`}
      ${old.length ? html`${secHead('Used before')}<div class="ilist">${old.slice(0, 8).map(useRow((a) => (a.mine ? 'You' : a.user.name)))}</div>` : ''}`, [r.name], actions(r));
  }, { every: 30000 });
  return stop;
}
