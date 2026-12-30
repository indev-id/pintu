// pintu: the web page. Where everything starts: which page is shown, what is around it, and hearing about changes.
import { html, raw, $, $$, on, post, api, ApiError, store, logoHtml, loading, toast, avatar, ic, seg, cap } from './lib.js';
import { menu, closePopup } from './ui.js';
import { changed, throttle, isBusy } from './live.js';
import { S, SECTIONS, user, isAdmin, overseer, seesAll, showLook, know, whoAmI, page, empty } from './common.js';
import { credit, unreachable, viewLogin, viewSetup, viewJoin, viewEnroll } from './signin.js';
import { viewHome, viewMine } from './home.js';
import { viewRequest, viewHistory } from './requests.js';
import { viewResources, viewResource } from './resources.js';
import { viewMetrics } from './metrics.js';
import { viewAccess } from './access.js';
import { viewRecordings, viewRecording } from './recordings.js';
import { viewAudit } from './audit.js';
import { viewRules } from './rules.js';
import { viewAgents, viewNew, viewGuard, viewGuardKind } from './agents.js';
import { viewTeam, viewPerson } from './team.js';
import { viewSettings } from './settings.js';
import { viewProfile } from './profile.js';
import { viewCli } from './connect.js';
import { viewAssistants } from './assistants.js';
import { searchButton, openSearch } from './search.js';
import { viewWorkspaces, viewWorkspace, spaceButton, spaceMenu } from './workspaces.js';

// ------------------------------------------------------------------ theme
const prefersLight = matchMedia('(prefers-color-scheme: light)');
const theme = () => store.get('pintu-theme') || 'dark';
const applyTheme = () => { const t = theme(); document.documentElement.dataset.theme = t === 'system' ? (prefersLight.matches ? 'light' : 'dark') : t; };
prefersLight.addEventListener('change', applyTheme);
document.documentElement.classList.toggle('mini', store.get('pintu-sidebar') === 'mini');

// ------------------------------------------------------------------ which page
const EVERYONE = [
  ['/resources/:id', viewResource], ['/workspaces', viewWorkspaces], ['/workspaces/:id', viewWorkspace], ['/requests/history', viewHistory],
  ['/requests/:id', viewRequest], ['/recordings', viewRecordings], ['/recordings/:id', viewRecording], ['/profile', viewProfile], ['/cli', viewCli], ['/assistants', viewAssistants],
];
/** Only in the admin panel. */
const OVERSEERS = [['/resources', viewResources], ['/requests', viewHistory], ['/metrics', viewMetrics], ['/access', viewAccess], ['/audit', viewAudit], ['/rules', viewRules], ['/agents', viewAgents], ['/team', viewTeam], ['/team/:id', viewPerson]];
const ADMINS = [['/settings', viewSettings], ['/agents/new', viewNew], ['/agents/guard', viewGuard], ['/agents/guard/*kind', viewGuardKind]];
/** The team view has these two on its start page. */
const onHome = (tab) => (x) => { history.replaceState(history.state, '', `/#${tab}`); return viewMine(x); };
const TEAM = [['/resources', onHome('request')], ['/requests', onHome('requests')]];
const routes = () => [['/', seesAll() ? viewHome : viewMine], ...EVERYONE, ...(seesAll() ? OVERSEERS : TEAM), ...(isAdmin() ? ADMINS : [])];

const fits = (part, value) => (part.startsWith(':') ? /^\d+$/.test(value) : part.startsWith('*') ? /^[a-z0-9]+$/.test(value) : part === value);
const matches = (pattern, b) => { const a = pattern.split('/'); return a.length === b.length && a.every((s, i) => fits(s, b[i])); };
/** The page for an address, and what the address says: /team/:id takes a number, *kind a word. */
function match(path) {
  const b = path.replace(/(.)\/$/, '$1').split('/'), found = routes().find(([pattern]) => matches(pattern, b));
  if (found) return { view: found[1], params: Object.fromEntries(found[0].split('/').map((s, i) => [s, b[i]]).filter(([s]) => /^[:*]/.test(s)).map(([s, v]) => [s.slice(1), v])) };
  const elsewhere = overseer() && !seesAll() && (user().role === 'admin' ? [...OVERSEERS, ...ADMINS] : OVERSEERS).some(([pattern]) => matches(pattern, b));
  const what = elsewhere ? empty('shield', 'This is in the admin panel', 'You are in the team view, where people ask, give and connect.', html`<button type="button" class="btn primary" data-look="panel" data-to="${path + location.search}">Open the admin panel</button>`)
    : problem('search', 'Not found', 'There is nothing at this address, or it is not for you.');
  return { view: ({ root }) => { root.innerHTML = String(page(what)); }, params: {} };
}
const problem = (icon, title, text) => empty(icon, title, text, html`<a class="btn" href="/">Back to the start</a>`);

