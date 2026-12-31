//! A grant is the right to something, for a while or for good. They only begin and end here.

use super::audit::{self, On};
use super::auth::{Role, User};
use super::db::Where;
use super::error::{ApiResult, AppError};
use super::notify::{self, About, Message};
use super::resources::{self, BRAND};
use super::rules::People;
use super::{access, requests, workspaces, AppState};
use axum::extract::{Path, Query, State};
use axum::Json;
use pintu_core::{fmt_minutes, now_ms};
use rusqlite::{Connection, ToSql};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Default)]
pub struct New<'a> {
    pub user: i64,
    pub resource: i64,
    pub level: &'a str,
    /// None: without an end.
    pub minutes: Option<i64>,
    /// Ask for a one-time code at every use.
    pub otp: bool,
    pub note: &'a str,
    /// The request that led to it, or whoever gave it without one.
    pub request: Option<i64>,
    pub by: Option<i64>,
    /// It ends when the person leaves this workspace.
    pub workspace: Option<i64>,
}

pub fn insert(c: &Connection, n: &New) -> ApiResult<i64> {
    let now = now_ms();
    c.prepare_cached("INSERT INTO grants(user_id,resource_id,level,status,otp,request_id,given_by,note,workspace_id,created_at,expires_at) VALUES(?,?,?,'active',?,?,?,?,?,?,?)")?.execute((
        n.user,
        n.resource,
        n.level,
        n.otp,
        n.request,
        n.by,
        n.note,
        n.workspace,
        now,
        n.minutes.map(|m| now + m * 60_000),
    ))?;
    Ok(c.last_insert_rowid())
}

/// End the ones that are still running and fit. What is in use because of them ends with the next `sweep`.
pub fn end(c: &Connection, status: &str, which: &str, values: &[&dyn ToSql]) -> ApiResult<usize> {
    let now = now_ms();
    let all: Vec<&dyn ToSql> = [&status as &dyn ToSql, &now].into_iter().chain(values.iter().copied()).collect();
    Ok(c.prepare_cached(&format!("UPDATE grants SET status=?, ended_at=? WHERE status='active' AND {which}"))?.execute(all.as_slice())?)
}

/// For how long, in words.
pub fn lasts(minutes: Option<i64>) -> String {
    minutes.map(|m| format!("for {}", fmt_minutes(m))).unwrap_or_else(|| "without an end".into())
}

/// The two that matter in every message about access.
pub fn facts(level: &str, minutes: Option<i64>) -> Vec<(&'static str, String)> {
    vec![("Access", level.into()), ("How long", minutes.map(fmt_minutes).unwrap_or_else(|| "Without an end".into()))]
}
/// What to type to use it. Servers and logs have a command of their own.
pub fn command(kind: &str, level: &str, name: &str) -> String {
    match kind {
        "ssh" => format!("pintu ssh {level}@{name}"),
        "logs" => format!("pintu logs {name} -f"),
        _ => format!("pintu connect {name}"),
    }
}

/// What someone typed, on one line.
pub fn plain_note(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(500).collect()
}

/// Only this resource, only this person, or only what is in this workspace.
#[derive(Deserialize)]
pub struct Scope {
    #[serde(default)]
    pub scope: String,
    pub resource: Option<i64>,
    pub user: Option<i64>,
    pub workspace: Option<i64>,
}

impl Scope {
    /// Does this look at everyone, and may they? A manager may, in a workspace of theirs. Then `IN_IT` has to count too.
    pub fn everyone(&self, c: &Connection, u: &User) -> ApiResult<bool> {
        Ok(self.scope == "all" && (u.sees_all() || self.workspace.map(|w| workspaces::runs(c, u, w)).transpose()?.unwrap_or(false)))
    }
}
/// Only people of this workspace. What others do with the same thing is none of a manager's business.
pub const IN_IT: &str = "user_id IN (SELECT user_id FROM workspace_members WHERE workspace_id=?)";

/// What is over goes back this far. The audit log has the rest.
pub const PAST: usize = 300;

