//! Who someone is: passwords, authenticator apps, sessions, and signing in from the command line.

use super::audit::{self, On, Who};
use super::crypto;
use super::error::{ApiResult, AppError};
use super::notify::Message;
use super::rules::People;
use super::{faces, limits, notify, App, AppState};
use argon2::password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::Json;
use pintu_core::{now_ms, random_text, random_token, sha256_hex};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

const COOKIE: &str = "pintu_sid";
const SESSION_MS: i64 = 7 * 86_400_000;
/// After a one-time code, this long nothing asks for another. Only using an access always does.
const CONFIRMED_MS: i64 = 10 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Admin,
    Auditor,
    Member,
}
impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "auditor" => Some(Role::Auditor),
            "member" => Some(Role::Member),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Auditor => "auditor",
            Role::Member => "member",
        }
    }
    pub fn with_article(self) -> &'static str {
        match self {
            Role::Admin => "an admin",
            Role::Auditor => "an auditor",
            Role::Member => "a member",
        }
    }
}

/// How someone comes here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Web,
    Cli,
    Slack,
    /// An AI assistant, with a personal token.
    Mcp,
}
impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Web => "web",
            Via::Cli => "cli",
            Via::Slack => "slack",
            Via::Mcp => "mcp",
        }
    }
}

#[derive(Clone, Debug)]
pub struct User {
    pub id: i64,
    pub email: String,
    pub name: String,
    pub role: Role,
    pub two_factor: bool,
    pub ip: String,
    pub via: Via,
    /// The fingerprint of this sign-in.
    pub session: String,
    confirmed_at: i64,
    otp: String,
}

impl User {
    pub fn who(&self) -> Who {
        Who { id: Some(self.id), name: self.name.clone(), ip: self.ip.clone() }
    }
    /// Would `confirm` ask for a code now? So a page can ask for it together with everything else.
    pub fn needs_code(&self) -> bool {
        !self.two_factor || self.confirmed_at <= now_ms() - CONFIRMED_MS
    }
    pub fn sees_all(&self) -> bool {
        self.role != Role::Member
    }
    fn json(&self) -> Value {
        json!({ "id": self.id, "email": self.email, "name": self.name, "role": self.role.as_str(), "two_factor": self.two_factor })
    }
}

/// Where a request comes from.
pub struct Ip(pub String);
impl FromRequestParts<AppState> for Ip {
    type Rejection = AppError;
    async fn from_request_parts(p: &mut Parts, app: &AppState) -> Result<Self, AppError> {
        let peer = p.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0).ok_or_else(|| AppError::Internal("no address".into()))?;
        Ok(Ip(app.opt.proxy.client(peer, &p.headers).to_string()))
    }
}

fn cookie(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|kv| kv.trim().split_once('=').filter(|(k, _)| *k == COOKIE).map(|(_, v)| v.to_string()))
}

/// Anyone with a session, also before they set up their authenticator app.
pub struct Signed(pub User);

impl FromRequestParts<AppState> for Signed {
    type Rejection = AppError;
    async fn from_request_parts(p: &mut Parts, app: &AppState) -> Result<Self, AppError> {
        let ip = Ip::from_request_parts(p, app).await?.0;
        let bearer = p.headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(String::from);
        let (secret, via) = match bearer {
            Some(b) => (b, Via::Cli),
            None => (cookie(&p.headers).ok_or(AppError::Unauthorized)?, Via::Web),
        };
        let otp = p.headers.get("x-pintu-otp").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        Ok(Signed(app.holder(&secret, via, ip, otp).await?.user))
    }
}

/// Whose secret it was, and what is written down with it.
pub struct Held {
    pub user: User,
    pub name: String,
    pub scope: String,
}

impl App {
    /// Whose sign-in or token this is. One kind is never good for another: a token for an assistant opens nothing else.
    pub async fn holder(self: &AppState, secret: &str, via: Via, ip: String, otp: String) -> ApiResult<Held> {
        let hash = sha256_hex(secret);
        let (h, now) = (hash.clone(), now_ms());
        let (last, role, mut held) = self
            .db
            .read(move |c| {
                let mut q = c.prepare_cached(
                    "SELECT u.id,u.email,u.name,u.role,u.totp<>'',s.confirmed_at,s.last_used_at,s.name,s.scope FROM sessions s JOIN users u ON u.id=s.user_id
                     WHERE s.token_hash=? AND s.kind=? AND s.expires_at>? AND u.removed=0",
                )?;
                let one = q
                    .query_row((&h, via.as_str(), now), |r| {
                        let user = User { id: r.get(0)?, email: r.get(1)?, name: r.get(2)?, role: Role::Member, two_factor: r.get(4)?, confirmed_at: r.get(5)?, ip, via, session: h.clone(), otp };
                        Ok((r.get::<_, i64>(6)?, r.get::<_, String>(3)?, Held { user, name: r.get(7)?, scope: r.get(8)? }))
                    })
                    .optional()?;
                one.ok_or(AppError::Unauthorized)
            })
            .await?;
        held.user.role = Role::parse(&role).ok_or(AppError::Unauthorized)?;
        if last < now - 60_000 {
            // Nobody has to wait for this.
            let (db, ip) = (self.db.clone(), held.user.ip.clone());
            tokio::spawn(async move { db.write(move |c| Ok(c.execute("UPDATE sessions SET last_used_at=?, ip=? WHERE token_hash=?", (now, ip, hash))?)).await });
        }
        Ok(held)
    }
}

