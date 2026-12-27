// pintu: pages that stay right by themselves. They look again when something changed, and never disturb whoever is busy on them.
import { $, $$, ApiError } from './lib.js';

const bus = new EventTarget();
/** Something changed, here or somewhere else. Every page that shows data looks again. */
export const changed = () => bus.dispatchEvent(new Event('changed'));
/** Draw the page again with the data that it has, after someone chose something on it. */
export const repaint = (root) => root.dispatchEvent(new Event('repaint'));
/** The same, but load the data again first, whatever someone is doing. */
export const reload = (root) => root.dispatchEvent(new Event('reload'));

/**
 * Run `fn` soon, at most once per `gap` ms and never twice at a time. Calls in between count as one, and more calls
 * don't push it back. When `fn` returns false it wasn't a good moment, and it is tried again a little later.
 */
export function throttle(fn, gap) {
  let timer = null, working = false, again = false, off = false;
  const plan = (ms) => { timer ??= setTimeout(work, ms); };
  const work = async () => {
    timer = null; working = true;
    let done = true;
    try { done = await fn(); } finally {
      working = false;
      if (!off && (again || done === false)) { again = false; plan(done === false ? Math.max(gap, 1000) : gap); }
    }
  };
  const run = () => { if (off) return; if (working) again = true; else plan(gap); };
  run.stop = () => { off = true; clearTimeout(timer); };
  return run;
}

// ------------------------------------------------------------------ is someone busy here?
const TYPED = 'textarea, input:not([type=radio], [type=checkbox])';
const touched = (f) => {
  if (['checkbox', 'radio'].includes(f.type)) return f.checked !== f.defaultChecked;
  if (f.tagName === 'SELECT') return f.selectedIndex !== Math.max(0, [...f.options].findIndex((o) => o.defaultSelected));
  return f.value !== f.defaultValue;
};
/**
 * Would painting `root` again take something away? Fields inside [data-kept] don't count: the page remembers what is
 * in them, and paints them with it.
 */
export const isBusy = (root) => !!$('dialog[open], .popup') || !!getSelection()?.toString()
  || $$(':is(input, textarea, select):not([data-kept] *)', root).some((f) => touched(f) || (f === document.activeElement && f.matches(TYPED)));

// ------------------------------------------------------------------ painting
/** Repaint, and put the keyboard focus back on the same control. */
function keepFocus(root, draw) {
  const a = document.activeElement;
  if (!a || a === root || !root.contains(a)) return draw();
  const says = (x) => /^(id|href|name|data-)/.test(x.name) || (x.name === 'value' && ['radio', 'checkbox'].includes(a.type));
  const same = a.tagName.toLowerCase() + [...a.attributes].filter(says).map((x) => `[${x.name}="${CSS.escape(x.value)}"]`).join('');
  const n = $$(same, root).indexOf(a);
  draw();
  // A moment later, because the styled dropdowns are only made then.
  queueMicrotask(() => { if (!a.isConnected) { const now = $$(same, root); (now[n] || now[0])?.focus({ preventScroll: true }); } });
}

const parsed = (text) => { const t = document.createElement('template'); t.innerHTML = text; return t.content; };
/**
 * Only the parts marked with data-part, for whoever is typing in a search box. The box stays the same one, so the
 * cursor stays where it is and a phone keeps its keyboard open.
 */
function paintParts(root, before, next) {
  const old = parsed(before);
  for (const now of $$('[data-part]', parsed(next))) {
    const same = `[data-part="${now.dataset.part}"]`, there = $(same, root);
    // The part around the field itself waits until nobody types there.
    if (there && !there.contains(document.activeElement) && $(same, old)?.outerHTML !== now.outerHTML) there.replaceWith(now);
  }
}

/**
 * Load, paint, and do both again whenever something changes. `every` also repaints after that many ms, for times that go on.
 * Gives back what stops it. That also has `data()`, and `soon()` to look again once nobody is busy.
 */
export async function live(root, load, draw, { every = 0 } = {}) {
  let data = await load(), turn = 0, must = false;
  // What was drawn last, and whether all of that is on the page or only parts of it.
  let last = '', whole = false;
  const paint = () => {
    const next = String(draw(data)), a = document.activeElement;
    if (whole && next === last) return;
    if (last && root.contains(a) && a.matches(TYPED) && a.closest('[data-kept]')) { paintParts(root, last, next); whole = false; }
    else { keepFocus(root, () => { root.innerHTML = next; }); whole = true; }
    last = next;
  };
  const refresh = async () => {
    const mine = ++turn, fresh = await load();
    // Asked again in the meantime. That answer is newer, whichever comes first.
    if (mine !== turn) return true;
    if (!must && isBusy(root)) return false;
    // Whoever asked for it gets a clean page, also when they typed something in the meantime.
    data = fresh; whole = whole && !must; must = false; paint();
    return true;
  };
  const now = async () => { must = true; try { await refresh(); } catch (e) { must = false; throw e; } };
  const soon = throttle(async () => {
    if (!root.isConnected || document.hidden) return true;
    if (isBusy(root)) return false;
    try { return await refresh(); } catch (e) { if (e instanceof ApiError) return true; throw e; }
  }, 400);
  paint();
  bus.addEventListener('changed', soon);
  root.addEventListener('repaint', paint);
  root.addEventListener('reload', now);
  const clock = every && setInterval(() => { if (!document.hidden && !isBusy(root)) paint(); }, every);
  const stop = () => { bus.removeEventListener('changed', soon); clearInterval(clock); soon.stop(); turn = -1; };
  return Object.assign(stop, { soon, now, data: () => data });
}
