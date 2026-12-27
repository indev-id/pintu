//! Projects: things that belong together, and the people who work on them. Someone who is added sees what is there, and
//! gets the starter access right away. Someone who leaves loses it.

use super::audit::{self, On, Who};
use super::auth::{Admin, User};
use super::error::{ApiResult, AppError};
use super::notify::{self, Message};
use super::resources::{self, Item};
use super::rules::{People, Rules};
use super::{access, grants, requests, AppState};
use axum::extract::{Path, Query, State};
use axum::Json;
use pintu_core::{fmt_minutes, now_ms};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;

fn name_of(c: &Connection, id: i64) -> ApiResult<String> {
    c.query_row("SELECT name FROM projects WHERE id=?", [id], |r| r.get(0)).optional()?.ok_or(AppError::NotFound)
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
    /// None: for as long as they are in the project.
    minutes: Option<i64>,
}
fn inside(c: &Connection, project: i64) -> ApiResult<Vec<Inside>> {
    let mut q = c.prepare_cached(&format!("SELECT {},p.level AS starter,p.minutes AS starter_minutes FROM project_resources p JOIN resources r ON r.id=p.resource_id WHERE p.project_id=? ORDER BY r.name", resources::ITEM))?;
    let v = q.query_map([project], |r| Ok(Inside { item: resources::item(r)?, level: r.get("starter")?, minutes: r.get("starter_minutes")? }))?.collect::<Result<_, _>>()?;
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
            let mut q = c.prepare("SELECT id,name,note,created_at FROM projects ORDER BY name COLLATE NOCASE")?;
            let all: Vec<(i64, String, String, i64)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
            let mut out = vec![];
            for (id, name, note, at) in all {
                let members = people.projects.get(&id).cloned().unwrap_or_default();
                if !u.sees_all() && !members.contains(&u.id) {
                    continue;
                }
                let mut faces: Vec<_> = members.iter().filter_map(|m| people.all.get(m).map(|n| (n.name.clone(), *m))).collect();
                faces.sort();
                let things: Vec<Value> = inside(c, id)?.iter().filter(|i| !i.item.gone || u.sees_all()).map(|i| thing(i, &online)).collect();
                let waiting: i64 = c.prepare_cached("SELECT COUNT(*) FROM requests q JOIN project_resources p ON p.resource_id=q.resource_id WHERE p.project_id=? AND q.status='pending' AND q.expires_at>? AND (? OR q.user_id=?)")?.query_row((id, now_ms(), u.sees_all(), u.id), |r| r.get(0))?;
                out.push(json!({ "id": id, "name": name, "note": note, "created_at": at, "mine": members.contains(&u.id), "members": faces.iter().map(|(n, m)| json!({ "id": m, "name": n })).collect::<Vec<_>>(), "resources": things, "waiting": waiting }));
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
            let mine = people.in_project(id, u.id);
            if !mine && !u.sees_all() {
                return Err(AppError::NotFound);
            }
            let (name, note, at): (String, String, i64) = c.query_row("SELECT name,note,created_at FROM projects WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let things: Vec<Value> = inside(c, id)?
                .iter()
                .filter(|i| !i.item.gone || u.sees_all())
                .map(|i| {
                    let mut v = thing(i, &online);
                    (v["level"], v["minutes"], v["levels"]) = (json!(i.level), json!(i.minutes), json!(i.item.info.levels));
                    v
                })
                .collect();
            let mut q = c.prepare("SELECT u.id,u.name,u.email,u.role,m.added_at FROM project_members m JOIN users u ON u.id=m.user_id WHERE m.project_id=? AND u.removed=0 ORDER BY u.name COLLATE NOCASE")?;
            let rows: Vec<(i64, String, String, String, i64)> = q.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
            let mut members = vec![];
            for (who, name, email, role, added) in rows {
                let mut v = json!({ "id": who, "name": name, "added_at": added, "me": who == u.id });
                // Colleagues see each other's names. How far someone is, and their address, is for those who help them.
                if u.sees_all() || who == u.id {
                    (v["email"], v["role"], v["progress"]) = (json!(email), json!(role), progress(c, who)?);
                    v["access"] = json!(c
                        .prepare_cached("SELECT COUNT(*) FROM grants WHERE user_id=? AND status='active' AND (expires_at IS NULL OR expires_at>?) AND resource_id IN (SELECT resource_id FROM project_resources WHERE project_id=?)")?
                        .query_row((who, now_ms(), id), |r| r.get::<_, i64>(0))?);
                }
                members.push(v);
            }
            let mut invites = vec![];
            if u.sees_all() {
                let mut q = c.prepare("SELECT id,email,role,expires_at FROM invites WHERE project_id=? AND expires_at>? ORDER BY id DESC")?;
                invites = q.query_map((id, now_ms()), |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "email": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?, "expires_at": r.get::<_, i64>(3)? })))?.collect::<Result<_, _>>()?;
            }
            Ok(Json(json!({ "id": id, "name": name, "note": note, "created_at": at, "mine": mine, "resources": things, "members": members, "invites": invites })))
        })
        .await
}