/// Someone who may work here.
impl FromRequestParts<AppState> for User {
    type Rejection = AppError;
    async fn from_request_parts(p: &mut Parts, app: &AppState) -> Result<Self, AppError> {
        let Signed(u) = Signed::from_request_parts(p, app).await?;
        app.ready(&u)?;
        Ok(u)
    }
}

pub struct Admin(pub User);
impl FromRequestParts<AppState> for Admin {
    type Rejection = AppError;
    async fn from_request_parts(p: &mut Parts, app: &AppState) -> Result<Self, AppError> {
        let u = User::from_request_parts(p, app).await?;
        if u.role == Role::Admin { Ok(Admin(u)) } else { Err(AppError::no("Only admins can do this")) }
    }
}

/// Admins and auditors.
pub struct Overseer;
impl FromRequestParts<AppState> for Overseer {
    type Rejection = AppError;
    async fn from_request_parts(p: &mut Parts, app: &AppState) -> Result<Self, AppError> {
        let u = User::from_request_parts(p, app).await?;
        if u.sees_all() { Ok(Overseer) } else { Err(AppError::no("Only admins and auditors can see this")) }
    }
}

impl App {
    /// An error for someone who still has to set up their authenticator app.
    pub fn ready(&self, u: &User) -> ApiResult<()> {
        if self.settings().require_2fa && !u.two_factor {
            return Err(AppError::Need("enroll", "Set up your authenticator app first, in the web page of pintu".into()));
        }
        Ok(())
    }

    /// Check a one-time code and use it up.
    async fn otp(self: &AppState, who: Who, code: &str) -> ApiResult<()> {
        enum Found {
            Right,
            Used,
            Wrong,
        }
        if code.trim().is_empty() {
            return Err(AppError::Need("otp", "Enter the code from your authenticator app".into()));
        }
        let user = who.id.ok_or(AppError::Unauthorized)?;
        let key = user.to_string();
        if !self.by_otp.hit(&key) {
            return Err(AppError::TooMany("Too many wrong codes. Wait ten minutes".into()));
        }
        let (vault, code) = (self.vault.clone(), code.to_string());
        let found = self
            .db
            .write(move |c| {
                let (sealed, last): (String, i64) = c.query_row("SELECT totp,totp_step FROM users WHERE id=?", [user], |r| Ok((r.get(0)?, r.get(1)?)))?;
                let secret = vault.unseal(&format!("totp:{user}"), &sealed).ok_or_else(|| AppError::Internal(format!("the authenticator secret of user {user} can't be read")))?;
                if let Some(step) = crypto::check_totp(&secret, &code, last, now_ms()) {
                    c.execute("UPDATE users SET totp_step=? WHERE id=?", (step, user))?;
                    return Ok(Found::Right);
                }
                if crypto::check_totp(&secret, &code, 0, now_ms()).is_some() {
                    return Ok(Found::Used);
                }
                // Not an error here, because that would undo this line.
                audit::add(c, &who, "otp.failed", On::Nothing, "Entered a wrong one-time code")?;
                Ok(Found::Wrong)
            })
            .await?;
        match found {
            Found::Right => {
                self.by_otp.clear(&key);
                Ok(())
            }
            Found::Used => {
                self.by_otp.undo(&key);
                Err(AppError::Need("otp", "That code was already used. Wait for the next one".into()))
            }
            Found::Wrong => {
                // Whoever gets this far knows the password or has the sign-in.
                if self.by_otp.count(&key) == 3 {
                    notify::send(self, vec![notify::Message::to(user, "Wrong one-time codes for your account", "Someone who is past your password entered three wrong codes. If that wasn't you, change your password now and end your other sign-ins in your profile.", "/profile")]);
                }
                Err(AppError::Need("otp", "That code is not right".into()))
            }
        }
    }

    /// Is it really this person, right now? `always` doesn't accept a code from a few minutes ago.
    pub async fn confirm(self: &AppState, u: &User, always: bool) -> ApiResult<()> {
        if !u.two_factor {
            return if always { Err(AppError::Need("enroll", "This needs an authenticator app. Set it up in your profile".into())) } else { Ok(()) };
        }
        if !always && !u.needs_code() {
            return Ok(());
        }
        self.otp(u.who(), &u.otp).await?;
        let session = u.session.clone();
        self.db.write(move |c| Ok(c.execute("UPDATE sessions SET confirmed_at=? WHERE token_hash=?", (now_ms(), session))?)).await?;
        Ok(())
    }

    /// For what a stranger can do. Whoever comes from the same place shares these.
    pub fn slow_down(&self, ip: &str) -> ApiResult<()> {
        if self.by_ip.hit(&limits::household(ip)) { Ok(()) } else { Err(AppError::TooMany("Too many tries. Wait ten minutes".into())) }
    }
}

// ---- passwords

fn hash_now(pw: &str) -> ApiResult<String> {
    Argon2::default().hash_password(pw.as_bytes()).map(|h| h.to_string()).map_err(|e| AppError::Internal(e.to_string()))
}

