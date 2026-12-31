// pintu: choosing someone or something. Every person, workspace and resource looks the same wherever you can pick it.
import { html, raw, $, $$, on, ic, attrs, avatar, hue, dt } from './lib.js';
import { kindIcon, kindName, plural, people, minutes, letterPic, iconPic, STAGES } from './common.js';

// ------------------------------------------------------------------ dropdowns
/** One option with a picture and a second line. The styled dropdown in ui.js shows both. */
export const choice = (value, label, { pic, sub, note, on: chosen = false } = {}) => html`<option ${attrs({ value, 'data-pic': pic || null, 'data-sub': sub || null, 'data-note': note, selected: chosen })}>${label}</option>`;
const ofUser = (u) => ({ pic: avatar(u.name, u.id, 'sm'), sub: u.email });
const ofResource = (r) => ({ pic: kindIcon(r), sub: r.agent ? `${kindName(r)}, on ${r.agent}` : kindName(r) });
const ofWorkspace = (p) => ({ pic: letterPic(p), sub: [STAGES[p.stage]?.[0], p.members && `${people(p.members.length)}, ${plural(p.resources.length, 'resource')}`].filter(Boolean).join(', ') });
export const userChoice = (u, chosen) => choice(u.id, u.name, { ...ofUser(u), on: chosen });
export const resourceChoice = (r, chosen) => choice(r.id, r.name, { ...ofResource(r), on: chosen });
export const workspaceChoice = (p, chosen) => choice(p.id, p.name, { ...ofWorkspace(p), on: chosen });

/** The same as choices for a filter: [value, label, note, look]. */
export const userOptions = (l) => l.map((u) => [u.id, u.name, undefined, ofUser(u)]);
export const resourceOptions = (l) => l.map((r) => [r.id, r.name, undefined, ofResource(r)]);
export const workspaceOptions = (l) => l.map((p) => [p.id, p.name, undefined, ofWorkspace(p)]);

/** The different values of something in a list, with how often each is there: [[value, label, count, look]]. `look` can add a picture. */
export function each(list, value, label = value, look = () => undefined) {
  const seen = new Map();
  for (const x of list) {
    const keys = [value(x)].flat(), names = [label(x)].flat(), looks = [look(x)].flat();
    keys.forEach((k, i) => { if (k != null && k !== '') seen.set(k, [names[i], (seen.get(k)?.[1] || 0) + 1, looks[i]]); });
  }
  return [...seen].map(([k, x]) => [k, ...x]).sort((a, b) => String(a[1]).localeCompare(String(b[1])));
}

/** Filters for `finder`. `of` finds the person, or the people, in one entry of the list. */
const filter = (name, label, of, id, word, more) => {
  const all = (x) => [...new Map([of(x)].flat().filter(Boolean).map((y) => [id(y), y])).values()];
  return { name, label, options: (l) => each(l, (x) => all(x).map(id), (x) => all(x).map(word), (x) => all(x).map(more)), test: (x, v) => all(x).some((y) => String(id(y)) === v) };
};
export const byUser = (of) => filter('user', 'Everyone', of, (u) => u.id, (u) => u.name, ofUser);
export const byResource = (of) => filter('resource', 'Everything', of, (r) => r.id, (r) => r.name, ofResource);
export const byWorkspace = (of) => filter('workspace', 'Every workspace', of, (p) => p.id, (p) => p.name, ofWorkspace);
export const byProvider = (of) => filter('provider', 'Every provider', of, (r) => r.brand, kindName, (r) => ({ pic: kindIcon(r) }));

// ------------------------------------------------------------------ cards and pills to choose from
/** A few choices that need a word of explanation: [value, title, text, picture]. */
export const tiles = (name, about, list, value) => html`<div class="tiles n${Math.min(list.length, 3)}" role="radiogroup" aria-label="${about}">${list.map(([v, title, text, pic]) => html`<label class="tile"><input type="radio" name="${name}" value="${v}" ${raw(v === value ? 'checked' : '')}>${pic || ''}<span><b>${title}</b>${text ? html`<small>${text}</small>` : ''}</span></label>`)}</div>`;
export const pills = (name, about, list, value) => html`<div class="pills" role="radiogroup" aria-label="${about}">${list.map(([v, label]) => html`<label><input type="radio" name="${name}" value="${v}" ${raw(String(v) === String(value) ? 'checked' : '')}><span>${label}</span></label>`)}</div>`;

