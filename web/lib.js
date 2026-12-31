// pintu: tiny helpers. No framework, no build step.
import { faceOf, faceSvg } from './faces.js';
import { LOGO } from './brand.js';

// ---------------------------------------------------------------- html
export class Raw { constructor(s) { this.s = s; } toString() { return this.s; } }
export const raw = (s) => new Raw(String(s ?? ''));
export const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const part = (v) => v == null || v === false ? '' : v instanceof Raw ? v.s : Array.isArray(v) ? v.map(part).join('') : esc(v);
/** Attributes from an object: { name: 'x', required: true }. Values are escaped, and what is false or missing is left out. */
export const attrs = (o) => raw(Object.entries(o).filter(([, v]) => v !== false && v != null).map(([k, v]) => (v === true ? k : `${k}="${esc(v)}"`)).join(' '));
/** Tagged template: interpolations are escaped unless wrapped in raw(). */
export function html(strings, ...vals) {
  let out = strings[0];
  for (let i = 0; i < vals.length; i++) out += part(vals[i]) + strings[i + 1];
  return new Raw(out);
}
export const $ = (s, r = document) => r.querySelector(s);
export const $$ = (s, r = document) => [...r.querySelectorAll(s)];
export function on(root, type, selector, fn) {
  root.addEventListener(type, (e) => {
    const t = e.target.closest(selector);
    if (t && root.contains(t)) fn(e, t);
  });
}

// ---------------------------------------------------------------- api
/** Browsers call every network problem "Failed to fetch", which helps nobody. */
export const reach = (...a) => fetch(...a).catch(() => { throw new ApiError("Can't reach pintu. Check your connection, then try again.", 0); });
export class ApiError extends Error { constructor(msg, status) { super(msg); this.status = status; } }
/** Someone closed the question for a code. Nothing went wrong, so nothing is said. */
export const STOPPED = -1;
/** Talks to the server. When it wants a one-time code, asks for one and tries again. */
export async function api(path, { method = 'GET', body, otp } = {}) {
  const res = await reach('/api' + path, {
    method,
    headers: { ...(body !== undefined ? { 'content-type': 'application/json' } : {}), ...(otp ? { 'x-pintu-otp': otp } : {}) },
    body: body !== undefined ? JSON.stringify(body) : undefined,
    credentials: 'same-origin',
  });
  let data = null;
  try { data = await res.json(); } catch { /* empty */ }
  if (res.ok) return data;
  if (data?.code === 'otp' && otp === undefined && !path.startsWith('/auth/login')) return askOtp(`${method} ${path}`, (code) => api(path, { method, body, otp: code }));
  if (res.status === 401 && !path.startsWith('/auth')) window.dispatchEvent(new Event('pintu:unauthorized'));
  const e = new ApiError(data?.error || `Request failed (${res.status})`, res.status);
  e.code = data?.code;
  throw e;
}
export const post = (path, body = {}, otp) => api(path, { method: 'POST', body, otp });
export const put = (path, body) => api(path, { method: 'PUT', body });
export const del = (path) => api(path, { method: 'DELETE' });

// ---------------------------------------------------------------- one-time codes
/** A code as boxes. Behind them is one ordinary input, so pasting, autofill and screen readers just work. */
export const codeInput = ({ name = 'otp', size = 6, letters = false, label = 'Code from your authenticator app', auto = true } = {}) => html`<span class="cbox"><input type="text" name="${name}" class="cin" data-size="${size}" ${raw(letters ? 'data-letters autocapitalize="characters" autocomplete="off"' : 'inputmode="numeric" autocomplete="one-time-code"')} ${raw(auto ? 'data-auto' : '')} maxlength="40" spellcheck="false" aria-label="${label}" required autofocus>
  <span class="cells" aria-hidden="true">${Array.from({ length: size }, (_, i) => html`<i class="${i ? '' : 'at'} ${i === size / 2 ? 'gap' : ''}"></i>`)}</span></span>`;
