// pintu: the audit log, which has everything that ever happened here.
import { html, on, api, busy, toast, clock, avatar, ic } from './lib.js';
import { info } from './ui.js';
import { live } from './live.js';
import { serverList } from './list.js';
import { page, head, kindIcon, letterPic, iconPic, levelTag, copyLine, plural, empty } from './common.js';
import { userOptions, resourceOptions, workspaceOptions } from './pick.js';
import { hop } from './flow.js';

// Yes, no, or still open. Everything else is only a change, and gets a plain arrow.
const YES = /^(grant\.new|request\.(approve|code)|access\.(start|connect)|login|login\.cli|user\.(setup|join)|(workspace|project)\.enter|workspace\.manager|agent\.join|resource\.(new|back)|token\.new)$/;
const NO = /^(grant\.revoke|request\.(deny|expire|cancel|code\.failed)|access\.(failed|stuck)|(login|otp)\.failed|(workspace|project)\.leave|workspace\.unmanager|(user|team|rule|workspace|project|resource|agent|token)\.remove|user\.uninvite|resource\.gone)$/;
const BAD = /failed|stuck/;
const signOf = (action) => {
  if (YES.test(action)) return 'ok';
  if (NO.test(action)) return 'no';
  return action === 'request.new' ? 'open' : '';
};
/** A picture for the first part of an action, when the line is about nobody and nothing. */
const SORT = {
  login: ['key', 'h5'], otp: ['phone', 'h5'], user: ['user', 'h0'], team: ['users', 'h2'], rule: ['shield', 'h7'], agent: ['server', 'h4'], recording: ['terminal', 'h6'], settings: ['settings', 'gray'], token: ['bot', 'h5'], workspace: ['folder', 'h1'], project: ['folder', 'h1'], resource: ['database', 'h4'],
};
const own = html`<span class="pic own" title="pintu"><img src="/static/favicon.svg" alt=""></span>`;
const face = (u) => avatar(u.name, u.id, 'sm');
/** What a line is about. Workspaces were called projects before 0.3, and what is written stays as it is. */
const about = (l) => { const { project, ...x } = l.about || {}; return project ? { workspace: project, ...x } : x; };
/** Who it is about, an arrow, and what it is about. */
const picture = (l) => {
  const x = about(l), thing = x.resource ? kindIcon(x.resource) : x.workspace ? letterPic(x.workspace) : null;
  const by = l.by ? face({ name: l.who, id: l.by }) : l.who === 'pintu' ? own : iconPic(...SORT.agent);
  const to = () => {
    if (l.action === 'agent.join') return own;
    if (thing) return thing;
    if (x.user && x.user.id !== l.by) return face(x.user);
    return iconPic(...(SORT[l.action.split('.')[0]] || ['key', 'gray']));
  };
  return hop(thing && x.user ? face(x.user) : by, to(), signOf(l.action));
};
/** The names in a line stand out, so it can be read at a glance. */
const text = (l) => {
  const x = about(l), names = [x.user?.name, x.resource?.name, x.workspace?.name].filter(Boolean).sort((a, b) => b.length - a.length);
  if (!names.length) return l.text;
  const parts = l.text.split(new RegExp(`(${names.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})`));
  return parts.map((p) => (names.includes(p) ? html`<b>${p}</b>` : p));
};
const row = (l) => {
  const x = about(l), cls = `irow au ${BAD.test(l.action) ? 'bad' : ''}`;
  const inner = html`${picture(l)}<div><h3>${text(l)}</h3><div class="meta"><span>${x.user && x.user.id !== l.by ? `by ${l.who}` : l.who}</span>${x.level ? levelTag(x.level) : ''}${l.ip ? html`<span class="mono">${l.ip}</span>` : ''}<span class="faint">${l.action}</span></div></div><div class="right">${clock(l.at)}</div>`;
  return x.request ? html`<a class="${cls}" href="/requests/${x.request}">${inner}</a>` : html`<div class="${cls}">${inner}</div>`;
};

const ABOUT = [
  ['access', 'Using access'], ['recording', 'Recordings'], ['grant', 'Giving access'], ['request', 'Requests'], ['login', 'Sign-ins'], ['otp', 'Wrong one-time codes'], ['token', 'AI assistants'], ['user', 'People'], ['team', 'Teams'], ['workspace', 'Workspaces'],
  ['resource', 'Resources'], ['rule', 'Rules'], ['agent', 'Agents'], ['settings', 'Settings'],
];
/** Read the whole log again, and say whether every line is still what it was. */
async function check() {
  const r = await api('/audit/verify');
  if (!r.ok) return toast(r.line ? `Line ${r.line} was changed or removed` : `Lines at the end are missing. The last one that is left is ${r.lines}`, 'err');
  info({
    title: `All ${plural(r.lines, 'line')} are untouched`,
    body: html`<p class="muted">This is the fingerprint of the last line. Keep it somewhere else, together with the number of lines. If someone ever writes the whole log anew, line ${r.lines} gets another one.</p>${copyLine(r.last, { what: 'the fingerprint' })}`,
  });
}

export async function viewAudit({ root }) {
  const [everyone, resources, workspaces] = await Promise.all([api('/users'), api('/resources'), api('/workspaces')]);
  const picks = [{ name: 'about', label: 'About everything', options: ABOUT }, { name: 'user', label: 'Everyone', options: userOptions(everyone) }, { name: 'resource', label: 'Everything', options: resourceOptions(resources) }];
  if (workspaces.length) picks.push({ name: 'workspace', label: 'Every workspace', options: workspaceOptions(workspaces) });
  const list = serverList(root, {
    path: '/audit', size: 100, search: 'Search names, words and addresses', picks, row, when: (l) => l.at, word: 'line',
    take: (lines, limit) => ({ list: lines, more: lines.length === limit }), none: empty('list', 'Nothing yet', 'Everything that happens is written down here.'),
  });
  on(root, 'click', '[data-verify]', (_, b) => busy(b, check));
  return live(root, list.load, (d) => page(html`${head('Audit log', 'Everything that happened here. It only grows, and pintu notices when someone changes it.')}${list.draw(d)}`, [],
    html`<button type="button" class="btn" data-verify>${ic('shield')}Check it</button>`));
}
