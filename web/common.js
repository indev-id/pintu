// pintu: what every page shares: who is here, words and pictures for things, and the parts that a page is made of.
import { html, raw, on, api, del, dur, avatar, ic, cap, hue, confirmDialog, toast } from './lib.js';
import { changed, repaint } from './live.js';

// ------------------------------------------------------------------ who is here
export const S = { me: null };
export const user = () => S.me?.user;
export const isAdmin = () => user()?.role === 'admin';
/** Admins and auditors. Members only see what is theirs. */
export const seesAll = () => ['admin', 'auditor'].includes(user()?.role);
export async function whoAmI() { S.me = await api('/me'); }
/** Go to another page here. The router in app.js listens. */
export const go = (path) => dispatchEvent(new CustomEvent('pintu:go', { detail: path }));
/** Make the whole page again, after something about the person or this pintu changed. */
export async function startOver() { await whoAmI(); dispatchEvent(new Event('pintu:again')); }

// ------------------------------------------------------------------ words
export const plural = (n, w, many = `${w}s`) => `${n} ${n === 1 ? w : many}`;
export const people = (n) => plural(n, 'person', 'people');
export const firstName = (u) => u.name.split(' ')[0];
export const minutes = (m) => {
  if (m == null) return 'No end';
  const parts = [[Math.floor(m / 1440), 'day'], [Math.floor((m % 1440) / 60), 'hour'], [m % 60, 'minute']].filter(([n]) => n);
  return parts.map(([n, w]) => plural(n, w)).join(' ') || '0 minutes';
};
export const left = (ts) => (ts == null ? 'No end' : ts <= Date.now() ? 'Over' : `${dur(ts - Date.now())} left`);
/** Less than a quarter of an hour left. */
export const soonOver = (ts) => ts != null && ts - Date.now() < 900000;
export const bytes = (n) => {
  if (n < 1024) return `${n} B`;
  const [size, unit, digits] = n < 1048576 ? [1024, 'KB', 0] : n < 1073741824 ? [1048576, 'MB', 1] : [1073741824, 'GB', 1];
  return `${(n / size).toFixed(digits)} ${unit}`;
};
/** What to type to use something. */
export const command = (r, level) => {
  if (r.kind === 'ssh') return `pintu ssh ${level}@${r.name}`;
  if (r.kind === 'logs') return `pintu logs ${r.name} -f`;
  return `pintu connect ${r.name}${level && r.kind !== 'tcp' ? ` --level ${level}` : ''}`;
};

