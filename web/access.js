// pintu: who may use what, and who is using it now.
import { html, raw, $, on, api, post, confirmDialog, toast, busy, dur, ago, dt, clock, avatar, dayGroups, field, opt } from './lib.js';
import { dialog } from './ui.js';
import { live, changed } from './live.js';
import { finder } from './list.js';
import {
  user, isAdmin, page, head, empty, table, tabs, adminButton, kindIcon, kindName, levelTag, who, thing, left, minutes, plural, bytes,
} from './common.js';
import { each, byUser, byResource, userChoice, resourceChoice, levelTiles, timePills, askedTime, endOf, giveIdeas } from './pick.js';
import { recordingsOf } from './recordings.js';
import { way, asPerson, asResource } from './flow.js';

// ------------------------------------------------------------------ in use
export const inUse = (a) => ['starting', 'active', 'ending'].includes(a.status);
const nowRow = (a) => html`<div class="irow res"><span class="live ${a.status === 'active' ? 'up' : 'pending'}">${kindIcon(a.resource)}</span><div><h3>${a.resource.name} ${levelTag(a.level)}</h3>
    <div class="meta">${a.mine ? '' : html`<span>${a.user.name}</span>`}${a.account ? html`<span class="mono">${a.account}</span>` : ''}<span>${a.open ? plural(a.open, 'open connection') : 'No open connection'}</span>${a.bytes ? html`<span>${bytes(a.bytes)}</span>` : ''}${a.error ? html`<span class="warn">${a.error}</span>` : ''}</div></div>
  <div class="right">${a.status === 'ending' ? 'Being removed' : left(a.expires_at)}${a.status === 'active' ? html`<div class="row"><button type="button" class="btn sm" data-end="${a.id}">End</button></div>` : ''}</div></div>`;
export const accessNow = (list) => html`<div class="ilist">${list.map(nowRow)}</div>`;
on(document, 'click', '[data-end]', (_, b) => busy(b, async () => { await post(`/access/${b.dataset.end}/end`); toast('Ended. The account is being removed'); changed(); }));

/** One use that is over, or still goes on. `what` says whose it was, or of what. */
export const useRow = (what) => (a) => html`<div class="irow"><span class="dot ${a.status === 'failed' ? 'down' : a.status === 'ended' ? 'unknown' : 'up'}"></span><div><h3>${what(a)} ${levelTag(a.level)}</h3>
    <div class="meta">${a.account ? html`<span class="mono">${a.account}</span>` : ''}<span>${plural(a.connections, 'connection')}</span>${a.bytes ? html`<span>${bytes(a.bytes)}</span>` : ''}${a.error ? html`<span class="warn">${a.error}</span>` : ''}</div></div>
  <div class="right">${dt(a.started_at)}<div class="faint">${a.ended_at ? `for ${dur(a.ended_at - a.started_at)}` : left(a.expires_at)}</div>${a.recordings ? html`<div class="row">${recordingsOf(a)}</div>` : ''}</div></div>`;
const pastRow = (a) => html`<div class="irow res"><span class="stackic">${kindIcon(a.resource)}${avatar(a.user.name, a.user.id)}</span><div><h3>${a.user.name} used ${a.level} on ${a.resource.name}</h3>
    <div class="meta">${a.account ? html`<span class="mono">${a.account}</span>` : ''}<span>${plural(a.connections, 'connection')}</span>${a.error ? html`<span class="warn">${a.error}</span>` : ''}</div></div>
  <div class="right">${clock(a.started_at)} to ${a.ended_at ? clock(a.ended_at) : '?'}${a.recordings ? html`<div class="row">${recordingsOf(a)}</div>` : ''}</div></div>`;

// ------------------------------------------------------------------ who has it
const since = (g) => (g.request_id ? html`<a class="link" href="/requests/${g.request_id}">${ago(g.created_at)}</a>` : `${ago(g.created_at)}${g.given_by ? `, from ${g.given_by}` : ''}`);
const time = (g) => (g.expires_at ? left(g.expires_at) : html`<span class="warn">No end</span>`);
/** Who has something, or what someone has. `first` draws the first column. */
export const grantTable = (list, title, first) => table([title, 'Level', 'Time', 'Since'], list.map((g) => html`<tr><td>${first(g)}</td><td>${levelTag(g.level)}</td><td>${time(g)}</td><td>${since(g)}</td></tr>`));

const UNTIL = { day: 'Ends within a day', later: 'Ends later', never: 'Has no end' };
const until = (g) => (g.expires_at == null ? 'never' : g.expires_at - Date.now() < 864e5 ? 'day' : 'later');