const LEVELS = { read: ['Look at data, change nothing', 'eye'], write: ['Read, add, change and delete data', 'edit'], schema: ['Also change tables and structure', 'database'], connect: ['Open the port on your computer', 'link'] };
/** The roles that every cluster has. */
export const CLUSTER = { view: ['See what runs and read logs, but no secrets', 'eye'], edit: ['Also change and restart things, and read secrets', 'edit'], admin: ['Also decide who else may do what in there', 'shield'] };
const levelText = (r, level) => {
  if (r.kind === 'ssh') return [`Sign in to the server as ${level}`, 'terminal'];
  if (r.kind === 'logs') return ['Follow and search the lines', 'file'];
  if (r.kind === 'kubernetes') return CLUSTER[level];
  if (r.kind === 's3') return level === 'write' ? ['Also upload, replace and delete files', 'edit'] : ['List and download files', 'eye'];
  return LEVELS[level] || ['', 'key'];
};
/** What someone can do with it: read, write, or a user on a server. */
export const levelTiles = (r, value) => tiles('level', r.kind === 'ssh' ? 'Sign in as' : 'What it allows', r.levels.map((l) => {
  const [text, icon] = levelText(r, l.name);
  return [l.name, l.name, text, iconPic(icon, `h${hue(l.name)}`)];
}), value);

const TIMES = [30, 60, 120, 240, 480, 1440, 4320, 10080, 43200];
/** For how long, with the longest that is allowed at the end. */
export const timePills = (max, permanent, chosen = 120) => {
  const list = TIMES.filter((m) => m <= max);
  if ((!list.includes(max) && max < 43200) || !list.length) list.push(max);
  const at = chosen === null && permanent ? 'permanent' : list.includes(chosen) ? chosen : list.at(-1);
  return pills('time', 'For how long', [...list.map((m) => [m, minutes(m)]), ...(permanent ? [['permanent', 'No end']] : [])], at);
};
export const askedTime = (v) => (v === 'permanent' ? { permanent: true } : { minutes: +v });
/** When that is over, if it starts now. */
export const endOf = (v) => (v === 'permanent' ? 'It stays until someone takes it away.' : `If it starts now, it ends ${dt(Date.now() + v * 60000)}.`);

// ------------------------------------------------------------------ reasons people often have
const WHY = {
  ssh: { any: ['Look into an error', 'Restart a service', 'Put a new version live', 'Check disk space and load', 'Change a setting'] },
  sql: {
    read: ['Look into what a customer reported', 'Check the data after a release', 'Find out why a query is slow', 'Get numbers for a report'],
    write: ['Correct wrong data', 'Finish an import that stopped', 'Clean up test data', 'Fix what a customer reported'],
    schema: ['Run a migration', 'Add an index for a slow query', 'Prepare the next release'],
  },
  mongodb: {
    read: ['Look into what a customer reported', 'Check documents after a release', 'Find out why a query is slow', 'Get numbers for a report'],
    write: ['Correct wrong documents', 'Fill in a new field', 'Clean up test data'],
    schema: ['Run a migration', 'Add an index for a slow query', 'Prepare the next release'],
  },
  redis: { read: ['Check why something old is still shown', 'See what uses the memory', 'Look into a stuck queue'], write: ['Clear keys that are stuck', 'Empty the cache after a release', 'Restart a stuck queue'] },
  kubernetes: { view: ['Look into an error', 'Watch a release', 'Find out why a pod restarts', 'Check what a workload uses'], edit: ['Restart a workload', 'Put a new version live', 'Go back to the last version', 'Change a setting', 'Scale up for a busy day'], admin: ['Set up a new service', 'Change who may do what', 'Move something to this namespace'] },
  logs: { any: ['Look into an error', 'Watch a release', 'Find out what happened to one request', 'Check who did what, and when'] },
  s3: { read: ['Look into what a customer reported', 'Download files for a report', 'Check that a backup is there', 'Check the files after a release'], write: ['Upload files for a release', 'Replace a wrong file', 'Clean up old files', 'Finish an upload that stopped'] },
  tcp: { any: ['Open the tool behind it', 'Check that it answers', 'Look into a connection that fails'] },
};
const GIVE = ['On call this week', 'Helps with a release', 'New in the team', 'Works on it until the project is done'];
const reasons = (r, level) => { const w = WHY[['postgres', 'mysql', 'mssql'].includes(r.kind) ? 'sql' : r.kind] || WHY.tcp; return w[level] || w.any || w.read; };
export const ideas = (list) => html`<div class="ideas" aria-label="Suggestions">${list.map((t) => html`<button type="button" data-idea="${t}">${ic('plus')}${t}</button>`)}</div>`;
export const askIdeas = (r, level) => ideas(reasons(r, level));
export const giveIdeas = () => ideas(GIVE);
// One press writes it down. It is a start: a ticket number or a name can go right behind it.
on(document, 'click', '[data-idea]', (_, b) => {
  const i = $('textarea, input', b.closest('.field')), t = b.dataset.idea, now = i.value.trim();
  i.value = !now || [...$$('[data-idea]', b.parentElement)].some((x) => x.dataset.idea === now) ? t : `${now.replace(/[.,;]$/, '')}. ${t}`;
  i.dispatchEvent(new Event('input', { bubbles: true })); i.focus(); i.setSelectionRange(i.value.length, i.value.length);
});

