// pintu: what every list shares: a search box, filters, a count, and a way back when nothing fits.
import { html, raw, $, on, ic, api, busy, dayGroups, dayStart } from './lib.js';
import { repaint, reload } from './live.js';
import { choice } from './pick.js';
import { empty } from './common.js';

let count = 0;
/** What someone chose. It is kept in the address, so going back or passing on the link shows the same list. */
function chosen(key, names) {
  const at = new URLSearchParams(location.search);
  const v = Object.fromEntries(names.map((n) => [n, at.get(key + n) || '']));
  return {
    v,
    any: () => Object.values(v).some((x) => x.trim()),
    clear: () => { for (const n in v) v[n] = ''; },
    keep: () => {
      const p = new URLSearchParams(location.search);
      for (const [n, x] of Object.entries(v)) if (x.trim()) p.set(key + n, x.trim()); else p.delete(key + n);
      const q = p.toString();
      history.replaceState(history.state, '', location.pathname + (q && `?${q}`) + location.hash);
    },
  };
}
/** The search box and the dropdowns. `tell` hears when someone chose something, and waits `ms` while they type. */
function listen(root, id, at, ms, tell) {
  let timer;
  const said = () => { clearTimeout(timer); if (root.isConnected) { at.keep(); tell(); } };
  on(root, 'input', `#${id} .tools [type=search]`, (_, i) => { at.v.q = i.value; clearTimeout(timer); timer = setTimeout(said, ms); });
  on(root, 'change', `#${id} .tools select`, (_, s) => { at.v[s.name] = s.value; said(); });
  on(root, 'click', `#${id} [data-clear]`, () => { at.clear(); said(); $(`#${id} .tools [type=search]`, root)?.focus(); });
}
const select = (name, label, options, now) => html`<select name="${name}" class="${now ? 'set' : ''}" aria-label="${label}"><option value="">${label}</option>${options.map(([k, l, note, look]) => choice(k, l, { ...look, note, on: String(k) === now }))}</select>`;
const bar = (id, at, search, picks, total, lead = '') => html`<div class="mbar filters ${lead ? 'led' : ''}">${lead}<div class="tools" data-kept>${search ? html`<label class="searchbox">${ic('search')}<input type="search" value="${at.v.q}" placeholder="${search}" aria-label="${search}" autocomplete="off" spellcheck="false"></label>` : ''}${picks}
  <button type="button" class="btn ghost clear" data-clear data-part="clear-${id}" ${raw(at.any() ? '' : 'hidden')}>${ic('x')}Clear</button></div>${total ? html`<span class="total" data-part="total-${id}" role="status">${total}</span>` : ''}</div>`;
const nothing = (text) => empty('search', 'Nothing fits', text, html`<button type="button" class="btn" data-clear>Clear the filters</button>`);
const showMore = (label, attr) => html`<div class="more-row"><span></span><button type="button" class="btn" ${raw(attr)}>${label}</button><span></span></div>`;

/** So many at once. More takes a slow computer a moment to draw, and nobody reads that far without searching. */
const FIRST = 200;
/**
 * A list that the page has as a whole, and searches by itself.
 *   word     what is counted: ['resource', 'resources']
 *   text     x => everything that the search looks at
 *   filters  [{ name, label, options: list => [[value, label, note?, { pic, sub }?]], test: (x, value) => bool }]
 *   key      goes before the names in the address, for a page with more than one list
 *   none     what to show when there is nothing at all
 *   search   what the search box says. Without it there is no box
 * Gives back (list, draw) => the list with its search on top. `lead` are tabs that share the line with the filters, and
 * `blank` takes the place of `none`.
 */
