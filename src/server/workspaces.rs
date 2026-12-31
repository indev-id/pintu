//! Workspaces: things that belong together, like everything for testing, and the people who work on them. Someone who is added
//! sees what is there, and gets the starter access right away. Someone who leaves loses it.
//!
//! Admins decide what is in one. Its managers look after its people: they bring them in, take them out, and see what they
//! have. That ends at the edge of the workspace, and an AI assistant never does any of it for them.

use super::audit::{self, On, Who};
use super::auth::{self, Admin, Link, Role, User, Via};
use super::error::{ApiResult, AppError};
use super::notify::{self, Message};
use super::resources::{self, Item};
use super::rules::{People, Rules, Workspace};
use super::{access, grants, people, requests, AppState};
use axum::extract::{Path, Query, State};
use axum::Json;
use pintu_core::{fmt_minutes, now_ms};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn name_of(c: &Connection, id: i64) -> ApiResult<String> {
    c.query_row("SELECT name FROM workspaces WHERE id=?", [id], |r| r.get(0)).optional()?.ok_or(AppError::NotFound)
}

/// What someone needs to know to tell one from the other.
pub fn labels(c: &Connection) -> ApiResult<HashMap<i64, Value>> {
    let mut q = c.prepare_cached("SELECT id,name,stage FROM workspaces")?;
    let v = q.query_map([], |r| Ok((r.get(0)?, json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "stage": r.get::<_, String>(2)? }))))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// The ones that this person can switch between, by name.
pub fn mine(c: &Connection, u: &User) -> ApiResult<Vec<Value>> {
    let mut q = c.prepare_cached(
        "SELECT w.id,w.name,w.stage,EXISTS(SELECT 1 FROM workspace_members WHERE workspace_id=w.id AND user_id=?1 AND manager) FROM workspaces w
         WHERE ?2 OR EXISTS(SELECT 1 FROM workspace_members WHERE workspace_id=w.id AND user_id=?1) ORDER BY w.name COLLATE NOCASE",
    )?;
    let v = q
        .query_map((u.id, u.sees_all()), |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "stage": r.get::<_, String>(2)?, "manage": u.role == Role::Admin || r.get::<_, bool>(3)? })))?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// Is this someone who looks after this workspace?
pub fn runs(c: &Connection, u: &User, id: i64) -> ApiResult<bool> {
    let mut q = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM workspace_members WHERE workspace_id=? AND user_id=? AND manager)")?;
    Ok(u.via != Via::Mcp && q.query_row((id, u.id), |r| r.get(0))?)
}
/// The same, for someone else in it and one thing.
pub fn looks_after(u: &User, people: &People, user: i64, thing: i64) -> bool {
    u.via != Via::Mcp && people.looks_after(u.id, user, thing)
}
/// Admins, and the managers of this workspace. Returns its name.
fn may_run(c: &Connection, u: &User, id: i64) -> ApiResult<String> {
    let name = name_of(c, id)?;
    if u.role == Role::Admin || runs(c, u, id)? {
        return Ok(name);
    }
    let member: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM workspace_members WHERE workspace_id=? AND user_id=?)", (id, u.id), |r| r.get(0))?;
    // Others don't even hear that it exists.
    Err(if member || u.sees_all() { AppError::no("Only admins and the managers of this workspace can do this") } else { AppError::NotFound })
}
/// First looks whether they may, so nobody spends a code on something that is refused anyway.
async fn confirm(app: &AppState, u: &User, id: i64) -> ApiResult<()> {
    let who = u.clone();
    app.db.read(move |c| may_run(c, &who, id)).await?;
    app.confirm(u, false).await
}

/// How far someone is: authenticator app, a computer that is signed in, and something used.
fn progress(c: &Connection, user: i64) -> ApiResult<Value> {
    Ok(c.prepare_cached(
        "SELECT (SELECT totp<>'' FROM users WHERE id=?1), EXISTS(SELECT 1 FROM sessions WHERE user_id=?1 AND kind='cli' AND expires_at>?2),
           EXISTS(SELECT 1 FROM access WHERE user_id=?1 AND status<>'failed')",
    )?
    .query_row((user, now_ms()), |r| Ok(json!({ "two_factor": r.get::<_, bool>(0)?, "computer": r.get::<_, bool>(1)?, "used": r.get::<_, bool>(2)? })))?)
}

