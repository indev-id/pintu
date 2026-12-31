//! Rules, settings and the audit log.

use super::audit::{self, On, Verdict};
use super::auth::{self, Admin, Overseer};
use super::db::{Js, Where};
use super::error::{ApiResult, AppError};
use super::rules::{self, People, Rule, Rules};
use super::settings::{plain_url, Settings};
use super::{notify, resources, AppState};
use axum::extract::{Path, Query, State};
use axum::Json;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};

const DONE: Json<Value> = Json(Value::Null);

// ---- rules

pub async fn rules(State(app): State<AppState>, _: Overseer) -> ApiResult<Json<Value>> {
    app.db
        .read(|c| {
            let people = People::load(c)?;
            let mut out = vec![];
            for r in Rules::load(c)?.list() {
                let mut v = json!(r);
                v["flow"] = json!(people.flow(&r.steps, None, true));
                out.push(v);
            }
            Ok(Json(json!(out)))
        })
        .await
}

fn describe(r: &Rule, p: &People) -> String {
    let steps: Vec<String> = r.steps.iter().map(|s| s.who.iter().map(|n| p.label(n)).collect::<Vec<_>>().join(if s.mode == rules::Mode::Any { " or " } else { " and " })).collect();
    let on = |b: bool, t: &str| b.then(|| t.to_string());
    [Some(if steps.is_empty() { "nobody has to approve".into() } else { steps.join(", then ") }), Some(format!("up to {}", pintu_core::fmt_minutes(r.max_minutes))), on(r.permanent, "or without an end"), on(!r.otp_use, "no code at use"), on(!r.otp_approve, "no code to approve"), on(!r.codes, "no codes to pass on"), on(r.is_default, "counts wherever no other is chosen")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

fn save_rule(c: &Connection, id: Option<i64>, r: &mut Rule, people: &People) -> ApiResult<String> {
    rules::check(r, people)?;
    let steps = serde_json::to_string(&r.steps)?;
    match id {
        Some(id) => {
            let n = c.execute("UPDATE rules SET name=?,steps=?,max_minutes=?,permanent=?,otp_use=?,otp_approve=?,codes=? WHERE id=?", (&r.name, steps, r.max_minutes, r.permanent, r.otp_use, r.otp_approve, r.codes, id))?;
            if n == 0 {
                return Err(AppError::NotFound);
            }
        }
        None => {
            c.execute("INSERT INTO rules(name,steps,max_minutes,permanent,otp_use,otp_approve,codes) VALUES(?,?,?,?,?,?,?)", (&r.name, steps, r.max_minutes, r.permanent, r.otp_use, r.otp_approve, r.codes))?;
        }
    }
    let id = id.unwrap_or_else(|| c.last_insert_rowid());
    if r.is_default {
        c.execute("UPDATE rules SET is_default=(id=?)", [id])?;
    }
    Ok(describe(r, people))
}

pub async fn add_rule(State(app): State<AppState>, Admin(u): Admin, Json(mut r): Json<Rule>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let out = app
        .db
        .write(move |c| {
            let people = People::load(c)?;
            let how = save_rule(c, None, &mut r, &people)?;
            let text = format!("Made the rule \"{}\": {how}", r.name);
            audit::add(c, &u.who(), "rule.new", On::Nothing, &text)?;
            Ok(notify::admins(&people, u.id, format!("{} made a new rule", u.name), text, "/rules"))
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(DONE)
}
pub async fn edit_rule(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(mut r): Json<Rule>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let out = app
        .db
        .write(move |c| {
            let people = People::load(c)?;
            let before = Rules::load(c)?.get(Some(id)).map(|r| describe(r, &people)).map_err(|_| AppError::NotFound)?;
            let how = save_rule(c, Some(id), &mut r, &people)?;
            let text = format!("Changed the rule \"{}\": {how}", r.name);
            audit::add(c, &u.who(), "rule.edit", On::Nothing, &text)?;
            Ok(notify::admins(&people, u.id, format!("{} changed a rule", u.name), format!("{text}.\nBefore: {before}."), "/rules"))
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(DONE)
}
pub async fn remove_rule(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    app.db
        .write(move |c| {
            let (name, default): (String, bool) = c.query_row("SELECT name,is_default FROM rules WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if default {
                return Err(AppError::Conflict("This rule counts wherever no other is chosen. Make another one the default first".into()));
            }
            if let Some(name) = resources::using(c, |i| i.rules.values().any(|r| *r == id))? {
                return Err(AppError::Conflict(format!("{name} still uses this rule")));
            }
            c.execute("DELETE FROM rules WHERE id=?", [id])?;
            audit::add(c, &u.who(), "rule.remove", On::Nothing, format!("Removed the rule \"{name}\""))
        })
        .await?;
    app.changed();
    Ok(DONE)
}

// ---- settings

/// Stands for a secret that is set. Sent back unchanged, it stays as it is.
const KEPT: &str = "••••••••";

pub async fn settings(State(app): State<AppState>, _: Admin) -> ApiResult<Json<Value>> {
    let mut s = app.settings();
    for (_, v) in s.secrets() {
        if !v.is_empty() {
            *v = KEPT.into();
        }
    }
    let mut v = json!(s);
    v["fixed_url"] = json!(app.opt.url.is_some());
    v["url"] = json!(app.base_url());
    v["recordings"] = app
        .db
        .read(|c| Ok(c.query_row("SELECT count(*),coalesce(sum(length(data)),0) FROM recordings", [], |r| Ok(json!({ "count": r.get::<_, i64>(0)?, "bytes": r.get::<_, i64>(1)? })))?))
        .await?;
    Ok(Json(v))
}

pub async fn save_settings(State(app): State<AppState>, Admin(u): Admin, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    let old = app.settings();
    // Only what was sent changes.
    let mut v = json!(old);
    for (k, x) in b.as_object().ok_or_else(|| AppError::bad("Nothing to save"))? {
        if v.get(k).is_some() && x != KEPT {
            v[k] = x.clone();
        }
    }
    let mut s: Settings = serde_json::from_value(v).map_err(|e| AppError::bad(e.to_string()))?;
    s.site_name = auth::name(&s.site_name)?;
    s.base_url = s.base_url.trim().trim_end_matches('/').to_string();
    if !s.base_url.is_empty() && !plain_url(&s.base_url) {
        return Err(AppError::bad("The address of pintu must look like https://pintu.example.com"));
    }
    if !s.webhook_url.is_empty() && !(s.webhook_url.starts_with("https://") || s.webhook_url.starts_with("http://")) {
        return Err(AppError::bad("The webhook must start with https://"));
    }
    if !["starttls", "tls", "none"].contains(&s.smtp_security.as_str()) {
        return Err(AppError::bad("Choose how the connection to the mail server is encrypted"));
    }
    if !s.smtp_host.is_empty() {
        auth::email(&s.smtp_from).map_err(|_| AppError::bad("Enter the address that mail comes from"))?;
    }
    if !(0..=3650).contains(&s.keep_recordings) {
        return Err(AppError::bad("Keep recordings for up to 3650 days, or 0 to never delete them"));
    }
    // A secret must not follow to another place: whoever changes where it goes has to know it.
    let moved = |new: &str, before: &str, secret: &str, sent: Option<&Value>| new != before && !secret.is_empty() && sent.is_none_or(|x| x == KEPT);
    if moved(&s.smtp_host, &old.smtp_host, &old.smtp_pass, b.get("smtp_pass")) && !s.smtp_host.is_empty() {
        return Err(AppError::bad("Enter the mail password again, because the server changed"));
    }
    app.confirm(&u, false).await?;
    let (before, after) = (json!(old), json!(s));
    let changed: Vec<&String> = after.as_object().into_iter().flatten().filter(|(k, v)| before[k.as_str()] != **v).map(|(k, _)| k).collect();
    if changed.is_empty() {
        return Ok(DONE);
    }
    let text = format!("Changed the settings: {}", changed.iter().map(|k| said(k, &after[k.as_str()])).collect::<Vec<_>>().join(", "));
    // Codes and warnings go where these settings say. So the others hear about a change the old way, or whoever turns
    // messages off could do the rest without anyone noticing.
    if changed.iter().any(|k| *k != "site_name") {
        let (id, name, t) = (u.id, u.name.clone(), text.clone());
        let news = app.db.read(move |c| Ok(notify::admins(&People::load(c)?, id, format!("{name} changed the settings of pintu"), t, "/settings"))).await?;
        notify::send_with(&app, old, news);
    }
    app.save_settings(s, Some((u.who(), text))).await?;
    app.changed();
    Ok(DONE)
}

/// A setting in words. Not what is secret, and of a webhook only where it goes, because the rest of it can be a password.
fn said(key: &str, v: &Value) -> String {
    let name = key.replace('_', " ");
    let text = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
    let secret = Settings::default().secrets().iter().any(|(k, _)| *k == key);
    match text.as_str() {
        "" => format!("{name} (removed)"),
        _ if secret => name,
        t if key == "webhook_url" => format!("{name} ({})", t.split('/').take(3).collect::<Vec<_>>().join("/")),
        t => format!("{name} ({t})"),
    }
}

pub async fn test_message(State(app): State<AppState>, Admin(u): Admin) -> ApiResult<Json<Value>> {
    if !app.by_code.hit("test") {
        return Err(AppError::TooMany("Too many tests. Wait an hour".into()));
    }
    let v = notify::test(&app, &u.email).await;
    if v.is_empty() {
        return Err(AppError::bad("Set up Slack, email or a webhook first, and save it"));
    }
    Ok(Json(json!(v.into_iter().map(|(n, e)| json!({ "channel": n, "error": e })).collect::<Vec<_>>())))
}

// ---- audit log

#[derive(Default, Deserialize)]
pub struct Look {
    pub before: Option<i64>,
    #[serde(default)]
    pub q: String,
    /// The first part of the action, like "grant".
    #[serde(default)]
    pub about: String,
    /// What this person did, and what happened to them.
    pub user: Option<i64>,
    pub resource: Option<i64>,
    pub workspace: Option<i64>,
    pub from: Option<i64>,
    /// How many, up to 500.
    pub limit: Option<i64>,
}
pub async fn audit(State(app): State<AppState>, _: Overseer, Query(l): Query<Look>) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let text = |s: &str| (!s.trim().is_empty()).then(|| super::db::contains(s));
            let w = Where::default()
                .maybe("id<?", l.before)
                .maybe("at>=?", l.from)
                .maybe("action || '.' LIKE ?", (!l.about.is_empty()).then(|| format!("{}.%", l.about)))
                .maybe("who || char(10) || text || char(10) || action || char(10) || ip LIKE ? ESCAPE '\\'", text(&l.q))
                .maybe("? IN (user_id, json_extract(NULLIF(about,''),'$.user.id'))", l.user)
                .maybe("json_extract(NULLIF(about,''),'$.resource.id')=?", l.resource)
                // Workspaces were called projects until 0.2, and these lines stay as they were written.
                .maybe("coalesce(json_extract(NULLIF(about,''),'$.workspace.id'), json_extract(NULLIF(about,''),'$.project.id'))=?", l.workspace);
            let mut q = c.prepare_cached(&format!("SELECT id,at,who,ip,action,text,user_id,NULLIF(about,'') FROM audit {} ORDER BY id DESC LIMIT {}", w.sql(), l.limit.unwrap_or(100).clamp(1, 500)))?;
            let v: Vec<Value> = q
                .query_map(w.values(), |r| {
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?, "at": r.get::<_, i64>(1)?, "who": r.get::<_, String>(2)?, "ip": r.get::<_, String>(3)?, "action": r.get::<_, String>(4)?, "text": r.get::<_, String>(5)?,
                        "by": r.get::<_, Option<i64>>(6)?, "about": r.get::<_, Option<Js<Value>>>(7)?.map(|x| x.0),
                    }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}
pub async fn verify_audit(State(app): State<AppState>, _: Overseer) -> ApiResult<Json<Value>> {
    Ok(Json(match app.db.read(audit::verify).await? {
        Verdict::Good { lines, last } => json!({ "ok": true, "lines": lines, "last": last }),
        Verdict::Changed(line) => json!({ "ok": false, "line": line }),
        Verdict::Cut { lines } => json!({ "ok": false, "lines": lines }),
    }))
}
