// pintu: everything before you are in: signing in, the first admin, invitations, and the authenticator app.
import { html, $, post, copy, submit, logoHtml, ic, field, passwordInput, newPassword, codeInput, nextCode } from './lib.js';
import { codeBlock } from './ui.js';
import { S, user, whoAmI, startOver } from './common.js';
import { enrollForm, recoveryList } from './profile.js';
import { scene } from './scene.js';

export const credit = () => html`<footer class="credit"><span>pintu ${S.me?.version || ''}</span><a href="https://github.com/indev-id/pintu" target="_blank" rel="noopener">Open-source temporary access</a></footer>`;
function show(inner) {
  document.body.innerHTML = String(html`<div class="auth"><div class="auth-l"><header>${logoHtml()}</header><main class="box">${inner}</main>${credit()}</div>
    <aside class="auth-r" aria-hidden="true"></aside></div>`);
  $('.auth-r').append(scene());
  if (matchMedia('(hover: hover)').matches) $('.auth [autofocus]')?.focus();
}
const problem = (title, text, end = '') => show(html`<h1>${title}</h1><p class="muted">${text}</p>${end}`);
export const unreachable = () => problem("Can't reach pintu", 'The server is not answering. This page tries again by itself.');
const errorAnd = (label) => html`<div class="err" role="alert"></div><button class="btn primary">${label}</button>`;

/** Signed in. Everything is drawn anew, for whoever that is. */
async function enter() {
  await whoAmI();
  if (!user()) throw new Error("Your browser didn't keep the sign-in. Allow cookies for this address, and open pintu at the address it is set up for.");
  history.replaceState({}, '', ['/join', '/setup'].includes(location.pathname) ? '/' : location.href);
  await startOver();
}

// ------------------------------------------------------------------ signing in
export function viewLogin() {
  const site = S.me.site_name;
  show(html`<h1>Sign in</h1><p class="muted">${site === 'pintu' ? 'Servers and databases, for as long as you need.' : `To ${site}.`}</p>
    <form>${field('Email', html`<input type="email" name="email" autocomplete="username" placeholder="you@company.com" required autofocus>`)}${field('Password', passwordInput({ name: 'password', autocomplete: 'current-password', placeholder: 'Your password', required: true }))}${errorAnd('Sign in')}</form>
    <dl class="help"><dt>Forgot your password?</dt><dd>An admin can send you a link for a new one.</dd><dt>New here?</dt><dd>An admin invites you by email.</dd></dl>`);
  submit($('form'), async (d) => {
    try { await post('/auth/login', d); } catch (e) { if (e.code === 'otp') return askCode(d); throw e; }
    await enter();
  });
}
/** The second step. `lost` is for whoever has a recovery code instead of a phone. */
function askCode(body, lost = false) {
  const title = lost ? 'Use a recovery code' : 'Enter your code';
  const text = lost ? 'One of the codes that you kept when you set up your app. Each works once.' : html`Open your authenticator app and type the code for <b>${body.email}</b>.`;
  const recovery = html`<input type="text" name="otp" class="code" placeholder="For example: k3f9-x2mq-7hd4-wn8p" autocomplete="off" autocapitalize="none" spellcheck="false" maxlength="40" required autofocus>`;
  show(html`<span class="glyph">${ic(lost ? 'key' : 'phone')}</span><h1>${title}</h1><p class="muted">${text}</p>
    <form>${lost ? field('Recovery code', recovery) : html`${codeInput()}${nextCode()}`}${errorAnd('Sign in')}</form>
    <p class="alt"><button type="button" class="linkish" data-lost>${lost ? 'Use my authenticator app' : 'I lost my phone'}</button><button type="button" class="linkish" data-back>Back</button></p>`);
  $('[data-back]').onclick = viewLogin;
  $('[data-lost]').onclick = () => askCode(body, !lost);
  submit($('form'), async ({ otp }) => { await post('/auth/login', { ...body, otp }); await enter(); });
}

// ------------------------------------------------------------------ new here
export function viewSetup() {
  const code = location.hash.slice(1);
  if (!code) {
    return problem('Almost there', 'For your safety only someone who can use this server makes the first admin. Print your link there:',
      html`${codeBlock('sudo pintu server setup-link', 'bash', { title: 'On the server' })}<p class="hint">With Docker: docker compose exec pintu pintu server setup-link</p>`);
  }
  show(html`<h1>Set up pintu</h1><p class="muted">You become the first admin.</p><form>${field('Your name', html`<input type="text" name="name" autocomplete="name" placeholder="First and last name" required autofocus>`)}
    ${field('Email', html`<input type="email" name="email" autocomplete="username" placeholder="you@company.com" required>`)}${newPassword('Password', 'password')}${errorAnd('Continue')}</form>`);
  submit($('form'), async (d) => { await post('/auth/setup', { ...d, code, url: location.origin }); await enter(); });
}
export async function viewJoin() {
  const token = location.hash.slice(1);
  let i;
  try { i = await post('/auth/join/look', { token }); } catch (e) { return problem("This link doesn't work", e.message, html`<a class="btn" href="/">Go to sign in</a>`); }
  const again = !!i.name, role = i.role === 'member' ? 'a member' : `an ${i.role}`;
  show(html`<h1>${again ? 'Choose a new password' : 'Welcome to pintu'}</h1>
    <p class="muted">${again ? 'You are signed out everywhere else, and set up your authenticator app again.' : `You were invited as ${role}${i.workspace ? `, and start in the workspace ${i.workspace}` : ''}.`}</p>
    <form>${field('Email', html`<input type="email" value="${i.email}" autocomplete="username" readonly>`)}${field('Your name', html`<input type="text" name="name" value="${i.name || ''}" autocomplete="name" placeholder="First and last name" required autofocus>`)}
      ${newPassword('Password', 'password')}${errorAnd('Continue')}</form>`);
  submit($('form'), async (d) => { await post('/auth/join', { ...d, token }); await enter(); });
}
export async function viewEnroll() {
  let e;
  try { e = await post('/auth/2fa'); } catch (x) { return problem('Something went wrong', x.message, html`<a class="btn" href="/">Try again</a>`); }
  show(html`<h1>Set up your authenticator app</h1><p class="muted">Whoever approves or uses access here shows a code from their phone. Scan this with an app like Google Authenticator or 1Password.</p>
    <form>${enrollForm(e)}${errorAnd('Continue')}</form>`);
  submit($('form'), async (d) => {
    const { recovery } = await post('/auth/2fa/confirm', { ticket: e.ticket, otp: d.otp });
    problem('Keep these codes', 'Each one signs you in once when your phone is gone. Put them in a safe place, because they are not shown again.',
      html`${recoveryList(recovery)}<div class="wiz-f"><button type="button" class="btn primary" data-go>I saved them</button><button type="button" class="btn" data-copy>${ic('copy')}Copy</button></div>`);
    $('[data-copy]').onclick = () => copy(recovery.join('\n'));
    $('[data-go]').onclick = enter;
  });
}
