// pintu: the search on top. It opens from every page, finds what someone can open or ask for, and does it right there.
import { html, $, $$, on, api, modal, ic, ago } from './lib.js';
import { closePopup } from './ui.js';
import { user, go, space, showSpace, inSpace, kindIcon, kindName, letterPic, iconPic, levelTag, left, chip, stageTag } from './common.js';
import { askFor } from './requests.js';
import { connectHelp } from './connect.js';

const MAC = /Mac|iPhone|iPad/.test(navigator.platform);
/** The field on top that opens it. */
export const searchButton = () => html`<button type="button" class="find-b" id="search" aria-haspopup="dialog" aria-keyshortcuts="Meta+K Control+K">${ic('search')}<span>Search<i> servers, databases and files</i></span><kbd>${MAC ? '⌘' : 'Ctrl '}K</kbd></button>`;

/** What was found out last, and by whom. Shown at once the next time, while the page asks again. */
let had = null;
async function load() {
  const [resources, mine, todo, recent, workspaces] = await Promise.all(['/resources', '/requests?scope=mine', '/requests?scope=todo', '/access?scope=recent', '/workspaces'].map((p) => api(p)));
  return { resources, asked: [...todo, ...mine.filter((q) => !todo.some((t) => t.id === q.id))], recent, workspaces };
}

// ------------------------------------------------------------------ everything that can be found
const about = (r) => [kindName(r), r.workspaces.map((p) => p.name).join(', '), r.note].filter(Boolean).join(' · ');
const connect = (r, g) => ({ pic: kindIcon(r), title: r.name, sub: about(r), end: html`${levelTag(g.level)}<small>${left(g.expires_at)}</small>`, act: 'Connect', text: `${g.level} ${r.brand} ${r.kind}`, run: () => connectHelp({ ...g, resource: r, direct: r.direct }) });
const request = (r, pending, level) => ({
  pic: kindIcon(r), title: r.name, sub: about(r), end: pending ? chip('pending') : level ? levelTag(level) : r.levels.slice(0, 3).map((l) => levelTag(l.name)), act: pending ? 'Open request' : 'Request',
  text: `${r.levels.map((l) => l.name).join(' ')} ${r.brand} ${r.kind}`, run: () => (pending ? go(`/requests/${pending.id}`) : askFor(r, level)),
});
const PAGES = [
  ['/#requests', 'inbox', 'Requests', 'What you asked for, and what waits for you'], ['/cli', 'terminal', 'Connect a computer', 'Install pintu and sign in'], ['/mcp', 'bot', 'MCP', 'Tokens for AI assistants like Claude Code and Cursor'],
  ['/recordings', 'play', 'Your recordings', 'What you did on servers that record'], ['/profile', 'user', 'Profile', 'Your name, password and authenticator app'],
].map(([href, icon, title, sub]) => ({ pic: iconPic(icon), title, sub, act: 'Open', text: '', run: () => go(href) }));

function groups({ resources, asked, recent, workspaces }) {
  const pending = (r) => asked.find((q) => q.mine && q.status === 'pending' && q.resource.id === r.id), can = resources.filter((r) => !r.gone).sort((a, b) => inSpace(b) - inSpace(a)), now = space();
  const last = recent.map((a) => {
    const r = can.find((x) => x.id === a.resource.id), g = r?.grants.find((x) => x.level === a.level);
    return g ? connect(r, g) : r?.ask ? request(r, pending(r), a.level) : null;
  }).filter(Boolean).slice(0, 5);
  const found = [
    ['You have access', can.flatMap((r) => r.grants.map((g) => connect(r, g)))],
    ['You can request', can.filter((r) => r.ask && !r.grants.length).map((r) => request(r, pending(r)))],
    ['Requests', asked.map((q) => ({ pic: kindIcon(q.resource), title: `${q.level} on ${q.resource.name}`, sub: [q.mine ? '' : q.user.name, q.reason, ago(q.created_at)].filter(Boolean).join(' · '), end: chip(q.status), act: 'Open', text: `request ${q.id}`, run: () => go(`/requests/${q.id}`) }))],
    ['Workspaces', workspaces.map((p) => ({ pic: letterPic(p), title: p.name, sub: p.note, end: stageTag(p), act: p.id === now?.id ? 'Open' : 'Switch', text: `workspace ${p.stage}`, run: () => (p.id === now?.id ? go(`/workspaces/${p.id}`) : showSpace(p.id)) }))],
    ['Go to', PAGES],
  ];
  return { start: [last.length ? ['Recent use', last] : ['You can request', found[1][1].slice(0, 5)], ['Go to', PAGES]], found };
}

