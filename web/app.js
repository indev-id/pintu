// pintu: the web page. Where everything starts: which page is shown, what is around it, and hearing about changes.
import { html, raw, $, $$, on, post, api, ApiError, store, logoHtml, loading, toast, avatar, ic, seg, cap } from './lib.js';
import { menu, closePopup } from './ui.js';
import { changed, throttle, isBusy } from './live.js';
import { S, SECTIONS, user, isAdmin, seesAll, whoAmI, page, empty } from './common.js';
import { credit, unreachable, viewLogin, viewSetup, viewJoin, viewEnroll } from './signin.js';
import { viewHome, viewMine } from './home.js';
import { viewRequests, viewRequest, viewHistory } from './requests.js';
import { viewResources, viewResource } from './resources.js';
import { viewProjects, viewProject } from './projects.js';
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

// ------------------------------------------------------------------ theme
const prefersLight = matchMedia('(prefers-color-scheme: light)');
const theme = () => store.get('pintu-theme') || 'dark';
const applyTheme = () => { const t = theme(); document.documentElement.dataset.theme = t === 'system' ? (prefersLight.matches ? 'light' : 'dark') : t; };
prefersLight.addEventListener('change', applyTheme);
document.documentElement.classList.toggle('mini', store.get('pintu-sidebar') === 'mini');

// ------------------------------------------------------------------ which page
const EVERYONE = [
  ['/resources', viewResources], ['/resources/:id', viewResource], ['/projects', viewProjects], ['/projects/:id', viewProject], ['/requests', viewRequests], ['/requests/history', viewHistory],
  ['/requests/:id', viewRequest], ['/recordings', viewRecordings], ['/recordings/:id', viewRecording], ['/profile', viewProfile], ['/cli', viewCli],
];
const OVERSEERS = [['/metrics', viewMetrics], ['/access', viewAccess], ['/audit', viewAudit], ['/rules', viewRules], ['/agents', viewAgents], ['/team', viewTeam], ['/team/:id', viewPerson]];
const ADMINS = [['/settings', viewSettings], ['/agents/new', viewNew], ['/agents/guard', viewGuard], ['/agents/guard/*kind', viewGuardKind]];
const routes = () => [['/', seesAll() ? viewHome : viewMine], ...EVERYONE, ...(seesAll() ? OVERSEERS : []), ...(isAdmin() ? ADMINS : [])];

const fits = (part, value) => (part.startsWith(':') ? /^\d+$/.test(value) : part.startsWith('*') ? /^[a-z0-9]+$/.test(value) : part === value);
/** The page for an address, and what the address says: /team/:id takes a number, *kind a word. */
function match(path) {
  const b = path.replace(/(.)\/$/, '$1').split('/');
  for (const [pattern, view] of routes()) {
    const a = pattern.split('/');
    if (a.length === b.length && a.every((s, i) => fits(s, b[i]))) return { view, params: Object.fromEntries(a.map((s, i) => [s.slice(1), b[i]]).filter((_, i) => /^[:*]/.test(a[i]))) };
  }
  return { view: ({ root }) => { root.innerHTML = String(page(problem('search', 'Not found', 'There is nothing at this address, or it is not for you.'))); }, params: {} };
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
  const n = S.me.todo || 0, badge = $('#nav-requests .count'), title = $('#view h1')?.textContent;
  if (badge) { badge.textContent = n > 99 ? '99+' : n || ''; badge.hidden = !n; badge.setAttribute('aria-label', `${n} waiting for you`); }
  document.title = [`${n ? `(${n}) ` : ''}${title || S.me.site_name}`, title && S.me.site_name].filter(Boolean).join(' · ');
}
/** Everything that decides how the page around the pages looks. */
const looks = (me) => [me.user?.id, me.user?.role, me.user?.name, me.user?.two_factor, me.enroll, me.site_name, me.base_url].join('\n');
/** Who is here and what waits for them. Someone may have changed their role, or signed them out. */
const refreshMe = throttle(async () => {
  if (!user()) return true;
  const me = await api('/me').catch(() => null);
  if (!me || !user()) return true;
  if (!me.user) { signedOut(); return true; }
  const same = looks(me) === looks(S.me);
  if (!same && isBusy(document.body)) return false;
  S.me = me;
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
/** Members ask, connect and sometimes decide. They get one line on top instead of a sidebar full of things. */
const simple = () => !seesAll();
function shell() {
  if ($('.shell')) return;
  const u = user(), brand = html`<a class="brand" href="/" aria-label="Home">${logoHtml()}</a>`, nav = html`<nav class="nav" aria-label="Main"></nav>`;
  const account = html`<button class="acct" id="acct" aria-label="Account, ${u.name}" aria-haspopup="menu" aria-expanded="false">${avatar(u.name, u.id)}<span class="who"><b>${u.name}</b><small>${cap(u.role)}</small></span>${ic('updown')}</button>`;
  const main = html`<div class="main"><main id="view"></main>${credit()}</div>`;
  document.body.innerHTML = String(simple() ? html`<div class="shell simple"><header class="top"><div>${brand}${nav}${account}</div></header>${main}</div>`
    : html`<div class="shell"><aside class="side"><div class="side-h">${brand}<button type="button" class="icon-btn" data-fold aria-label="Fold the sidebar">${ic('sidebar')}</button></div>${nav}<div class="foot">${account}</div></aside><div class="scrim"></div>${main}</div>`);
  $('#acct').onclick = (e) => accountMenu(e.currentTarget);
  if (simple()) return;
  on($('.main'), 'click', '[data-menu]', () => $('.side').classList.add('open'));
  $('.scrim').onclick = () => $('.side').classList.remove('open');
  $('[data-fold]').onclick = () => store.set('pintu-sidebar', document.documentElement.classList.toggle('mini') ? 'mini' : 'full');
}
function accountMenu(b) {
  const p = menu(b, [
    html`<div class="id"><b>${user().name}</b><small>${user().email}</small></div>`, '-',
    { label: 'Profile', icon: 'user', href: '/profile' }, { label: 'Connect a computer', icon: 'terminal', href: '/cli' },
    html`<div class="line"><span>Theme</span>${seg('theme', 'Theme', [['light', 'Light'], ['dark', 'Dark'], ['system', 'Auto']], theme())}</div>`, '-',
    { label: 'Sign out', icon: 'logout', act: async () => { await post('/auth/logout'); location.href = '/'; } },
  ], simple() ? {} : { side: 'top', align: 'start', match: true });
  if (p) on(p.el, 'change', '[name=theme]', (_, i) => { store.set('pintu-theme', i.value); applyTheme(); });
}
function paintNav() {
  const link = (href) => {
    const [, icon, label, h] = SECTIONS.find(([p]) => p === href), at = href === '/' ? location.pathname === '/' : location.pathname.startsWith(href);
    return html`<a href="${href}" id="nav-${href.slice(1) || 'home'}" title="${label}" class="h${h} ${at ? 'on' : ''}" ${raw(at ? 'aria-current="page"' : '')}>${ic(icon)}<span class="t">${label}</span><span class="count" hidden></span></a>`;
  };
  const group = (title, list) => html`<h2><span>${title}</span></h2>${list.map(link)}`;
  $('.nav').innerHTML = String(simple() ? html`${['/', '/requests'].map(link)}`
    : html`${['/', '/requests', '/resources', '/projects'].map(link)}${group('Oversight', ['/metrics', '/access', '/recordings', '/audit'])}${group('Setup', ['/rules', '/agents', '/team', ...(isAdmin() ? ['/settings'] : [])])}`);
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
