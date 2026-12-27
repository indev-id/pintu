// pintu: reads what happened in a terminal as a history of commands, and can show it again the way it was on the screen.
import { html, raw, $, on, ic, seg, toggle } from './lib.js';

/** What a recording says about its size is not to be trusted. */
const size = (cols, rows) => [Math.min(400, Math.max(2, cols | 0)), Math.min(150, Math.max(2, rows | 0))];
/** Longer pauses are cut to this many seconds, if someone wants that. */
const PAUSE = 2;
const THEME = { background: '#0F0F0F', foreground: '#E6E6E6', cursor: '#E6E6E6', selectionBackground: '#3E53D788' };

/** An asciicast: a line about the whole, and then one for everything that happened. */
export function readCast(text) {
  const [first, ...rest] = text.split('\n').filter(Boolean).map((l) => JSON.parse(l));
  let last = 0;
  const events = rest.map(([at, kind, data]) => ({ at: last = Math.max(last, +at || 0), kind: String(kind), data: String(data) }));
  return { size: size(first.width, first.height), events, length: last };
}
export const time = (s) => {
  const [h, m, r] = [s / 3600, (s / 60) % 60, s % 60].map(Math.floor);
  return `${h ? `${h}:${String(m).padStart(2, '0')}` : m}:${String(r).padStart(2, '0')}`;
};

// Only whoever opens a recording needs this, and it is large.
let Terminal = null;
async function terminal([cols, rows], more) {
  if (!Terminal) {
    document.head.insertAdjacentHTML('beforeend', '<link rel="stylesheet" href="/static/xterm/xterm.css">');
    ({ Terminal } = await import('/static/xterm/xterm.mjs'));
  }
  // Someone could have put a link on the screen for whoever looks at it later. So links do nothing.
  const t = new Terminal({ cols, rows, disableStdin: true, linkHandler: { activate() {} }, theme: THEME, ...more });
  return { t, put: (s) => new Promise((done) => { t.write(s, done); }) };
}
const resized = (e) => size(...e.data.split('x').map(Number));