pub async fn progress_of_me(State(app): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    app.db.read(move |c| Ok(Json(progress(c, u.id)?))).await
}

struct Inside {
    item: Item,
    /// What new people get right away. Empty: nothing, they ask for it.
    level: String,
    /// None: for as long as they are in the workspace.
    minutes: Option<i64>,
}
fn inside(c: &Connection, workspace: i64) -> ApiResult<Vec<Inside>> {
    let mut q = c.prepare_cached(&format!("SELECT {},p.level AS starter,p.minutes AS starter_minutes FROM workspace_resources p JOIN resources r ON r.id=p.resource_id WHERE p.workspace_id=? ORDER BY r.name", resources::ITEM))?;
    let v = q.query_map([workspace], |r| Ok(Inside { item: resources::item(r)?, level: r.get("starter")?, minutes: r.get("starter_minutes")? }))?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn thing(i: &Inside, online: &HashSet<i64>) -> Value {
    let info = &i.item.info;
    json!({ "id": i.item.id, "name": i.item.name, "kind": info.kind, "brand": i.item.brand(), "note": info.note,
        "online": online.contains(&i.item.agent) && !i.item.gone, "gone": i.item.gone })
}

pub async fn list(State(app): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let online = app.online();
    app.db
        .read(move |c| {
            let people = People::load(c)?;
            let mut q = c.prepare("SELECT id,name,note,created_at,stage FROM workspaces ORDER BY name COLLATE NOCASE")?;
            let all: Vec<(i64, String, String, i64, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
            let (mut out, nobody) = (vec![], Workspace::default());
            for (id, name, note, at, stage) in all {
                let w = people.workspaces.get(&id).unwrap_or(&nobody);
                if !u.sees_all() && !w.members.contains(&u.id) {
                    continue;
                }
                let mut faces: Vec<_> = w.members.iter().filter_map(|m| people.all.get(m).map(|n| (n.name.clone(), *m))).collect();
                faces.sort();
                let things: Vec<Value> = inside(c, id)?.iter().filter(|i| !i.item.gone || u.sees_all()).map(|i| thing(i, &online)).collect();
                let runs = runs(c, &u, id)?;
                let waiting: i64 = c
                    .prepare_cached(
                        "SELECT COUNT(*) FROM requests q JOIN workspace_resources p ON p.resource_id=q.resource_id WHERE p.workspace_id=?1 AND q.status='pending' AND q.expires_at>?2
                           AND (?3 OR q.user_id=?4 OR (?5 AND q.user_id IN (SELECT user_id FROM workspace_members WHERE workspace_id=?1)))",
                    )?
                    .query_row((id, now_ms(), u.sees_all(), u.id, runs), |r| r.get(0))?;
                out.push(json!({
                    "id": id, "name": name, "note": note, "stage": stage, "created_at": at, "mine": w.members.contains(&u.id), "manage": runs || u.role == Role::Admin, "resources": things, "waiting": waiting,
                    "members": faces.iter().map(|(n, m)| json!({ "id": m, "name": n, "manager": w.managers.contains(m) })).collect::<Vec<_>>(),
                }));
            }
            Ok(Json(json!(out)))
        })
        .await
}

pub async fn one(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let online = app.online();
    app.db
        .read(move |c| {
            let people = People::load(c)?;
            let mine = people.in_workspace(id, u.id);
            if !mine && !u.sees_all() {
                return Err(AppError::NotFound);
            }
            let (name, note, at, stage): (String, String, i64, String) = c.query_row("SELECT name,note,created_at,stage FROM workspaces WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            let runs = runs(c, &u, id)?;
            let closer = runs || u.sees_all();
            let things: Vec<Value> = inside(c, id)?
                .iter()
                .filter(|i| !i.item.gone || u.sees_all())
                .map(|i| {
                    let mut v = thing(i, &online);
                    (v["level"], v["minutes"], v["levels"]) = (json!(i.level), json!(i.minutes), json!(i.item.info.levels));
                    v
                })
                .collect();
            let mut q = c.prepare("SELECT u.id,u.name,u.email,u.role,m.added_at,m.manager FROM workspace_members m JOIN users u ON u.id=m.user_id WHERE m.workspace_id=? AND u.removed=0 ORDER BY m.manager DESC,u.name COLLATE NOCASE")?;
            let rows: Vec<(i64, String, String, String, i64, bool)> = q.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<Result<_, _>>()?;
            let mut members = vec![];
            for (who, name, email, role, added, manager) in rows {
                let mut v = json!({ "id": who, "name": name, "added_at": added, "me": who == u.id, "manager": manager });
                // Colleagues see each other's names. How far someone is, and their address, is for those who help them.
                if closer || who == u.id {
                    (v["email"], v["role"], v["progress"]) = (json!(email), json!(role), progress(c, who)?);
                    v["unconfirmed"] = json!(people.all.get(&who).is_some_and(|p| p.brought_by.is_some()));
                    v["access"] = json!(c
                        .prepare_cached("SELECT COUNT(*) FROM grants WHERE user_id=? AND status='active' AND (expires_at IS NULL OR expires_at>?) AND resource_id IN (SELECT resource_id FROM workspace_resources WHERE workspace_id=?)")?
                        .query_row((who, now_ms(), id), |r| r.get::<_, i64>(0))?);
                }
                members.push(v);
            }
            let mut invites = vec![];
            if closer {
                let mut q = c.prepare("SELECT id,email,role,expires_at FROM invites WHERE workspace_id=? AND expires_at>? ORDER BY id DESC")?;
                invites = q.query_map((id, now_ms()), |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "email": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?, "expires_at": r.get::<_, i64>(3)? })))?.collect::<Result<_, _>>()?;
            }
            Ok(Json(json!({ "id": id, "name": name, "note": note, "stage": stage, "created_at": at, "mine": mine, "manage": runs || u.role == Role::Admin, "resources": things, "members": members, "invites": invites })))
        })
        .await
}