const paintCode = (i) => {
  const size = +i.dataset.size;
  const clean = i.dataset.letters !== undefined ? i.value.toUpperCase().replace(/[^A-Z0-9]/g, '') : i.value.replace(/\D/g, '');
  i.value = clean.slice(0, size);
  $$('.cells i', i.parentElement).forEach((c, n) => { c.textContent = i.value[n] || ''; c.classList.toggle('at', n === Math.min(i.value.length, size - 1)); });
};
on(document, 'input', '.cin', (_, i) => {
  i.parentElement.classList.remove('bad'); paintCode(i);
  // The last digit is the whole code, so there is nothing left to press.
  if (i.dataset.auto !== undefined && i.value.length === +i.dataset.size) i.form?.requestSubmit();
});
for (const e of ['focusin', 'click', 'keyup']) on(document, e, '.cin', (_, i) => i.setSelectionRange(i.value.length, i.value.length));
/** Say that a code was wrong, and let the person type again right away. */
export function wrongCode(form) {
  const i = $('.cin', form); if (!i) return;
  i.value = ''; paintCode(i); i.parentElement.classList.remove('bad'); void i.parentElement.offsetWidth; i.parentElement.classList.add('bad'); i.focus();
}
/** Codes change every half minute. Seeing when saves people from typing one that is just over. */
export const nextCode = () => html`<span class="next" data-next><i></i><span></span></span>`;
const countDown = () => $$('[data-next]').forEach((n) => {
  const left = 30 - Math.floor((Date.now() / 1000) % 30);
  n.style.setProperty('--p', left / 30); n.lastElementChild.textContent = `The next code comes in ${left} s`;
});
setInterval(countDown, 1000);
const DOING = [[/^POST \/requests/, 'approve this request'], [/^POST \/grants/, 'give someone access'], [/^POST \/access/, 'open this access'], [/^POST \/agents/, 'add an agent'], [/^DELETE \/agents/, 'remove this agent'], [/ \/rules/, 'change the approval rules'],
  [/^POST \/workspaces$/, 'make a workspace'], [/^DELETE \/workspaces\/\d+$/, 'remove this workspace'], [/ \/workspaces\/\d+\/members/, 'change who is in this workspace'], [/ \/workspaces/, 'change this workspace'], [/ \/teams/, 'change the teams'], [/^POST \/invites/, 'invite someone'],
  [/ \/users\/\d+\/reset/, 'reset this sign-in'], [/ \/users\/\d+\/confirm/, 'confirm this person'], [/^DELETE \/users/, 'remove this person'], [/ \/users/, 'change this role'], [/ \/settings/, 'change the settings'], [/^DELETE \/resources/, 'remove this resource'], [/ \/resources/, 'change who can have this'], [/ \/auth\/2fa/, 'move your authenticator app']];
/** Asks for a code and sends the same thing again with it. Stays open until the code is right. */
function askOtp(what, send) {
  return new Promise((resolve, reject) => {
    let over = false;
    const end = (f, x) => { over = true; f(x); m.close(); };
    const doing = DOING.find(([re]) => re.test(what))?.[1];
    const m = modal(html`<form class="ask"><span class="glyph">${ic('shield')}</span><h3>Confirm it's you</h3>
      <p>${doing ? html`To <b>${doing}</b>, enter` : 'Enter'} the code from your authenticator app.</p>
      ${codeInput()}<div class="err" role="alert"></div>${nextCode()}
      <div class="ask-f"><button class="btn primary">Confirm</button><button type="button" class="btn ghost" data-close>Cancel</button></div>
      <small>${what.startsWith('POST /access') ? 'Every use asks for a new code, so an open browser is never enough.' : "After this, pintu doesn't ask again for ten minutes."}</small></form>`,
    { cls: 'narrow', onClose: () => { if (!over) reject(new ApiError('', STOPPED)); } });
    countDown();
    const form = $('form', m.el), b = $('.btn.primary', form);
    form.onsubmit = async (e) => {
      e.preventDefault();
      if (b.disabled) return;
      $('.err', form).textContent = ''; b.disabled = true; b.classList.add('busy');
      // It can't be closed while the server works on it: the answer may be a password that is shown only once.
      m.hold(true);
      try { end(resolve, await send($('.cin', form).value)); } catch (x) {
        if (x.code !== 'otp') return end(reject, x);
        $('.err', form).textContent = x.message; wrongCode(form);
      } finally { b.disabled = false; b.classList.remove('busy'); m.hold(false); }
    };
  });
}

