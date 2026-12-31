// pintu: rules, which say who has to agree before someone gets access.
import { html, raw, $, on, api, post, put, avatar, ic, field, toggle } from './lib.js';
import { menu, dialog } from './ui.js';
import { live } from './live.js';
import { finder } from './list.js';
import { isAdmin, page, head, adminButton, moreButton, plural, people, minutes, letterPic, iconPic, logos, remove } from './common.js';
import { each, choice, byResource } from './pick.js';
import { ruleFlow } from './flow.js';

/** A rule in one line. */
export const summary = (r) => r.flow.map((s) => s.who.map((w) => w.name).join(s.mode === 'any' ? ' or ' : ' and ')).join(', then ') || 'Nobody has to say yes';
const picture = (w) => {
  if (w.kind === 'admins') return iconPic('shield', 'h7');
  if (w.kind === 'managers') return iconPic('folder', 'h6');
  return w.kind === 'team' ? letterPic(w) : avatar(w.name, w.id, 'sm');
};
const keyOf = (w) => `${w.kind}:${w.id}`;
/** Everyone and every group that a rule names, once. */
const namedIn = (r) => [...new Map(r.flow.flatMap((s) => s.who).map((w) => [keyOf(w), w])).values()];

const facts = (r) => {
  const list = [];
  if (r.otp_use) list.push(['phone', 'Code at every use']);
  if (r.steps.length && r.otp_approve) list.push(['shield', 'Approvers confirm with a code']);
  if (r.steps.length && r.codes) list.push(['mail', 'Approvers can pass on a code']);
  if (r.permanent) list.push(['alert', 'Also without an end', 'warn']);
  return html`<div class="meta">${list.map(([icon, text, cls]) => html`<span class="${cls || ''}">${ic(icon)}${text}</span>`)}</div>`;
};
const ruleCard = (r) => html`<article class="rule"><header><div><h3>${r.name}${r.is_default ? html` <span class="tag h0">Default</span>` : ''}</h3>${facts(r)}</div>
  <div class="end">${r.used.length ? logos(r.used) : html`<small class="faint">Not used yet</small>`}${isAdmin() ? moreButton(`data-more="${r.id}"`, r.name) : ''}</div></header><div class="wf-x">${ruleFlow(r)}</div></article>`;

export async function viewRules({ root }) {
  const load = async () => {
    const [rules, resources] = await Promise.all([api('/rules'), api('/resources')]);
    return rules.map((r) => ({ ...r, used: resources.filter((x) => !x.gone && x.levels.some((l) => l.rule === r.name)) }));
  };
  on(root, 'click', '[data-new]', () => editRule(null));
  on(root, 'click', '[data-more]', (_, b) => {
    const r = stop.data().find((x) => x.id === +b.dataset.more);
    menu(b, [{ label: 'Change', icon: 'edit', act: () => editRule(r) },
      r.is_default ? null : { label: 'Remove', icon: 'trash', danger: true, act: () => remove(`/rules/${r.id}`, { title: `Remove the rule ${r.name}?`, body: 'Requests that already wait keep it.' }) }]);
  });
  const approver = {
    name: 'who', label: 'Any approver', test: (r, v) => namedIn(r).some((w) => keyOf(w) === v),
    options: (l) => each(l, (r) => namedIn(r).map(keyOf), (r) => namedIn(r).map((w) => w.name), (r) => namedIn(r).map((w) => ({ pic: picture(w), sub: w.kind === 'user' ? w.people[0]?.email : people(w.count) }))),
  };
  const levels = {
    name: 'levels', label: 'Any number of levels', test: (r, v) => String(r.steps.length) === v,
    options: (l) => each(l, (r) => String(r.steps.length), (r) => (r.steps.length ? plural(r.steps.length, 'level') : 'Nobody approves')),
  };
  const find = finder(root, {
    word: ['rule', 'rules'], search: 'Search rules, approvers and resources', text: (r) => `${r.name} ${summary(r)} ${r.used.map((x) => x.name).join(' ')}`,
    filters: [approver, byResource((r) => r.used), levels],
  });
  const stop = await live(root, load, (rules) => page(html`${head('Approval rules', 'Who has to say yes before someone gets access. Choose which rule counts under Resources.')}
    ${find(rules, (l) => html`<div class="rules">${l.map(ruleCard)}</div>`)}`, [], adminButton('New rule', 'data-new')));
  return stop;
}