// ---- for admins

#[derive(Deserialize)]
pub struct Edit {
    name: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    stage: String,
}
/// What a workspace is for. Production stands out in the page, so nobody mistakes it for a place to try things.
const STAGES: [&str; 5] = ["", "dev", "test", "staging", "prod"];
impl Edit {
    fn check(&self) -> ApiResult<(String, String)> {
        if !STAGES.contains(&self.stage.as_str()) {
            return Err(AppError::bad("Choose what the workspace is for"));
        }
        let name: String = self.name.trim().chars().filter(|c| !c.is_control()).collect();
        let note: String = self.note.trim().chars().filter(|c| !c.is_control()).collect();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(AppError::bad("Give the workspace a name of up to 60 characters"));
        }
        if note.chars().count() > 200 {
            return Err(AppError::bad("Describe it in up to 200 characters"));
        }
        Ok((name, note))
    }
}
fn free(c: &Connection, name: &str, id: i64) -> ApiResult<()> {
    let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM workspaces WHERE name=? AND id<>?)", (name, id), |r| r.get(0))?;
    if taken { Err(AppError::Conflict("There already is a workspace with that name".into())) } else { Ok(()) }
}

pub async fn add(State(app): State<AppState>, Admin(u): Admin, Json(b): Json<Edit>) -> ApiResult<Json<Value>> {
    let (name, note) = b.check()?;
    app.confirm(&u, false).await?;
    let id = app
        .db
        .write(move |c| {
            free(c, &name, 0)?;
            c.execute("INSERT INTO workspaces(name,note,stage,created_at) VALUES(?,?,?,?)", (&name, &note, &b.stage, now_ms()))?;
            let id = c.last_insert_rowid();
            audit::add(c, &u.who(), "workspace.new", On::Workspace(id), format!("Made the workspace {name}"))?;
            Ok(id)
        })
        .await?;
    app.changed();
    Ok(Json(json!({ "id": id })))
}