/// Takes 19 MB and a full core on purpose, so only a few at once and away from everything else.
async fn slowly<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
    let _slot = SLOTS.acquire().await.map_err(|e| AppError::Internal(e.to_string()))?;
    tokio::task::spawn_blocking(f).await.map_err(|e| AppError::Internal(e.to_string()))
}

async fn hash_password(pw: &str) -> ApiResult<String> {
    let n = pw.chars().count();
    if !(12..=200).contains(&n) {
        return Err(AppError::bad("Choose a password of at least 12 characters. A few words in a row work well"));
    }
    let pw = pw.to_string();
    slowly(move || hash_now(&pw)).await?
}

/// Takes as long when there is no such person, so the answer doesn't tell who has an account.
async fn right_password(pw: &str, hash: Option<String>) -> ApiResult<bool> {
    static DUMMY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| hash_now("nobody has this password").unwrap_or_default());
    let pw: String = pw.chars().take(200).collect();
    slowly(move || {
        let real = hash.is_some();
        let h = hash.unwrap_or_else(|| DUMMY.clone());
        PasswordHash::new(&h).is_ok_and(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok()) && real
    })
    .await
}

pub fn email(s: &str) -> ApiResult<String> {
    let s = s.trim().to_lowercase();
    let good = s.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.starts_with('.') && !b.contains('@')) && s.len() <= 200 && !s.chars().any(|c| c.is_whitespace() || c.is_control() || "<>,;\"".contains(c));
    if good { Ok(s) } else { Err(AppError::bad("That is not an email address")) }
}
/// A list that someone typed or pasted, each once.
pub fn emails(list: &[String]) -> ApiResult<Vec<String>> {
    let mut out: Vec<String> = vec![];
    for e in list {
        let e = email(e).map_err(|_| AppError::bad(format!("{} is not an email address", e.trim())))?;
        if !out.contains(&e) {
            out.push(e);
        }
    }
    if out.is_empty() || out.len() > 100 {
        return Err(AppError::bad("Enter between one and a hundred email addresses"));
    }
    Ok(out)
}

pub fn name(s: &str) -> ApiResult<String> {
    let s: String = s.trim().chars().filter(|c| !c.is_control()).collect();
    if (1..=60).contains(&s.chars().count()) { Ok(s) } else { Err(AppError::bad("Enter a name of up to 60 characters")) }
}

// ---- sessions

fn new_session(c: &Connection, user: i64, kind: &str, name: &str, ip: &str, confirmed: bool) -> ApiResult<String> {
    let (token, now) = (random_token(), now_ms());
    c.execute("DELETE FROM sessions WHERE expires_at<?", [now])?;
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    c.execute(
        "INSERT INTO sessions(token_hash,user_id,kind,name,ip,created_at,expires_at,last_used_at,confirmed_at) VALUES(?,?,?,?,?,?,?,?,?)",
        (sha256_hex(&token), user, kind, name, ip, now, now + SESSION_MS, now, if confirmed { now } else { 0 }),
    )?;
    c.execute("UPDATE users SET last_login_at=? WHERE id=?", (now, user))?;
    Ok(token)
}

fn set_cookie(app: &App, token: &str) -> String {
    let secure = if app.base_url().starts_with("https://") { "; Secure" } else { "" };
    let age = if token.is_empty() { 0 } else { SESSION_MS / 1000 };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{secure}")
}