// Every page in the history keeps where it was scrolled to, so going back shows the same place again.
history.scrollRestoration = 'manual';
const places = new Map();
let here = history.state?.key ?? 0, last = here;
const leave = () => places.set(here, scrollY);
function go(path) {
  leave(); here = ++last;
  history.pushState({ key: here }, '', path);
  render(0);
}
addEventListener('popstate', (e) => { leave(); here = e.state?.key ?? 0; render(places.get(here) || 0); });
addEventListener('pagehide', () => history.replaceState({ ...history.state, y: scrollY }, ''));
addEventListener('pintu:go', (e) => go(e.detail));
document.addEventListener('click', (e) => {
  const a = e.target.closest('a[href]');
  if (!a || e.defaultPrevented || a.target || a.hasAttribute('download') || e.metaKey || e.ctrlKey || e.shiftKey || e.button || !/^\/(?!\/|api\/|static\/)/.test(a.getAttribute('href'))) return;
  e.preventDefault(); $('.side')?.classList.remove('open'); go(a.getAttribute('href'));
});

let cleanup = null, turn = 0, goal = null;
/** Show the page for this address, `y` far down. `moved` says whether someone just came here. */
async function render(y, moved = true) {
  // Workspaces were called projects before 0.3, and old messages still link there.
  if (/^\/projects(\/|$)/.test(location.pathname)) history.replaceState(history.state, '', location.pathname.replace('projects', 'workspaces') + location.search);
  const mine = ++turn;
  goal = y;
  closePopup(); cleanup?.(); cleanup = null;
  $$('dialog[open]').forEach((d) => d.close());
  if (location.pathname === '/join') return viewJoin();
  if (S.me.setup) return viewSetup();
  if (!user()) { stopEvents(); return viewLogin(); }
  if (S.me.enroll) return viewEnroll();
  shell(); paintNav(); startEvents(); refreshMe();
  const { view, params } = match(location.pathname), old = $('#view'), root = old.cloneNode(false);
  old.replaceWith(root);
  root.innerHTML = String(page(loading()));
  try {
    const stop = (await view({ root, params })) || null;
    if (mine === turn) cleanup = stop; else return stop?.();
  } catch (e) {
    if (!(e instanceof ApiError)) console.error(e);
    if (mine !== turn) return;
    root.innerHTML = String(page(problem('alert', e.status === 404 ? 'Not found' : 'Something went wrong', e.message)));
  }
  paintCount();
  scrollTo(0, y); goal = null;
  if (!moved) return;
  // So a screen reader says where it is now, and the keyboard goes on from the top of the new page.
  const h1 = $('h1', root), a = document.activeElement;
  if (h1 && !root.contains(a) && !a?.closest('dialog')) { h1.tabIndex = -1; h1.focus({ preventScroll: true }); }
}

// ------------------------------------------------------------------ hearing about changes
let events = null, lost = null, retry = null, heard = false;
function startEvents() {
  if (events || document.hidden || !user() || S.me.enroll) return;
  events = new EventSource('/api/events');
  events.onopen = () => {
    clearTimeout(lost); lost = null; $('#offline')?.remove();
    // Whatever happened while nobody listened.
    if (heard) { changed(); refreshMe(); }
    heard = true;
  };
  events.onmessage = () => { changed(); refreshMe(); };
  events.onerror = () => {
    lost ??= setTimeout(() => $('.main')?.insertAdjacentHTML('afterbegin', String(html`<div id="offline" role="status">${ic('alert')}<span>Connection lost. This page may be old. Trying to reconnect.</span></div>`)), 6000);
    // The browser gives up after an answer like "not signed in", so find out what is wrong and try again.
    if (events?.readyState === EventSource.CLOSED) { events = null; clearTimeout(retry); retry = setTimeout(startEvents, 5000); refreshMe(); }
  };
}
function stopEvents() { events?.close(); events = null; clearTimeout(lost); clearTimeout(retry); lost = null; heard = false; }
document.addEventListener('visibilitychange', () => { if (!document.hidden && user()) { startEvents(); changed(); refreshMe(); } });

function paintCount() {
  const n = S.me.todo || 0, title = $('#view h1')?.textContent;
  $$('.todo-n').forEach((x) => { x.textContent = n > 99 ? '99+' : n || ''; x.hidden = !n; x.setAttribute('aria-label', `${n} waiting for you`); });
  document.title = [`${n ? `(${n}) ` : ''}${title || S.me.site_name}`, title && S.me.site_name].filter(Boolean).join(' · ');
}
/** Everything that decides how the page around the pages looks. */
const looks = (me) => [me.user?.id, me.user?.role, me.user?.name, me.user?.two_factor, me.enroll, me.site_name, me.base_url, me.manages, JSON.stringify(me.spaces), me.faces?.[me.user?.id]].join('\n');
/** Who is here and what waits for them. Someone may have changed their role, or signed them out. */
const refreshMe = throttle(async () => {
  if (!user()) return true;
  const me = await api('/me').catch(() => null);
  if (!me || !user()) return true;
  if (!me.user) { signedOut(); return true; }
  const same = looks(me) === looks(S.me);
  if (!same && isBusy(document.body)) return false;
  know(me);
  if (same) paintCount(); else again();
  return true;
}, 300);
function signedOut() {
  if (!user()) return;
  S.me = { ...S.me, user: null }; again(); toast('You were signed out', 'err');
}
/** Draw everything anew, also what is around the page, and stay at the same place. */
function again() {
  const y = goal ?? scrollY;
  $('.shell')?.remove();
  render(y, false);
}
addEventListener('pintu:unauthorized', signedOut);
addEventListener('pintu:again', again);