pub async fn edit(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(b): Json<Edit>) -> ApiResult<Json<Value>> {
    let (name, note) = b.check()?;
    app.confirm(&u, false).await?;
    app.db
        .write(move |c| {
            let old = name_of(c, id)?;
            free(c, &name, id)?;
            c.execute("UPDATE workspaces SET name=?, note=?, stage=? WHERE id=?", (&name, &note, &b.stage, id))?;
            audit::add(c, &u.who(), "workspace.edit", On::Workspace(id), if old == name { format!("Changed the workspace {name}") } else { format!("Renamed the workspace {old} to {name}") })
        })
        .await?;
    app.changed();
    Ok(Json(Value::Null))
}

pub async fn remove(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let name = name_of(c, id)?;
            let n = grants::end(c, "revoked", "workspace_id=?", &[&id])?;
            audit::add(c, &u.who(), "workspace.remove", On::Workspace(id), format!("Removed the workspace {name}, and ended {n} accesses given through it"))?;
            c.execute("DELETE FROM workspaces WHERE id=?", [id])?;
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    access::sweep(&app).await?;
    app.changed();
    Ok(Json(Value::Null))
}

#[derive(Deserialize)]
pub struct Put {
    id: i64,
    #[serde(default)]
    level: String,
    minutes: Option<i64>,
}
#[derive(Deserialize)]
pub struct Things {
    resources: Vec<Put>,
    /// What the page showed before. Someone else may have changed it since then.
    was: Option<Vec<Put>>,
}
/// Everything that is in the workspace, and what new people get of it right away.
pub async fn things(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(b): Json<Things>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let name = name_of(c, id)?;
            let before = inside(c, id)?;
            if let Some(was) = &b.was {
                let (then, now): (HashSet<_>, HashSet<_>) = (was.iter().map(|r| (r.id, r.level.as_str(), r.minutes)).collect(), before.iter().map(|o| (o.item.id, o.level.as_str(), o.minutes)).collect());
                if then != now {
                    return Err(AppError::Conflict("Someone else changed this in the meantime. Close it and open it again to see what is in it now".into()));
                }
            }
            let mut seen = HashSet::new();
            let mut say = vec![];
            c.execute("DELETE FROM workspace_resources WHERE workspace_id=?", [id])?;
            for r in b.resources.iter().filter(|r| seen.insert(r.id)) {
                let it = resources::by_id(c, r.id).map_err(|_| AppError::bad("One of these resources doesn't exist anymore"))?;
                let old = before.iter().find(|o| o.item.id == r.id);
                // A level that the agent stopped offering may stay as it was, but not be chosen.
                if !r.level.is_empty() && old.is_none_or(|o| o.level != r.level) {
                    it.offers(&r.level)?;
                }
                let minutes = r.minutes.filter(|_| !r.level.is_empty());
                if minutes.is_some_and(|m| !(5..=525_600).contains(&m)) {
                    return Err(AppError::bad("Choose between 5 minutes and a year"));
                }
                c.execute("INSERT INTO workspace_resources(workspace_id,resource_id,level,minutes) VALUES(?,?,?,?)", (id, r.id, &r.level, minutes))?;
                if old.is_none_or(|o| o.level != r.level || o.minutes != minutes) {
                    say.push(match (r.level.as_str(), minutes) {
                        ("", _) => format!("{} is in it, people ask for it", it.name),
                        (l, None) => format!("new people get {l} on {} for as long as they are in it", it.name),
                        (l, Some(m)) => format!("new people get {l} on {} for {}", it.name, fmt_minutes(m)),
                    });
                }
            }
            for o in before.iter().filter(|o| !seen.contains(&o.item.id)) {
                grants::end(c, "revoked", "workspace_id=? AND resource_id=?", &[&id, &o.item.id])?;
                say.push(format!("{} is not in it anymore", o.item.name));
            }
            if say.is_empty() {
                return Ok(vec![]);
            }
            audit::add(c, &u.who(), "workspace.resources", On::Workspace(id), format!("Changed the workspace {name}: {}", say.join("; ")))?;
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    access::sweep(&app).await?;
    app.changed();
    Ok(Json(Value::Null))
}

