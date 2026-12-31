// pintu: popups, menus, dropdowns, dialogs and code snippets.
import { html, raw, esc, $, $$, on, ic, copy, modal, submit, toast } from './lib.js';
import { changed } from './live.js';

// ---------------------------------------------------------------- popover
let open = null;
export const closePopup = () => open?.close();

/** Show `content` next to `anchor`. Lives in the top layer, so it also works inside modals. */
export function popup(anchor, content, { align = 'start', side = 'bottom', match = false, cls = '', onClose, keep, refocus = true } = {}) {
  closePopup();
  const el = document.createElement('div');
  el.className = `popup ${cls}`;
  el.popover = 'manual';
  el.innerHTML = String(content);
  (anchor.closest('dialog') || document.body).append(el);
  el.showPopover();
  const place = () => {
    if (!anchor.isConnected) return;
    const a = anchor.getBoundingClientRect(), gap = 6, pad = 8;
    if (match) el.style.minWidth = a.width + 'px';
    el.style.maxHeight = '';
    const w = el.offsetWidth, h = el.offsetHeight, below = innerHeight - a.bottom - gap - pad, above = a.top - gap - pad;
    const up = side === 'top' ? above >= Math.min(h, 160) || above > below : h > below && above > below;
    el.style.maxHeight = Math.min(up ? above : below, 380) + 'px';
    el.style.top = (up ? a.top - gap - Math.min(h, above, 380) : a.bottom + gap) + 'px';
    el.style.left = Math.max(pad, Math.min(innerWidth - w - pad, align === 'end' ? a.right - w : align === 'center' ? a.left + (a.width - w) / 2 : a.left)) + 'px';
  };
  place();
  const away = (e) => { if (!el.contains(e.target) && !anchor.contains(e.target) && !keep?.contains(e.target)) close(); };
  const esckey = (e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); if (refocus) anchor.focus?.(); } };
  const moved = (e) => { if (!el.contains(e.target)) place(); };
  document.addEventListener('pointerdown', away, true);
  document.addEventListener('keydown', esckey, true);
  addEventListener('scroll', moved, true);
  addEventListener('resize', place);
  const self = { el, place, close };
  function close() {
    if (open === self) open = null;
    document.removeEventListener('pointerdown', away, true);
    document.removeEventListener('keydown', esckey, true);
    removeEventListener('scroll', moved, true);
    removeEventListener('resize', place);
    el.remove();
    onClose?.();
  }
  return (open = self);
}

/** Dropdown menu. Items: { label, icon, href, target, act, danger, note } | '-' | raw html. */
export function menu(anchor, items, opts = {}) {
  if (open?.anchor === anchor) return closePopup();
  const p = popup(anchor, html`<div class="menu" role="menu">${items.filter(Boolean).map((i, n) => i === '-' ? raw('<hr>') : i.s !== undefined ? i
    : i.href ? html`<a role="menuitem" href="${i.href}" ${raw(i.target ? 'target="_blank"' : '')}>${i.icon ? ic(i.icon) : ''}<span>${i.label}</span></a>`
      : html`<button type="button" ${raw(i.on === undefined ? 'role="menuitem"' : `role="menuitemradio" aria-checked="${!!i.on}"`)} data-n="${n}" class="${i.danger ? 'danger' : ''}">${i.pic || (i.icon ? ic(i.icon) : '')}<span>${i.label}</span>${i.end || ''}${i.on ? ic('check') : ''}</button>`)}</div>`,
  { align: 'end', ...opts, onClose: () => { anchor.setAttribute('aria-expanded', 'false'); opts.onClose?.(); } });
  p.anchor = anchor;
  anchor.setAttribute('aria-expanded', 'true');
  const list = items.filter(Boolean), els = $$('[role^=menuitem]', p.el);
  on(p.el, 'click', '[role^=menuitem]', (e, b) => { const it = list[+b.dataset.n]; p.close(); if (b.dataset.n !== undefined) { anchor.focus?.({ preventScroll: true }); it.act?.(); } });
  p.el.addEventListener('keydown', (e) => {
    const d = { ArrowDown: 1, ArrowUp: -1 }[e.key]; if (!d) return;
    e.preventDefault(); els[(els.indexOf(document.activeElement) + d + els.length) % els.length].focus();
  });
  els[0]?.focus({ preventScroll: true });
  return p;
}