// ------------------------------------------------------------------ making one
const MOST_LEVELS = 5;
const LONGEST = [60, 240, 480, 1440, 4320, 10080, 43200, 129600, 525600];
const ADMINS = { kind: 'admins', id: 0 }, MANAGERS = { kind: 'managers', id: 0 };
/** What to start from, instead of an empty page. */
const START = [
  ['An admin', 'shield', [{ mode: 'any', who: [ADMINS] }]],
  ['A workspace manager', 'folder', [{ mode: 'any', who: [MANAGERS] }]],
  ['Someone, then an admin', 'swap', [{ mode: 'any', who: [] }, { mode: 'any', who: [ADMINS] }]],
  ['Several people, all of them', 'users', [{ mode: 'all', who: [] }]],
  ['Nobody', 'zap', []],
];
const readKey = (k) => { const [kind, id] = k.split(':'); return { kind, id: +id }; };
const end = (pic, title, text) => html`<li class="wf-e">${pic}<span><b>${title}</b><small>${text}</small></span></li>`;

/** The levels of a rule as something to build with. `all` is everyone who can be chosen. */
function builder(box, all, first) {
  let steps = first;
  const know = (w) => all.find((x) => keyOf(x) === keyOf(w)) || { ...w, name: 'Someone who left', sub: '' };
  const modes = (s, i) => html`<div class="gates">${[['any', 'OR', 'one is enough'], ['all', 'AND', 'all of them']].map(([mode, word, text]) => html`<label class="${mode}"><input type="radio" name="mode-${i}" value="${mode}" ${raw(s.mode === mode ? 'checked' : '')}><span>${word}</span> ${text}</label>`)}</div>`;
  const person = (s, i) => (w, k) => {
    const x = know(w);
    return html`${k ? html`<p class="j ${s.mode}"><span>${s.mode === 'any' ? 'or' : 'and'}</span></p>` : ''}<div class="nd">${picture(x)}<span><b>${x.name}</b><small>${x.sub}</small></span><button type="button" class="icon-btn" data-out="${i}:${k}" aria-label="Remove ${x.name}">${ic('x')}</button></div>`;
  };
  const adder = (s, i) => html`<select data-placeholder data-add="${i}" class="adder" aria-label="Add someone to level ${i + 1}"><option value="">${s.who.length ? 'Add someone else' : 'Choose who has to say yes'}</option>
    ${all.filter((x) => !s.who.some((w) => keyOf(w) === keyOf(x))).map((x) => choice(keyOf(x), x.name, { pic: picture(x), sub: x.sub }))}</select>`;
  const level = (s, i) => html`<li class="wf-l ${s.who.length > 1 ? s.mode : 'one'}"><header><b>Level ${i + 1}</b>${s.who.length > 1 || s.mode === 'all' ? modes(s, i) : ''}<button type="button" class="icon-btn" data-drop="${i}" aria-label="Remove level ${i + 1}">${ic('trash')}</button></header>
    <div class="nds">${s.who.map(person(s, i))}${adder(s, i)}</div></li>`;
  const nobody = html`<li class="wf-l none"><div class="nds"><div class="nd">${iconPic('zap', 'h6')}<span><b>Nobody has to say yes</b><small>They get it at once. It is written down, and still ends.</small></span></div></div></li>`;
  let until = '';
  const paint = () => {
    box.innerHTML = String(html`<ol class="wf down edit">${end(iconPic('user'), 'Someone asks', 'and says for how long')}${steps.map(level)}${steps.length ? '' : nobody}
      ${steps.length < MOST_LEVELS ? html`<li class="wf-add"><button type="button" class="btn sm" data-level>${ic('plus')}${steps.length ? 'Then someone else' : 'Add a level'}</button></li>` : ''}${end(iconPic('check', 'h5'), 'Gets access', until)}</ol>`);
  };
  const change = (fn) => (e, x) => { fn(x); paint(); };
  on(box, 'change', '[data-add]', (e, s) => { if (s.value) { steps[+s.dataset.add].who.push(readKey(s.value)); paint(); } });
  on(box, 'change', '[type=radio]', change((i) => { steps[+i.name.slice(5)].mode = i.value; }));
  on(box, 'click', '[data-out]', change((b) => { const [i, k] = b.dataset.out.split(':'); steps[+i].who.splice(+k, 1); }));
  on(box, 'click', '[data-drop]', change((b) => { steps.splice(+b.dataset.drop, 1); }));
  on(box, 'click', '[data-level]', change(() => { steps.push({ mode: 'any', who: [] }); }));
  return { steps: () => steps, use: (list) => { steps = structuredClone(list); paint(); }, until: (text) => { until = text; paint(); } };
}

