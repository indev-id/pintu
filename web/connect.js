// pintu: opening what someone has access to, and getting a computer ready for that.
import { html, $, on, post, confirmDialog, submit, busy, dt, ic, block, codeInput } from './lib.js';
import { codeBlock, info, sh } from './ui.js';
import { changed } from './live.js';
import { installCommand, loginCommand, command, page, head, empty, note, brand, copyLine, throughAgent } from './common.js';

const WHAT = {
  ssh: 'This signs you in to the server. Your key is made for this one time and thrown away afterwards.',
  logs: 'This shows the log and follows it.',
  tcp: 'This opens the port on your own computer, until you press Ctrl-C.',
};
const CLUSTER = 'This opens the cluster on your own computer and writes a kubeconfig for it, for kubectl, Lens or k9s. The one you have already stays as it is. The account disappears when you press Ctrl-C.';
const STORAGE = 'This opens the bucket on your own computer and shows an address and a key. Paste them into the program you already use, like Cyberduck or rclone. They stop working when you press Ctrl-C.';
const DATABASE = 'This opens the database on your own computer and shows an address, user and password. Paste them into the program you already use. The account disappears when you press Ctrl-C.';

/** How to use an access that someone has. */
export function connectHelp(g) {
  const r = g.resource, files = r.kind === 's3' && !throughAgent(r), cluster = r.kind === 'kubernetes', direct = files || (g.direct && !['ssh', 'logs'].includes(r.kind));
  const here = files ? html`Make a key here, and paste it into the program you already use, like Cyberduck or rclone. It opens the files directly at the provider, and is deleted when its time is over.`
    : cluster ? html`Make an account here, and use its kubeconfig with kubectl, Lens or k9s. It works at <b>${g.direct}</b>, and is deleted when its time is over.`
    : html`Make an account here, and paste it into the program you already use, like DBeaver or Compass. It works at <b>${g.direct}</b>, and is deleted when its time is over.`;
  const m = info({
    title: `Connect to ${r.name}`, close: 'Close', primary: false,
    body: html`${direct ? html`<p class="muted">${here}</p>
      <div><button type="button" class="btn primary" data-make>${ic(files ? 'key' : 'plug')}${files ? 'Make a key now' : 'Make an account now'}</button></div>` : html`<p class="muted">${WHAT[r.kind] || (cluster ? CLUSTER : r.kind === 's3' ? STORAGE : DATABASE)}</p>`}
      ${codeBlock(command(r, g.level), 'bash', { title: direct ? 'Or on the command line' : 'On your computer' })}
      ${r.kind === 'ssh' ? html`<p class="hint">For scp, sftp or another program, add --tunnel to get the settings instead.</p>` : ''}${r.recorded ? note('terminal', html`<b>What you do there is recorded.</b> Admins and auditors can look at it afterwards.`) : ''}
      <details class="adv"><summary>${ic('chevron')}First time on this computer?</summary><div class="body">${codeBlock(`${installCommand()}\n${loginCommand()}`, 'bash', { title: 'Mac or Linux' })}<p class="hint">On Windows, download pintu.exe from the releases on GitHub, then run the second line.</p></div></details>`,
  });
  const b = $('[data-make]', m.el);
  if (b) b.onclick = () => busy(b, async () => { const a = await post('/access', { grant_id: g.id }); m.close(); credentials(a); changed(); });
}
/** What was made just now, for something that people reach without a tunnel. */
function credentials(a) {
  if (a.resource.kind === 'kubernetes') return kubeconfig(a);
  const c = a.credentials, files = a.resource.kind === 's3', [host, port] = a.direct.split(/:(?=\d+$)/);
  const rows = (files ? [['Access key', c.access_key], ['Secret key', c.password], ['Endpoint', c.endpoint], ['Region', c.region], ['Bucket', c.database], ['Folder', c.folder]]
    : [['Host', host], ['Port', port], ['User', c.username], ['Password', c.password], ['Database', c.database]]).filter(([, v]) => v);
  // For the programs that read it from there.
  // An old session token would spoil the key, and older versions of aws only know the region by its other name.
  const env = () => `unset AWS_SESSION_TOKEN\nexport AWS_ACCESS_KEY_ID=${sh(c.access_key)}\nexport AWS_SECRET_ACCESS_KEY=${sh(c.password)}\nexport AWS_REGION=${sh(c.region)} AWS_DEFAULT_REGION=${sh(c.region)}\nexport AWS_ENDPOINT_URL_S3=${sh(c.endpoint)}\naws s3 ls ${sh(`s3://${c.database}/${c.folder}`)}`;
  info({
    title: files ? `Your key for ${a.resource.name}` : `Your account on ${a.resource.name}`, stay: true,
    body: html`<p class="muted">Shown only once. It ends ${dt(a.expires_at)}, or as soon as you end it on the start page.</p>
      <div class="stack tight">${rows.map(([k, v]) => html`<div class="kv"><span>${k}</span>${copyLine(v, { what: k })}</div>`)}</div>
      ${files ? html`<details class="adv"><summary>${ic('chevron')}For the AWS command line</summary><div class="body">${codeBlock(env(), 'bash', { title: 'Paste it into a terminal' })}</div></details>` : ''}`,
  });
}
/** The same for a cluster, as the file that every program for it reads. A string of JSON is one of YAML too. */
function kubeconfig(a) {
  const c = a.credentials, q = JSON.stringify, name = q(a.resource.name);
  const file = ['apiVersion: v1', 'kind: Config', `current-context: ${name}`, 'clusters:', `- name: ${name}`, '  cluster:', `    server: ${q(`https://${a.direct}`)}`, `    tls-server-name: ${q(c.endpoint)}`,
    c.certificate && `    certificate-authority-data: ${q(c.certificate)}`, 'contexts:', `- name: ${name}`, '  context:', `    cluster: ${name}`, `    user: ${q(c.username)}`, c.database && `    namespace: ${q(c.database)}`,
    'users:', `- name: ${q(c.username)}`, '  user:', `    token: ${q(c.password)}`].filter(Boolean).join('\n');
  info({
    title: `Your account on ${a.resource.name}`, stay: true,
    body: html`<p class="muted">Shown only once. It ends ${dt(a.expires_at)}, or as soon as you end it on the start page.</p>
      ${codeBlock(file, 'yaml', { title: `Save it as ${a.resource.name}.yaml` })}${codeBlock(`export KUBECONFIG=${sh(`${a.resource.name}.yaml`)}\nkubectl get pods`, 'bash', { title: 'Then, in the same folder' })}`,
  });
}
export async function giveBack(id) {
  if (!await confirmDialog({ title: 'Give this access back?', body: 'It ends right away. You can ask for it again.', confirm: 'Give it back' })) return;
  await post(`/grants/${id}/revoke`); changed();
}

