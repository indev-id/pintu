// pintu: who gets to what, and who has to say yes on the way there, as pictures.
import { html, ic, avatar } from './lib.js';
import { kindIcon, kindName, minutes, iconPic, people } from './common.js';

// ------------------------------------------------------------------ from one to the other
const SIGN = { ok: 'check', no: 'x', open: 'clock' };
/** Someone, an arrow, and what they get to. `state`: ok, no, open or nothing. */
export const way = (from, to, { state = '', text = '' } = {}) => html`<div class="way ${state}"><div class="way-e">${from.pic}<b>${from.name}</b><small>${from.sub}</small></div>
  <div class="way-a"><span>${text}</span><i>${state ? html`<em>${ic(SIGN[state])}</em>` : ''}</i></div><div class="way-e">${to.pic}<b>${to.name}</b><small>${to.sub}</small></div></div>`;
export const asPerson = (u, me = false) => ({ pic: avatar(u.name, u.id, 'lg'), name: me ? `${u.name} (you)` : u.name, sub: u.email });
export const asResource = (r) => ({ pic: kindIcon(r), name: r.name, sub: kindName(r) });
/** The same on one line, for lists. */
export const hop = (from, to, state = '') => html`<span class="hop ${state}">${from}<i>${state && SIGN[state] ? html`<em>${ic(SIGN[state])}</em>` : ''}</i>${to}</span>`;

// ------------------------------------------------------------------ who decides
const group = (w) => w.kind !== 'user';
/** Everyone at one level, once. */
const crowd = (s) => [...new Map(s.who.flatMap((w) => w.people || []).map((p) => [p.id, p])).values()];
const size = (s) => Math.max(crowd(s).length, ...s.who.map((w) => w.count || 0));
const single = (s) => s.mode === 'any' || s.who.length === 1;
/** The rule of one level in words. */
export const explain = (s) => {
  const n = size(s);
  if (!n) return s.who.some((w) => w.you) ? 'Only you, and nobody approves their own request' : 'Nobody is there who could say yes';
  if (single(s)) return n === 1 ? `${crowd(s)[0].name} has to say yes` : `Any one of these ${people(n)} is enough`;
  return `${s.who.length === 2 ? 'Both' : `All ${s.who.length}`} have to say yes${s.who.some(group) ? ', one person for each' : ''}`;
};
const gate = (s) => html`<span class="gate ${s.mode}">${s.mode === 'any' ? 'OR' : 'AND'}</span>`;
const face = (p, yes, size = 'sm') => html`<span class="face ${yes?.has(p.id) ? 'yes' : ''}">${avatar(p.name, p.id, size)}</span>`;
export const stack = (list, { max = 4, total = list.length, yes, size = 'sm' } = {}) => html`<span class="avs">${list.slice(0, max).map((p) => face(p, yes, size))}${total > max ? html`<span class="avatar none ${size}">+${total - Math.min(max, list.length)}</span>` : ''}</span>`;

/** What pops up when you point at someone's picture: everyone that it stands for, and what they have to do. */
const card = (s, yes) => html`<template><div class="crowd"><header>${s.who.length > 1 ? gate(s) : ''}<b>${explain(s)}</b></header>${s.who.map((w, i) => html`${i ? html`<p class="j ${s.mode}"><span>${s.mode === 'any' ? 'or' : 'and'}</span></p>` : ''}${group(w) ? html`<h4>${w.name}<small>${w.count ? `anyone of ${w.count}` : 'nobody in it'}</small></h4>` : ''}
  ${(w.people || []).map((p) => html`<div class="who-c">${face(p, yes)}<span><b>${p.name}</b><small>${yes?.has(p.id) ? 'Said yes' : p.email}</small></span></div>`)}${w.count > (w.people || []).length ? html`<small class="faint">and ${w.count - w.people.length} more</small>` : ''}`)}</div></template>`;
const names = (s) => s.who.map((w) => w.name).join(s.mode === 'any' ? ' or ' : ' and ');

/** Short: one stack of faces for each level, from asking to having it. Pointing at a level shows everyone in it. */
export const chain = (steps, { yes = new Set() } = {}) => html`<ol class="chain">${steps.map((s, i) => html`<li><button type="button" class="ch ${s.mode}" data-hover aria-label="${steps.length > 1 ? `Level ${i + 1}. ` : ''}${explain(s)}: ${names(s)}">${size(s) ? stack(crowd(s), { total: size(s), yes }) : iconPic('users')}<span><b>${names(s)}</b><small>${s.who.length > 1 ? gate(s) : ''}${explain(s)}</small></span>${card(s, yes)}</button></li>`)}</ol>`;

/** Someone or some group in the big drawing. */
const node = (w, s, yes) => (group(w)
  ? html`<button type="button" class="nd" data-hover aria-label="${w.name}, ${w.count ? `anyone of ${w.count}` : 'nobody in it'}">${w.count ? stack(w.people, { max: 3, total: w.count, yes }) : iconPic('users')}<span><b>${w.name}</b><small>${w.count ? `anyone of ${w.count}` : 'nobody in it yet'}</small></span>${card({ mode: 'any', who: [w] }, yes)}</button>`
  : html`<div class="nd">${w.people?.length ? face(w.people[0], yes) : html`<span class="avatar sm none">?</span>`}<span><b>${w.name}</b><small>${yes?.has(w.id) ? 'Said yes' : w.people?.[0]?.email || 'Can\'t say yes here'}</small></span></div>`);
/**
 * The whole way: someone asks, level after level says yes, and there is access.
 * OR is drawn as ways next to each other, where any of them leads on. AND is one way past everyone.
 */
export const workflow = (steps, { start, end, yes = new Set(), level = '' } = {}) => html`<ol class="wf ${level}"><li class="wf-e">${start}</li>
  ${steps.map((s, i) => html`<li class="wf-l ${s.who.length > 1 ? s.mode : 'one'} ${s.state || (s.done ? 'done' : s.current ? 'now' : '')}"><header>${s.who.length > 1 ? gate(s) : ''}<span class="${steps.length > 1 ? '' : 'first-up'}">${steps.length > 1 ? `Level ${i + 1}: ` : ''}${s.who.length > 1 ? (s.mode === 'any' ? 'one is enough' : s.who.length === 2 ? 'both are needed' : `all ${s.who.length} are needed`) : group(s.who[0]) && s.who[0].count > 1 ? 'one of them is enough' : 'has to say yes'}</span></header>
    <div class="nds">${s.who.map((w, k) => html`${k ? html`<p class="j ${s.mode}"><span>${s.mode === 'any' ? 'or' : 'and'}</span></p>` : ''}${node(w, s, yes)}`)}</div></li>`)}
  ${steps.length ? '' : html`<li class="wf-l none"><div class="nds"><div class="nd">${iconPic('zap', 'h6')}<span><b>Nobody has to say yes</b><small>It is still written down</small></span></div></div></li>`}<li class="wf-e">${end}</li></ol>`;
export const wfEnd = (icon, title, text, h = 'gray') => html`${iconPic(icon, h)}<span><b>${title}</b><small>${text}</small></span>`;
/** How a rule looks to someone who sets it up. */
export const ruleFlow = (r) => workflow(r.flow, { start: wfEnd('user', 'Someone asks', 'and says for how long'), end: wfEnd('check', 'Gets access', r.permanent ? `up to ${minutes(r.max_minutes)}, or no end` : `up to ${minutes(r.max_minutes)}`, 'h5') });