/// Everything that still counts, and the last ones that are over.
pub async fn list(State(app): State<AppState>, u: User, Query(s): Query<Scope>) -> ApiResult<Json<Value>> {
    let online = app.online();
    app.db
        .read(move |c| {
            let now = now_ms();
            let mine = (!s.everyone(c, &u)?).then_some(u.id);
            // Workspaces that someone isn't in have names that are none of their business.
            let me = u.id;
            let part = |over: bool| -> ApiResult<Vec<Value>> {
                let w = Where::default()
                    .maybe("g.user_id=?", mine)
                    .maybe("g.user_id=?", s.user)
                    .maybe("g.resource_id=?", s.resource)
                    .maybe("g.resource_id IN (SELECT resource_id FROM workspace_resources WHERE workspace_id=?)", s.workspace)
                    .maybe(IN_IT, s.workspace.filter(|_| !u.sees_all()))
                    .and(if over { "NOT (g.status='active' AND COALESCE(g.expires_at,9e18)>?)" } else { "g.status='active' AND COALESCE(g.expires_at,9e18)>?" }, now);
                let mut q = c.prepare_cached(&format!(
                    "SELECT g.id,g.level,g.status,g.otp,g.request_id,g.note,g.workspace_id,g.created_at,g.expires_at,g.ended_at,u.id AS user_id,u.name AS user,u.email,r.id AS resource_id,r.name AS resource,r.kind,{BRAND} AS brand,
                       r.agent_id,r.gone,json_extract(r.info,'$.direct') AS direct,(SELECT name FROM users WHERE id=g.given_by) AS given_by,(SELECT name FROM workspaces w WHERE id=g.workspace_id AND ({} OR g.user_id={me} OR EXISTS(SELECT 1 FROM workspace_members WHERE workspace_id=w.id AND user_id={me}))) AS workspace
                     FROM grants g JOIN users u ON u.id=g.user_id JOIN resources r ON r.id=g.resource_id {} ORDER BY g.id DESC {}",
                    u.sees_all(),
                    w.sql(),
                    if over { format!("LIMIT {PAST}") } else { String::new() }
                ))?;
                let v = q
                    .query_map(w.values(), |r| {
                        let status: String = r.get("status")?;
                        // The note says the name too.
                        let elsewhere = r.get::<_, Option<i64>>("workspace_id")?.is_some() && r.get::<_, Option<String>>("workspace")?.is_none();
                        Ok(json!({
                            "id": r.get::<_, i64>("id")?, "level": r.get::<_, String>("level")?, "status": if over && status == "active" { "expired" } else { &status }, "otp": r.get::<_, bool>("otp")?,
                            "request_id": r.get::<_, Option<i64>>("request_id")?, "note": if elsewhere { "Starter access of another workspace".into() } else { r.get::<_, String>("note")? },
                            "created_at": r.get::<_, i64>("created_at")?, "expires_at": r.get::<_, Option<i64>>("expires_at")?, "ended_at": r.get::<_, Option<i64>>("ended_at")?,
                            "user": { "id": r.get::<_, i64>("user_id")?, "name": r.get::<_, String>("user")?, "email": r.get::<_, String>("email")? },
                            "resource": { "id": r.get::<_, i64>("resource_id")?, "name": r.get::<_, String>("resource")?, "kind": r.get::<_, String>("kind")?, "brand": r.get::<_, String>("brand")? },
                            "online": online.contains(&r.get("agent_id")?) && !r.get::<_, bool>("gone")?, "direct": r.get::<_, Option<String>>("direct")?,
                            "given_by": r.get::<_, Option<String>>("given_by")?, "workspace": r.get::<_, Option<String>>("workspace")?,
                        }))
                    })?
                    .collect::<Result<_, _>>()?;
                Ok(v)
            };
            let mut out = part(false)?;
            out.extend(part(true)?);
            Ok(Json(json!(out)))
        })
        .await
}

