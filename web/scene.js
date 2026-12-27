// pintu: the picture next to the sign-in. It shows what pintu does, over and over: someone asks, the right people say yes,
// there is an account for just that person, and when the time is up it is gone.
import { html, $, $$, ic, avatar, cap } from './lib.js';
import { kindIcon, kindName, levelTag, minutes } from './common.js';

const BUDI = ['Budi Santoso', 2], CICI = ['Cici Lestari', 3], DEWI = ['Dewi Putri', 4], EKO = ['Eko Prasetyo', 5], HADI = ['Hadi Wibowo', 1], ANNA = ['Anna Wijaya', 0], GITA = ['Gita Rahma', 6];
/** One round for each kind of system. `yes`: who of `ask` says yes, one after the other. */
const ROUNDS = [
  { kind: 'postgres', name: 'orders-db', who: BUDI, level: 'write', time: 120, mode: 'all', ask: [CICI, ANNA], yes: [0, 1], gets: 'pintu_budi_write_42' },
  { kind: 'ssh', name: 'web-1', who: EKO, level: 'deploy', time: 60, mode: 'any', ask: [DEWI, HADI], yes: [1], gets: 'deploy@web-1', what: 'certificate' },
  { kind: 'mongodb', name: 'catalog', who: GITA, level: 'read', time: 30, mode: 'any', ask: [CICI], yes: [0], gets: 'pintu_gita_read_43' },
  { kind: 'redis', name: 'sessions', who: BUDI, level: 'read', time: 60, mode: 'all', ask: [CICI, HADI], yes: [1, 0], gets: 'pintu_budi_read_44' },
  { kind: 's3', name: 'invoices', who: DEWI, level: 'read', time: 60, mode: 'any', ask: [CICI, GITA], yes: [1], gets: 'pintu_dewi_read_45', what: 'key' },
  { kind: 'mysql', name: 'billing-db', who: EKO, level: 'write', time: 60, mode: 'any', ask: [GITA, ANNA], yes: [0], gets: 'pintu_eko_write_46' },
  { kind: 'logs', name: 'shop-logs', who: DEWI, level: 'read', time: 240, mode: 'any', ask: [HADI], yes: [0], gets: 'shop-logs, to read', what: 'view' },
  { kind: 'redis', brand: 'valkey', name: 'cache', who: GITA, level: 'write', time: 120, mode: 'all', ask: [ANNA, CICI], yes: [0, 1], gets: 'pintu_gita_write_47' },
];
const CODES = ['4821 7730', '9054 1268', '3367 8015', '7142 0596'];
const first = ([name]) => name.split(' ')[0];
/** The four parts of a round: how long each takes, and what it says below. */
const PARTS = [
  ['ask', 2600, (r) => [`${first(r.who)} asks for ${r.name}`, `${cap(r.level)} access for ${minutes(r.time)}, and not longer.`]],
  ['yes', 3600, () => ['The right people say yes', 'One click, or a code from Slack or email.']],
  ['use', 4400, (r) => [`A ${r.what || 'new account'}, just for ${first(r.who)}`, 'Opens in the programs they already use.']],
  ['end', 2600, (r) => ['Time is up, and it is gone', `The ${r.what || 'account'} is removed, and nothing stays open.`]],
];

const digits = (code) => [...code].map((c, i) => html`<i style="--n:${i}">${c}</i>`);
const approver = (r, i) => html`<div class="sc-p" data-p="${i}">${avatar(...r.ask[i], 'sm')}<span><b>${first(r.ask[i])}</b><small><span>Asked</span><code>${digits(CODES[(r.time + i) % CODES.length])}</code></small></span><em>${ic('check')}</em></div>`;
const gate = (r) => html`${r.ask.map((_, i) => html`${i ? html`<span class="gate ${r.mode}">${r.mode === 'all' ? 'AND' : 'OR'}</span>` : ''}${approver(r, i)}`)}`;
const stage = () => html`<div class="scene" data-part="ask">
  <div class="sc-who" data-person></div><i class="sc-line"></i><div class="sc-gate" data-gate></div><i class="sc-line two"></i>
  <div class="sc-things">${ROUNDS.map((r) => html`<div class="sc-t" title="">${kindIcon(r)}</div>`)}<svg viewBox="0 0 100 100"><circle cx="50" cy="50" r="47"/><circle class="left" cx="50" cy="50" r="47" pathLength="100"/></svg></div>
  <div class="sc-name"><b data-name></b><small data-kind></small></div>
  <div class="sc-gets"><code data-gets></code><span data-time></span></div>
  <div class="sc-say"><b data-title></b><span data-text></span></div><ol class="sc-bars">${PARTS.map(() => html`<li></li>`)}</ol></div>`;

