//! What the agents guard: who may ask for it, which rule counts, and who decides.

use super::audit::{self, On};
use super::auth::{Admin, User};
use super::db::Js;
use super::error::{ApiResult, AppError};
use super::rules::{People, Progress, Rule, Rules};
use super::{access, notify, requests, AppState};
use axum::extract::{Path, Query, State};
use axum::Json;
use pintu_core::now_ms;
use pintu_core::proto::Resource;
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

/// A resource as the server keeps it.
pub struct Item {
    pub id: i64,
    pub agent: i64,
    /// What the agent calls it. The name can differ, when two agents have the same.
    pub key: String,
    pub name: String,
    pub info: Resource,
    /// Level to rule. "*" stands for every other level.
    pub rules: HashMap<String, i64>,
    pub teams: Vec<i64>,
    pub workspaces: Vec<i64>,
    /// The agent doesn't guard it anymore.
    pub gone: bool,
}

/// The columns that `item` reads, from `resources r`.
pub const ITEM: &str = "r.id,r.agent_id,r.key,r.name,r.info,r.rules,r.teams,r.gone,(SELECT json_group_array(p.workspace_id) FROM workspace_resources p WHERE p.resource_id=r.id) AS workspaces";
/// Whose logo it wears: MariaDB is one kind with MySQL, and Valkey with Redis.
pub const BRAND: &str = "COALESCE(NULLIF(json_extract(r.info,'$.brand'),''),r.kind)";

pub fn item(r: &rusqlite::Row) -> rusqlite::Result<Item> {
    Ok(Item {
        id: r.get("id")?,
        agent: r.get("agent_id")?,
        key: r.get("key")?,
        name: r.get("name")?,
        info: r.get::<_, Js<_>>("info")?.0,
        rules: r.get::<_, Js<_>>("rules")?.0,
        teams: r.get::<_, Js<_>>("teams")?.0,
        workspaces: r.get::<_, Js<_>>("workspaces")?.0,
        gone: r.get("gone")?,
    })
}

const HAS: &str = "status='active' AND (expires_at IS NULL OR expires_at>?)";

impl Item {
    /// Without teams and workspaces, everyone may know that it exists and ask for it.
    pub fn may_ask(&self, user: i64, people: &People) -> bool {
        people.sees_all(user)
            || (self.teams.is_empty() && self.workspaces.is_empty())
            || self.teams.iter().any(|t| people.in_team(*t, user))
            || self.workspaces.iter().any(|p| people.in_workspace(*p, user))
    }
    /// An admin can give access to someone who may not ask for it. They have to see it to use it, but may not ask for more.
    pub fn known(&self, c: &Connection, user: i64, people: &People) -> ApiResult<bool> {
        let has = || c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM grants WHERE {HAS} AND user_id=? AND resource_id=?)"), (now_ms(), user, self.id), |r| r.get(0));
        Ok(self.may_ask(user, people) || has()?)
    }
    pub fn rule(&self, all: &Rules, level: &str) -> ApiResult<Rule> {
        Ok(all.get(self.rules.get(level).or_else(|| self.rules.get("*")).copied())?.for_thing(self.id))
    }
    pub fn brand(&self) -> &str {
        if self.info.brand.is_empty() { self.info.kind.as_str() } else { &self.info.brand }
    }
    /// An error when the agent doesn't offer this level.
    pub fn offers(&self, level: &str) -> ApiResult<()> {
        if self.info.levels.iter().any(|l| l == level) { Ok(()) } else { Err(AppError::bad(format!("{} offers {}", self.name, self.info.levels.join(", ")))) }
    }
}

/// Also one that isn't guarded anymore.
pub fn by_id(c: &Connection, id: i64) -> ApiResult<Item> {
    c.prepare_cached(&format!("SELECT {ITEM} FROM resources r WHERE r.id=?"))?.query_row([id], item).optional()?.ok_or(AppError::NotFound)
}

/// One that is guarded now, by number or by name.
pub fn find(c: &Connection, which: &Value) -> ApiResult<Item> {
    let one = |sql: &str, v: &dyn rusqlite::ToSql| c.query_row(&format!("SELECT {ITEM} FROM resources r WHERE r.gone=0 AND {sql}"), [v], item).optional();
    let found = match which {
        Value::Number(n) => one("r.id=?", &n.as_i64())?,
        Value::String(s) => one("r.name=?", &s.trim())?,
        _ => return Err(AppError::bad("Say what you want access to")),
    };
    found.ok_or_else(|| AppError::bad("There is nothing with that name here"))
}