#[derive(Deserialize)]
pub struct Give {
    user_id: i64,
    resource: Value,
    level: String,
    minutes: Option<i64>,
    #[serde(default)]
    permanent: bool,
    #[serde(default)]
    note: String,
}
/// Give access without being asked. It is the same yes as for a request, so the same rule counts: when the rule wants more
/// than the yes of the one who gives it, the others are asked first.
pub async fn give(State(app): State<AppState>, u: User, Json(b): Json<Give>) -> ApiResult<Json<Value>> {
    if b.user_id == u.id {
        return Err(AppError::no("You can't give yourself access. Ask for it, so someone else decides"));
    }
    if !b.permanent && !b.minutes.is_some_and(|m| (5..=525_600).contains(&m)) {
        return Err(AppError::bad("Choose between 5 minutes and a year"));
    }
    // Look first, so nobody spends a code on something they may not do.
    let (who, what) = (u.clone(), b.resource.clone());
    app.db.read(move |c| requests::may_give(&who, b.user_id, &resources::find(c, &what)?, &People::load(c)?)).await?;
    app.confirm(&u, false).await?;
    let a = app.clone();
    let (request, out) = app
        .db
        .write(move |c| {
            let (it, people) = (resources::find(c, &b.resource)?, People::load(c)?);
            requests::may_give(&u, b.user_id, &it, &people)?;
            it.offers(&b.level)?;
            let (name, email) = people.all.get(&b.user_id).map(|p| (p.name.clone(), p.email.clone())).ok_or(AppError::NotFound)?;
            let (note, minutes, rule) = (plain_note(&b.note), b.minutes.filter(|_| !b.permanent), resources::rule_of(c, &it, &b.level)?);
            // It counts as a yes, so it needs what a yes needs.
            if rule.otp_approve && !rule.steps.is_empty() && !u.two_factor {
                return Err(AppError::Need("enroll", "Giving this needs an authenticator app. Set it up in your profile".into()));
            }
            // Whoever sets the rules can also give more time than they allow. Everyone sees it in the audit log.
            if u.role != Role::Admin {
                rule.allows(minutes)?;
            }
            if requests::enough(&rule, &people, b.user_id, u.id).is_some() {
                if u.role != Role::Admin && !a.by_ask.hit(&u.id.to_string()) {
                    return Err(AppError::TooMany("That is a lot of requests. Wait an hour".into()));
                }
                let mut out = vec![];
                let new = requests::New { resource: b.resource, level: b.level, minutes, reason: note };
                let (id, done) = requests::submit(c, &a, &u, Some(b.user_id), new, &mut out)?;
                return Ok(((!done).then_some(id), out));
            }
            let id = insert(c, &New { user: b.user_id, resource: it.id, level: &b.level, minutes, otp: rule.otp_use, note: &note, by: Some(u.id), ..Default::default() })?;
            let what = format!("{} on {}, {}", b.level, it.name, lasts(minutes));
            audit::add(c, &u.who(), "grant.new", On::Grant(id), format!("Gave {name} {what}"))?;
            let mut facts = facts(&b.level, minutes);
            facts.extend((!note.is_empty()).then_some(("Note", note)));
            let about = About { who: (b.user_id, name.clone(), email), resource: it.name.clone(), brand: it.brand().into(), facts };
            Ok((None, vec![Message::to(b.user_id, format!("{} gave you access", u.name), format!("{what}."), "/").about(about).command(command(it.info.kind.as_str(), &b.level, &it.name)).shout(format!("{} gave {name} access: {what}", u.name))]))
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    // With a number when others still have to say yes.
    Ok(Json(json!({ "request": request })))
}

pub async fn revoke(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let m = app
        .db
        .write(move |c| {
            let (user, level, resource, name, thing): (i64, String, String, String, i64) = c.query_row(
                "SELECT g.user_id,g.level,r.name,u.name,r.id FROM grants g JOIN resources r ON r.id=g.resource_id JOIN users u ON u.id=g.user_id WHERE g.id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            // Whoever said yes can also take it back. Taking access away should never wait for an admin.
            let approved: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM grants g JOIN approvals a ON a.request_id=g.request_id WHERE g.id=? AND a.user_id=? AND a.decision='yes')", (id, u.id), |r| r.get(0))?;
            if user != u.id && u.role != Role::Admin && !approved && !workspaces::looks_after(&u, &People::load(c)?, user, thing) {
                return Err(AppError::NotFound);
            }
            if end(c, "revoked", "id=?", &[&id])? == 0 {
                return Err(AppError::Conflict("This access is already over".into()));
            }
            audit::add(c, &u.who(), "grant.revoke", On::Grant(id), if user == u.id { format!("Gave back {level} on {resource}") } else { format!("Took {level} on {resource} from {name}") })?;
            Ok((user != u.id).then(|| Message::to(user, "Your access was ended", format!("{} ended {level} on {resource}.", u.name), "/")))
        })
        .await?;
    notify::send(&app, m.into_iter().collect());
    access::sweep(&app).await?;
    app.changed();
    Ok(Json(json!({})))
}
