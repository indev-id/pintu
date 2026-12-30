// pintu: what people did on servers, as the agents wrote it down.
import { html, $, on, api, reach, ApiError, dt, dur, clock, ic } from './lib.js';
import { live } from './live.js';
import { serverList } from './list.js';
import { user, overseer, seesAll, page, head, bigHead, secHead, empty, note, stackIcon, levelTag, bytes, plural } from './common.js';
import { userOptions, resourceOptions } from './pick.js';
import { facts, fact } from './metrics.js';
import { readCast, study, player } from './player.js';

const KINDS = { terminal: ['terminal', 'In a terminal'], command: ['code', 'A command'], files: ['folder', 'Files'] };
const name = (r) => (r.user.id === user().id ? 'You' : r.user.name);
const long = (r) => (r.ended_at - r.started_at < 1000 ? '< 1s' : dur(r.ended_at - r.started_at));
/** How it ended, and whether that is something to look at. */
const ending = (r) => (r.exit == null ? ['Cut off', 'It ended while something was still going on.'] : r.exit ? [`With error ${r.exit}`, ''] : ['Normally', '']);

// ------------------------------------------------------------------ all of them
const what = (r) => (r.kind === 'command' ? html`<span class="mono cut">${r.command}</span>` : html`<span>${KINDS[r.kind][1]}</span>`);
const row = (r) => html`<a class="irow res" href="/recordings/${r.id}">${stackIcon(r)}<div><h3>${name(r)} on ${r.resource.name} ${levelTag(r.level)}</h3>
    <div class="meta">${ic(KINDS[r.kind][0])}${what(r)}${r.exit == null ? html`<span class="warn">Cut off</span>` : r.exit && r.kind !== 'files' ? html`<span>Error ${r.exit}</span>` : ''}</div></div>
  <div class="right">${clock(r.started_at)}<div class="faint">${long(r)}</div></div></a>`;

/** A link to what was recorded during one use of an access. */
export const recordingsOf = (a) => (a.recordings ? html`<a class="btn sm" href="${a.recordings === 1 ? `/recordings/${a.recording}` : `/recordings?access=${a.id}`}">${ic('terminal')}${a.recordings === 1 ? 'Recording' : plural(a.recordings, 'recording')}</a>` : '');

export async function viewRecordings({ root }) {
  const all = seesAll(), access = new URLSearchParams(location.search).get('access');
  const [everyone, resources] = await Promise.all([all ? api('/users') : [], api('/resources')]);
  const servers = resources.filter((r) => r.kind === 'ssh');
  const picks = [{ name: 'resource', label: 'Every server', options: resourceOptions(servers) }, { name: 'kind', label: 'Every kind', options: Object.entries(KINDS).map(([k, [, l]]) => [k, l]) }];
  if (all) picks.unshift({ name: 'user', label: 'Everyone', options: userOptions(everyone) });
  const list = serverList(root, {
    path: '/recordings', size: 60, search: 'Search names and servers', picks, row, when: (r) => r.started_at, word: 'recording', also: { ...(access ? { access } : {}), ...(all || !overseer() ? {} : { user: user().id }) },
    take: (l, limit) => ({ list: l, more: l.length === limit }),
    none: servers.some((r) => r.recorded) ? empty('terminal', 'Nothing yet', 'A recording shows up here once someone is done on a server.')
      : empty('terminal', 'No server is recorded', all ? html`Whoever runs the agent can switch it on for a server, with <span class="mono">record = true</span> in its settings.` : 'You will see it before you connect, if one ever is.'),
  });
  return live(root, list.load, (d) => page(html`${head('Recordings', all ? 'What people did on servers. It comes in once they are done.' : 'What you did on servers. Admins and auditors see it too.')}
    ${access ? note('terminal', html`Only what was recorded during one use. <a class="linkish" href="/recordings">Show all</a>`, 'lead') : ''}${list.draw(d)}`));
}

// ------------------------------------------------------------------ one of them
async function getCast(id) {
  const res = await reach(`/api/recordings/${id}/cast`, { credentials: 'same-origin' });
  if (!res.ok) throw new ApiError((await res.json().catch(() => null))?.error || `Request failed (${res.status})`, res.status);
  return readCast(await res.text());
}
// Colors and the like. Without a terminal nobody asked for them.
const plain = (s) => s.replace(/\x1b(\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(\x07|\x1b\\)?|.)/g, '').replace(/\r\n/g, '\n').replace(/[^\n\t\x20-\x7e\xa0-\uffff]/g, '');

/** When something happened, as the time of that day. */
const when = (r, at) => new Date(r.started_at + at * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });

/** Without a terminal there is no history to make: what went in and what came out, one after the other. */
function asText(r, { events }) {
  if (r.kind === 'files') {
    const lines = events.filter((e) => e.kind === 'o').flatMap((e) => plain(e.data).split('\n').filter(Boolean).map((l) => [e.at, l]));
    return lines.length ? html`<ol class="typed wide">${lines.map(([at, l]) => html`<li><time>${when(r, at)}</time><code class="${l.startsWith("didn't work") ? 'warn' : ''}">${l}</code></li>`)}</ol>` : html`<p class="muted pad">Only looked around. No file was read, changed or removed.</p>`;
  }
  const parts = events.filter((e) => 'oi'.includes(e.kind)).map((e) => (e.kind === 'i' ? html`<i>${plain(e.data)}</i>` : plain(e.data)));
  return html`<pre class="output"><b>$ ${r.command}</b>\n${parts}</pre>${events.some((e) => e.kind === 'i') ? html`<p class="hint">What was sent to the command is <span class="sent">blue</span>.</p>` : ''}`;
}