// ---- for admins

#[derive(Deserialize)]
pub struct Edit {
    name: String,
    #[serde(default)]
    note: String,
}
impl Edit {
    fn check(&self) -> ApiResult<(String, String)> {
        let name: String = self.name.trim().chars().filter(|c| !c.is_control()).collect();
        let note: String = self.note.trim().chars().filter(|c| !c.is_control()).collect();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(AppError::bad("Give the project a name of up to 60 characters"));
        }
        if note.chars().count() > 200 {
            return Err(AppError::bad("Describe it in up to 200 characters"));
        }
        Ok((name, note))
    }
}
fn free(c: &Connection, name: &str, id: i64) -> ApiResult<()> {
    let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE name=? AND id<>?)", (name, id), |r| r.get(0))?;
    if taken { Err(AppError::Conflict("There already is a project with that name".into())) } else { Ok(()) }
}

pub async fn add(State(app): State<AppState>, Admin(u): Admin, Json(b): Json<Edit>) -> ApiResult<Json<Value>> {
    let (name, note) = b.check()?;
    app.confirm(&u, false).await?;
    let id = app
        .db
        .write(move |c| {
            free(c, &name, 0)?;
            c.execute("INSERT INTO projects(name,note,created_at) VALUES(?,?,?)", (&name, &note, now_ms()))?;
            let id = c.last_insert_rowid();
            audit::add(c, &u.who(), "project.new", On::Project(id), format!("Made the project {name}"))?;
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
            c.execute("UPDATE projects SET name=?, note=? WHERE id=?", (&name, &note, id))?;
            audit::add(c, &u.who(), "project.edit", On::Project(id), if old == name { format!("Changed the project {name}") } else { format!("Renamed the project {old} to {name}") })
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
            let n = grants::end(c, "revoked", "project_id=?", &[&id])?;
            audit::add(c, &u.who(), "project.remove", On::Project(id), format!("Removed the project {name}, and ended {n} accesses given through it"))?;
            c.execute("DELETE FROM projects WHERE id=?", [id])?;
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
}
/// Everything that is in the project, and what new people get of it right away.
pub async fn things(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(b): Json<Things>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let name = name_of(c, id)?;
            let before = inside(c, id)?;
            let mut seen = HashSet::new();
            let mut say = vec![];
            c.execute("DELETE FROM project_resources WHERE project_id=?", [id])?;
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
                c.execute("INSERT INTO project_resources(project_id,resource_id,level,minutes) VALUES(?,?,?,?)", (id, r.id, &r.level, minutes))?;
                if old.is_none_or(|o| o.level != r.level || o.minutes != minutes) {
                    say.push(match (r.level.as_str(), minutes) {
                        ("", _) => format!("{} is in it, people ask for it", it.name),
                        (l, None) => format!("new people get {l} on {} for as long as they are in it", it.name),
                        (l, Some(m)) => format!("new people get {l} on {} for {}", it.name, fmt_minutes(m)),
                    });
                }
            }
            for o in before.iter().filter(|o| !seen.contains(&o.item.id)) {
                grants::end(c, "revoked", "project_id=? AND resource_id=?", &[&id, &o.item.id])?;
                say.push(format!("{} is not in it anymore", o.item.name));
            }
            if say.is_empty() {
                return Ok(vec![]);
            }
            audit::add(c, &u.who(), "project.resources", On::Project(id), format!("Changed the project {name}: {}", say.join("; ")))?;
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    access::sweep(&app).await?;
    app.changed();
    Ok(Json(Value::Null))
}

/// Put someone in a project, with the access that comes with it. Also gives what is missing to someone who is already in it.
pub fn enter(c: &Connection, by: &Who, project: i64, person: i64) -> ApiResult<Message> {
    let title = name_of(c, project)?;
    let name: String = c.query_row("SELECT name FROM users WHERE id=? AND removed=0", [person], |r| r.get(0)).map_err(|_| AppError::bad("One of these people has left"))?;
    let now = now_ms();
    let new = c.execute("INSERT OR IGNORE INTO project_members(project_id,user_id,added_at) VALUES(?,?,?)", (project, person, now))? == 1;
    let (mut got, mut ask, rules) = (vec![], vec![], Rules::load(c)?);
    for i in inside(c, project)?.iter().filter(|i| !i.item.gone) {
        // The same as everywhere: nobody gives themselves access.
        if i.level.is_empty() || by.id == Some(person) || !i.item.info.levels.contains(&i.level) {
            ask.push(i.item.name.clone());
            continue;
        }
        // Only what came with the project counts. What they got some other way ends some other day.
        let has: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM grants WHERE user_id=? AND resource_id=? AND level=? AND project_id=? AND status='active' AND (expires_at IS NULL OR expires_at>?))", (person, i.item.id, &i.level, project, now), |r| r.get(0))?;
        if has {
            continue;
        }
        let note = format!("Starter access of the project {title}");
        grants::insert(c, &grants::New { user: person, resource: i.item.id, level: &i.level, minutes: i.minutes, otp: i.item.rule(&rules, &i.level)?.otp_use, note: &note, by: by.id, project: Some(project), ..Default::default() })?;
        got.push(format!("{} on {}, {}", i.level, i.item.name, i.minutes.map(|m| format!("for {}", fmt_minutes(m))).unwrap_or_else(|| "for as long as they are in it".into())));
    }
    if new || !got.is_empty() {
        let access = if got.is_empty() { String::new() } else { format!(", with {}", got.join("; ")) };
        audit::add(c, by, "project.enter", On::Member(project, person), if new { format!("Added {name} to the project {title}{access}") } else { format!("Gave {name} starter access of the project {title}{access}") })?;
    }
    let mut text = String::new();
    if !got.is_empty() {
        text += &format!("You can use this now:\n{}\n", got.iter().map(|g| format!("- {}", g.replace("they are", "you are"))).collect::<Vec<_>>().join("\n"));
    }
    if !ask.is_empty() {
        text += &format!("You can ask for: {}\n", ask.join(", "));
    }
    Ok(Message::to(person, format!("You are in the project {title}"), text.trim_end(), format!("/projects/{project}")))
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
    let out = app.db.write(move |c| b.users.iter().map(|p| enter(c, &u.who(), id, *p)).collect::<ApiResult<Vec<_>>>()).await?;
    notify::send(&app, out.into_iter().filter(|m| m.user != Some(me)).collect());
    app.changed();
    Ok(Json(Value::Null))
}