async function editRule(r) {
  const [everyone, teams] = await Promise.all([api('/users'), api('/teams')]);
  const all = [
    { ...ADMINS, name: 'Admins', sub: `Anyone of ${everyone.filter((u) => u.role === 'admin').length}` },
    { ...MANAGERS, name: 'Workspace managers', sub: 'Whoever manages a workspace that it is in' },
    ...teams.map((t) => ({ kind: 'team', id: t.id, name: t.name, sub: `Team, anyone of ${t.members.length}` })),
    ...everyone.map((u) => ({ kind: 'user', id: u.id, name: u.name, sub: u.email })),
  ];
  const max = r?.max_minutes ?? 480, times = [...new Set([...LONGEST, max])].sort((a, b) => a - b);
  const m = dialog({
    title: r ? `Change ${r.name}` : 'New rule', sub: 'Which people have to say yes, one after the other or together.', pic: iconPic('shield', 'h7'), cls: 'big', act: r ? 'Save' : 'Make the rule',
    body: html`<div class="two-col"><section>${field('Name', html`<input type="text" name="name" value="${r?.name || ''}" maxlength="60" placeholder="For example: Production, two people" required ${raw(r ? '' : 'autofocus')}>`)}
        <div class="field"><span class="lbl">Who has to say yes?</span>${r ? '' : html`<div class="ideas" aria-label="Start with">${START.map(([t, icon], i) => html`<button type="button" data-start="${i}">${ic(icon)}${t}</button>`)}</div>`}<div data-steps></div></div></section>
      <section>${field('For how long at most', html`<select name="max">${times.map((x) => html`<option value="${x}" ${raw(x === max ? 'selected' : '')}>${minutes(x)}</option>`)}</select>`)}
        ${toggle('permanent', r?.permanent ?? false, 'Allow access without an end', 'Every use still has its own temporary account.')}
        <h4>Codes</h4>${toggle('otp_use', r?.otp_use ?? true, 'Ask for a code at every use', 'From the authenticator app of the one who connects.')}
        ${toggle('otp_approve', r?.otp_approve ?? true, 'Ask approvers for a code', 'So an open browser is not enough to approve.')}
        ${toggle('codes', r?.codes ?? true, 'Approvers can pass on a code', 'They get one by Slack or email and tell it to the one who asked. So they can say yes without opening pintu.')}
        <h4>Where it counts</h4>${toggle('is_default', r?.is_default ?? false, 'Use this where no other rule is chosen')}</section></div>`,
    send: async ({ max: longest, ...d }) => {
      const steps = build.steps(), bare = steps.findIndex((s) => !s.who.length);
      if (bare >= 0) throw new Error(`Choose who has to say yes at level ${bare + 1}, or remove it`);
      const body = { ...pickKeys(d, ['name', 'permanent', 'otp_use', 'otp_approve', 'codes', 'is_default']), steps, max_minutes: +longest };
      await (r ? put(`/rules/${r.id}`, body) : post('/rules', body));
      return 'Saved';
    },
  });
  const build = builder($('[data-steps]', m.el), all, structuredClone(r?.steps ?? START[0][2]));
  const until = () => build.until(`up to ${minutes(+$('[name=max]', m.el).value)}${$('[name=permanent]', m.el).checked ? ', or without an end' : ''}`);
  until();
  on(m.el, 'change', '[name=max], [name=permanent]', until);
  on(m.el, 'click', '[data-start]', (_, b) => build.use(START[+b.dataset.start][2]));
}
/** The fields of the form also have the choice of OR and AND for each level in them, which `steps` already says. */
const pickKeys = (o, keys) => Object.fromEntries(keys.map((k) => [k, o[k]]));
