//! Personal tokens, with which an AI assistant works in someone's name. Each belongs to one person, always has an end, and is
//! only good for `/mcp`. There it can do less than the person: never decide about a request, and never see a password.

use super::audit::{self, On};
use super::auth::{self, Held, Role, User, Via};
use super::error::{ApiResult, AppError};
use super::notify::{self, Message};
use super::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::Json;
use pintu_core::{now_ms, random_text, sha256_hex};
use serde::Deserialize;
use serde_json::{json, Value};

/// So people and programs that search for secrets know one when they see it.
const PREFIX: &str = "pintu_pat_";
const DAYS: [i64; 4] = [7, 30, 90, 365];
const PER_PERSON: i64 = 20;
/// The ones with a logo and instructions in the web page.
const APPS: [&str; 6] = ["claude", "cursor", "vscode", "codex", "gemini", "other"];

/// What a token is good for, besides looking at what belongs to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    /// Ask for access, take that back, enter a code from an approver, and end what the person uses.
    pub ask: bool,
    /// See what everyone does. Only for admins and auditors.
    pub all: bool,
}
impl Rights {
    fn parse(s: &str) -> Rights {
        let has = |w: &str| s.split(' ').any(|x| x == w);
        Rights { ask: has("ask"), all: has("all") }
    }
    fn text(self) -> String {
        ["look", if self.ask { "ask" } else { "" }, if self.all { "all" } else { "" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
    }
    fn words(self) -> &'static str {
        match (self.ask, self.all) {
            (false, false) => "look",
            (true, false) => "look and ask for access",
            (false, true) => "look, also at what everyone does",
            (true, true) => "look, also at what everyone does, and ask for access",
        }
    }
}

/// The person that an assistant works for, and with which rights.
pub struct Assistant {
    pub user: User,
    pub rights: Rights,
    /// What the person called the token.
    pub name: String,
}

pub async fn assistant(app: &AppState, h: &HeaderMap, ip: String) -> ApiResult<Assistant> {
    let bearer = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.split_once(' ')).filter(|(how, _)| how.eq_ignore_ascii_case("bearer"));
    let token = bearer.map(|(_, t)| t.trim()).filter(|t| t.starts_with(PREFIX)).ok_or(AppError::Unauthorized)?;
    let Held { mut user, name, scope } = app.holder(token, Via::Mcp, ip, String::new()).await?;
    app.ready(&user)?;
    let mut rights = Rights::parse(&scope);
    // Someone who isn't an admin or auditor anymore sees no more than their role allows, whatever the token says.
    rights.all &= user.sees_all();
    // Never more than looking, not even for an admin.
    user.role = if rights.all { Role::Auditor } else { Role::Member };
    // For the audit log, next to where it came from.
    user.ip = format!("{} · {name}", user.ip);
    Ok(Assistant { user, rights, name })
}

#[derive(Deserialize)]
pub struct Whose {
    /// For admins and auditors: the tokens of this person.
    user: Option<i64>,
}
pub async fn list(State(app): State<AppState>, u: User, Query(w): Query<Whose>) -> ApiResult<Json<Value>> {
    let whose = w.user.unwrap_or(u.id);
    if whose != u.id && !u.sees_all() {
        return Err(AppError::NotFound);
    }
    let (on, url) = (app.settings().assistants, format!("{}/mcp", app.base_url()));
    app.db
        .read(move |c| {
            let mut q = c.prepare_cached("SELECT rowid,name,app,scope,ip,created_at,expires_at,last_used_at FROM sessions WHERE user_id=? AND kind='mcp' AND expires_at>? ORDER BY created_at DESC")?;
            let tokens: Vec<Value> = q
                .query_map((whose, now_ms()), |r| {
                    let (may, used) = (Rights::parse(&r.get::<_, String>(3)?), r.get::<_, i64>(7)?);
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "app": r.get::<_, String>(2)?, "ask": may.ask, "all": may.all, "ip": r.get::<_, String>(4)?,
                        "created_at": r.get::<_, i64>(5)?, "expires_at": r.get::<_, i64>(6)?, "last_used_at": (used > 0).then_some(used),
                    }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!({ "on": on, "url": url, "tokens": tokens })))
        })
        .await
}

