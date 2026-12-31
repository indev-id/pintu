// pintu: MCP, with which AI assistants work in someone's name, and the personal tokens they do it with.
import { html, $, on, api, post, ago, dateOnly, ic, field, toggle } from './lib.js';
import { codeBlock, dialog, info, sh } from './ui.js';
import { live } from './live.js';
import { overseer, plainHttp, page, head, secHead, empty, note, brand, copyLine, iconPic, soonOver, remove } from './common.js';
import { tiles, pills } from './pick.js';

const json = (o) => JSON.stringify(o, null, 2);
/** Every program: its name, what to do with the token there, and in which form. */
const APPS = {
  claude: ['Claude Code', 'Run this once in a terminal. It counts for all your projects.', 'Terminal', 'bash', (url, bearer) => `claude mcp add --transport http --scope user pintu ${sh(url)} --header "Authorization: ${bearer}"`],
  cursor: ['Cursor', 'Put this into the file ~/.cursor/mcp.json. When there is something in it already, only add the part about pintu.', '~/.cursor/mcp.json', 'json', (url, bearer) => json({ mcpServers: { pintu: { url, headers: { Authorization: bearer } } } })],
  vscode: ['VS Code', 'Put this into the file ~/.copilot/mcp-config.json. When there is something in it already, only add the part about pintu.', '~/.copilot/mcp-config.json', 'json', (url, bearer) => json({ mcpServers: { pintu: { type: 'http', url, headers: { Authorization: bearer }, tools: ['*'] } } })],
  codex: ['Codex', 'Add this at the end of the file ~/.codex/config.toml.', '~/.codex/config.toml', 'toml', (url, bearer) => `[mcp_servers.pintu]\nurl = "${url}"\nhttp_headers = { "Authorization" = "${bearer}" }`],
  gemini: ['Gemini CLI', 'Run this once in a terminal. It counts for all your projects.', 'Terminal', 'bash', (url, bearer) => `gemini mcp add --transport http --scope user --header "Authorization: ${bearer}" pintu ${sh(url)}`],
  other: ['Another one', 'It needs an MCP server over HTTP, also called "streamable HTTP", and a header of your own.', 'Address and header', 'text', (url, bearer) => `${url}\nAuthorization: ${bearer}`],
};
const appIcon = (key) => brand(key === 'other' || !APPS[key] ? 'mcp' : key);
const DAYS = [[7, '7 days'], [30, '30 days'], [90, '90 days'], [365, '1 year']];
const TRY = ['What can I use in pintu right now, and until when?', 'I need to look something up in the orders database. Ask for access for one hour.', 'Is anyone still waiting for my yes?'];
const TRY_ALL = ['Who can change data in the production databases, and why?', 'What happened in pintu in the last two days?'];

const may = (t) => html`<span class="tag ${t.ask ? 'h2' : 'gray'}">${t.ask ? 'Looks and asks' : 'Only looks'}</span>${t.all ? html`<span class="tag h5">Sees everyone</span>` : ''}`;
const card = (t) => html`<article class="card"><header>${appIcon(t.app)}<div><h3>${t.name}</h3><p>${t.last_used_at ? `Used ${ago(t.last_used_at)} from ${t.ip}` : 'Not used yet'}</p></div></header>
  <div class="tags">${may(t)}</div>
  <footer><span class="${soonOver(t.expires_at) ? 'warn' : ''}">Until ${dateOnly(t.expires_at)}</span><button type="button" class="btn sm ghost" data-drop="${t.id}" data-name="${t.name}">Remove</button></footer></article>`;
export const tokenCards = (list) => html`<div class="cards">${list.map(card)}</div>`;
export const dropToken = (b) => remove(`/tokens/${b.dataset.drop}`, { title: `Remove "${b.dataset.name}"?`, body: 'The assistant that uses it is shut out right away. What it asked for stays.' });