#[derive(Deserialize)]
pub struct Leave {
    /// Also end what they got some other way, for anything in this project.
    #[serde(default)]
    all: bool,
}
pub async fn remove_member(State(app): State<AppState>, Admin(u): Admin, Path((id, person)): Path<(i64, i64)>, Query(l): Query<Leave>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let title = name_of(c, id)?;
            if c.execute("DELETE FROM project_members WHERE project_id=? AND user_id=?", (id, person))? == 0 {
                return Err(AppError::NotFound);
            }
            let name: String = c.query_row("SELECT name FROM users WHERE id=?", [person], |r| r.get(0))?;
            let mut n = grants::end(c, "revoked", "project_id=? AND user_id=?", &[&id, &person])?;
            if l.all {
                n += grants::end(c, "revoked", "user_id=? AND resource_id IN (SELECT resource_id FROM project_resources WHERE project_id=?)", &[&person, &id])?;
            }
            audit::add(c, &u.who(), "project.leave", On::Member(id, person), format!("Took {name} out of the project {title}, and ended {n} accesses"))?;
            let mut out = requests::tidy(c, &a, &u.who())?;
            if person != u.id {
                out.push(Message::to(person, format!("You are no longer in the project {title}"), if n > 0 { "Your access that came with it has ended." } else { "" }, "/"));
            }
            Ok(out)
        })
        .await?;
    notify::send(&app, out);
    access::sweep(&app).await?;
    app.changed();
    Ok(Json(Value::Null))
}
