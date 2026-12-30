// pintu: your own name, password, authenticator app and sign-ins.
import { html, raw, $, $$, on, api, post, put, del, copy, busy, toast, ago, avatar, ic, field, block, formData, codeInput, passwordInput, newPassword } from './lib.js';
import { dialog, info } from './ui.js';
import { live } from './live.js';
import { faceKeys, faceName, faceOf, faceSvg } from './faces.js';
import { user, startOver, page, head } from './common.js';

/** What someone sees while they set up an app. The code that it shows proves that it worked. */
export const enrollForm = (e) => html`<div class="qr"><img src="data:image/svg+xml,${encodeURIComponent(e.qr)}" alt="QR code for your authenticator app"></div>
  <p class="hint">Can't scan it? Type this key: <button type="button" class="chip mono" data-key="${e.secret}">${e.secret.match(/.{1,4}/g).join(' ')}</button></p>
  <div class="ask-in"><span class="lbl">Then type the code that the app shows</span>${codeInput()}</div>`;
on(document, 'click', '[data-key]', (_, b) => copy(b.dataset.key));
export const recoveryList = (codes) => html`<div class="recovery">${codes.map((c) => html`<code>${c}</code>`)}</div>`;

const keepThese = (codes) => info({
  title: 'Keep these codes', stay: true, close: 'I saved them', body: html`<p class="muted">Each one signs you in once when your phone is gone. They are not shown again.</p>${recoveryList(codes)}`,
  foot: html`<button type="button" class="btn" data-cp="${codes.join('\n')}">${ic('copy')}Copy</button>`, onClose: startOver,
});
async function setUpApp() {
  const e = await post('/auth/2fa');
  dialog({
    title: 'Set up your authenticator app', stay: true, act: 'Continue', body: enrollForm(e),
    send: async (d) => { const r = await post('/auth/2fa/confirm', { ticket: e.ticket, otp: d.otp }); return () => keepThese(r.recovery); },
  });
}

/** All the faces, with their names. */
function chooseFace() {
  const now = faceOf(user().id);
  const m = dialog({
    title: 'Choose your avatar', sub: 'Everyone here sees it next to your name.', cls: 'big', act: 'Use this one', foot: html`<button type="button" class="btn" data-any>${ic('zap')}Surprise me</button><span class="grow"></span>`,
    body: html`<div class="faces-g" role="radiogroup" aria-label="Avatar">${faceKeys.map((k) => html`<label><input type="radio" name="face" value="${k}" ${raw(k === now ? 'checked' : '')}><span class="avatar">${raw(faceSvg(k))}</span><small>${faceName(k)}</small></label>`)}</div>`,
    send: async (d) => { await put('/auth/profile', { name: user().name, face: d.face }); await startOver(); return `You are ${faceName(d.face)} now`; },
  });
  $('[data-any]', m.el).onclick = () => {
    const others = $$('[name=face]:not(:checked)', m.el), i = others[Math.floor(Math.random() * others.length)];
    i.checked = true; i.closest('label').scrollIntoView({ block: 'center', behavior: 'smooth' }); i.focus({ preventScroll: true });
  };
}

const session = (s) => html`<div>${ic(s.kind === 'cli' ? 'terminal' : 'globe')}<span><b>${s.name}</b><small>${s.ip}, ${s.current ? 'this one' : `used ${ago(s.last_used_at)}`}</small></span>${s.current ? '' : html`<button type="button" class="btn sm" data-out="${s.id}">Sign out</button>`}</div>`;
export async function viewProfile({ root }) {
  on(root, 'click', '[data-out]', (_, b) => busy(b, async () => { await del(`/auth/sessions/${b.dataset.out}`); await stop.now(); }));
  on(root, 'click', '[data-2fa]', (_, b) => busy(b, setUpApp));
  on(root, 'click', '[data-faces]', chooseFace);
  on(root, 'submit', '#name', (e, f) => { e.preventDefault(); busy($('button', f), async () => { await put('/auth/profile', formData(f)); await startOver(); toast('Saved'); }); });
  on(root, 'submit', '#pw', (e, f) => { e.preventDefault(); busy($('.btn', f), async () => { await put('/auth/password', formData(f)); f.reset(); await stop.now(); toast('Changed. You are signed out everywhere else'); }); });
  const stop = await live(root, () => api('/auth/sessions'), (list) => page(html`${head('Profile', user().email)}
    ${block('Avatar', 'Your face in here. Until you choose one, it is picked by your email address.', html`<div class="row face-now">${avatar(user().name, user().id, 'lg')}<div><b>${faceName(faceOf(user().id))}</b><button type="button" class="btn" data-faces>Choose another</button></div></div>`)}
    ${block('Name', 'Others see this when you ask or approve.', html`<form id="name" class="row"><input type="text" name="name" value="${user().name}" maxlength="60" placeholder="First and last name" required aria-label="Name"><button class="btn">Save</button></form>`)}
    ${block('Authenticator app', 'Its codes prove that it is you who approves and connects.', html`<div class="row"><span class="chip ${user().two_factor ? 'ok' : ''}">${user().two_factor ? 'Set up' : 'Not set up'}</span><button type="button" class="btn" data-2fa>${user().two_factor ? 'Move to another phone' : 'Set up'}</button></div>`)}
    ${block('Password', 'A new one signs you out everywhere else, and shuts out your AI assistants.', html`<form id="pw" class="stack">${field('Current password', passwordInput({ name: 'old', autocomplete: 'current-password', placeholder: 'The one you use now', required: true }))}${newPassword('New password', 'new')}<div><button class="btn">Change password</button></div></form>`)}
    ${block('Where you are signed in', 'A sign-in lasts a week.', html`<div class="slist">${list.map(session)}</div>`)}`));
  return stop;
}