// ---------------------------------------------------------------- hover
/** Shows the <template> inside [data-hover] next to it while the pointer is on either of them. The keyboard and a tap do the same. */
let tip = null, tipTimer;
const tipLater = () => { clearTimeout(tipTimer); tipTimer = setTimeout(() => tip?.close(), 180); };
const tipShow = (a) => {
  clearTimeout(tipTimer);
  if (tip?.anchor === a || (open && open !== tip)) return;
  const p = popup(a, raw($('template', a).innerHTML), { cls: 'hover', align: 'center', keep: a, refocus: false, onClose: () => { if (tip === p) tip = null; } });
  tip = Object.assign(p, { anchor: a });
  p.el.addEventListener('pointerenter', () => clearTimeout(tipTimer)); p.el.addEventListener('pointerleave', tipLater);
};
const tipOf = (e) => e.target.closest?.('[data-hover]');
document.addEventListener('pointerover', (e) => { const a = tipOf(e); if (a && e.pointerType !== 'touch') tipShow(a); });
document.addEventListener('pointerout', (e) => { const a = tipOf(e); if (a && !a.contains(e.relatedTarget)) tipLater(); });
document.addEventListener('focusin', (e) => { const a = tipOf(e); if (a?.matches(':focus-visible')) tipShow(a); });
document.addEventListener('focusout', (e) => { if (tipOf(e)) tipLater(); });
document.addEventListener('click', (e) => { const a = tipOf(e); if (a) tipShow(a); });

// Shared list behaviour for select and combobox popups.
const optionList = (items, active) => html`<div class="opts" role="listbox" id="opts">${items.length ? items.map((o, i) => html`<div class="opt ${i === active ? 'at' : ''} ${o.cls || ''}" role="option" id="opt-${i}" data-i="${i}" aria-selected="${!!o.on}">${o.pic ? raw(o.pic) : ''}<span>${o.label}${o.sub ? html`<small>${o.sub}</small>` : ''}</span>${o.note ? html`<small>${o.note}</small>` : ''}${o.on ? ic('check') : ''}</div>`) : html`<div class="none">Nothing matches</div>`}</div>`;
const markActive = (el, i) => $$('.opt', el).forEach((o, n) => { o.classList.toggle('at', n === i); if (n === i) o.scrollIntoView({ block: 'nearest' }); });
/** Focus stays on the control while the arrows move through the list, so tell screen readers which option is current. */
const pointAt = (ctl, i, isOpen = true) => {
  ctl.setAttribute('aria-expanded', isOpen);
  if (isOpen) ctl.setAttribute('aria-controls', 'opts'); else ctl.removeAttribute('aria-controls');
  if (isOpen && i >= 0) ctl.setAttribute('aria-activedescendant', `opt-${i}`); else ctl.removeAttribute('aria-activedescendant');
};