// Anything that failed without telling the person gets a message. 401 opens the sign-in dialog instead.
addEventListener('unhandledrejection', (e) => {
  if (!(e.reason instanceof ApiError)) return;
  e.preventDefault();
  if (!e.reason.shown && ![401, STOPPED].includes(e.reason.status)) toast(e.reason.message, 'err');
});

/** Small choices kept in this browser. Storage can be blocked or full, and nothing here is worth failing for. */
export const store = {
  get(k) { try { return localStorage.getItem(k); } catch { return null; } },
  set(k, v) { try { localStorage.setItem(k, v); } catch { /* not remembered */ } },
};

// ---------------------------------------------------------------- brand
export const logoHtml = (cls = 'logo') => raw(`<svg class="${cls}" viewBox="${LOGO.box}" role="img" aria-label="pintu"><path d="${LOGO.path}"/></svg>`);
export const loading = (text = 'Loading') => html`<div class="loading"><span class="beat" aria-hidden="true"><i></i><i></i><i></i></span><span>${text}</span></div>`;

// ---------------------------------------------------------------- feedback
export function toast(msg, kind = 'ok') {
  // An open dialog covers the page and makes the rest of it unreachable, so the message goes inside the dialog.
  const home = $$('dialog[open]').at(-1) || document.documentElement;
  let host = [...home.children].find((x) => x.className === 'toasts');
  if (!host) { host = document.createElement('div'); host.className = 'toasts'; host.popover = 'manual'; host.setAttribute('role', 'status'); home.append(host); }
  if (host.matches(':popover-open')) host.hidePopover();
  host.showPopover(); // again, so it ends up above everything opened since
  const el = document.createElement('div');
  el.className = `toast ${kind}`; if (kind === 'err') el.setAttribute('role', 'alert');
  el.innerHTML = `${kind === 'err' ? icon('alert') : icon('check')}<span>${esc(msg)}</span>`;
  host.append(el);
  requestAnimationFrame(() => el.classList.add('in'));
  setTimeout(() => { el.classList.remove('in'); setTimeout(() => { el.remove(); if (!host.children.length && host.isConnected && host.matches(':popover-open')) host.hidePopover(); }, 300); }, kind === 'err' ? 5000 : 2800);
}

let names = 0;
/** Open a modal. `content` is html. With `stay` only its own buttons close it, and nothing does while it is on `hold`. */
export function modal(content, { stay = false, cls = '', label = '', onClose } = {}) {
  const d = document.createElement('dialog');
  let held = false;
  d.className = `modal ${stay ? 'stay' : ''} ${cls}`;
  d.innerHTML = String(content);
  const title = $('h3', d);
  if (label) d.setAttribute('aria-label', label);
  else if (title) { title.id = `modal-${++names}`; d.setAttribute('aria-labelledby', title.id); }
  document.body.append(d);
  const close = () => d.close();
  d.addEventListener('close', () => { d.remove(); onClose?.(); });
  // A click outside closes it, but not one that began inside, as when selecting text, and never over something typed.
  // Nor the second click of a double-click on the button that opened it.
  let outside = false, typed = false;
  const born = performance.now();
  d.addEventListener('pointerdown', (e) => { outside = e.target === d && performance.now() - born > 400; });
  d.addEventListener('input', (e) => { if (!e.target.matches('[data-filter]')) typed = true; });
  d.addEventListener('click', (e) => {
    if (!held && (e.target.closest('[data-close]') || (e.target === d && outside && !typed && !stay))) close();
  });
  d.addEventListener('cancel', (e) => { if (stay || held) e.preventDefault(); });
  d.addEventListener('keydown', (e) => { if (e.key === 'Escape' && (stay || held)) e.preventDefault(); });
  d.showModal();
  $('[autofocus]', d)?.focus();
  return { el: d, close, hold: (on) => { held = on; } };
}