// ------------------------------------------------------------------ around the page
/** The team view has one line on top. The admin panel has a menu on the side. */
const simple = () => !seesAll();
const waits = html`<span class="count todo-n" hidden></span>`;
function shell() {
  const now = $('.shell');
  if (now?.classList.contains('simple') === simple()) return;
  const u = user(), brand = html`<a class="brand" href="/" aria-label="Home">${logoHtml()}</a>`;
  const account = html`<button class="acct" id="acct" aria-label="Account, ${u.name}" aria-haspopup="menu" aria-expanded="false">${avatar(u.name, u.id)}<span class="who"><b>${u.name}</b><small>${cap(u.role)}</small></span>${ic('updown')}</button>`;
  const main = html`<div class="main"><main id="view"></main>${credit()}</div>`;
  const panel = overseer() ? html`<button type="button" class="btn to-panel" data-look="panel" title="Set up and look after pintu">${ic('shield')}<span>Admin panel</span></button>` : '';
  const team = html`<button type="button" class="to-team" data-look="team" title="Ask, give, decide and connect">${ic('swap')}<span>Team view</span>${waits}</button>`;
  document.body.innerHTML = String(simple() ? html`<div class="shell simple"><header class="top"><div>${brand}${spaceButton()}${searchButton()}${panel}${account}</div></header>${main}</div>`
    : html`<div class="shell"><aside class="side"><div class="side-h">${brand}<button type="button" class="icon-btn" data-fold aria-label="Fold the sidebar">${ic('sidebar')}</button></div><nav class="nav" aria-label="Main"></nav><div class="foot">${team}${account}</div></aside><div class="scrim"></div>${main}</div>`);
  $('#acct').onclick = (e) => accountMenu(e.currentTarget);
  if (simple()) {
    $('#search').onclick = openSearch;
    on($('.top'), 'click', '#space', (_, b) => spaceMenu(b));
    return;
  }
  on($('.main'), 'click', '[data-menu]', () => $('.side').classList.add('open'));
  $('.scrim').onclick = () => $('.side').classList.remove('open');
  $('[data-fold]').onclick = () => store.set('pintu-sidebar', document.documentElement.classList.toggle('mini') ? 'mini' : 'full');
}
document.addEventListener('keydown', (e) => {
  if (!$('.shell.simple')) return;
  const typing = e.target.closest?.('input, textarea, select, [contenteditable]'), k = (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'k';
  if (k || (e.key === '/' && !typing)) { e.preventDefault(); openSearch(); }
});
function accountMenu(b) {
  const p = menu(b, [
    html`<div class="id"><b>${user().name}</b><small>${user().email}</small></div>`, '-',
    { label: 'Profile', icon: 'user', href: '/profile' }, { label: 'Connect a computer', icon: 'terminal', href: '/cli' }, { label: 'AI assistants', icon: 'bot', href: '/assistants' },
    overseer() ? { label: simple() ? 'Admin panel' : 'Team view', icon: simple() ? 'shield' : 'swap', act: () => showLook(simple() ? 'panel' : 'team') } : null,
    html`<div class="line"><span>Theme</span>${seg('theme', 'Theme', [['light', 'Light'], ['dark', 'Dark'], ['system', 'Auto']], theme())}</div>`, '-',
    { label: 'Sign out', icon: 'logout', act: async () => { await post('/auth/logout'); location.href = '/'; } },
  ], simple() ? {} : { side: 'top', align: 'start', match: true });
  if (p) on(p.el, 'change', '[name=theme]', (_, i) => { store.set('pintu-theme', i.value); applyTheme(); });
}
function paintNav() {
  if (simple()) { const b = $('#space'); if (b) b.outerHTML = String(spaceButton()); return; }
  const link = (href) => {
    const [, icon, label, h] = SECTIONS.find(([p]) => p === href), at = href === '/' ? location.pathname === '/' : location.pathname.startsWith(href);
    return html`<a href="${href}" id="nav-${href.slice(1) || 'home'}" title="${label}" class="h${h} ${at ? 'on' : ''}" ${raw(at ? 'aria-current="page"' : '')}>${ic(icon)}<span class="t">${label}</span></a>`;
  };
  const group = (title, list) => html`<h2><span>${title}</span></h2>${list.map(link)}`;
  $('.nav').innerHTML = String(html`${['/', '/requests', '/resources', '/workspaces'].map(link)}${group('Oversight', ['/metrics', '/access', '/recordings', '/audit'])}${group('Setup', ['/rules', '/agents', '/team', ...(isAdmin() ? ['/settings'] : [])])}`);
  paintCount();
}

// ------------------------------------------------------------------ start
(async function boot() {
  try { await whoAmI(); } catch {
    S.me = {};
    unreachable();
    return void setTimeout(boot, 5000);
  }
  document.title = S.me.site_name;
  document.body.innerHTML = '';
  render(history.state?.y ?? 0, false);
})();