const EACH = 8;
/** Every word has to fit somewhere. A name that starts with it comes first, then a name with it in it. */
function look(all, words) {
  const near = (x) => { const t = x.title.toLowerCase(); return t.startsWith(words[0]) ? 0 : words.every((w) => t.includes(w)) ? 1 : 2; };
  const fits = (x) => { const t = `${x.title} ${x.sub} ${x.text}`.toLowerCase(); return words.every((w) => t.includes(w)); };
  return all.map(([name, list]) => { const l = list.filter(fits).sort((a, b) => near(a) - near(b)); return [name, l.slice(0, EACH), l.length]; }).filter(([, list]) => list.length);
}
const marked = (text, words) => {
  if (!words.length || !text) return text;
  const any = [...words].sort((a, b) => b.length - a.length).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|');
  return String(text).split(new RegExp(`(${any})`, 'gi')).map((s, i) => (i % 2 ? html`<mark>${s}</mark>` : s));
};

// ------------------------------------------------------------------ the popup
export function openSearch() {
  if ($('dialog[open]')) return;
  closePopup();
  const me = user().id;
  if (had?.me !== me) had = null;
  let words = [], at = 0, rows = [];
  const m = modal(html`<div class="find-in">${ic('search')}<input type="text" role="combobox" aria-expanded="true" aria-controls="found" aria-autocomplete="list" aria-label="Search" placeholder="Search by name, kind, workspace or request" autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="go" autofocus><button type="button" data-close aria-label="Close"><kbd>esc</kbd></button></div>
    <div class="found" id="found" role="listbox" aria-label="Results"></div>
    <footer class="find-f"><span><kbd>↑</kbd><kbd>↓</kbd>Move</span><span><kbd>↵</kbd>Choose</span><span class="n" role="status"></span></footer>`, { cls: 'palette', label: 'Search' });
  const input = $('input', m.el), box = $('.found', m.el);
  const point = (i, scroll = true) => {
    at = i;
    $$('.hit', box).forEach((x, n) => x.setAttribute('aria-selected', n === at));
    input.setAttribute('aria-activedescendant', rows.length ? `hit-${at}` : '');
    // The first one brings the title above it along.
    if (scroll) { if (at) $(`#hit-${at}`, box)?.scrollIntoView({ block: 'nearest' }); else box.scrollTop = 0; }
  };
  const paint = () => {
    if (!had) { box.innerHTML = String(html`<p class="none">Loading</p>`); return; }
    const { start, found } = groups(had.data), list = words.length ? look(found, words) : start.filter(([, l]) => l.length);
    rows = list.flatMap(([, l]) => l);
    let n = 0;
    box.innerHTML = String(html`${rows.length ? list.map(([name, l]) => html`<div role="group" aria-label="${name}"><h4>${name}</h4>${l.map((x) => html`<div class="hit" role="option" id="hit-${n}" data-n="${n++}" aria-selected="false">${x.pic}<div><b>${marked(x.title, words)}</b>${x.sub ? html`<small>${marked(x.sub, words)}</small>` : ''}</div>${x.end ? html`<span class="end">${x.end}</span>` : ''}<span class="do">${x.act}${ic('chevron')}</span></div>`)}</div>`)
      : html`<div class="none"><b>Nothing fits “${input.value.trim()}”</b><p>Try a name, a kind like PostgreSQL, or a workspace.</p></div>`}`);
    const all = list.reduce((sum, [, l, of]) => sum + (of ?? l.length), 0);
    $('.find-f .n', m.el).textContent = !words.length ? '' : all > rows.length ? `${rows.length} of ${all}. Type more to narrow it down` : `${all} found`;
    point(Math.min(at, Math.max(0, rows.length - 1)), false);
  };
  const choose = (i) => { const x = rows[i]; if (x) { m.close(); x.run(); } };
  input.addEventListener('input', () => { words = input.value.toLowerCase().split(/\s+/).filter(Boolean); at = 0; paint(); box.scrollTop = 0; });
  input.addEventListener('keydown', (e) => {
    if (e.isComposing) return;
    const to = { ArrowDown: at + 1, ArrowUp: at - 1 }[e.key];
    if (to !== undefined && rows.length) { e.preventDefault(); point((to + rows.length) % rows.length); }
    if (e.key === 'Enter') { e.preventDefault(); choose(at); }
  });
  on(box, 'click', '.hit', (_, x) => choose(+x.dataset.n));
  on(box, 'pointermove', '.hit', (_, x) => { if (+x.dataset.n !== at) point(+x.dataset.n, false); });
  // Something typed here is nothing to lose, so a click outside closes it.
  m.el.addEventListener('click', (e) => { if (e.target === m.el) m.close(); });
  paint();
  load().then((data) => { had = { me, data }; if (m.el.isConnected) paint(); }, (e) => { if (!had && m.el.isConnected) box.innerHTML = String(html`<p class="none">${e.message}</p>`); });
}