/** Yes or no. With `extra`, a tick box in it, yes is { on }. */
export function confirmDialog({ title, body = '', confirm = 'Remove', danger = true, extra = '' }) {
  return new Promise((resolve) => {
    let said = false;
    // Whoever holds Enter a moment too long must not remove something with it.
    const m = modal(html`<div class="modal-h"><h3>${title}</h3></div><div class="modal-b"><p class="muted">${body}</p>${extra}</div>
      <div class="modal-f"><button type="button" class="btn ghost" data-close ${raw(danger ? 'autofocus' : '')}>Cancel</button>
        <button type="button" class="btn ${danger ? 'danger' : 'primary'}" data-ok ${raw(danger ? '' : 'autofocus')}>${confirm}</button></div>`,
    { onClose: () => resolve(said) });
    $('[data-ok]', m.el).onclick = () => { said = extra ? { on: !!$('input:checked', m.el) } : true; m.close(); };
  });
}

export async function copy(text, label = 'Copied') {
  try { await navigator.clipboard.writeText(text); } catch {
    // Browsers only offer the clipboard over https or localhost, and a new install is often plain http on an IP address.
    const t = document.createElement('textarea'), host = $('dialog[open]') || document.body, back = document.activeElement;
    t.value = text; t.style.cssText = 'position:fixed;opacity:0'; host.append(t); t.select();
    const ok = document.execCommand('copy');
    t.remove(); back?.focus?.();
    if (!ok) return toast("Couldn't copy. Select the text and copy it yourself.", 'err');
  }
  toast(label);
}

/** Disable a button while something runs, so a double click does it once. Says what went wrong. */
export async function busy(btn, fn) {
  btn.disabled = true; btn.classList.add('busy');
  try { return await fn(); } catch (e) {
    if (![401, STOPPED].includes(e.status)) toast(e.message || String(e), 'err');
    e.shown = true;
    throw e;
  } finally { btn.disabled = false; btn.classList.remove('busy'); }
}

// ---------------------------------------------------------------- formatting
export function dur(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  if (d) return d > 6 || !h ? `${d}d` : `${d}d ${h}h`; if (h) return `${h}h ${m}m`; if (m) return `${m}m`; return `${s}s`;
}
export function ago(ts) {
  if (!ts) return '—';
  const diff = Date.now() - ts;
  if (diff < 5000) return 'just now';
  return dur(diff) + ' ago';
}
// Making a formatter is slow and a page can show thousands of times, so there is one of each.
const F = (opts) => { const f = new Intl.DateTimeFormat(undefined, opts); return (ts) => f.format(ts); };
const moment = F({ month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }), fullDay = F({ month: 'short', day: 'numeric', year: 'numeric' });
export const clock = F({ hour: '2-digit', minute: '2-digit' });
export const dt = (ts) => ts ? moment(ts) : '—';
export const dateOnly = (ts) => ts ? fullDay(ts) : '—';

// ---------------------------------------------------------------- color and dates
/** A steady color slot (0 to 7) for a person, team or tag: the same one gets the same color everywhere. */
export const hue = (x) => (typeof x === 'number' ? x : [...String(x)].reduce((h, c) => (h * 31 + c.codePointAt(0)) >>> 0, 7)) % 8;
/** Someone's face. `id` is their number, or the address of someone who is only invited. */
export const avatar = (name, id, cls = '') => html`<span class="avatar ${cls}" title="${name}" aria-hidden="true">${raw(faceSvg(faceOf(id)))}</span>`;