export function finder(root, { key = '', word, search, text, filters = [], none = '' }) {
  const id = `find-${++count}`, at = chosen(key, ['q', ...filters.map((f) => f.name)]), { v } = at;
  let most = FIRST;
  listen(root, id, at, 100, () => { most = FIRST; repaint(root); });
  on(root, 'click', `#${id} [data-rest]`, () => { most += FIRST; repaint(root); });
  const fits = (list) => {
    const words = v.q.toLowerCase().split(/\s+/).filter(Boolean);
    const said = (x) => { const t = text(x).toLowerCase(); return words.every((w) => t.includes(w)); };
    return list.filter((x) => filters.every((f) => !v[f.name] || f.test(x, v[f.name])) && (!words.length || said(x)));
  };
  const pick = (f, list) => {
    const options = f.options(list);
    // A choice from the address that isn't there anymore would show an empty list without saying why.
    if (v[f.name] && !options.some(([k]) => String(k) === v[f.name])) v[f.name] = '';
    return select(f.name, f.label, options, v[f.name]);
  };
  return (list, draw, { lead = '', blank = none } = {}) => {
    if (!list.length) return lead ? html`<div id="${id}" class="finder">${bar(id, at, search, [], '', lead)}<div class="flat">${blank}</div></div>` : html`<div id="${id}">${blank}</div>`;
    const picks = filters.map((f) => pick(f, list)), hits = fits(list), n = hits.length;
    const total = at.any() ? `${n} of ${list.length}` : `${n} ${word[n === 1 ? 0 : 1]}`;
    return html`<div id="${id}" class="finder">${bar(id, at, search, picks, lead ? '' : total, lead)}<div class="flat" data-part="rows-${id}">
      ${n ? draw(hits.slice(0, most)) : nothing(search ? 'Try another word, or take a filter away.' : 'Take a filter away.')}${n > most ? showMore(`Show more of ${n}`, 'data-rest') : ''}</div></div>`;
  };
}

/** The most that the server gives at once. */
const MOST = 500;
const SINCE = [['1', 'Today'], ['7', 'Last 7 days'], ['30', 'Last 30 days'], ['91', 'Last 3 months']];
/**
 * A list that only grows, so the server searches it and gives a part at a time, the newest first.
 *   path   where it comes from      size   how many at a time
 *   picks  [{ name, label, options: [[value, label, note?, { pic, sub }?]] }]
 *   take   (answer, limit) => { list, more }
 *   also   what to ask for besides that
 *   row, when, word    how to draw one, when it was, and what it is called
 * Gives back { load, draw } for a page that uses `live`, and `query` for a link to the same list.
 */
export function serverList(root, { path, size, search, picks, take = (d) => d, also = {}, row, when, word, none }) {
  const id = `find-${++count}`, at = chosen('', ['q', 'days', ...picks.map((p) => p.name)]), { v } = at;
  let now = { list: [], more: false };
  const query = (more = {}) => {
    const { q, days, ...rest } = v;
    return new URLSearchParams(Object.entries({ ...also, ...rest, q: q.trim(), from: days && dayStart(days - 1), ...more }).filter(([, x]) => x)).toString();
  };
  const get = async (limit, more) => take(await api(`${path}?${query({ ...more, limit })}`), limit);
  listen(root, id, at, 250, () => { now = { list: [], more: false }; reload(root); });
  on(root, 'click', `#${id} [data-older]`, (_, b) => busy(b, async () => {
    const before = now.list.at(-1).id, old = await get(size, { before });
    if (now.list.at(-1)?.id !== before) return; // something else is shown by now
    now.list.push(...old.list); now.more = old.more;
    repaint(root);
  }));
  return {
    query,
    /** The same as before, with what is new on top. What came with "Show older" stays. */
    load: async () => {
      const had = now, fresh = await get(Math.min(MOST, Math.max(size, had.list.length))), last = fresh.list.at(-1)?.id;
      const rest = fresh.more ? had.list.filter((x) => x.id < last) : [];
      return { list: [...fresh.list, ...rest], more: rest.length ? had.more : fresh.more };
    },
    draw: (d) => {
      now = d;
      const bars = bar(id, at, search, [select('days', 'Any time', SINCE, v.days), ...picks.map((p) => select(p.name, p.label, p.options, v[p.name]))]);
      const rows = d.list.length ? html`${dayGroups(d.list, when, row, word)}${d.more ? showMore('Show older', 'data-older') : ''}` : at.any() ? nothing('Try another word, or a longer time.') : none;
      return html`<div id="${id}">${bars}<div class="flat" data-part="rows-${id}">${rows}</div></div>`;
    },
  };
}