pub fn all(c: &Connection) -> ApiResult<Vec<Item>> {
    let mut q = c.prepare_cached(&format!("SELECT {ITEM} FROM resources r ORDER BY r.gone, r.name"))?;
    let v = q.query_map([], item)?.collect::<Result<_, _>>()?;
    Ok(v)
}

struct Held {
    id: i64,
    level: String,
    until: Option<i64>,
}
/// What this person can use now, by resource.
fn held(c: &Connection, user: i64) -> ApiResult<HashMap<i64, Vec<Held>>> {
    let mut out: HashMap<i64, Vec<Held>> = HashMap::new();
    let mut q = c.prepare_cached(&format!("SELECT resource_id,id,level,expires_at FROM grants WHERE {HAS} AND user_id=? ORDER BY id"))?;
    for r in q.query_map((now_ms(), user), |r| Ok((r.get(0)?, Held { id: r.get(1)?, level: r.get(2)?, until: r.get(3)? })))? {
        let (resource, h) = r?;
        out.entry(resource).or_default().push(h);
    }
    Ok(out)
}

pub async fn list(State(app): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let online = app.online();
    app.db
        .read(move |c| {
            let (people, rules, mut held) = (People::load(c)?, Rules::load(c)?, held(c, u.id)?);
            let names = |sql: &str| -> ApiResult<HashMap<i64, String>> { Ok(c.prepare_cached(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?) };
            let agents = names("SELECT id,name FROM agents")?;
            let workspaces = super::workspaces::labels(c)?;
            let mut out = vec![];
            for i in all(c)? {
                let mut grants = held.remove(&i.id).unwrap_or_default();
                // Whoever was given access sees it too, even when they may not ask for it.
                let ask = i.may_ask(u.id, &people);
                if (!ask && grants.is_empty()) || (i.gone && !u.sees_all()) {
                    continue;
                }
                // The one with the most rights first, and of those the one that lasts longest.
                let rank = |l: &str| i.info.levels.iter().position(|x| x == l);
                grants.sort_by_key(|g| std::cmp::Reverse((rank(&g.level), g.until.unwrap_or(i64::MAX))));
                let mut levels = vec![];
                for l in &i.info.levels {
                    let r = i.rule(&rules, l)?;
                    levels.push(json!({ "name": l, "rule": r.name, "max_minutes": r.max_minutes, "permanent": r.permanent, "auto": r.steps.is_empty() }));
                }
                let mut v = json!({
                    "id": i.id, "name": i.name, "kind": i.info.kind, "brand": i.brand(), "levels": levels, "note": i.info.note, "database": i.info.database,
                    "agent": agents.get(&i.agent), "agent_id": i.agent, "online": online.contains(&i.agent) && !i.gone, "gone": i.gone, "ask": ask && !i.gone, "max_minutes": i.info.max_minutes, "recorded": i.info.recorded,
                    "direct": if grants.is_empty() { "" } else { &i.info.direct },
                    "grants": grants.iter().map(|g| json!({ "id": g.id, "level": g.level, "expires_at": g.until })).collect::<Vec<_>>(),
                    // Members only hear of the workspaces that they are in.
                    "workspaces": i.workspaces.iter().filter(|p| u.sees_all() || people.in_workspace(**p, u.id)).filter_map(|p| workspaces.get(p)).collect::<Vec<_>>(),
                });
                if u.sees_all() {
                    (v["rules"], v["teams"]) = (json!(i.rules), json!(i.teams));
                }
                out.push(v);
            }
            Ok(Json(json!(out)))
        })
        .await
}

#[derive(Default, Deserialize)]
pub struct Whom {
    /// Someone else who should have it.
    pub user: Option<i64>,
}
/// Who would decide about this, for each level. So whoever asks knows it before they ask, and whom to talk to.
pub async fn deciders(State(app): State<AppState>, u: User, Path(id): Path<i64>, Query(w): Query<Whom>) -> ApiResult<Json<Value>> {
    let can_send = app.settings().can_send();
    app.db
        .read(move |c| {
            let (people, rules, it) = (People::load(c)?, Rules::load(c)?, by_id(c, id)?);
            if !it.known(c, u.id, &people)? || (it.gone && !u.sees_all()) {
                return Err(AppError::NotFound);
            }
            let who = w.user.unwrap_or(u.id);
            if who != u.id {
                requests::may_give(&u, who, &it, &people)?;
            }
            let mut out = serde_json::Map::new();
            for l in &it.info.levels {
                let r = it.rule(&rules, l)?;
                let possible = Progress::new(&r.steps, &people, who, &[]).feasible();
                let mut v = json!({ "rule": r.name, "steps": people.flow(&r.steps, Some(who), true), "possible": possible, "codes": r.codes && can_send, "otp": r.otp_use });
                if who != u.id {
                    // Is the yes of the one who gives it enough, or do others have to say yes too?
                    v["enough"] = json!(requests::enough(&r, &people, who, u.id).is_none());
                }
                out.insert(l.clone(), v);
            }
            Ok(Json(json!(out)))
        })
        .await
}

// ---- for admins

#[derive(Deserialize)]
pub struct Edit {
    rules: HashMap<String, i64>,
    teams: Vec<i64>,
}
pub async fn edit(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(b): Json<Edit>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let (old, people, rules) = (by_id(c, id)?, People::load(c)?, Rules::load(c)?);
            for (level, r) in &b.rules {
                rules.get(Some(*r)).map_err(|_| AppError::bad("That rule doesn't exist anymore"))?;
                // One that the agent stopped offering may stay as it was.
                if level != "*" && !old.rules.contains_key(level) {
                    old.offers(level)?;
                }
            }
            if b.teams.iter().any(|t| !people.teams.contains_key(t)) {
                return Err(AppError::bad("That team doesn't exist anymore"));
            }
            c.execute("UPDATE resources SET rules=?, teams=? WHERE id=?", (serde_json::to_string(&b.rules)?, serde_json::to_string(&b.teams)?, id))?;
            let mut say = vec![];
            for (level, r) in &b.rules {
                say.push(format!("{} needs \"{}\"", if level == "*" { "every level" } else { level }, rules.get(Some(*r))?.name));
            }
            say.sort();
            if say.is_empty() {
                say.push(format!("every level needs \"{}\"", rules.get(None)?.name));
            }
            say.push(match b.teams.len() {
                0 if old.workspaces.is_empty() => "everyone can ask".into(),
                0 => "the people of its workspaces can ask".into(),
                n => format!("{n} teams can ask"),
            });
            let text = format!("Changed {}: {}", old.name, say.join(", "));
            audit::add(c, &u.who(), "resource.edit", On::Resource(id), &text)?;
            let mut out = requests::tidy(c, &a, &u.who())?;
            if old.rules != b.rules {
                out.extend(notify::admins(&people, u.id, format!("{} changed who decides about {}", u.name, old.name), text, format!("/resources/{id}")));
            }
            Ok(out)
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(Json(Value::Null))
}

#[derive(Deserialize)]
pub struct Force {
    /// Also when accounts are left that nobody will clean up anymore.
    #[serde(default)]
    pub force: bool,
}
pub async fn remove(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Query(f): Query<Force>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let left = app
        .db
        .write(move |c| {
            let it = by_id(c, id)?;
            if !it.gone {
                return Err(AppError::Conflict("The agent still guards this. Take it out of the settings of the agent first".into()));
            }
            let left = access::leftovers(c, "r.id=?", id)?;
            left.allow(f.force)?;
            audit::add(c, &u.who(), "resource.remove", On::Resource(id), format!("Removed {}, with its history of requests{}", it.name, left.text()))?;
            c.execute("DELETE FROM resources WHERE id=?", [id])?;
            Ok(left)
        })
        .await?;
    left.cut(&app);
    app.changed();
    Ok(Json(Value::Null))
}

/// For the ones that can't be removed as long as something uses them.
pub fn using(c: &Connection, f: impl Fn(&Item) -> bool) -> ApiResult<Option<String>> {
    Ok(all(c)?.into_iter().find(|i| f(i)).map(|i| i.name))
}

/// The rule of a level, for the one place that has no list of them at hand.
pub fn rule_of(c: &Connection, it: &Item, level: &str) -> ApiResult<Rule> {
    it.rule(&Rules::load(c)?, level)
}