const midnight = (ts) => new Date(ts).setHours(0, 0, 0, 0);
export const dayStart = (daysAgo = 0) => { const d = new Date(); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - daysAgo); return d.getTime(); };
/** ["Today", "Wednesday, Dec 23"] */
export function dayLabel(ts) {
  const n = Math.round((midnight(ts) - dayStart()) / 86400000), d = new Date(ts);
  const full = d.toLocaleDateString(undefined, { weekday: 'long', month: 'short', day: 'numeric', ...(d.getFullYear() === new Date().getFullYear() ? {} : { year: 'numeric' }) });
  const near = { 0: 'Today', 1: 'Tomorrow', [-1]: 'Yesterday' }[n];
  return near ? [near, full] : [full, ''];
}
/** Split an already sorted list into runs of the same local day. */
export function byDay(list, at) {
  const out = [];
  for (const x of list) { const k = midnight(at(x)); if (out.at(-1)?.k !== k) out.push({ k, items: [] }); out.at(-1).items.push(x); }
  return out;
}
export const dayGroups = (list, at, row, word) => html`<div class="ilist">${byDay(list, at).map(({ k, items }) => { const [a, b] = dayLabel(k); return html`<section><div class="dgrp"><h2>${a}</h2>${b ? html`<span>${b}</span>` : ''}<small>${items.length} ${word}${items.length === 1 ? '' : 's'}</small></div>${items.map(row)}</section>`; })}</div>`;