/// Put someone in a workspace, with the access that comes with it. Also gives what is missing to someone who is already in it.
/// Without `again`, not what they had before: it ran out, or someone took it away, and a manager doesn't get around that.
pub fn enter(c: &Connection, by: &Who, workspace: i64, person: i64, again: bool) -> ApiResult<Message> {
    let title = name_of(c, workspace)?;
    let name: String = c.query_row("SELECT name FROM users WHERE id=? AND removed=0", [person], |r| r.get(0)).map_err(|_| AppError::bad("One of these people has left"))?;
    let now = now_ms();
    let new = c.execute("INSERT OR IGNORE INTO workspace_members(workspace_id,user_id,added_at) VALUES(?,?,?)", (workspace, person, now))? == 1;
    let (mut got, mut ask, rules) = (vec![], vec![], Rules::load(c)?);
    for i in inside(c, workspace)?.iter().filter(|i| !i.item.gone) {
        // The same as everywhere: nobody gives themselves access.
        if i.level.is_empty() || by.id == Some(person) || !i.item.info.levels.contains(&i.level) {
            ask.push(i.item.name.clone());
            continue;
        }
        // Only what came with the workspace counts. What they got some other way ends some other day.
        let has: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM grants WHERE user_id=? AND resource_id=? AND level=? AND workspace_id=? AND (NOT ? OR (status='active' AND (expires_at IS NULL OR expires_at>?))))", (person, i.item.id, &i.level, workspace, again, now), |r| r.get(0))?;
        if has {
            continue;
        }
        let note = format!("Starter access of the workspace {title}");
        grants::insert(c, &grants::New { user: person, resource: i.item.id, level: &i.level, minutes: i.minutes, otp: i.item.rule(&rules, &i.level)?.otp_use, note: &note, by: by.id, workspace: Some(workspace), ..Default::default() })?;
        got.push(format!("{} on {}, {}", i.level, i.item.name, i.minutes.map(|m| format!("for {}", fmt_minutes(m))).unwrap_or_else(|| "for as long as they are in it".into())));
    }
    if new || !got.is_empty() {
        let access = if got.is_empty() { String::new() } else { format!(", with {}", got.join("; ")) };
        audit::add(c, by, "workspace.enter", On::Member(workspace, person), if new { format!("Added {name} to the workspace {title}{access}") } else { format!("Gave {name} starter access of the workspace {title}{access}") })?;
    }
    let mut text = String::new();
    if !got.is_empty() {
        text += &format!("You can use this now:\n{}\n", got.iter().map(|g| format!("- {}", g.replace("they are", "you are"))).collect::<Vec<_>>().join("\n"));
    }
    if !ask.is_empty() {
        text += &format!("You can ask for: {}\n", ask.join(", "));
    }
    Ok(Message::to(person, format!("You are in the workspace {title}"), text.trim_end(), format!("/workspaces/{workspace}")))
}

#[derive(Deserialize)]
pub struct Persons {
    users: Vec<i64>,
}
pub async fn add_members(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(b): Json<Persons>) -> ApiResult<Json<Value>> {
    if b.users.is_empty() || b.users.len() > 200 {
        return Err(AppError::bad("Choose who to add"));
    }
    app.confirm(&u, false).await?;
    let me = u.id;
    let out = app.db.write(move |c| b.users.iter().map(|p| enter(c, &u.who(), id, *p, true)).collect::<ApiResult<Vec<_>>>()).await?;
    notify::send(&app, out.into_iter().filter(|m| m.user != Some(me)).collect());
    app.changed();
    Ok(Json(Value::Null))
}