fn browser(h: &HeaderMap) -> String {
    let ua = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let pick = |list: &[(&str, &'static str)]| list.iter().find(|(k, _)| ua.contains(k)).map(|x| x.1);
    let b = pick(&[("Edg/", "Edge"), ("Firefox/", "Firefox"), ("Chrome/", "Chrome"), ("Safari/", "Safari")]).unwrap_or("Browser");
    match pick(&[("iPhone", "iPhone"), ("iPad", "iPad"), ("Android", "Android"), ("Mac OS", "Mac"), ("Windows", "Windows"), ("Linux", "Linux")]) {
        Some(os) => format!("{b} on {os}"),
        None => b.into(),
    }
}

pub async fn me(State(app): State<AppState>, signed: Result<Signed, AppError>) -> ApiResult<Json<Value>> {
    let user = match signed {
        Ok(Signed(u)) => Some(u),
        Err(AppError::Unauthorized) => None,
        Err(e) => return Err(e),
    };
    let u = user.clone();
    let (people, about): (i64, Value) = app
        .db
        .read(move |c| {
            let n = c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
            let Some(u) = u else { return Ok((n, json!({}))) };
            let manages: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM workspace_members WHERE user_id=? AND manager)", [u.id], |r| r.get(0))?;
            Ok((n, json!({ "todo": super::requests::to_decide(c, &u)?, "manages": manages, "spaces": super::workspaces::mine(c, &u)?, "faces": faces::all(c)? })))
        })
        .await?;
    let s = app.settings();
    let enroll = s.require_2fa && user.as_ref().is_some_and(|u| !u.two_factor);
    Ok(Json(json!({ "setup": people == 0, "site_name": s.site_name, "base_url": app.base_url(), "require_2fa": s.require_2fa, "version": env!("CARGO_PKG_VERSION"), "enroll": enroll, "todo": about["todo"].as_u64().unwrap_or(0), "manages": about["manages"], "spaces": about["spaces"], "managers_invite": s.managers_invite, "mail": !s.smtp_host.is_empty(), "faces": about["faces"], "user": user.map(|u| u.json()) })))
}

#[derive(Deserialize)]
pub struct Setup {
    code: String,
    email: String,
    name: String,
    password: String,
    #[serde(default)]
    url: String,
}
pub async fn setup(State(app): State<AppState>, Ip(ip): Ip, h: HeaderMap, Json(b): Json<Setup>) -> ApiResult<Response> {
    app.slow_down(&ip)?;
    if !crypto::same(b.code.trim(), &app.setup_code()) {
        return Err(AppError::no("Open the link that the server printed. You can see it again with: pintu server setup-link"));
    }
    let (email, name) = (email(&b.email)?, name(&b.name)?);
    let hash = hash_password(&b.password).await?;
    let title = browser(&h);
    let token = app
        .db
        .write(move |c| {
            if c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0))? > 0 {
                return Err(AppError::no("This pintu already has an admin"));
            }
            c.execute("INSERT INTO users(email,name,password_hash,role,created_at) VALUES(?,?,?,'admin',?)", (&email, &name, hash, now_ms()))?;
            let id = c.last_insert_rowid();
            audit::add(c, &Who { id: Some(id), name, ip: ip.clone() }, "user.setup", On::Nothing, format!("Set up pintu as {email}"))?;
            new_session(c, id, "web", &title, &ip, false)
        })
        .await?;
    // The address in the browser is the one that works. Settings can change it later.
    if app.opt.url.is_none() && super::settings::plain_url(&b.url) {
        let mut s = app.settings();
        s.base_url = b.url.trim_end_matches('/').into();
        app.save_settings(s, None).await?;
    }
    Ok(([(header::SET_COOKIE, set_cookie(&app, &token))], Json(json!({}))).into_response())
}

#[derive(Deserialize)]
pub struct Login {
    email: String,
    password: String,
    #[serde(default)]
    otp: String,
}
/// Someone who signs in, as far as the password.
struct Account {
    id: i64,
    name: String,
    hash: String,
    two_factor: bool,
    recovery: String,
}
pub async fn login(State(app): State<AppState>, Ip(ip): Ip, h: HeaderMap, Json(b): Json<Login>) -> ApiResult<Response> {
    let wrong = || AppError::bad("The email or password is not right");
    let mail = email(&b.email).map_err(|_| wrong())?;
    // Counted before the password is looked at, so many at once don't get more tries. Per address the limit is much lower
    // for one place than for all together. Otherwise a stranger could keep someone out by guessing wrong all day.
    let home = limits::household(&ip);
    let pair = format!("{mail} {home}");
    let tries = [(&app.by_ip, &home), (&app.by_pair, &pair), (&app.by_email, &mail)];
    if !tries.iter().fold(true, |good, (l, key)| l.hit(key) && good) {
        return Err(AppError::TooMany("Too many tries. Wait ten minutes".into()));
    }
    let key = mail.clone();
    let found = app
        .db
        .read(move |c| {
            let one = |r: &rusqlite::Row| Ok(Account { id: r.get(0)?, name: r.get(1)?, hash: r.get(2)?, two_factor: r.get(3)?, recovery: r.get(4)? });
            Ok(c.query_row("SELECT id,name,password_hash,totp<>'',recovery FROM users WHERE email=? AND removed=0", [key], one).optional()?)
        })
        .await?;
    let good = right_password(&b.password, found.as_ref().map(|f| f.hash.clone())).await?;
    let a = match found {
        Some(a) if good => a,
        found => {
            // On the side, because the time that this takes would tell who has an account.
            if let Some(a) = found {
                let db = app.db.clone();
                tokio::spawn(async move { db.write(move |c| audit::add(c, &Who { id: Some(a.id), name: a.name, ip }, "login.failed", On::Nothing, "Tried to sign in with a wrong password")).await });
            }
            return Err(wrong());
        }
    };
    tries.iter().for_each(|(l, key)| l.undo(key));
    let who = Who { id: Some(a.id), name: a.name.clone(), ip: ip.clone() };
    let mut how = "Signed in";
    if a.two_factor {
        // A recovery code is for when the phone is gone, and works once.
        let given: String = b.otp.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase();
        if given.len() == 16 {
            recover(&app, &a, &who, &given).await?;
            how = "Signed in with a recovery code";
        } else {
            app.otp(who.clone(), &b.otp).await?;
        }
    }
    app.by_pair.clear(&pair);
    let title = browser(&h);
    let token = app
        .db
        .write(move |c| {
            audit::add(c, &who, "login", On::Nothing, how)?;
            new_session(c, a.id, "web", &title, &ip, a.two_factor)
        })
        .await?;
    Ok(([(header::SET_COOKIE, set_cookie(&app, &token))], Json(json!({}))).into_response())
}