// ---------------------------------------------------------------- icons
const P = {
  chart: '<path d="M4 20V11M10 20V4M16 20v-7M22 20H2"/>',
  dashboard: '<rect x="3.5" y="3.5" width="7" height="9" rx="1.5"/><rect x="13.5" y="3.5" width="7" height="5" rx="1.5"/><rect x="13.5" y="11.5" width="7" height="9" rx="1.5"/><rect x="3.5" y="15.5" width="7" height="5" rx="1.5"/>',
  alert: '<circle cx="12" cy="12" r="9"/><path d="M12 7.5v5.5M12 16.5v.01"/>',
  globe: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>',
  users: '<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M16 4.5a3.5 3.5 0 0 1 0 7M18.5 14.5A6.5 6.5 0 0 1 21.5 20"/>',
  settings: '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>',
  trash: '<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16v4z"/><path d="m13.5 6.5 4 4"/>',
  link: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V5a1 1 0 0 1 1-1h10"/>',
  check: '<path d="m5 12 5 5 9-10"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
  logout: '<path d="M15 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3M10 17l-5-5 5-5M5 12h11"/>',
  key: '<circle cx="8" cy="15" r="4"/><path d="m11 12 9-9M17 6l3 3M15 8l2 2"/>',
  more: '<circle cx="5" cy="12" r="1.3"/><circle cx="12" cy="12" r="1.3"/><circle cx="19" cy="12" r="1.3"/>',
  back: '<path d="M15 5l-7 7 7 7"/>',
  swap: '<path d="M7 20V5M3.5 8.5L7 5l3.5 3.5M17 4v15M13.5 15.5L17 19l3.5-3.5"/>',
  updown: '<path d="m8 10 4-4 4 4M8 14l4 4 4-4"/>',
  up: '<path d="M12 19V5M6 11l6-6 6 6"/>',
  down: '<path d="M12 5v14M6 13l6 6 6-6"/>',
  user: '<circle cx="12" cy="8" r="4"/><path d="M4.5 20.5a7.5 7.5 0 0 1 15 0"/>',
  server: '<rect x="3.5" y="4" width="17" height="7" rx="1.5"/><rect x="3.5" y="13" width="17" height="7" rx="1.5"/><path d="M7 7.5v.01M7 16.5v.01"/>',
  play: '<path d="M7.500 4.800v14.400L19 12z"/>',
  pause: '<path d="M8.500 5v14M15.500 5v14"/>',
  chevron: '<path d="m9 6 6 6-6 6"/>',
  clock: '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>',
  shield: '<path d="M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6z"/>',
  eyeOff: '<path d="M10.6 5.1A10 10 0 0 1 12 5c6.5 0 10 7 10 7a17 17 0 0 1-3 3.8M6.5 6.6A16.500 16.500 0 0 0 2 12s3.500 7 10 7a9.600 9.600 0 0 0 5-1.400M9.900 9.900a3 3 0 0 0 4.200 4.200M3 3l18 18"/>',
  eye: '<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>',
  mail: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3 7 9 6 9-6"/>',
  code: '<path d="m8 8-5 4 5 4M16 8l5 4-5 4M14 4l-4 16"/>',
  zap: '<path d="M13 2 4 14h7l-1 8 9-12h-7z"/>',
  sidebar: '<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M9.5 4.5v15"/>',
  inbox: '<path d="M3.5 13.500 6 5h12l2.500 8.500V19a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z"/><path d="M3.500 13.500H8.500a3.500 3.500 0 0 0 7 0h5"/>',
  database: '<ellipse cx="12" cy="5.500" rx="7.500" ry="3"/><path d="M4.500 5.500v13c0 1.700 3.400 3 7.500 3s7.500-1.300 7.500-3v-13M4.500 12c0 1.700 3.400 3 7.500 3s7.500-1.300 7.500-3"/>',
  terminal: '<rect x="3" y="4.500" width="18" height="15" rx="2"/><path d="m7 9.500 3 2.500-3 2.500M12.500 15h4"/>',
  file: '<path d="M6 3.500h8l4 4v13H6z"/><path d="M9 11h6M9 14.500h6M9 7.500h2"/>',
  list: '<path d="M8 6.500h12M8 12h12M8 17.500h12M4 6.500v.01M4 12v.01M4 17.500v.01"/>',
  menu: '<path d="M4 7h16M4 12h16M4 17h16"/>',
  folder: '<path d="M3.5 7a2 2 0 0 1 2-2h4l2 2.500h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>',
  userPlus: '<circle cx="10" cy="8" r="4"/><path d="M2.500 20.500a7.500 7.500 0 0 1 15 0M19 8v6M16 11h6"/>',
  bot: '<rect x="4" y="8" width="16" height="11.500" rx="3"/><path d="M12 8V4.500M9 13v1.500M15 13v1.500M1.500 12.500v2.500M22.500 12.500v2.500"/><circle cx="12" cy="3.500" r="1"/>',
  phone: '<rect x="7" y="2.500" width="10" height="19" rx="2.500"/><path d="M11 18.500h2"/>',
  plug: '<path d="M9 3v5M15 3v5M6.500 8h11v3a5.500 5.500 0 0 1-11 0zM12 16.500V21"/>',
};
export const icon = (n, cls = 'i') => `<svg class="${cls}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[n] || ''}</svg>`;
export const ic = (n, cls) => raw(icon(n, cls));