#[derive(Deserialize)]
pub struct Leave {
    /// Also end what they got some other way, for anything in this workspace. What comes with another one they are in stays.
    #[serde(default)]
    all: bool,
}
pub async fn remove_member(State(app): State<AppState>, u: User, Path((id, person)): Path<(i64, i64)>, Query(l): Query<Leave>) -> ApiResult<Json<Value>> {
    confirm(&app, &u, id).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let title = may_run(c, &u, id)?;
            if c.execute("DELETE FROM workspace_members WHERE workspace_id=? AND user_id=?", (id, person))? == 0 {
                return Err(AppError::NotFound);
            }
            let name: String = c.query_row("SELECT name FROM users WHERE id=?", [person], |r| r.get(0))?;
            let mut n = grants::end(c, "revoked", "workspace_id=? AND user_id=?", &[&id, &person])?;
            if l.all {
                n += grants::end(c, "revoked", "user_id=? AND resource_id IN (SELECT resource_id FROM workspace_resources WHERE workspace_id=?)
                    AND (workspace_id IS NULL OR workspace_id NOT IN (SELECT workspace_id FROM workspace_members WHERE user_id=?))", &[&person, &id, &person])?;
            }
            audit::add(c, &u.who(), "workspace.leave", On::Member(id, person), format!("Took {name} out of the workspace {title}, and ended {n} accesses"))?;
            let mut out = requests::tidy(c, &a, &u.who())?;
            if person != u.id {
                out.push(Message::to(person, format!("You are no longer in the workspace {title}"), if n > 0 { "Your access that came with it has ended." } else { "" }, "/"));
            }
            Ok(out)
        })
        .await?;
    notify::send(&app, out);
    access::sweep(&app).await?;
    app.changed();
    Ok(Json(Value::Null))
}

// ---- for managers too

#[derive(Deserialize)]
pub struct Emails {
    emails: Vec<String>,
}
/// Bring people in by their address. Who is in pintu already is added, and the others are invited as members.
///
/// A manager never sees the link of an invitation. With it they could join as somebody who doesn't exist, and then say yes to
/// their own requests. So it only goes out by email, and the admins hear about it.
pub async fn add_people(State(app): State<AppState>, u: User, Path(id): Path<i64>, Json(b): Json<Emails>) -> ApiResult<Json<Value>> {
    let emails = auth::emails(&b.emails)?;
    confirm(&app, &u, id).await?;
    let s = app.settings();
    let (admin, me, by) = (u.role == Role::Admin, u.id, u.name.clone());
    let why = match (admin, s.managers_invite, s.smtp_host.is_empty()) {
        (true, ..) | (_, true, false) => None,
        (_, false, _) => Some("isn't in pintu yet. An admin has to invite them"),
        (_, true, true) => Some("isn't in pintu yet. An admin has to invite them, because this pintu can't send email"),
    };
    let a = app.clone();
    let (title, added, made, mut refused, news) = app
        .db
        .write(move |c| {
            let title = may_run(c, &u, id)?;
            let (mut added, mut made, mut refused, mut news) = (vec![], vec![], vec![], vec![]);
            for email in emails {
                let old: Option<(i64, String, bool)> = c.query_row("SELECT id,name,removed FROM users WHERE email=?", [&email], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
                if let Some((person, name, false)) = old {
                    news.push(enter(c, &u.who(), id, person, admin)?);
                    added.push(json!({ "id": person, "email": email, "name": name }));
                    continue;
                }
                // An invitation from someone else stays as it is. It can be for another role or workspace.
                let theirs: bool = c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM invites i WHERE {} AND i.email=? AND i.invited_by IS NOT ?)", auth::LINK_WORKS), (now_ms(), &email, u.id), |r| r.get(0))?;
                let no = match () {
                    _ if admin => None,
                    _ if old.is_some() => Some("was removed from pintu. Only an admin can bring them back"),
                    _ if theirs => Some("is invited already. You can add them once they have joined"),
                    _ if why.is_none() && !(a.by_letter.hit(&format!("{me}:{email}")) && a.by_invite.hit(&me.to_string())) => Some("wasn't invited, because you sent a lot of invitations. Wait an hour"),
                    _ => why,
                };
                if let Some(no) = no {
                    refused.push(json!({ "email": email, "why": no }));
                    continue;
                }
                let token = auth::invite(c, &Link { email: &email, role: "member", workspace: Some(id), by: Some(u.id) })?;
                audit::add(c, &u.who(), "user.invite", On::Workspace(id), format!("Invited {email} as member, for the workspace {title}"))?;
                made.push((email, token));
            }
            if !admin && !made.is_empty() {
                let list: Vec<&str> = made.iter().map(|m: &(String, String)| m.0.as_str()).collect();
                news.extend(notify::admins(&People::load(c)?, u.id, format!("{} invited people to {title}", u.name), format!("They can join as members: {}.", list.join(", ")), "/team"));
            }
            Ok((title, added, made, refused, news))
        })
        .await?;
    notify::send(&app, news.into_iter().filter(|m| m.user != Some(me)).collect());
    let mut invited = people::send_links(&app, &by, &format!(" You start in the workspace {title}."), made).await;
    if !admin {
        let (sent, lost): (Vec<Value>, Vec<Value>) = invited.into_iter().partition(|x| x["sent"] == true);
        invited = sent.into_iter().map(|x| json!({ "email": x["email"], "sent": true })).collect();
        let gone: Vec<String> = lost.iter().filter_map(|x| x["email"].as_str().map(String::from)).collect();
        refused.extend(gone.iter().map(|e| json!({ "email": e, "why": "couldn't be reached by email. Try again, or ask an admin to invite them" })));
        app.db.write(move |c| gone.iter().try_for_each(|e| c.execute("DELETE FROM invites WHERE email=? AND invited_by=?", (e, me)).map(|_| ()).map_err(AppError::from))).await?;
    }
    app.changed();
    Ok(Json(json!({ "added": added, "invited": invited, "refused": refused })))
}