/** What someone does with a new token. This is the only time that it can be seen. */
function setUp(key, { token }) {
  const [name, what, title, lang, code] = APPS[key], bearer = `Bearer ${token}`, url = `${location.origin}/mcp`;
  info({
    title: key === 'other' ? 'Connect your assistant' : `Connect ${name}`, sub: 'Shown only once, because the token is in it.', pic: appIcon(key), stay: true, cls: 'wide',
    body: html`<p class="muted">${what}</p>${codeBlock(code(url, bearer), lang, { title })}
      ${plainHttp(url) && !/^[^/]+\/\/[^/:]+\.localhost[:/]/.test(url) ? note('alert', html`<b>This pintu has no https.</b> Whoever can listen in on your network can read the token, and use it.`, 'warn') : ''}
      ${note('key', html`<b>It is yours alone.</b> Keep it out of shared files and chats. A project can still share the settings, with a token for each person. <a class="link" href="https://github.com/indev-id/pintu/blob/main/docs/mcp.md#for-a-whole-team" target="_blank" rel="noopener">Show me how</a>`)}
      <div class="field"><span class="lbl">Then ask it something</span>${copyLine(TRY[0], { what: 'the question' })}</div>`,
  });
}
function newToken() {
  let own = '';
  const m = dialog({
    title: 'New MCP token', sub: 'With it, an assistant works in your name.', pic: iconPic('bot', 'h5'), act: 'Make the token', cls: 'wide',
    body: html`<div class="field"><span class="lbl">For which one?</span>${tiles('app', 'Assistant', Object.entries(APPS).map(([k, [name]]) => [k, name, '', appIcon(k)]), 'claude')}</div>
      ${field('Name', html`<input type="text" name="name" maxlength="60" required value="${APPS.claude[0]}" placeholder="Claude Code on my laptop">`, 'So you know which one it is later. It is also in the audit log.')}
      <div class="field"><span class="lbl">What may it do?</span>${tiles('may', 'What it may do', [['ask', 'Look and ask', 'It can also ask for access, enter a code you got, and end what you use.', iconPic('inbox', 'h2')], ['look', 'Only look', 'It can find things and tell you what you have.', iconPic('eye', 'gray')]], 'ask')}</div>
      ${overseer() ? toggle('all', false, 'Also see what everyone does', 'Everyone\'s access and requests, and the audit log. It still can\'t change anything there.') : ''}
      <div class="field"><span class="lbl">For how long?</span>${pills('days', 'For how long', DAYS, 30)}</div>`,
    send: async (d) => {
      const r = await post('/tokens', { name: d.name, app: d.app, ask: d.may === 'ask', all: !!d.all, days: +d.days });
      return () => setUp(d.app, r);
    },
  });
  // The name follows the program, until someone types their own.
  const name = $('[name=name]', m.el);
  name.oninput = () => { own = name.value; };
  on(m.el, 'change', '[name=app]', (_, i) => { if (!own) name.value = i.value === 'other' ? '' : APPS[i.value][0]; });
}

const can = (icon, list) => html`<ul class="plain">${list.map((t) => html`<li>${ic(icon)}<span>${t}</span></li>`)}</ul>`;
export async function viewMcp({ root }) {
  on(root, 'click', '[data-new]', newToken);
  on(root, 'click', '[data-drop]', (_, b) => dropToken(b));
  const make = (cls = 'primary') => html`<button type="button" class="btn ${cls}" data-new>${ic('plus')}New token</button>`;
  return live(root, () => api('/tokens'), ({ on: open, tokens }) => page(html`${head('MCP', 'Connect Claude Code, Cursor and others with a token of your own. They look things up here and ask for access, in your name.')}
    ${open ? '' : note('alert', html`<b>An admin turned MCP off.</b> No assistant can use pintu right now, and there are no new tokens.`, 'warn')}
    ${tokens.length ? tokenCards(tokens) : open ? empty('bot', 'No assistant yet', 'Make a token, and connect the assistant that you already use. It takes a minute.', html`<div class="logos">${['claude', 'cursor', 'vscode', 'codex', 'gemini'].map((k) => brand(k))}</div>${make()}`) : ''}
    <div class="cols even"><section>${secHead('What it can do')}${can('check', ['Find servers, databases and files, and say who decides about them', 'Ask for access, and tell you when someone said yes', 'Show the command with which you connect', 'End what you no longer need'])}</section>
      <section>${secHead('What it can\'t do')}${can('x', ['Approve or deny a request, not even yours', 'See a password or a key. You connect yourself, with your own code', 'Change settings, rules or people', 'Work any longer than its token, or your account'])}</section></div>
    ${secHead('Things to ask it')}<div class="stack tight questions">${[...TRY, ...(overseer() ? TRY_ALL : [])].map((q) => copyLine(q, { what: 'the question' }))}</div>`,
  [], open && tokens.length ? make() : ''), { every: 30000 });
}