// ---------------------------------------------------------------- forms
export function formData(form) {
  const o = {};
  for (const el of form.elements) {
    if (!el.name || el.disabled) continue;
    if (el.type === 'checkbox') {
      if (el.dataset.multi !== undefined) { (o[el.name] ||= []); if (el.checked) o[el.name].push(isNaN(+el.value) ? el.value : +el.value); }
      else o[el.name] = el.checked;
    } else if (el.type === 'radio') { if (el.checked) o[el.name] = el.value; }
    else if (el.type === 'number') o[el.name] = el.value === '' ? null : +el.value;
    else o[el.name] = el.value;
  }
  return o;
}
/** Send a form, and say what went wrong right above its button. */
export function submit(form, send) {
  form.onsubmit = async (e) => {
    e.preventDefault();
    const err = $('.err', form), b = $('.btn.primary, .btn.danger', form);
    if (b.disabled) return;
    err.textContent = ''; b.disabled = true;
    try { await send(formData(form)); } catch (x) {
      if (x.status === STOPPED) return;
      err.textContent = x.message;
      if ($('.cin', form)) wrongCode(form);
    } finally {
      b.disabled = false;
      if (form.isConnected && document.activeElement === document.body) b.focus(); // a button that can't be pressed loses it
    }
  };
}
/** A password box with a button that shows what was typed. */
export const passwordInput = (o) => html`<span class="pw"><input type="password" ${attrs(o)}><button type="button" data-eye aria-label="Show password" aria-pressed="false">${ic('eye')}</button></span>`;
on(document, 'click', '[data-eye]', (e, b) => {
  const i = b.previousElementSibling, show = i.type === 'password';
  i.type = show ? 'text' : 'password';
  b.innerHTML = String(ic(show ? 'eyeOff' : 'eye')); b.setAttribute('aria-pressed', show); b.setAttribute('aria-label', show ? 'Hide password' : 'Show password');
  i.focus();
});
/** A field for a new password, with a button that makes a strong one, shows it and offers to copy it. */
export const newPassword = (label, name) => html`<div class="pw-f gen">${field(label, passwordInput({ name, autocomplete: 'new-password', placeholder: 'At least 12 characters', minlength: 12, required: true }))}<button type="button" data-gen>Generate password</button></div>`;
const PW_CHARS = 'abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789-_!*'; // 60, without look-alikes
function generatePassword(length = 20) {
  let out = '';
  while (out.length < length) for (const n of crypto.getRandomValues(new Uint8Array(32))) if (n < 240 && out.length < length) out += PW_CHARS[n % 60]; // 240 = 4 * 60, so every character is equally likely
  return out;
}
on(document, 'click', '[data-gen]', (e, b) => {
  const box = $('.pw', b.parentElement), i = $('input', box);
  i.value = generatePassword(); i.dispatchEvent(new Event('input', { bubbles: true }));
  if (i.type === 'password') $('[data-eye]', box).click();
  if (!$('[data-cpw]', box)) box.insertAdjacentHTML('beforeend', String(html`<button type="button" data-cpw aria-label="Copy password" title="Copy password">${ic('copy')}</button>`));
  box.classList.add('made');
});
on(document, 'click', '[data-cpw]', (e, b) => copy($('input', b.parentElement).value, 'Password copied'));
document.addEventListener('reset', (e) => $$('.pw', e.target).forEach((box) => {
  if ($('input', box).type === 'text') $('[data-eye]', box).click();
  box.classList.remove('made'); $('[data-cpw]', box)?.remove(); document.activeElement.blur();
}));
/** A label or section title of something that may stay empty. */
export const opt = (label) => html`${label} <em class="lbl-opt">optional</em>`;
/** Label + control. Composite controls get a plain wrapper, since a <label> would forward clicks into them. */
export const field = (label, control, hint = '') => {
  const tag = raw(/<select|data-emails|class="(seg|checklist)|data-filter|data-cp/.test(String(control)) ? 'div' : 'label');
  return html`<${tag} class="field"><span class="lbl">${label}</span>${control}${hint ? html`<span class="hint">${hint}</span>` : ''}</${tag}>`;
};
/** One row of a settings-style form: what it is on the left, the controls on the right. */
export const block = (title, desc, body, id = '') => html`<section class="fs" ${raw(id ? `id="${id}"` : '')}><div class="fs-t"><h2>${title}</h2>${desc ? html`<p>${desc}</p>` : ''}</div><div class="fs-b">${body}</div></section>`;
export const cap = (s) => { s = String(s ?? '').replace(/_/g, ' '); return s.charAt(0).toUpperCase() + s.slice(1); };
export const seg = (name, label, options, value) => html`<div class="seg" role="radiogroup" aria-label="${label}">${options.map(([v, l]) => html`<label><input type="radio" name="${name}" value="${v}" ${v === value ? raw('checked') : ''}><span>${l}</span></label>`)}</div>`;
export const toggle = (name, checked, label, hint = '') => html`<label class="switch"><input type="checkbox" name="${name}" ${checked ? raw('checked') : ''}><span class="track"></span><span class="sw-t"><b>${label}</b>${hint ? html`<small>${hint}</small>` : ''}</span></label>`;