// ------------------------------------------------------------------ pictures
/** What pintu can guard: [name, icon, color]. */
const KINDS = {
  ssh: ['Linux server', 'terminal', 4], postgres: ['PostgreSQL', 'database', 0], mysql: ['MySQL', 'database', 6], mongodb: ['MongoDB', 'database', 5],
  redis: ['Redis', 'zap', 3], logs: ['Logs', 'file', 1], s3: ['Amazon S3', 'folder', 5], tcp: ['Port', 'link', 7],
};
/** What has a logo in /static/logos. */
const BRANDS = {
  ssh: 'Linux', postgres: 'PostgreSQL', mysql: 'MySQL', mariadb: 'MariaDB', mongodb: 'MongoDB', redis: 'Redis', valkey: 'Valkey',
  s3: 'Amazon S3', r2: 'Cloudflare R2', b2: 'Backblaze B2', spaces: 'DigitalOcean Spaces', minio: 'MinIO', silo: 'Silo',
  slack: 'Slack', apple: 'macOS', windows: 'Windows',
};
export const brand = (name, cls = '') => html`<span class="klogo ${cls}" title="${BRANDS[name]}"><img src="/static/logos/${name}.svg" alt=""></span>`;
export const kindName = (r) => (r.brand && r.brand !== r.kind && BRANDS[r.brand]) || KINDS[r.kind]?.[0] || r.kind;
export const kindIcon = (r) => {
  const name = r.brand || r.kind, [, icon, h] = KINDS[r.kind] || ['', 'server', 0];
  return BRANDS[name] ? brand(name) : html`<span class="klogo plain h${h}" title="${kindName(r)}">${ic(icon)}</span>`;
};
/** Goes with everything that a session there is recorded. */
export const recordedTag = (r) => (r.recorded ? html`<span class="tag h6" title="What people do there is recorded">${ic('terminal')}Recorded</span>` : '');
/** A project or a team: its first letter, always in the same color. */
export const letterPic = (x) => html`<span class="pic h${hue(x.name)}" title="${x.name}">${x.name.slice(0, 1).toUpperCase()}</span>`;
/** A picture made of an icon, for what has neither a face nor a logo. */
export const iconPic = (icon, h = 'gray') => html`<span class="pic ${h}">${ic(icon)}</span>`;
/** What is asked for, and who asks: the logo with the person on its corner. */
export const stackIcon = (r) => html`<span class="stackic">${kindIcon(r.resource)}${avatar(r.user.name, r.user.id)}</span>`;
export const person = (u, sub = u.email) => html`<span class="who-c">${avatar(u.name, u.id, 'sm')}<span><b>${u.name}</b>${sub ? html`<small>${sub}</small>` : ''}</span></span>`;
/** The same, as a link for those who may look at others. */
export const who = (u, sub = u.email) => (seesAll() ? html`<a class="who-l" href="/team/${u.id}">${person(u, sub)}</a>` : person(u, sub));
/** A few of many, next to each other. */
export const faces = (list, max = 5) => html`<span class="avs">${list.slice(0, max).map((u) => avatar(u.name, u.id, 'sm'))}${list.length > max ? html`<span class="avatar sm none">+${list.length - max}</span>` : ''}</span>`;
export const logos = (list, max = 5) => html`<span class="lgs" title="${list.map((r) => r.name).join(', ')}">${list.slice(0, max).map(kindIcon)}${list.length > max ? html`<span class="klogo plain gray">+${list.length - max}</span>` : ''}</span>`;
export const thing = (r) => html`<a class="who-c" href="/resources/${r.id}">${kindIcon(r)}<b>${r.name}</b></a>`;
export const levelTag = (level) => html`<span class="tag h${hue(level)}">${level}</span>`;
const TONE = { pending: 'identified', approved: 'ok', denied: 'critical' };
export const chip = (s) => html`<span class="chip ${TONE[s] || ''}">${cap(s)}</span>`;