// More than this of one command only when someone wants it.
const LINES = 12;
/** One command and what came back. With something to look for, only the lines that have it. */
function step(r, x, n, find, open) {
  const lines = x.out ? x.out.split('\n') : [], fits = find ? lines.filter((l) => l.toLowerCase().includes(find)) : [], shown = fits.length && !open ? fits : lines;
  const more = open ? lines.length > LINES || fits.length : lines.length > Math.min(LINES, shown.length);
  return html`<li><time>${when(r, x.at)}</time><div><code class="cmd"><span>${x.prompt}</span> ${x.cmd}</code>
    ${shown.length ? html`<pre>${(open ? shown : shown.slice(0, LINES)).join('\n')}</pre>` : ''}${more ? html`<button type="button" class="linkish" data-open="${n}">${open ? 'Show less' : `Show all ${plural(lines.length, 'line')}`}</button>` : ''}
    ${x.full ? html`<p class="hint">This took over the whole screen, like an editor does. <button type="button" class="linkish" data-from="${x.i}">See it in the replay</button></p>` : ''}</div></li>`;
}

export async function viewRecording({ root, params }) {
  const r = await api(`/recordings/${params.id}`), [end, about] = ending(r), screen = r.kind === 'terminal', mine = r.user.id === user().id;
  const cast = await getCast(r.id);
  const tools = html`<label class="searchbox">${ic('search')}<input type="search" data-find placeholder="Search commands and output" aria-label="Search commands and output" autocomplete="off" spellcheck="false"></label><button type="button" class="btn" data-replay aria-expanded="false">${ic('play')}Replay</button>`;
  root.innerHTML = String(page(html`${bigHead(stackIcon(r), `${name(r)} on ${r.resource.name}`, html`as ${levelTag(r.level)}`, html`<a class="btn" href="/resources/${r.resource.id}">Open the server</a><a class="btn" href="/api/recordings/${r.id}/cast" download>${ic('down')}Download</a>`)}
    ${facts([fact('Started', dt(r.started_at)), fact('Took', long(r)), fact('Ended', html`<span class="${r.exit == null ? 'warn' : ''}">${end}</span>`, about), fact('What it was', KINDS[r.kind][1], bytes(r.size))])}
    ${screen ? html`${secHead('History', '', tools)}<div class="replay" hidden><p class="hint">This is over. The replay shows it again, the way it was on the screen.</p><div data-player></div></div><div data-history><p class="muted pad">Reading it…</p></div>`
    : html`${secHead(r.kind === 'files' ? 'What happened to files' : 'What went in and out')}${asText(r, cast)}`}
    <p class="hint foot-note">${mine ? 'Admins and auditors can look at this too.' : 'That you looked at this is in the audit log.'} The fingerprint is there as well: <span class="mono">${r.hash.slice(0, 16)}…</span></p>`, [`${name(r)}, ${dt(r.started_at)}`]));
  if (!screen) return null;

  // The replay is only made when someone wants it.
  const box = $('.replay', root), button = $('[data-replay]', root);
  let replay = null;
  const show = async (yes) => {
    box.hidden = !yes; button.setAttribute('aria-expanded', yes);
    if (yes) return replay ??= player($('[data-player]', root), cast);
    (await replay)?.stop(); replay = null;
  };
  on(root, 'click', '[data-replay]', () => show(box.hidden));
  on(root, 'click', '[data-from]', async (_, b) => { const p = await show(true); box.scrollIntoView({ block: 'center' }); p.go(+b.dataset.from); });

  const found = await study(cast), open = new Set(), find = $('[data-find]', root), out = $('[data-history]', root);
  const draw = () => {
    const q = find.value.trim().toLowerCase(), list = found.steps.map((x, n) => [x, n]).filter(([x]) => !q || `${x.cmd}\n${x.out}`.toLowerCase().includes(q));
    out.innerHTML = String(html`${found.cut ? html`<p class="hint pad">It was very long, so this is only the last part. The download has all of it.</p>` : ''}
      ${found.before && !q ? html`<pre class="before">${found.before}</pre>` : ''}
      ${list.length ? html`<ol class="typed wide did">${list.map(([x, n]) => step(r, x, n, q, open.has(n)))}</ol>` : q ? empty('search', 'Nothing fits', 'No command and no output has these words.') : html`<p class="muted pad">Nobody typed a command.</p>`}`);
  };
  on(root, 'input', '[data-find]', () => { open.clear(); draw(); });
  on(root, 'click', '[data-open]', (_, b) => { const n = +b.dataset.open; if (!open.delete(n)) open.add(n); draw(); });
  draw();
  return () => show(false);
}