#[derive(Deserialize)]
pub struct New {
    name: String,
    #[serde(default)]
    app: String,
    #[serde(default)]
    ask: bool,
    #[serde(default)]
    all: bool,
    days: i64,
}
/// Shows the token this once. Only its fingerprint is kept.
pub async fn add(State(app): State<AppState>, u: User, Json(b): Json<New>) -> ApiResult<Json<Value>> {
    if u.via != Via::Web {
        return Err(AppError::no("Make tokens in the browser"));
    }
    if !app.settings().assistants {
        return Err(AppError::no("An admin turned off AI assistants for this pintu"));
    }
    let name = auth::name(&b.name)?;
    if !DAYS.contains(&b.days) {
        return Err(AppError::bad("Choose 7, 30, 90 or 365 days"));
    }
    if b.all && !u.sees_all() {
        return Err(AppError::no("Only admins and auditors can see what everyone does"));
    }
    let which = if APPS.contains(&b.app.as_str()) { b.app } else { "other".into() };
    let rights = Rights { ask: b.ask, all: b.all };
    // It works for a long time without asking for another code, so this one has to be new.
    app.confirm(&u, true).await?;
    let token = format!("{PREFIX}{}", random_text(43, b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"));
    let hash = sha256_hex(&token);
    let (id, text, user) = app
        .db
        .write(move |c| {
            let now = now_ms();
            let n: i64 = c.query_row("SELECT COUNT(*) FROM sessions WHERE user_id=? AND kind='mcp' AND expires_at>?", (u.id, now), |r| r.get(0))?;
            if n >= PER_PERSON {
                return Err(AppError::Conflict(format!("You already have {PER_PERSON} tokens. Remove one that you don't use anymore")));
            }
            c.execute(
                "INSERT INTO sessions(token_hash,user_id,kind,name,app,scope,ip,created_at,expires_at,last_used_at) VALUES(?,?,'mcp',?,?,?,?,?,?,0)",
                (hash, u.id, &name, which, rights.text(), &u.ip, now, now + b.days * 86_400_000),
            )?;
            let id = c.last_insert_rowid();
            let text = format!("Made the token \"{name}\" for an AI assistant. It may {}, for {} days", rights.words(), b.days);
            audit::add(c, &u.who(), "token.new", On::Nothing, &text)?;
            Ok((id, text, u.id))
        })
        .await?;
    notify::send(&app, vec![Message::to(user, "A token for an AI assistant was made with your account", format!("{text}. If this wasn't you, remove it in pintu under AI assistants and change your password."), "/assistants")]);
    app.changed();
    Ok(Json(json!({ "id": id, "token": token, "url": format!("{}/mcp", app.base_url()) })))
}

/// Taking something away never waits for a code.
pub async fn remove(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let news = app
        .db
        .write(move |c| {
            let (owner, whose, name): (i64, String, String) =
                c.query_row("SELECT s.user_id,u.name,s.name FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.rowid=? AND s.kind='mcp'", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            if owner != u.id && u.role != Role::Admin {
                return Err(AppError::NotFound);
            }
            c.execute("DELETE FROM sessions WHERE rowid=?", [id])?;
            if owner == u.id {
                audit::add(c, &u.who(), "token.remove", On::Nothing, format!("Removed their token \"{name}\""))?;
                return Ok(None);
            }
            audit::add(c, &u.who(), "token.remove", On::User(owner), format!("Removed the token \"{name}\" of {whose}"))?;
            Ok(Some(Message::to(owner, "A token of yours was removed", format!("{} removed your token \"{name}\". The AI assistant that used it can't get into pintu anymore.", u.name), "/assistants")))
        })
        .await?;
    notify::send(&app, news.into_iter().collect());
    app.changed();
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::Rights;

    #[test]
    fn rights_survive_being_written_down() {
        for (ask, all) in [(false, false), (true, false), (false, true), (true, true)] {
            let r = Rights { ask, all };
            assert_eq!(Rights::parse(&r.text()), r);
        }
        // Nothing that isn't exactly one of the words gives a right.
        assert_eq!(Rights::parse("asks overall"), Rights { ask: false, all: false });
        assert_eq!(Rights::parse(""), Rights { ask: false, all: false });
    }
}