export async function viewAccess({ root }) {
  const tab = tabs(root, { now: '', grants: 'has', old: 'earlier' });
  const load = async () => {
    const [now, grants, all] = await Promise.all([api('/access?scope=now'), api('/grants?scope=all'), api('/access?scope=all')]);
    return { now, grants: grants.filter((g) => g.status === 'active'), old: all.filter((a) => !inUse(a)) };
  };
  on(root, 'click', '[data-give]', (_, b) => busy(b, () => giveAccess()));
  on(root, 'click', '[data-take]', (_, b) => busy(b, async () => {
    const g = stop.data().grants.find((x) => x.id === +b.dataset.take);
    if (!await confirmDialog({ title: `Take ${g.level} on ${g.resource.name} from ${g.user.name}?`, body: 'Open connections end at once, and the account is removed.', confirm: 'Take it away' })) return;
    await post(`/grants/${g.id}/revoke`); toast('Taken away'); changed();
  }));
  const text = (x) => `${x.user.name} ${x.user.email} ${x.resource.name} ${kindName(x.resource)} ${x.level} ${x.account || ''} ${x.error || ''}`;
  const by = [byUser((x) => x.user), byResource((x) => x.resource), { name: 'level', label: 'Any level', options: (l) => each(l, (x) => x.level), test: (x, v) => x.level === v }];
  const lists = {
    now: finder(root, {
      key: 'now-', word: ['in use', 'in use'], search: 'Search names, accounts and resources', text, filters: by,
      none: empty('key', 'Nobody is connected', 'Right now there is no temporary account anywhere.'),
    }),
    grants: finder(root, {
      key: 'has-', word: ['right', 'rights'], search: 'Search names and resources', text,
      filters: [...by, { name: 'until', label: 'Any end', options: (l) => each(l, until, (g) => UNTIL[until(g)]), test: (g, v) => until(g) === v }],
      none: empty('key', 'Nobody has access', 'Access shows up here once a request is approved.'),
    }),
    old: finder(root, {
      key: 'old-', word: ['use', 'uses'], search: 'Search names, accounts and errors', text,
      filters: [...by, { name: 'how', label: 'Any end', options: () => [['ended', 'Went well'], ['failed', 'Failed']], test: (x, v) => x.status === v }],
      none: empty('clock', 'Nothing yet', 'Every use of an access is kept here.'),
    }),
  };
  const grantRow = (g) => html`<tr><td>${who(g.user)}</td><td>${thing(g.resource)}</td><td>${levelTag(g.level)}</td><td>${time(g)}</td><td>${since(g)}${g.project ? html`<br><small class="faint">Came with ${g.project}</small>` : ''}</td>
    <td class="actions">${isAdmin() || g.user.id === user().id ? html`<button type="button" class="btn sm" data-take="${g.id}">Take away</button>` : ''}</td></tr>`;
  const draw = {
    now: accessNow,
    grants: (l) => table(['Who', 'What', 'Level', 'Time', 'Since', ''], l.map(grantRow)),
    old: (l) => dayGroups(l, (a) => a.started_at, pastRow, 'time'),
  };
  const stop = await live(root, load, (d) => page(html`${head('Access', 'Who may use what, and who is using it now.')}
    ${tab.draw([['now', 'In use now', d.now.length], ['grants', 'Who has access', d.grants.length], ['old', 'Earlier']])}${lists[tab.at()](d[tab.at()], draw[tab.at()])}`,
  [], adminButton('Give access', 'data-give')), { every: 30000 });
  return stop;
}

// ------------------------------------------------------------------ giving it without a request
/** `r` is the resource when that is clear already, `to` the person. */
export async function giveAccess(r = null, to = 0) {
  const [everyone, all, grants] = await Promise.all([api('/users'), r ? [r] : api('/resources'), api('/grants?scope=all')]);
  const things = all.filter((x) => !x.gone), others = everyone.filter((u) => u.id !== user().id);
  if (!others.length) return toast('Invite someone first. You can only give access to others.', 'err');
  if (!things.length) return toast('There is nothing to give yet. Add an agent first.', 'err');
  let what = things[0], whom = others.find((u) => u.id === to) || others[0], level = what.levels[0].name;
  const m = dialog({
    title: 'Give access', cls: 'asking', act: 'Give access', foot: html`<small>Nobody else has to say yes. They get a message.</small>`, banner: raw('<div data-way></div>'),
    body: html`<div class="grid2">${field('Who', html`<select name="user_id">${others.map((u) => userChoice(u, u === whom))}</select>`)}${field('What', html`<select name="resource" ${raw(r ? 'disabled' : '')}>${things.map((x) => resourceChoice(x, x === what))}</select>`)}</div>
      <div class="note" data-has hidden></div>
      <div class="field" data-level><span class="lbl" data-as></span><div data-levels></div></div>
      <div class="field"><span class="lbl">For how long?</span>${timePills(43200, true)}<span class="hint" data-end-of></span></div>
      <div class="field"><label class="lbl" for="note">${opt('Why?')}</label><input type="text" id="note" name="note" maxlength="500" placeholder="They and everyone who reads the audit log see this">${giveIdeas()}</div>`,
    send: async (d) => {
      await post('/grants', { user_id: whom.id, resource: what.id, level: d.level, note: d.note, ...askedTime(d.time) });
      return `${whom.name} has access now`;
    },
  });
  const paint = () => {
    const t = $('[name=time]:checked', m.el).value, has = grants.filter((g) => g.status === 'active' && g.user.id === whom.id && g.resource.id === what.id), n = $('[data-has]', m.el);
    $('[data-way]', m.el).innerHTML = String(way(asPerson(whom), asResource(what), { state: 'ok', text: `${level}, ${t === 'permanent' ? 'no end' : minutes(+t)}` }));
    $('[data-end-of]', m.el).textContent = endOf(t);
    n.hidden = !has.length;
    n.innerHTML = String(html`<span>${whom.name} already has <b>${has.map((g) => `${g.level}, ${left(g.expires_at).toLowerCase()}`).join(' and ')}</b>. This comes on top of it.</span>`);
  };
  const paintLevels = () => {
    level = what.levels[0].name;
    $('[data-level]', m.el).hidden = what.levels.length < 2;
    $('[data-as]', m.el).textContent = what.kind === 'ssh' ? 'Signs in as' : 'What may they do?';
    $('[data-levels]', m.el).innerHTML = String(levelTiles(what, level));
    paint();
  };
  paintLevels();
  on(m.el, 'change', '[name=resource]', (_, i) => { what = things.find((x) => x.id === +i.value); paintLevels(); });
  on(m.el, 'change', '[name=user_id]', (_, i) => { whom = others.find((x) => x.id === +i.value); paint(); });
  on(m.el, 'change', '[name=level]', (_, i) => { level = i.value; paint(); });
  on(m.el, 'change', '[name=time]', paint);
}