// ------------------------------------------------------------------ the first day
const STEPS = [
  ['two_factor', 'phone', 'Set up your authenticator app', 'Its codes prove that it is you.', '/profile', 'Set it up'],
  ['computer', 'terminal', 'Connect your computer', 'Install pintu there and sign in once.', '/cli', 'Show me how'],
  ['used', 'plug', 'Open something', 'Ask for it, then connect with the program you already use.', '/resources', 'See what there is'],
];
/** What someone does on the first day. Gone once it is done. `few` leaves out the last one, which people who only run pintu never do. */
export const firstSteps = (progress, few = false) => {
  const list = STEPS.map(([key, ...x]) => [progress[key], ...x]), next = list.findIndex(([done]) => !done);
  if (next < 0 || (few && next === 2)) return '';
  return html`<ol class="first">${list.map(([done, icon, title, text, href, act], i) => html`<li class="${done ? 'done' : i === next ? 'now' : ''}"><span class="n">${ic(done ? 'check' : icon)}</span><div><b>${title}</b><small>${done ? 'Done' : text}</small>${done ? '' : html`<a class="btn sm ${i === next ? 'primary' : ''}" href="${href}">${act}</a>`}</div></li>`)}</ol>`;
};

// ------------------------------------------------------------------ signing in a computer
const isIt = (c) => html`<div class="confirm"><h2>Sign in this computer?</h2><dl class="dl"><dt>Name</dt><dd>${c.name}</dd><dt>Address</dt><dd>${c.ip}${c.ip === c.yours ? ', the same as yours here' : ''}</dd></dl>
  ${c.ip === c.yours ? '' : note('alert', html`It has <b>another address</b> than this browser (${c.yours}). Did someone send you this code? Then stop: they would get your access.`)}
  <div class="row"><button type="button" class="btn primary" data-ok>Yes, that is mine</button><button type="button" class="btn ghost" data-no>No</button></div></div>`;
const three = () => html`${block('1. Install', 'Once on every computer.', html`${codeBlock(installCommand(), 'bash', { title: html`${brand('apple', 'xs')}${brand('ssh', 'xs')}Mac or Linux` })}<p class="hint row">${brand('windows', 'xs')}On Windows, download pintu.exe from the releases on GitHub.</p>`)}
  ${block('2. Sign in', 'It shows a code.', codeBlock(loginCommand(), 'bash', { title: 'On that computer' }))}
  ${block('3. Enter the code', 'Only one that you see on your own computer right now.', html`<form id="look" class="stack">${codeInput({ name: 'code', size: 8, letters: true, label: 'Code that your computer shows' })}<div class="err" role="alert"></div><div><button class="btn primary">Continue</button></div></form>`)}`;
export async function viewCli({ root }) {
  const paint = (inner) => { root.innerHTML = String(page(html`${head('Connect a computer', 'For the command line, which opens servers and databases.')}${inner}`)); };
  let code = '';
  const start = () => {
    paint(three());
    submit($('#look', root), async (d) => { code = d.code; paint(isIt(await post('/cli/look', { code }))); });
  };
  on(root, 'click', '[data-no]', start);
  on(root, 'click', '[data-ok]', (_, b) => busy(b, async () => {
    await post('/cli/confirm', { code });
    paint(empty('check', 'That computer is signed in', 'You can go back to it now.', html`<a class="btn" href="/">Go to the start</a>`));
  }));
  start();
}