// ------------------------------------------------------------------ ticking some of many
/** Tick some of many. Gets a search box once there are more than fit. Items: { id, label, note, icon }. */
export const pickList = (name, items, chosen, { search = 'Search' } = {}) => html`<div class="picklist">${items.length > 7 ? html`<label class="searchbox">${ic('search')}<input type="search" data-filter placeholder="${search}" aria-label="${search}" autocomplete="off"></label>` : ''}
  <div class="checklist">${items.map((i) => html`<label data-text="${`${i.label} ${i.note || ''}`.toLowerCase()}"><input type="checkbox" name="${name}" data-multi value="${i.id}" ${raw(chosen.includes(i.id) ? 'checked' : '')}>${i.icon}<span class="two"><b>${i.label}</b>${i.note ? html`<small>${i.note}</small>` : ''}</span></label>`)}<p class="none" hidden>Nothing fits</p></div></div>`;
// A search box inside a form only hides what doesn't fit. Everything stays in the form, ticked or not.
on(document, 'input', '[data-filter]', (_, i) => {
  const box = i.closest('.picklist'), n = i.value.trim().toLowerCase();
  let any = false;
  $$('[data-text]', box).forEach((x) => { x.hidden = !x.dataset.text.includes(n); any ||= !x.hidden; });
  $('.none', box).hidden = any;
});
on(document, 'keydown', '[data-filter]', (e) => { if (e.key === 'Enter') e.preventDefault(); });

// ------------------------------------------------------------------ many addresses at once
export const mailBox = () => raw('<div class="tagbox mails" data-emails><span class="tb"></span><input type="text" inputmode="email" aria-label="Email addresses" autocomplete="off" autocapitalize="off" spellcheck="false" autofocus></div>');
/** A name to show for an address: ana.lee@company.com becomes ana lee. */
export const nameOf = (email) => email.split('@')[0].replace(/[._-]+/g, ' ');
const looksRight = (e) => /^[^\s@]+@[^\s@.][^\s@]*\.[^\s@]+$/.test(e);
/** Turns what is typed or pasted into one chip for each address. `tell` hears which are good and which are not. */
export function mountMails(box, tell) {
  const inp = $('input', box);
  let list = [];
  const paint = () => {
    $('.tb', box).innerHTML = String(html`${list.map((e) => html`<span class="tag ${looksRight(e) ? 'gray' : 'bad'}">${looksRight(e) ? avatar(nameOf(e), e, 'xs') : ic('alert')}<span>${e}</span><button type="button" data-unmail="${e}" aria-label="Remove ${e}">${ic('x')}</button></span>`)}`);
    inp.placeholder = list.length ? 'Add another' : 'ana@company.com, budi@company.com';
    tell(list.filter(looksRight), list.filter((e) => !looksRight(e)));
  };
  const add = (text) => {
    // Names around an address are left out, like in "Ana Lee <ana@company.com>". A single word is more likely a mistake, so it is pointed out.
    const parts = text.split(/[\n,;]+/).flatMap((piece) => {
      const words = piece.split(/[\s<>()"]+/).filter(Boolean), mails = words.filter((w) => w.includes('@'));
      return mails.length || words.length !== 1 ? mails : words;
    });
    for (const e of parts.map((p) => p.toLowerCase())) if (!list.includes(e)) list.push(e);
    paint(); box.scrollTop = box.scrollHeight;
  };
  const take = () => { const v = inp.value; inp.value = ''; if (v.trim()) add(v); };
  inp.addEventListener('keydown', (e) => {
    if ([',', ';', ' '].includes(e.key) || (e.key === 'Enter' && inp.value.trim())) { e.preventDefault(); take(); }
    else if (e.key === 'Backspace' && !inp.value && list.length) { list.pop(); paint(); }
  });
  inp.addEventListener('input', () => { if (/[\s,;]/.test(inp.value)) take(); }); // phone keyboards don't say which key was pressed
  inp.addEventListener('paste', (e) => { const t = e.clipboardData.getData('text'); if (/[\s,;]/.test(t.trim())) { e.preventDefault(); take(); add(t); } });
  inp.addEventListener('blur', take);
  box.addEventListener('click', (e) => { const b = e.target.closest('[data-unmail]'); if (b) { list = list.filter((x) => x !== b.dataset.unmail); paint(); } inp.focus(); });
  paint();
  return { get: () => { take(); return list; } };
}