async fn recover(app: &AppState, a: &Account, who: &Who, code: &str) -> ApiResult<()> {
    if !app.by_otp.hit(&a.id.to_string()) {
        return Err(AppError::TooMany("Too many wrong codes. Wait ten minutes".into()));
    }
    let mut codes: Vec<String> = serde_json::from_str(&a.recovery)?;
    let Some(i) = codes.iter().position(|c| crypto::same(c, &sha256_hex(code))) else {
        let who = who.clone();
        app.db.write(move |c| audit::add(c, &who, "otp.failed", On::Nothing, "Entered a wrong recovery code")).await?;
        return Err(AppError::Need("otp", "That code is not right".into()));
    };
    codes.remove(i);
    let (new, old, id) = (serde_json::to_string(&codes)?, a.recovery.clone(), a.id);
    // Only if nobody used one in the meantime, or the same code would work twice.
    app.db.write(move |c| if c.execute("UPDATE users SET recovery=? WHERE id=? AND recovery=?", (new, id, old))? == 1 { Ok(()) } else { Err(AppError::bad("Try again")) }).await?;
    let left = codes.len();
    notify::send(app, vec![notify::Message::to(a.id, "A recovery code was used", format!("Someone signed in to your account with one of your recovery codes. {left} are left. If that wasn't you, change your password now."), "/profile")]);
    Ok(())
}

pub async fn logout(State(app): State<AppState>, Signed(u): Signed) -> ApiResult<Response> {
    app.db.write(move |c| Ok(c.execute("DELETE FROM sessions WHERE token_hash=?", [&u.session])?)).await?;
    Ok(([(header::SET_COOKIE, set_cookie(&app, ""))], Json(json!({}))).into_response())
}

// ---- invitations and new passwords

/// How long the links to join and to choose a new password work.
pub const LINK_DAYS: i64 = 3;

pub struct Link<'a> {
    pub email: &'a str,
    pub role: &'a str,
    /// The workspace that they start in.
    pub workspace: Option<i64>,
    /// None: made with the command line of the server.
    pub by: Option<i64>,
}

/// A link for someone who can't sign in anymore. The old password keeps working until the link is used.
pub fn reset(c: &Connection, w: &Who, email: &str) -> ApiResult<String> {
    let (id, name, email, role): (i64, String, String, String) = c.query_row("SELECT id,name,email,role FROM users WHERE email=? AND removed=0", [email.trim()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    let token = invite(c, &Link { email: &email, role: &role, workspace: None, by: w.id })?;
    audit::add(c, w, "user.reset", On::User(id), format!("Made a link for {name} to choose a new password"))?;
    Ok(token)
}

/// One link per address. A new one replaces the one before.
pub fn invite(c: &Connection, l: &Link) -> ApiResult<String> {
    let (token, now) = (random_token(), now_ms());
    c.execute("DELETE FROM invites WHERE email=? OR expires_at<?", (l.email, now))?;
    c.execute(
        "INSERT INTO invites(token_hash,email,role,workspace_id,invited_by,created_at,expires_at) VALUES(?,?,?,?,?,?,?)",
        (sha256_hex(&token), l.email, l.role, l.workspace, l.by, now, now + LINK_DAYS * 86_400_000),
    )?;
    Ok(token)
}

/// A link is worth as much as whoever made it. When they aren't an admin anymore, it isn't either. One from the manager of a
/// workspace is only good for a new member of it, and never for the account of someone who is or was here.
pub const LINK_WORKS: &str = "i.expires_at>? AND (i.invited_by IS NULL OR EXISTS(SELECT 1 FROM users a WHERE a.id=i.invited_by AND a.removed=0 AND (a.role='admin'
    OR (i.role='member' AND EXISTS(SELECT 1 FROM workspace_members m WHERE m.workspace_id=i.workspace_id AND m.user_id=a.id AND m.manager) AND NOT EXISTS(SELECT 1 FROM users o WHERE o.email=i.email)))))";

#[derive(Deserialize)]
pub struct Token {
    token: String,
}
struct Invited {
    id: i64,
    email: String,
    role: String,
    workspace: Option<i64>,
    by: Option<Who>,
}
fn invited(c: &Connection, token: &str) -> ApiResult<Invited> {
    let one = |r: &rusqlite::Row| {
        let by: Option<i64> = r.get(4)?;
        let name: Option<String> = r.get(5)?;
        Ok(Invited { id: r.get(0)?, email: r.get(1)?, role: r.get(2)?, workspace: r.get(3)?, by: by.map(|id| Who { id: Some(id), name: name.unwrap_or_default(), ip: String::new() }) })
    };
    c.query_row(&format!("SELECT i.id,i.email,i.role,i.workspace_id,i.invited_by,(SELECT name FROM users WHERE id=i.invited_by) FROM invites i WHERE {LINK_WORKS} AND i.token_hash=?"), (now_ms(), sha256_hex(token)), one)
        .optional()?
        .ok_or_else(|| AppError::bad("This link was already used, or is too old. Ask an admin for a new one"))
}
/// Who is this link for? The token comes in the body, so it doesn't end up in the log of a proxy.
pub async fn join_look(State(app): State<AppState>, Ip(ip): Ip, Json(t): Json<Token>) -> ApiResult<Json<Value>> {
    app.slow_down(&ip)?;
    app.db
        .read(move |c| {
            let i = invited(c, &t.token)?;
            let workspace: Option<String> = i.workspace.map(|p| c.query_row("SELECT name FROM workspaces WHERE id=?", [p], |r| r.get(0))).transpose()?;
            let name: Option<String> = c.query_row("SELECT name FROM users WHERE email=? AND removed=0", [&i.email], |r| r.get(0)).optional()?;
            Ok(Json(json!({ "email": i.email, "role": i.role, "name": name, "workspace": workspace, "face": faces::face("", &i.email) })))
        })
        .await
}