// ------------------------------------------------------------------ the parts of a page
export const SECTIONS = [
  ['/resources', 'database', 'Resources', 0], ['/projects', 'folder', 'Projects', 6], ['/requests', 'inbox', 'Requests', 2], ['/metrics', 'chart', 'Metrics', 3],
  ['/access', 'key', 'Access', 5], ['/recordings', 'terminal', 'Recordings', 6], ['/audit', 'list', 'Audit log', 1], ['/rules', 'shield', 'Approval rules', 7], ['/agents', 'server', 'Agents', 4],
  ['/team', 'users', 'Team', 2], ['/settings', 'settings', 'Settings', 0], ['/profile', 'user', 'Profile', 0], ['/cli', 'terminal', 'Command line', 0],
  ['/', 'dashboard', 'Home', 0],
];
export const section = () => SECTIONS.find(([p]) => location.pathname.startsWith(p));
/** A whole page: the bar on top with where you are and what you can do, and then `inner`. */
export const page = (inner, trail = [], actions = '') => {
  const [href, icon, label, h] = section();
  const at = trail.length ? html`<a href="${href}">${label}</a>${trail.map((t) => html`<i>/</i><span aria-current="page">${t}</span>`)}` : html`<span aria-current="page">${label}</span>`;
  return html`<div class="page"><div class="bar"><button type="button" class="icon-btn" data-menu aria-label="Menu">${ic('menu')}</button>
    ${trail.length ? html`<a class="icon-btn to-parent" href="${href}" aria-label="Back">${ic('back')}</a>` : ''}<span class="bi h${h}">${ic(icon)}</span>
    <nav class="trail" aria-label="Where you are">${at}</nav>${actions ? html`<div class="actions">${actions}</div>` : ''}</div>${inner}</div>`;
};
export const head = (title, sub = '') => html`<header class="ph"><h1>${title}</h1>${sub ? html`<p>${sub}</p>` : ''}</header>`;
/** The top of a page about one thing or one person. */
export const bigHead = (pic, title, sub, end = '') => html`<header class="ph big">${pic}<div><h1>${title}</h1><p>${sub}</p></div>${end ? html`<div class="end">${end}</div>` : ''}</header>`;
export const secHead = (title, sub = '', end = '') => html`<div class="sec-h"><h2>${title}</h2>${sub ? html`<p>${sub}</p>` : ''}${end ? html`<div class="end">${end}</div>` : ''}</div>`;
export const empty = (icon, title, text, end = '') => html`<div class="empty"><span class="glyph">${ic(icon)}</span><h3>${title}</h3><p>${text}</p>${end}</div>`;
/**
 * Tabs that switch a part of the page. `names` has what each is called in the address, so a link can open one: { now: '', old: 'earlier' }.
 * Gives back { at } for the one that is open, and { draw } for a list of [key, label, how many].
 */
export function tabs(root, names) {
  const keys = Object.keys(names), asked = location.hash.slice(1);
  let at = keys.find((k) => names[k] && names[k] === asked) || keys[0];
  on(root, 'click', '[data-tab]', (_, b) => {
    at = b.dataset.tab;
    history.replaceState(history.state, '', location.pathname + location.search + (names[at] && `#${names[at]}`));
    repaint(root);
  });
  return {
    at: () => at,
    draw: (list) => html`<div class="tabs" role="tablist">${list.map(([k, label, n]) => html`<button type="button" role="tab" aria-selected="${at === k}" class="${at === k ? 'on' : ''}" data-tab="${k}">${label}<small>${n || ''}</small></button>`)}</div>`,
  };
}
/** A button that only admins get. */
export const adminButton = (label, attr, { icon = 'plus', cls = 'primary' } = {}) => (isAdmin() ? html`<button type="button" class="btn ${cls}" ${raw(attr)}>${ic(icon)}${label}</button>` : '');
export const moreButton = (attr, about = '') => html`<button type="button" class="icon-btn" ${raw(attr)} aria-label="${about ? `More for ${about}` : 'More'}" aria-haspopup="menu">${ic('more')}</button>`;
export const table = (heads, rows) => html`<div class="tw-x"><table class="table"><thead><tr>${heads.map((h) => html`<th>${h}</th>`)}</tr></thead><tbody>${rows}</tbody></table></div>`;
export const note = (icon, text, cls = '') => html`<div class="note ${cls}">${ic(icon)}<span>${text}</span></div>`;
export const copyLine = (value, { label = '', what = label } = {}) => html`<div class="copyline">${label ? html`<small>${label}</small>` : ''}<code>${value}</code><button type="button" class="icon-btn" data-cp="${value}" aria-label="Copy ${what}">${ic('copy')}</button></div>`;

/** Ask first, then remove it. Says true when it is gone. */
export async function remove(path, { title, body, confirm = 'Remove' }) {
  if (!await confirmDialog({ title, body, confirm })) return false;
  try { await del(path); } catch (e) {
    // An agent that is away can't remove its temporary accounts anymore. Whoever takes it out has to know which stay behind.
    if (e.code !== 'leftovers') throw e;
    if (!await confirmDialog({ title: 'Some accounts are still there', body: e.message, confirm: 'Remove it anyway' })) return false;
    await del(`${path}?force=true`);
  }
  toast('Removed'); changed();
  return true;
}