const put = (x, text) => { if (x.textContent !== text) x.textContent = text; };
const two = (n) => String(n).padStart(2, '0');
const clock = (s) => `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(Math.floor(s) % 60)}`;

/** Draw one moment: round `n`, part `p`, and how far that part is, from 0 to 1. */
function draw(el, n, p, at) {
  const r = ROUNDS[n], [part, , say] = PARTS[p], moment = `${n}/${p}`;
  if (el.dataset.round !== String(n)) {
    el.dataset.round = n;
    $('[data-person]', el).innerHTML = String(html`${avatar(...r.who, 'lg')}<b>${first(r.who)}</b><p>${levelTag(r.level)}<span>for ${minutes(r.time)}</span></p>`);
    $('[data-gate]', el).innerHTML = String(gate(r));
    $('[data-name]', el).textContent = r.name; $('[data-kind]', el).textContent = kindName(r); $('[data-gets]', el).textContent = r.gets;
    // The others wait left and right of it. Whoever moves from one end to the other does so out of sight.
    $$('.sc-t', el).forEach((t, i) => { const half = Math.floor(ROUNDS.length / 2), off = (((i - n + half) % ROUNDS.length) + ROUNDS.length) % ROUNDS.length - half; t.style.setProperty('--off', off); t.dataset.off = Math.abs(off); });
  }
  if (el.dataset.moment !== moment) {
    el.dataset.moment = moment; el.dataset.part = part;
    const [title, text] = say(r);
    $('[data-title]', el).textContent = title; $('[data-text]', el).textContent = text;
    $$('.sc-bars li', el).forEach((b, i) => b.style.setProperty('--p', i < p ? 1 : 0));
  }
  // Each yes has its own turn, and the last one leaves a moment to look at it.
  const said = part === 'ask' ? 0 : part === 'yes' ? Math.floor(at * (r.yes.length + 0.75) + 0.2) : r.yes.length;
  $$('.sc-p', el).forEach((x, i) => { const turn = r.yes.indexOf(i); x.classList.toggle('ok', turn >= 0 && turn < said); if (turn < 0) put($('small > span', x), said < r.yes.length ? 'Asked' : 'Not needed'); });
  const left = part === 'use' ? 1 - Math.max(0, (at - 0.12) / 0.88) : part === 'end' ? 0 : 1;
  $('.left', el).style.setProperty('--left', left);
  put($('[data-time]', el), part === 'end' ? 'gone' : clock(left * r.time * 60));
  $$('.sc-bars li', el)[p].style.setProperty('--p', at);
}

let running = null;
/** The picture. It is one and the same while someone goes from the password to the code, so it doesn't start over. */
export function scene() {
  if (running) return running;
  const box = document.createElement('div');
  box.innerHTML = String(stage());
  const el = running = box.firstElementChild;
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) { draw(el, 0, 2, 0.4); running = null; return el; }
  const seen = matchMedia('(min-width: 960px)'); // on a small screen there is no room for it
  let n = 0, p = 0, spent = 0, last = performance.now();
  draw(el, n, p, 0);
  const tick = (now) => {
    if (!el.isConnected) { running = null; return; } // signed in
    spent += Math.min(now - last, 1000); last = now; // right on a slow computer too, and a tab in the background goes on where it was
    if (spent >= PARTS[p][1]) { spent = 0; p = (p + 1) % PARTS.length; if (!p) n = (n + 1) % ROUNDS.length; }
    if (seen.matches) draw(el, n, p, spent / PARTS[p][1]);
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  return el;
}