// ------------------------------------------------------------------ reading it
const KEPT = 50000;
/** What a shell shows before a command: "web-1:~$ ". */
const PROMPT = /^(.*?[$#>%❯➜])\s+(\S.*)$/, ONLY_PROMPT = /[$#>%❯➜]$/;
/** One line as someone sees it, even when it goes over several rows, where it starts, and where the next one does. */
function lineAt(b, y) {
  while (y > 0 && b.getLine(y)?.isWrapped) y--;
  const first = y;
  let text = '';
  do text += b.getLine(y)?.translateToString(false) ?? ''; while (b.getLine(++y)?.isWrapped);
  return [text.trimEnd(), y, first];
}
/**
 * Goes through all of it once and makes a history: every command, with what came back.
 * Gives { before, steps: [{ at, i, prompt, cmd, out, full }], cut }. `full` is for what took over the whole screen, like an editor.
 */
export async function study({ size: first, events }) {
  const { t, put } = await terminal(first, { scrollback: KEPT }), b = () => t.buffer.normal, normal = () => t.buffer.active.type === 'normal';
  const before = { out: [] }, all = [];
  let now = before, from = { row: 0 }, cut = false;
  const start = () => { const y = from.mark && !from.mark.isDisposed ? from.mark.line : from.row; return from.after ? lineAt(b(), y)[1] : y; };
  /** What came on the screen since the last look, up to this row. */
  const take = (end) => {
    const got = [];
    for (let y = start(), text; y < end;) { [text, y] = lineAt(b(), y); got.push(text); }
    const text = got.join('\n').replace(/^\n+/, '').trimEnd();
    if (text) now.out.push(text);
  };
  // Someone may clear the screen. What was there before still belongs to the history.
  t.parser.registerCsiHandler({ final: 'J' }, ([how]) => {
    const top = b().baseY;
    if (!normal()) return false;
    if (how === 2 || (!how && !b().cursorX && !b().cursorY)) { take(b().length); from = { row: top }; }
    if (how === 3) { const y = start(); take(top); from = { row: Math.max(0, y - top) }; }
    return false;
  });
  t.parser.registerEscHandler({ final: 'c' }, () => { if (normal()) take(b().length); from = { row: 0 }; return false; });
  t.buffer.onBufferChange(() => { if (!normal()) now.full = true; });

  let s = '';
  for (const [i, e] of events.entries()) {
    if (e.kind === 'o') { s += e.data; continue; }
    if (e.kind !== 'm' && e.kind !== 'r') continue;
    await put(s); s = '';
    if (e.kind === 'r') { t.resize(...resized(e)); continue; }
    // In an editor Enter says nothing about a command.
    if (!normal()) continue;
    const y = b().baseY + b().cursorY, [text, , line] = lineAt(b(), y);
    take(line);
    cut ||= b().length >= KEPT;
    from = { row: y, mark: t.registerMarker(0), after: true };
    if (!text || ONLY_PROMPT.test(text)) continue;
    const [, prompt = '', cmd = text] = PROMPT.exec(text) ?? [];
    all.push(now = { at: e.at, i, prompt, cmd, out: [] });
  }
  await put(s);
  if (normal()) take(b().length);
  cut ||= b().length >= KEPT;
  t.dispose();

  // Not every line that ends with Enter is a command: some answer a question, and some go on with the line before.
  const known = all.some((x) => x.prompt), steps = [];
  for (const x of all) {
    const last = steps.at(-1);
    if (last && x.prompt === '>' && !last.out.length) { last.cmd += `\n${x.cmd}`; last.out = x.out; last.full ||= x.full; } else if (known && !x.prompt) { (last ?? before).out.push(x.cmd, ...x.out); if (last) last.full ||= x.full; } else steps.push(x);
  }
  for (const x of [before, ...steps]) x.out = x.out.join('\n');
  return { before: before.out, steps, cut };
}

// ------------------------------------------------------------------ playing it
const SPEEDS = [['1', '1×'], ['2', '2×'], ['5', '5×']];
/**
 * A replay in `box`. Gives back { go, stop }: go to something that happened, and stop everything.
 */
export async function player(box, cast) {
  const { events, length } = cast;
  box.innerHTML = String(html`<div class="player"><div class="tty"><div></div><button type="button" class="big" data-play aria-label="Play">${ic('play')}</button></div>
    <div class="ctl"><button type="button" class="icon-btn" data-play aria-label="Play">${ic('play')}</button><span class="num" data-at>0:00</span>
      <div class="seek"><input type="range" min="0" max="1000" value="0" step="1" aria-label="Where in the recording"><div></div></div><span class="num">${time(length)}</span>
      ${seg('speed', 'Speed', SPEEDS, '1')}${toggle('skip', true, 'Skip pauses')}</div></div>`);
  const tty = $('.tty', box), range = $('[type=range]', box), { t, put } = await terminal(cast.size, { scrollback: 1000, fontFamily: getComputedStyle(box).getPropertyValue('--mono'), fontSize: 13 });
  t.open(tty.firstElementChild);

  // As large as fits next to what else is on the page.
  const fit = () => {
    const s = $('.xterm-screen', tty), now = t.options.fontSize;
    if (!s?.offsetWidth) return;
    const most = Math.min((tty.clientWidth - 28) / s.offsetWidth, (innerHeight * 0.68) / s.offsetHeight);
    t.options.fontSize = Math.min(15, Math.max(7, Math.floor(now * most * 2) / 2));
  };
  const watch = new ResizeObserver(fit);
  watch.observe(tty); fit();

  // When everything happens, in seconds from the start, and without long pauses if nobody wants them.
  let when = [], total = 0, speed = 1, skip = true;
  const plan = () => {
    let at = 0, last = 0;
    when = events.map((e) => { at += skip ? Math.min(e.at - last, PAUSE) : e.at - last; last = e.at; return at; });
    total = at;
    const marks = events.map((e, i) => [e, i]).filter(([e]) => e.kind === 'm').slice(0, 400);
    $('.seek div', box).innerHTML = String(html`${marks.map(([, i]) => html`<i style="left:${((when[i] / (total || 1)) * 100).toFixed(2)}%"></i>`)}`);
  };
  plan();

  let at = 0, shown = 0, next = 0, drawing = false, playing = false, from = 0, frame = 0, off = false;
  const bring = async (to) => {
    if (to < shown) { await put('\x1bc'); t.resize(...cast.size); next = 0; }
    let s = '';
    while (next < events.length && when[next] <= to) {
      const e = events[next++];
      if (e.kind === 'o') s += e.data;
      else if (e.kind === 'r') { await put(s); s = ''; t.resize(...resized(e)); fit(); }
    }
    if (s) await put(s);
    shown = to;
  };
  const say = () => {
    const real = next ? events[next - 1].at + Math.min(at - when[next - 1], (events[next]?.at ?? Infinity) - events[next - 1].at) : at;
    $('[data-at]', box).textContent = time(Math.min(real, length));
    range.value = total ? (at / total) * 1000 : 0;
    range.setAttribute('aria-valuetext', `${time(real)} of ${time(length)}`);
  };
  /** Bring the screen to where it should be by now. Whatever is asked for in the meantime comes right after. */
  const draw = async () => {
    if (drawing) return;
    drawing = true;
    try { while (!off && shown !== at) await bring(at); } finally { drawing = false; }
    if (!off) say();
  };
  const look = () => {
    if (playing) box.firstElementChild.classList.add('seen');
    for (const b of box.querySelectorAll('[data-play]')) { b.setAttribute('aria-label', playing ? 'Pause' : 'Play'); b.innerHTML = String(ic(playing ? 'pause' : 'play')); }
  };
  const tick = (now) => {
    if (!playing) return;
    at = Math.min(total, at + ((now - from) / 1000) * speed); from = now;
    draw();
    if (at >= total) { playing = false; look(); } else frame = requestAnimationFrame(tick);
  };
  // Where there is something to see for the first time.
  const start = when[events.findIndex((e) => e.kind === 'o')] ?? 0;
  const play = (yes) => {
    playing = yes; cancelAnimationFrame(frame);
    if (yes) { if (at >= total) at = 0; from = performance.now(); frame = requestAnimationFrame(tick); }
    look();
  };
  const to = (x) => { box.firstElementChild.classList.toggle('seen', x > start); at = Math.min(total, Math.max(0, x)); from = performance.now(); return draw(); };

  on(box, 'click', '[data-play]', () => play(!playing));
  on(box, 'input', '[type=range]', () => to((range.value / 1000) * total));
  on(box, 'change', '[name=speed]', (_, i) => { speed = +i.value; });
  on(box, 'change', '[name=skip]', (_, i) => { const n = next; skip = i.checked; plan(); shown = at = n ? when[n - 1] : 0; say(); });
  tty.addEventListener('click', (e) => { if (!e.target.closest('button') && !t.hasSelection()) play(!playing); });
  await to(start);
  return {
    go: (i) => to(when[i]),
    stop: () => { off = true; playing = false; cancelAnimationFrame(frame); watch.disconnect(); t.dispose(); },
  };
}