#[derive(Deserialize)]
pub struct Part {
    manager: bool,
}
pub async fn edit_member(State(app): State<AppState>, u: User, Path((id, person)): Path<(i64, i64)>, Json(b): Json<Part>) -> ApiResult<Json<Value>> {
    confirm(&app, &u, id).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let title = may_run(c, &u, id)?;
            let (name, was): (String, bool) =
                c.query_row("SELECT u.name,m.manager FROM workspace_members m JOIN users u ON u.id=m.user_id WHERE m.workspace_id=? AND m.user_id=? AND u.removed=0", (id, person), |r| Ok((r.get(0)?, r.get(1)?)))?;
            if was == b.manager {
                return Ok(vec![]);
            }
            if b.manager {
                if u.role != Role::Admin && People::load(c)?.all.get(&person).is_some_and(|p| p.brought_by.is_some()) {
                    return Err(AppError::no(format!("A manager invited {name}. An admin has to confirm them before they can manage something")));
                }
                // An admin who trusts them with this knows them.
                c.execute("UPDATE users SET brought_by=NULL WHERE id=?", [person])?;
            }
            c.execute("UPDATE workspace_members SET manager=? WHERE workspace_id=? AND user_id=?", (b.manager, id, person))?;
            let text = if b.manager { format!("Made {name} a manager of the workspace {title}") } else { format!("{name} doesn't manage the workspace {title} anymore") };
            audit::add(c, &u.who(), if b.manager { "workspace.manager" } else { "workspace.unmanager" }, On::Member(id, person), &text)?;
            let mut out = notify::admins(&People::load(c)?, u.id, format!("{} changed who manages {title}", u.name), format!("{text}."), format!("/workspaces/{id}"));
            if person != u.id {
                let (now, more) = if b.manager { ("now manage", "You can bring in people, take them out, and see what they have there.") } else { ("no longer manage", "") };
                out.push(Message::to(person, format!("You {now} the workspace {title}"), more, format!("/workspaces/{id}")));
            }
            // Someone else can decide now about what waits.
            out.extend(requests::tidy(c, &a, &u.who())?);
            Ok(out)
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(Json(Value::Null))
}

pub async fn remove_invite(State(app): State<AppState>, u: User, Path((id, invite)): Path<(i64, i64)>) -> ApiResult<Json<Value>> {
    app.db
        .write(move |c| {
            may_run(c, &u, id)?;
            let email: String = c.query_row("SELECT email FROM invites WHERE id=? AND workspace_id=? AND (role='member' OR ?)", (invite, id, u.role == Role::Admin), |r| r.get(0))?;
            c.execute("DELETE FROM invites WHERE id=?", [invite])?;
            audit::add(c, &u.who(), "user.uninvite", On::Workspace(id), format!("Took back the link of {email}"))
        })
        .await?;
    app.changed();
    Ok(Json(Value::Null))
}