#[derive(Deserialize)]
pub struct Join {
    token: String,
    name: String,
    password: String,
}
pub async fn join(State(app): State<AppState>, Ip(ip): Ip, h: HeaderMap, Json(b): Json<Join>) -> ApiResult<Response> {
    app.slow_down(&ip)?;
    let name = name(&b.name)?;
    let hash = hash_password(&b.password).await?;
    let (title, a) = (browser(&h), app.clone());
    let (token, news) = app
        .db
        .write(move |c| {
            let i = invited(c, &b.token)?;
            c.execute("DELETE FROM invites WHERE id=?", [i.id])?;
            let old: Option<i64> = c.query_row("SELECT id FROM users WHERE email=?", [&i.email], |r| r.get(0)).optional()?;
            let id = match old {
                Some(id) => {
                    c.execute("DELETE FROM sessions WHERE user_id=?", [id])?;
                    // Someone who comes back starts with the role of the new invitation.
                    c.execute("UPDATE users SET name=?1, password_hash=?2, role=CASE WHEN removed=1 THEN ?3 ELSE role END, brought_by=CASE WHEN removed=0 THEN brought_by END, removed=0, totp='', totp_step=0, recovery='[]' WHERE id=?4", (&name, hash, i.role, id))?;
                    id
                }
                None => {
                    let brought_by: Option<i64> = c.query_row("SELECT id FROM users WHERE id=? AND role<>'admin'", [i.by.as_ref().and_then(|b| b.id)], |r| r.get(0)).optional()?;
                    c.execute("INSERT INTO users(email,name,password_hash,role,created_at,brought_by) VALUES(?,?,?,?,?,?)", (&i.email, &name, hash, i.role, now_ms(), brought_by))?;
                    c.last_insert_rowid()
                }
            };
            let people = People::load(c)?;
            let manager = people.all.get(&id).and_then(|p| people.all.get(&p.brought_by?)).map(|p| p.name.clone());
            let what = if old.is_some() { "Chose a new password for" } else { "Joined as" };
            audit::add(c, &Who { id: Some(id), name: name.clone(), ip: ip.clone() }, "user.join", On::Nothing, format!("{what} {}", i.email))?;
            if let (Some(workspace), Some(by)) = (i.workspace, i.by) {
                super::workspaces::enter(c, &by, workspace, id, true)?;
            }
            // Someone new can be the one that a request was waiting for.
            let mut news = super::requests::tidy(c, &a, &Who::pintu())?;
            if let Some(m) = manager {
                news.extend(people.admins.iter().map(|a| Message::to(*a, format!("Is {name} a real person?"), format!("{m} invited {} to a workspace, and they have joined. Confirm them if you know them. Until then, {m} can't approve anything for them or make them a manager.", i.email), format!("/team/{id}"))));
            }
            Ok((new_session(c, id, "web", &title, &ip, false)?, news))
        })
        .await?;
    notify::send(&app, news);
    app.changed();
    Ok(([(header::SET_COOKIE, set_cookie(&app, &token))], Json(json!({}))).into_response())
}

// ---- authenticator app

pub async fn enroll(State(app): State<AppState>, Signed(u): Signed) -> ApiResult<Json<Value>> {
    if u.two_factor {
        app.confirm(&u, true).await?;
    }
    let secret = crypto::new_totp();
    let site = app.settings().site_name;
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let uri = format!("otpauth://totp/{0}:{1}?secret={secret}&issuer={0}", enc(&site), enc(&u.email));
    let svg = qrcode::QrCode::new(uri.as_bytes()).map_err(|e| AppError::Internal(e.to_string()))?.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).build();
    // Sealed and handed back to the browser, so nothing is stored before it is known to work.
    let id = u.id;
    let now_set = app.db.read(move |c| authenticator(c, id)).await?;
    let ticket = app.vault.seal(&format!("enroll:{}", u.id), &serde_json::to_string(&Ticket { at: now_ms(), secret: secret.clone(), instead_of: now_set })?);
    Ok(Json(json!({ "secret": secret, "qr": svg, "ticket": ticket })))
}

/// What has to come back to set up an authenticator app.
#[derive(serde::Serialize, Deserialize)]
struct Ticket {
    at: i64,
    secret: String,
    /// The app that was set up when this began. When it is another one by then, this ticket is worth nothing. Otherwise
    /// someone with a stolen sign-in could keep one from before there was an app, and replace it without a code.
    instead_of: String,
}
fn authenticator(c: &Connection, user: i64) -> ApiResult<String> {
    let sealed: String = c.query_row("SELECT totp FROM users WHERE id=?", [user], |r| r.get(0))?;
    Ok(if sealed.is_empty() { sealed } else { sha256_hex(&sealed) })
}

