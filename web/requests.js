// pintu: asking for access, and saying yes or no to it.
import { html, raw, $, on, api, post, toast, ago, dt, avatar, dayGroups, ic, field, opt, cap, codeInput, wrongCode, nextCode, busy } from './lib.js';
import { dialog } from './ui.js';
import { live, changed } from './live.js';
import { finder, serverList } from './list.js';
import {
  user, seesAll, go, minutes, firstName, page, head, empty, note, chip, brand, kindIcon, kindName, stackIcon, who,
} from './common.js';
import { each, levelTiles, timePills, askedTime, endOf, askIdeas, byUser, byResource, resourceOptions, projectOptions, userOptions } from './pick.js';
import { way, asPerson, asResource, chain, workflow, wfEnd } from './flow.js';

// ------------------------------------------------------------------ asking
/** Everything about asking in one place: what, how long, why, and who will decide about it. */
export async function askFor(r, wanted) {
  const deciders = await api(`/resources/${r.id}/deciders`);
  let level = r.levels.find((l) => l.name === wanted) || r.levels[0], time = '';
  const m = dialog({
    title: `Ask for ${r.name}`, cls: 'asking', act: 'Ask for access', foot: html`<small data-then></small>`, banner: raw('<div data-way></div>'),
    body: html`<div class="field" ${raw(r.levels.length > 1 ? '' : 'hidden')}><span class="lbl">${r.kind === 'ssh' ? 'Sign in as' : 'What do you need?'}</span>${levelTiles(r, level.name)}</div>
      <div class="field"><span class="lbl">For how long?</span><div data-time></div><span class="hint" data-until></span></div>
      ${r.recorded ? note('terminal', html`<b>What you do there is recorded.</b> Admins and auditors can look at it afterwards. Passwords that you type in a terminal are not kept.`) : ''}
      <div class="field"><span class="lbl">Who decides?</span><div data-who></div></div>
      <div class="field"><label class="lbl" for="why">${opt('Why do you need it?')}</label><textarea id="why" name="reason" maxlength="500" rows="2" placeholder="Whoever decides reads this. A ticket number helps."></textarea><div data-ideas></div></div>`,
    send: async (d) => {
      const q = await post('/requests', { resource: r.id, level: d.level, reason: d.reason, ...askedTime(d.time) });
      return () => { if (q.status === 'approved') { go('/'); toast('You have access'); } else go(`/requests/${q.id}`); };
    },
  });
  const put = (key, x) => { $(`[data-${key}]`, m.el).innerHTML = String(x); };
  const paintTime = () => {
    time = $('[name=time]:checked', m.el).value;
    const state = level.auto ? 'ok' : deciders[level.name].possible ? 'open' : 'no';
    put('way', way(asPerson(user(), true), asResource(r), { state, text: `${level.name}, ${time === 'permanent' ? 'no end' : minutes(+time)}` }));
    put('until', endOf(time));
  };
  const paint = () => {
    const d = deciders[level.name], b = $('.btn.primary', m.el);
    put('time', timePills(level.max_minutes, level.permanent, time === 'permanent' ? null : +time || 120));
    put('ideas', askIdeas(r, level.name));
    paintTime();
    if (level.auto) put('who', note('zap', html`<b>Nobody has to say yes.</b> You get it right away, and it is written down.`, 'good'));
    else put('who', html`${chain(d.steps)}${d.possible ? '' : note('alert', html`<b>Nobody can approve this for you.</b> The rule needs people who aren't there, or only you. Ask an admin to change it.`)}`);
    put('then', level.auto ? '' : d.codes ? 'They get a code that they can pass on to you.' : 'They hear about it right away.');
    b.textContent = level.auto ? 'Get access' : 'Ask for access'; b.disabled = !d.possible;
  };
  paint();
  on(m.el, 'change', '[name=level]', (_, i) => { level = r.levels.find((l) => l.name === i.value); paint(); });
  on(m.el, 'change', '[name=time]', paintTime);
}

// ------------------------------------------------------------------ deciding
const named = (step) => step.who.map((w) => w.name).join(step.mode === 'any' ? ' or ' : ' and ');
/** What happens after this yes. */
const afterYes = (r) => {
  if (r.waiting_for.length > 1) return 'Others at this level have to say yes too.';
  const next = r.steps[r.steps.findIndex((s) => s.current) + 1];
  return next ? `The next yes has to come from ${named(next)}.` : 'Yours is the last yes that is needed.';
};
const prove = (r) => {
  if (!r.otp) return '';
  if (!user().two_factor) return note('phone', html`You need an authenticator app to approve this. <a class="linkish" href="/profile">Set it up</a>`);
  return html`<div class="ask-in"><span class="lbl">Code from your authenticator app</span>${codeInput()}${nextCode()}</div>`;
};
/** Yes or no, with everything that matters for it in one place. */
export function decide(r, yes) {
  if (yes ? !r.can_approve : !r.can_deny) { changed(); return toast('Someone decided about this in the meantime', 'err'); }
  const name = r.user.name, time = r.minutes == null ? 'no end' : minutes(r.minutes);
  dialog({
    cls: 'dec', act: yes ? 'Approve' : 'Reject', danger: !yes,
    banner: way(asPerson(r.user), asResource(r.resource), { state: yes ? 'ok' : 'no', text: `${r.level}, ${time}` }),
    body: html`<div class="dec-t"><h3>${yes ? 'Approve this request?' : 'Reject this request?'}</h3><p>Request ${r.id}, asked ${ago(r.created_at)}. ${yes ? afterYes(r) : 'One no closes it. They can ask again.'}</p></div>
      ${r.minutes == null ? note('alert', html`<b>This access has no end.</b> It stays until someone takes it away.`) : ''}
      <div class="why">${r.reason ? html`<span class="lbl">Why</span><p>${r.reason}</p>` : html`<p class="faint">${firstName(r.user)} gave no reason.</p>`}</div>
      ${yes ? prove(r) : field(opt('Tell them why'), html`<textarea name="note" maxlength="500" rows="3" placeholder="For example: use the copy for reports instead" autofocus></textarea>`)}`,
    send: async (d) => {
      if (!yes) { await post(`/requests/${r.id}/deny`, { note: d.note }); return `${name} hears that you said no`; }
      const now = await post(`/requests/${r.id}/approve`, {}, d.otp);
      return now.status === 'approved' ? `Approved. ${name} has access now` : 'Your yes counts. More are needed';
    },
  });
}
// The buttons in a list. Asks the server again first, because the list may be a moment old.
on(document, 'click', '[data-approve], [data-reject]', (_, b) => busy(b, async () => {
  const yes = !!b.dataset.approve;
  decide(await api(`/requests/${b.dataset.approve || b.dataset.reject}`), yes);
}));

const saidBy = (r) => html`<span class="faces" title="${r.decisions.map((d) => `${d.user.name} said ${d.decision}`).join(', ')}">${r.decisions.map((d) => avatar(d.user.name, d.user.id, 'xs'))}</span>`;
export const requestRow = (r) => html`<div class="irow res rq">${stackIcon(r)}<div><h3><a class="cover" href="/requests/${r.id}">${r.mine ? 'You' : r.user.name} asked for <b>${r.level}</b> on <b>${r.resource.name}</b></a></h3>
    <div class="meta"><span>${minutes(r.minutes)}</span>${r.reason ? html`<span class="cut">${r.reason}</span>` : ''}${r.decisions.length ? saidBy(r) : ''}</div></div>
  <div class="right"><span class="faint">${ago(r.created_at)}</span>${r.can_approve ? '' : chip(r.status)}
    ${r.can_deny ? html`<button type="button" class="btn sm" data-reject="${r.id}">Reject</button>` : ''}${r.can_approve ? html`<button type="button" class="btn sm primary" data-approve="${r.id}">${ic('check')}Approve</button>` : ''}</div></div>`;
export const requestList = (list) => html`<div class="ilist">${list.map(requestRow)}</div>`;

// ------------------------------------------------------------------ all of them
let known = {};
/** Kept, so the numbers don't come and go when someone moves between these pages. */
const requestTabs = (at, counts = known) => {
  known = counts;
  const list = [['todo', 'For you', '/requests#todo'], ['mine', 'Yours', '/requests#mine'], ['history', seesAll() ? 'History' : 'Earlier', '/requests/history']];
  return html`<nav class="tabs" aria-label="Requests">${list.map(([k, label, href]) => html`<a href="${href}" ${raw(at === k ? 'class="on" aria-current="page"' : '')}>${label}<small class="${k === 'todo' && counts.todo ? 'pending' : ''}">${counts[k] || ''}</small></a>`)}</nav>`;
};
const heading = () => head('Requests', 'Who asked for what, and who decided.');
const everything = (r) => `${r.user.name} ${r.user.email} ${r.resource.name} ${kindName(r.resource)} ${r.level} ${r.reason} request ${r.id}`;

export async function viewRequests({ root }) {
  let at = { '#todo': 'todo', '#mine': 'mine' }[location.hash];
  const load = async () => {
    const [todo, mine] = await Promise.all([api('/requests?scope=todo'), api('/requests?scope=mine')]);
    return { todo, mine };
  };
  const word = ['request', 'requests'], what = byResource((r) => r.resource);
  const outcome = { name: 'status', label: 'Any outcome', options: (l) => each(l, (r) => r.status, (r) => cap(r.status)), test: (r, v) => r.status === v };
  const lists = {
    todo: finder(root, {
      key: 'todo-', word, search: 'Search names and reasons', text: everything, filters: [what, byUser((r) => r.user)],
      none: empty('inbox', 'Nothing waits for you', 'When someone needs your approval, it shows up here.'),
    }),
    mine: finder(root, {
      key: 'mine-', word, search: 'Search what you asked for', text: everything, filters: [what, outcome],
      none: empty('inbox', 'You have not asked for anything', 'Find something and ask for it.', html`<a class="btn primary" href="${seesAll() ? '/resources' : '/'}">See what there is</a>`),
    }),
  };
  return live(root, load, (d) => {
    at ??= d.todo.length ? 'todo' : 'mine';
    const list = lists[at](d[at], (l) => dayGroups(l, (r) => r.created_at, requestRow, 'request'));
    return page(html`${heading()}${requestTabs(at, { todo: d.todo.length, mine: d.mine.length })}${list}`);
  }, { every: 60000 });
}

const OUTCOME = [['approved', 'Approved'], ['denied', 'Denied'], ['pending', 'Waiting'], ['expired', 'Nobody decided'], ['cancelled', 'Taken back']];
export async function viewHistory({ root }) {
  const [resources, everyone, projects] = await Promise.all([api('/resources'), seesAll() ? api('/users') : [], api('/projects')]);
  const picks = [{ name: 'status', label: 'Any outcome', options: OUTCOME }, { name: 'resource', label: 'Everything', options: resourceOptions(resources) }];
  if (projects.length) picks.push({ name: 'project', label: 'Every project', options: projectOptions(projects) });
  if (seesAll()) picks.push({ name: 'user', label: 'Everyone', options: userOptions(everyone) });
  const list = serverList(root, {
    path: '/requests/history', size: 50, search: 'Search reasons and names', picks, row: requestRow, when: (r) => r.created_at, word: 'request',
    none: empty('inbox', 'No requests yet', 'Everything that someone asks for is kept here.'),
  });
  return live(root, list.load, (d) => page(html`${heading()}${requestTabs('history')}${list.draw(d)}`, [],
    html`<a class="btn" data-part="csv" href="/api/requests/history.csv?${list.query()}" download>${ic('file')}Download CSV</a>`));
}

// ------------------------------------------------------------------ one of them
const VIA = { code: 'with a code they passed on', slack: 'from Slack', cli: 'on the command line' };
const ASKED_VIA = { slack: ' from Slack', cli: ' on the command line' };
const CLOSED = { denied: 'Closed', expired: 'Nobody decided in time', cancelled: 'Taken back' };
const name = (r) => (r.mine ? 'You' : r.user.name);

/** The way of this request through its levels, as a drawing. */
const drawing = (r) => {
  const no = r.decisions.find((d) => d.decision === 'no'), given = r.status === 'approved', first = firstName(r.user);
  const state = (s, i) => (no?.step === i ? 'stop' : given || s.done ? 'done' : s.current ? 'now' : 'off');
  const end = () => {
    if (given) return wfEnd('check', r.mine ? 'You have access' : `${first} has access`, `since ${dt(r.decided_at)}`, 'h5');
    if (r.status === 'pending') return wfEnd('clock', 'Access', 'once everyone needed said yes');
    return wfEnd('x', 'No access', { denied: `${no ? firstName(no.user) : 'Someone'} said no`, expired: 'nobody decided in time', cancelled: 'taken back' }[r.status], 'h3');
  };
  return workflow(r.steps.map((s, i) => ({ ...s, state: state(s, i) })), {
    yes: new Set(r.decisions.filter((d) => d.decision === 'yes').map((d) => d.user.id)), end: end(),
    start: html`${avatar(r.user.name, r.user.id)}<span><b>${r.mine ? 'You' : first} asked</b><small>${r.level}, ${r.minutes == null ? 'no end' : minutes(r.minutes)}</small></span>`,
  });
};
/** Where whoever asked enters the code that an approver told them. */
const codeForm = (r) => {
  const several = r.waiting_for.length > 1;
  return html`<form id="code"><div><b>Enter the ${several ? 'codes' : 'code'} from ${r.waiting_for.join(' and ')}</b><small>${several ? 'Each of them got one' : 'They got it'} by Slack or email. Call or message them and ask for it. They don't have to open pintu.</small></div>
    <div class="code-r">${codeInput({ name: 'code', size: 8, label: 'Code from the one who approves' })}<div class="err" role="alert"></div></div><button class="btn primary">Enter</button></form>`;
};
const decision = (d) => html`<li class="${d.decision === 'yes' ? 'resolved' : 'investigating'}"><div class="tl-h"><b>${d.user.name} said ${d.decision}</b><span>${dt(d.at)}${VIA[d.via] ? `, ${VIA[d.via]}` : ''}</span>${d.via === 'slack' ? brand('slack', 'xs') : ''}</div>${d.note ? html`<div class="muted">${d.note}</div>` : ''}</li>`;
const outcome = (r) => {
  if (r.status === 'pending') return html`<li class="identified"><div class="tl-h"><b>Waiting for ${r.waiting_for.join(' and ') || 'nobody who is here'}</b><span>until ${dt(r.expires_at)}</span></div></li>`;
  if (r.status === 'approved') return html`<li class="resolved"><div class="tl-h"><b>Access was given</b><span>${dt(r.decided_at)}</span></div>${r.mine ? html`<a class="btn sm" href="/">Connect</a>` : ''}</li>`;
  return html`<li><div class="tl-h"><b>${CLOSED[r.status]}</b><span>${dt(r.decided_at || r.expires_at)}</span></div></li>`;
};
const story = (r) => html`<ol class="timeline"><li><div class="tl-h"><b>${name(r)} asked</b><span>${dt(r.created_at)}</span></div>${r.reason ? html`<div class="reason">${r.reason}</div>` : html`<div class="faint">Without a reason.</div>`}</li>
  ${r.decisions.map(decision)}${outcome(r)}</ol>`;
const details = (r) => html`<dl class="dl"><dt>Who</dt><dd>${who(r.user)}</dd><dt>What</dt><dd><a class="row" href="/resources/${r.resource.id}">${kindIcon(r.resource)}${r.resource.name}, ${r.level}</a></dd>
  <dt>For</dt><dd>${minutes(r.minutes)}</dd><dt>Rule</dt><dd>${r.rule}</dd></dl>`;

export async function viewRequest({ root, params }) {
  const path = `/requests/${params.id}`;
  on(root, 'click', '[data-yes]', () => decide(stop.data(), true));
  on(root, 'click', '[data-no]', () => decide(stop.data(), false));
  on(root, 'click', '[data-back-out]', (_, b) => busy(b, async () => { await post(`${path}/cancel`); await stop.now(); }));
  on(root, 'submit', '#code', async (e, f) => {
    e.preventDefault();
    const b = $('button', f), err = $('.err', f);
    if (b.disabled) return;
    err.textContent = ''; b.disabled = true;
    try {
      const r = await post(`${path}/code`, { code: f.code.value });
      toast(r.approved ? 'Approved. You have access' : 'That counts as one approval');
      await stop.now();
    } catch (x) { err.textContent = x.message; wrongCode(f); } finally { b.disabled = false; }
  });
  const buttons = (r) => html`${r.can_deny ? html`<button type="button" class="btn" data-no>${ic('x')}Reject</button>` : ''}${r.can_approve ? html`<button type="button" class="btn primary" data-yes>${ic('check')}Approve</button>` : ''}`;
  const stop = await live(root, () => api(path), (r) => page(html`
    <header class="ph big">${stackIcon(r)}<div><h1>${r.level} on ${r.resource.name}</h1><p>${name(r)} asked ${ago(r.created_at)}${ASKED_VIA[r.via] || ''}.</p></div><div class="end">${chip(r.status)}</div></header>
    <div class="wf-x">${drawing(r)}</div>${r.code ? codeForm(r) : ''}
    <div class="cols req"><section><div class="sec-h"><h2>What happened</h2></div>${story(r)}</section>
      <section><div class="sec-h"><h2>Details</h2></div>${details(r)}${r.mine && r.status === 'pending' ? html`<div class="decide"><button type="button" class="btn ghost" data-back-out>Take back the request</button></div>` : ''}</section></div>`,
  [`Request ${r.id}`], r.can_approve || r.can_deny ? buttons(r) : ''), { every: 60000 });
  return stop;
}