// ---------------------------------------------------------------- select
/** Replace a native <select> with a styled one. The native element keeps the value, so forms work unchanged. */
function mountSelect(sel) {
  sel.dataset.on = ''; sel.hidden = true;
  const btn = document.createElement('button');
  btn.type = 'button'; btn.className = 'select ' + sel.className; btn.style.cssText = sel.style.cssText;
  btn.dataset.select = sel.name; // so the focus finds its way back after a repaint
  btn.setAttribute('role', 'combobox'); btn.setAttribute('aria-haspopup', 'listbox'); btn.setAttribute('aria-expanded', 'false');
  const label = sel.closest('.field')?.querySelector('.lbl')?.textContent || sel.getAttribute('aria-label') || '';
  sel.before(btn);
  const paint = () => {
    const o = sel.selectedOptions[0], t = o?.textContent || '', { pic, sub } = o?.dataset || {};
    btn.classList.toggle('rich', !!(pic || sub));
    btn.innerHTML = String(html`${pic ? raw(pic) : ''}<span>${t}${sub ? html`<small>${sub}</small>` : ''}</span>${ic('updown')}`); btn.setAttribute('aria-label', label ? `${label}: ${t}` : t);
  };
  paint();
  sel.addEventListener('change', paint);
  new MutationObserver(paint).observe(sel, { childList: true });
  let p = null, items = [], at = 0, typed = '', typedAt = 0, ctl = btn;
  const choose = (i) => { const o = items[i]; if (!o) return; p.close(); btn.focus(); if (sel.value !== o.v) { sel.value = o.v; sel.dispatchEvent(new Event('change', { bubbles: true })); } };
  const show = () => {
    const all = [...sel.options].filter((o) => !o.hidden && !(sel.dataset.placeholder !== undefined && o.value === '')).map((o) => ({ v: o.value, label: o.textContent, note: o.dataset.note, pic: o.dataset.pic, sub: o.dataset.sub, on: o.selected }));
    const search = all.length > (all.some((o) => o.sub) ? 6 : 9);
    items = all; at = Math.max(0, all.findIndex((o) => o.on));
    p = popup(btn, html`${search ? html`<div class="find">${ic('search')}<input type="text" role="combobox" aria-autocomplete="list" placeholder="Search" aria-label="Search"></div>` : ''}<div data-list>${optionList(items, at)}</div>`,
      { match: true, cls: 'list', align: sel.dataset.align || 'start', onClose: () => { p = null; pointAt(btn, -1, false); } });
    on(p.el, 'click', '.opt', (e, o) => choose(+o.dataset.i));
    on(p.el, 'mousemove', '.opt', (e, o) => { if (at !== +o.dataset.i) { at = +o.dataset.i; $$('.opt', p.el).forEach((x, n) => x.classList.toggle('at', n === at)); pointAt(ctl, at); } });
    const q = $('.find input', p.el); ctl = q || btn;
    if (q) {
      q.focus();
      q.oninput = () => { const n = q.value.toLowerCase(); items = all.filter((o) => `${o.label} ${o.sub || ''} ${o.note || ''}`.toLowerCase().includes(n)); at = 0; $('[data-list]', p.el).innerHTML = String(optionList(items, 0)); pointAt(q, items.length ? 0 : -1); p.place(); };
      q.onkeydown = key;
    }
    pointAt(btn, at); mark();
  };
  const mark = () => { markActive(p.el, at); pointAt(ctl, items.length ? at : -1); };
  const key = (e) => {
    if (!p) { if (['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(e.key)) { e.preventDefault(); show(); } return; }
    const move = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: items.length - 1 }[e.key];
    if (move !== undefined) { e.preventDefault(); at = Math.max(0, Math.min(items.length - 1, move)); mark(); }
    else if (e.key === 'Enter' || (e.key === ' ' && e.target === btn)) { e.preventDefault(); choose(at); }
    else if (e.key === 'Tab') { p.close(); btn.focus(); } // and from there the browser goes to the next one
    else if (e.key.length === 1 && e.target === btn) {
      typed = Date.now() - typedAt > 700 ? e.key : typed + e.key; typedAt = Date.now();
      const i = items.findIndex((o) => o.label.toLowerCase().startsWith(typed.toLowerCase()));
      if (i >= 0) { at = i; mark(); }
    }
  };
  btn.addEventListener('click', () => (p ? p.close() : show()));
  btn.addEventListener('keydown', key);
}

// ---------------------------------------------------------------- dialogs
const top = ({ title, sub = '', pic = '' }) => (pic
  ? html`<div class="dec-h">${pic}<div><h3>${title}</h3>${sub ? html`<p>${sub}</p>` : ''}</div></div>`
  : html`<div class="modal-h"><h3>${title}</h3></div>`);

/** Something to read. `foot` goes before the button that closes it. */
export const info = ({ body, foot = '', close = 'Done', primary = true, ...o }) => modal(html`${top(o)}<div class="modal-b">${body}</div>
  <div class="modal-f">${foot}<button type="button" class="btn ${primary ? 'primary' : ''}" data-close>${close}</button></div>`, o);

/**
 * A form in a popup. `banner` replaces the title, `foot` is a small remark next to the buttons.
 * What `send` gives back is said once the popup is gone. When it is a function, that happens instead.
 */
export function dialog({ banner, body, act, danger = false, foot = '', send, ...o }) {
  const m = modal(html`<form>${banner || top(o)}<div class="modal-b">${body}</div>
    <div class="modal-f"><div class="err" role="alert"></div>${foot}<button type="button" class="btn ghost" data-close>Cancel</button><button class="btn ${danger ? 'danger' : 'primary'}">${act}</button></div></form>`,
  { ...o, label: banner ? o.title : '' });
  submit($('form', m.el), async (d) => {
    const then = await send(d, m);
    m.close();
    if (typeof then === 'function') then(); else if (then) toast(then);
    changed();
  });
  return m;
}

// ---------------------------------------------------------------- highlighting
const lexer = (rules) => {
  const re = new RegExp(rules.map(([r]) => `(${r})`).join('|'), 'gm');
  return (code) => {
    let out = '', last = 0;
    for (const m of code.matchAll(re)) {
      const k = m.slice(1).findIndex((x) => x !== undefined);
      out += esc(code.slice(last, m.index)) + `<span class="c-${rules[k][1]}">${esc(m[0])}</span>`;
      last = m.index + m[0].length;
    }
    return out + esc(code.slice(last));
  };
};
const LEX = {
  sql: lexer([['--.*$', 'com'], ["'[^']*'|"+'"[^"]*"|`[^`]*`'+"", 'str'], ['\\b(?:CREATE|GRANT|ALTER|ROLE|USER|LOGIN|CREATEROLE|PASSWORD|IDENTIFIED|BY|CONNECT|SELECT|PROCESS|ALL|TABLES|SEQUENCES|IN|ON|TO|WITH|OPTION|ADMIN|DATABASE|SCHEMA)\\b', 'kw']]),
  js: lexer([['"[^"]*"', 'str'], ['\\b(?:use|db)\\b', 'kw'], ['\\b\\w+(?=:)', 'key']]),
  bash: lexer([['(?<=^|\\s)#.*$', 'com'], ["'[^']*'|\"(?:\\\\.|[^\"\\\\])*\"", 'str'], ['^(?:curl|sudo|docker|pintu|claude|gemini)\\b', 'kw'], ['(?<=\\s)--?[A-Za-z][\\w-]*', 'key'], ['https?://[^\\s"\']+', 'num'], ['\\\\$', 'pun']]),
  json: lexer([['"[^"]*"(?=\\s*:)', 'key'], ['"[^"]*"', 'str']]),
  toml: lexer([['^\\[.*\\]$', 'kw'], ['^[\\w-]+(?=\\s*=)', 'key'], ['"[^"]*"', 'str']]),
  text: (c) => esc(c),
};
/** For a shell, in quotes when it needs them. */
export const quoted = (s) => `'${s.replace(/'/g, "'\\''")}'`;
export const sh = (s) => (/^[\w@%+=:,./-]+$/.test(s) ? s : quoted(s));
export const highlight = (code, lang) => (LEX[lang] || LEX.text)(code);

/** Read-only snippet: always on a dark surface, highlighted, with a copy button. */
export const codeBlock = (code, lang = 'bash', { title = '', copyText = code } = {}) => html`<figure class="code"><figcaption><span>${title}</span><button type="button" class="cp" data-cp="${copyText}">${ic('copy')}Copy</button></figcaption><pre tabindex="0"><code>${raw(highlight(code, lang))}</code></pre></figure>`;
document.addEventListener('click', (e) => { const b = e.target.closest('[data-cp]'); if (b) copy(b.dataset.cp); });

// ---------------------------------------------------------------- enhance anything that gets added to the page
function enhance(root) {
  const each = (s, fn) => { if (root.matches?.(s)) fn(root); $$(s, root).forEach(fn); };
  each('select:not([data-on])', mountSelect);
}
new MutationObserver((list) => { for (const m of list) for (const n of m.addedNodes) if (n.nodeType === 1 && n.isConnected) enhance(n); }).observe(document.documentElement, { childList: true, subtree: true });

// ---------------------------------------------------------------- slides
/** Cards in one row that slides, with arrows and a dot for each page. `id` remembers where someone was. */
export const slides = (id, title, cards) => (cards.length ? html`<pintu-slides id="${id}"><div class="sec-h"><h2>${title}</h2><div class="end pager" hidden><button type="button" class="icon-btn" data-step="-1" aria-label="Back">${ic('back')}</button><span class="dots"></span><button type="button" class="icon-btn" data-step="1" aria-label="Next">${ic('chevron')}</button></div></div>
  <div class="track" tabindex="0" role="group" aria-label="${title}">${cards}</div></pintu-slides>` : '');
const slid = new Map();
const DOTS = 8;
customElements.define('pintu-slides', class extends HTMLElement {
  connectedCallback() {
    if (this.track) return;
    const track = this.track = $('.track', this);
    track.scrollLeft = slid.get(this.id) || 0;
    track.addEventListener('scroll', () => { slid.set(this.id, track.scrollLeft); this.paint(); }, { passive: true });
    on(this, 'click', '[data-step]', (_, b) => this.to(this.at + +b.dataset.step));
    on(this, 'click', '[data-page]', (_, b) => this.to(+b.dataset.page));
    this.sized = new ResizeObserver(() => this.paint()); this.sized.observe(track);
    this.paint();
  }
  disconnectedCallback() { this.sized?.disconnect(); }
  /** A page is what fits next to each other, with the space after it. */
  get step() { return this.track.clientWidth + (parseFloat(getComputedStyle(this.track).columnGap) || 0); }
  to(page) { this.track.scrollTo({ left: page * this.step, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' }); }
  paint() {
    const { track, step } = this, most = track.scrollWidth - track.clientWidth, pages = most > 2 ? Math.ceil(most / step - 0.02) + 1 : 1;
    this.at = track.scrollLeft >= most - 2 ? pages - 1 : Math.min(pages - 1, Math.round(track.scrollLeft / step));
    $('.pager', this).hidden = pages < 2;
    const dots = $('.dots', this);
    if (this.pages !== pages) dots.innerHTML = pages > DOTS ? '' : String(html`${Array.from({ length: pages }, (_, i) => html`<button type="button" data-page="${i}" aria-label="Page ${i + 1} of ${pages}"></button>`)}`);
    this.pages = pages;
    if (pages > DOTS) dots.textContent = `${this.at + 1} of ${pages}`; else $$('button', dots).forEach((b, i) => b.setAttribute('aria-current', i === this.at));
    for (const b of $$('[data-step]', this)) b.setAttribute('aria-disabled', this.at + +b.dataset.step < 0 || this.at + +b.dataset.step >= pages);
  }
});