#[derive(Deserialize)]
pub struct Enroll {
    ticket: String,
    otp: String,
}
pub async fn enroll_confirm(State(app): State<AppState>, Signed(u): Signed, Json(b): Json<Enroll>) -> ApiResult<Json<Value>> {
    let t: Ticket = app.vault.unseal(&format!("enroll:{}", u.id), &b.ticket).and_then(|t| serde_json::from_str(&t).ok()).ok_or_else(|| AppError::bad("Start again"))?;
    if t.at < now_ms() - 900_000 {
        return Err(AppError::bad("That took too long. Start again"));
    }
    if !app.by_otp.hit(&format!("enroll:{}", u.id)) {
        return Err(AppError::TooMany("Too many wrong codes. Wait ten minutes".into()));
    }
    let step = crypto::check_totp(&t.secret, &b.otp, 0, now_ms()).ok_or_else(|| AppError::bad("That code is not right. Check that the clock of your phone is right"))?;
    let codes: Vec<String> = (0..8).map(|_| random_text(16, b"abcdefghjkmnpqrstuvwxyz23456789")).collect();
    let hashes = serde_json::to_string(&codes.iter().map(|c| sha256_hex(c)).collect::<Vec<_>>())?;
    let sealed = app.vault.seal(&format!("totp:{}", u.id), &t.secret);
    app.db
        .write(move |c| {
            if authenticator(c, u.id)? != t.instead_of {
                return Err(AppError::bad("Your authenticator app was set up in the meantime. Start again"));
            }
            c.execute("UPDATE users SET totp=?, totp_step=?, recovery=? WHERE id=?", (sealed, step, hashes, u.id))?;
            c.execute("DELETE FROM sessions WHERE user_id=? AND token_hash<>?", (u.id, &u.session))?;
            c.execute("UPDATE sessions SET confirmed_at=? WHERE token_hash=?", (now_ms(), &u.session))?;
            audit::add(c, &u.who(), "user.2fa", On::Nothing, "Set up an authenticator app")
        })
        .await?;
    let pretty: Vec<String> = codes.iter().map(|c| format!("{}-{}-{}-{}", &c[..4], &c[4..8], &c[8..12], &c[12..])).collect();
    Ok(Json(json!({ "recovery": pretty })))
}

pub async fn unenroll(State(app): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    if app.settings().require_2fa {
        return Err(AppError::no("Everyone here needs an authenticator app. You can set up a new one instead"));
    }
    app.confirm(&u, true).await?;
    app.db
        .write(move |c| {
            c.execute("UPDATE users SET totp='', totp_step=0, recovery='[]' WHERE id=?", [u.id])?;
            audit::add(c, &u.who(), "user.2fa", On::Nothing, "Turned off their authenticator app")
        })
        .await?;
    Ok(Json(json!({})))
}

// ---- profile

