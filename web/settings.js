// pintu: settings. How pintu looks, reaches people and stays safe.
import { html, attrs, raw, $, api, post, put, toast, busy, submit, field, opt, block, toggle, passwordInput } from './lib.js';
import { info } from './ui.js';
import { whoAmI, page, head, note, brand, bytes, plural } from './common.js';

const SECURITY = [['starttls', 'STARTTLS'], ['tls', 'TLS'], ['none', 'None, only inside your own network']];
const form = (s) => {
  const text = (name, label, hint, more) => field(label, html`<input ${attrs({ type: 'text', name, value: s[name], autocomplete: 'off', ...more })}>`, hint);
  const secret = (name, label, hint, placeholder) => field(label, passwordInput({ name, value: s[name], placeholder, autocomplete: 'off' }), hint);
  const address = s.fixed_url ? ['Set when pintu was started, which counts more than this.', { placeholder: s.url, disabled: true }] : ['Used in links and messages. It must be the one that people open.', { placeholder: s.url }];
  return html`<form>
    ${block('General', '', html`${text('site_name', 'Name', '', { placeholder: 'pintu', required: true, maxlength: 60 })}${text('base_url', 'Address', ...address)}`)}
    ${block('Sign-in', '', toggle('require_2fa', s.require_2fa, 'Everyone needs an authenticator app', 'Without it, a stolen password is enough to ask in the name of someone.'))}
    ${block('Recordings', 'What people did on servers that are recorded.', text('keep_recordings', 'Delete them after', `In days. With 0 they stay for good. Now there ${s.recordings.count === 1 ? 'is' : 'are'} ${plural(s.recordings.count, 'recording')}, which take ${bytes(s.recordings.bytes)}.`, { type: 'number', placeholder: '90', min: 0, max: 3650, required: true }))}
    ${block(html`${brand('slack', 'xs')}Slack`, html`Approvers get a message with their code, and people can ask with <b>/pintu</b>.`, html`
      ${secret('slack_token', opt('Bot token'), 'It needs chat:write, im:write, users:read, users:read.email and commands.', 'xoxb-…')}
      ${text('slack_channel', opt('Channel for news'), 'Everyone there reads along, so codes are never sent to it.', { placeholder: '#access' })}
      ${secret('slack_app_token', opt('App token'), html`For the command <b>/pintu</b>. pintu calls Slack, so this also works when pintu is only on your own network.`, 'xapp-…')}
      ${secret('slack_signing', opt('Signing secret'), html`Only without an app token: then Slack has to reach <b>${s.url}/api/slack/command</b>`, 'From the page of your Slack app')}`)}
    ${block('Email', 'The same messages and codes, for people without Slack. Also sends invitations.', html`
      <div class="grid2">${text('smtp_host', opt('Mail server'), '', { placeholder: 'smtp.example.com' })}${text('smtp_port', 'Port', '', { type: 'number', placeholder: '587', min: 1, max: 65535, required: true })}</div>
      ${field('Encryption', html`<select name="smtp_security">${SECURITY.map(([k, l]) => html`<option value="${k}" ${raw(k === s.smtp_security ? 'selected' : '')}>${l}</option>`)}</select>`)}
      <div class="grid2">${text('smtp_user', opt('User'), '', { placeholder: 'pintu@example.com' })}${secret('smtp_pass', opt('Password'), '', 'Of that mail account')}</div>
      ${text('smtp_from', 'From', '', { type: 'email', placeholder: 'pintu@example.com' })}`)}
    ${block('Webhook', 'Tells another program about requests and access. Never includes codes.', html`
      ${text('webhook_url', opt('Address'), '', { type: 'url', placeholder: 'https://example.com/hooks/pintu' })}
      ${secret('webhook_secret', opt('Secret'), 'Signs every message, in the header X-Pintu-Signature.', 'Something long that only both sides know')}`)}
    <div class="sticky-actions"><div class="err" role="alert"></div><button type="button" class="btn" data-test>Send a test</button><button class="btn primary">Save</button></div></form>`;
};
const tested = (list) => info({ title: 'Test', body: list.map((c) => note(c.error ? 'alert' : 'check', html`<b>${c.channel}</b><br>${c.error || 'Sent to you. Check that it arrived.'}`)) });

export async function viewSettings({ root }) {
  let s = await api('/settings');
  root.innerHTML = String(page(html`${head('Settings', 'How pintu looks, reaches people and stays safe.')}${form(s)}`));
  submit($('form', root), async (d) => {
    // Only what is different, so two admins who save at the same time don't undo each other.
    const now = Object.fromEntries(Object.entries(d).filter(([k, v]) => v !== (s[k] ?? '')));
    if (!Object.keys(now).length) return toast('Nothing changed');
    await put('/settings', now);
    s = { ...s, ...now };
    await whoAmI(); toast('Saved');
  });
  $('[data-test]', root).onclick = (e) => busy(e.currentTarget, async () => tested(await post('/settings/test')));
}