#[derive(Deserialize)]
pub struct Profile {
    name: String,
    #[serde(default)]
    face: String,
}
pub async fn profile(State(app): State<AppState>, u: User, Json(b): Json<Profile>) -> ApiResult<Json<Value>> {
    let name = name(&b.name)?;
    if !b.face.is_empty() && !faces::FACES.contains(&b.face.as_str()) {
        return Err(AppError::bad("Choose one of the avatars"));
    }
    app.db
        .write(move |c| {
            if name != u.name {
                audit::add(c, &u.who(), "user.name", On::Nothing, format!("Changed their name to {name}"))?;
            }
            c.execute("UPDATE users SET name=?1, face=CASE ?2 WHEN '' THEN face ELSE ?2 END WHERE id=?3", (name, b.face, u.id))?;
            Ok(())
        })
        .await?;
    app.changed();
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Password {
    old: String,
    new: String,
}
pub async fn password(State(app): State<AppState>, u: User, Json(b): Json<Password>) -> ApiResult<Json<Value>> {
    let key = format!("password:{}", u.id);
    if !app.by_pair.hit(&key) {
        return Err(AppError::TooMany("Too many tries. Wait ten minutes".into()));
    }
    let id = u.id;
    let hash: String = app.db.read(move |c| Ok(c.query_row("SELECT password_hash FROM users WHERE id=?", [id], |r| r.get(0))?)).await?;
    if !right_password(&b.old, Some(hash)).await? {
        let who = u.who();
        app.db.write(move |c| audit::add(c, &who, "login.failed", On::Nothing, "Entered a wrong password to choose a new one")).await?;
        return Err(AppError::bad("Your current password is not right"));
    }
    app.by_pair.clear(&key);
    let new = hash_password(&b.new).await?;
    app.db
        .write(move |c| {
            c.execute("UPDATE users SET password_hash=? WHERE id=?", (new, u.id))?;
            c.execute("DELETE FROM sessions WHERE user_id=? AND token_hash<>?", (u.id, &u.session))?;
            audit::add(c, &u.who(), "user.password", On::Nothing, "Changed their password")?;
            Ok(Json(json!({})))
        })
        .await
}

pub async fn sessions(State(app): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let mut q = c.prepare("SELECT rowid,kind,name,ip,created_at,last_used_at,token_hash FROM sessions WHERE user_id=? AND expires_at>? AND kind<>'mcp' ORDER BY last_used_at DESC")?;
            let v: Vec<Value> = q
                .query_map((u.id, now_ms()), |r| {
                    Ok(json!({ "id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "ip": r.get::<_, String>(3)?, "created_at": r.get::<_, i64>(4)?, "last_used_at": r.get::<_, i64>(5)?, "current": r.get::<_, String>(6)? == u.session }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}
pub async fn end_session(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.db.write(move |c| Ok(c.execute("DELETE FROM sessions WHERE rowid=? AND user_id=? AND kind<>'mcp'", (id, u.id))?)).await?;
    Ok(Json(json!({})))
}

// ---- the command line

fn plain_code(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_uppercase()
}

#[derive(Deserialize)]
pub struct CliStart {
    name: String,
}
pub async fn cli_start(State(app): State<AppState>, Ip(ip): Ip, Json(b): Json<CliStart>) -> ApiResult<Json<Value>> {
    app.slow_down(&ip)?;
    let (device, code) = (random_token(), random_text(8, b"BCDFGHJKLMNPQRSTVWXZ"));
    let name: String = b.name.chars().filter(|c| !c.is_control()).take(80).collect();
    let answer = json!({ "device": device, "code": format!("{}-{}", &code[..4], &code[4..]) });
    app.db
        .write(move |c| {
            c.execute("DELETE FROM cli_logins WHERE expires_at<?", [now_ms()])?;
            c.execute("INSERT INTO cli_logins(device_hash,code,name,ip,expires_at) VALUES(?,?,?,?,?)", (sha256_hex(&device), code, name, ip, now_ms() + 600_000))?;
            Ok(Json(answer))
        })
        .await
}

#[derive(Deserialize)]
pub struct CliPoll {
    device: String,
}
pub async fn cli_poll(State(app): State<AppState>, Ip(ip): Ip, Json(b): Json<CliPoll>) -> ApiResult<Json<Value>> {
    fn look(c: &Connection, device: &str) -> ApiResult<(Option<i64>, String)> {
        let one = c.query_row("SELECT user_id,name FROM cli_logins WHERE device_hash=? AND expires_at>?", (device, now_ms()), |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        one.ok_or_else(|| AppError::bad("Nobody confirmed this in time. Start again"))
    }
    let device = sha256_hex(&b.device);
    let d = device.clone();
    // It asks every few seconds, and nearly always nothing happened yet.
    if app.db.read(move |c| look(c, &d)).await?.0.is_none() {
        return Ok(Json(json!({})));
    }
    app.db
        .write(move |c| {
            let (Some(user), name) = look(c, &device)? else { return Ok(Json(json!({}))) };
            c.execute("DELETE FROM cli_logins WHERE device_hash=?", [&device])?;
            let email: String = c.query_row("SELECT email FROM users WHERE id=? AND removed=0", [user], |r| r.get(0))?;
            let token = new_session(c, user, "cli", &name, &ip, false)?;
            Ok(Json(json!({ "token": token, "email": email })))
        })
        .await
}

#[derive(Deserialize)]
pub struct CliCode {
    code: String,
}
fn waiting(c: &Connection, code: &str) -> ApiResult<(String, String, String)> {
    c.query_row("SELECT device_hash,name,ip FROM cli_logins WHERE code=? AND expires_at>? AND user_id IS NULL", (plain_code(code), now_ms()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?
        .ok_or_else(|| AppError::bad("No computer is waiting with this code"))
}
/// What is asking, so the person can compare before saying yes.
pub async fn cli_look(State(app): State<AppState>, u: User, Json(b): Json<CliCode>) -> ApiResult<Json<Value>> {
    if !app.by_code.hit(&format!("cli:{}", u.id)) {
        return Err(AppError::TooMany("Too many tries. Wait an hour".into()));
    }
    app.db.read(move |c| waiting(c, &b.code).map(|(_, name, ip)| Json(json!({ "name": name, "ip": ip, "yours": u.ip })))).await
}
pub async fn cli_confirm(State(app): State<AppState>, u: User, Json(b): Json<CliCode>) -> ApiResult<Json<Value>> {
    if u.via != Via::Web {
        return Err(AppError::no("Confirm this in the browser"));
    }
    if !app.by_code.hit(&format!("cli:{}", u.id)) {
        return Err(AppError::TooMany("Too many tries. Wait an hour".into()));
    }
    app.confirm(&u, false).await?;
    let (id, text) = app
        .db
        .write(move |c| {
            let (device, name, ip) = waiting(c, &b.code)?;
            c.execute("UPDATE cli_logins SET user_id=? WHERE device_hash=?", (u.id, device))?;
            let text = format!("Signed in the command line on {name} ({ip})");
            audit::add(c, &u.who(), "login.cli", On::Nothing, &text)?;
            Ok((u.id, text))
        })
        .await?;
    notify::send(&app, vec![notify::Message::to(id, "A computer was signed in to pintu with your account", format!("{text}. If this wasn't you, end it in your profile and change your password."), "/profile")]);
    Ok(Json(json!({})))
}

impl User {
    /// Someone that Slack vouches for. Good for asking, but never for approving or for using an access.
    pub fn from_slack(id: i64, email: String, name: String, role: Role, two_factor: bool) -> User {
        User { id, email, name, role, two_factor, ip: "Slack".into(), via: Via::Slack, session: String::new(), confirmed_at: 0, otp: String::new() }
    }
}
