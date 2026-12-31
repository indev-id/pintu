//! An access is one short use of a grant, with an account of its own that disappears afterwards.

use super::audit::{self, On, Who};
use super::auth::{Role, User, Via};
use super::db::Where;
use super::error::{ApiResult, AppError};
use super::grants::{self, Scope, PAST};
use super::notify::{self, Message};
use super::resources::{self, BRAND};
use super::rules::People;
use super::{requests, workspaces, AppState};
use axum::extract::{Path, Query, State};
use axum::Json;
use pintu_core::proto::{valid_level, Credentials, Kind, Start, ToAgent, MAX_ACCESS_MINUTES};
use pintu_core::now_ms;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// The life of an access: starting, active, ending, ended. Or failed, when it was never made.
pub enum Turn<'a> {
    Active { account: &'a str },
    Failed(&'a str),
    Ending,
    /// The agent could not remove the account, and keeps trying.
    Stuck(&'a str),
    Ended,
}

/// The only place that changes the state of an access. Returns whether it did, because some ways don't exist: what is over
/// stays over, and nothing becomes active after its grant ended.
pub fn turn(c: &Connection, id: i64, to: Turn) -> ApiResult<bool> {
    let now = now_ms();
    let n = match to {
        Turn::Active { account } => {
            c.execute("UPDATE access SET status='active', account=? WHERE id=? AND status='starting' AND EXISTS(SELECT 1 FROM grants g WHERE g.id=grant_id AND g.status='active')", (account, id))?
        }
        Turn::Failed(why) => c.execute("UPDATE access SET status='failed', error=?, ended_at=? WHERE id=? AND status='starting'", (why, now, id))?,
        Turn::Ending => c.execute("UPDATE access SET status='ending' WHERE id=? AND status IN ('starting','active')", [id])?,
        // Also one that failed, when the agent finds out later that there is an account after all.
        Turn::Stuck(why) => c.execute("UPDATE access SET status='ending', error=?, ended_at=NULL WHERE id=? AND status<>'ended'", (why, id))?,
        Turn::Ended => c.execute("UPDATE access SET status='ended', error='', ended_at=? WHERE id=? AND status IN ('starting','active','ending')", (now, id))?,
    };
    Ok(n == 1)
}

/// How many of the last uses someone sees.
const RECENT: usize = 20;
pub async fn list(State(app): State<AppState>, u: User, Query(s): Query<Scope>) -> ApiResult<Json<Value>> {
    // The last use of each thing at each level, for the start page of someone.
    let recent = s.scope == "recent";
    let now_only = !recent && s.scope != "all";
    app.db
        .read(move |c| {
            let mine = !s.everyone(c, &u)? && !(s.scope == "now" && u.sees_all());
            let mut w = Where::default()
                .maybe("x.user_id=?", mine.then_some(u.id))
                .maybe("x.user_id=?", s.user)
                .maybe("x.resource_id=?", s.resource)
                .maybe("x.resource_id IN (SELECT resource_id FROM workspace_resources WHERE workspace_id=?)", s.workspace)
                .maybe(grants::IN_IT, s.workspace.filter(|_| !u.sees_all()));
            if now_only {
                w = w.fixed("x.status IN ('starting','active','ending')");
            }
            if recent {
                w = w.and("x.id IN (SELECT MAX(id) FROM access WHERE user_id=? AND status<>'failed' GROUP BY resource_id,level)", u.id);
            }
            let mut q = c.prepare_cached(&format!(
                "SELECT x.id,x.grant_id,x.level,x.account,x.status,x.error,x.started_at,x.expires_at,x.ended_at,u.id AS user_id,u.name AS user,u.email,r.id AS resource_id,r.name AS resource,r.kind,{BRAND} AS brand,
                   COUNT(n.id) AS connections,COUNT(n.id)-COUNT(n.closed_at) AS open,COALESCE(SUM(n.sent+n.received),0) AS bytes,
                   (SELECT COUNT(*) FROM recordings WHERE access_id=x.id) AS recordings, (SELECT MAX(id) FROM recordings WHERE access_id=x.id) AS recording
                 FROM (SELECT * FROM access x {} ORDER BY x.id DESC {}) x JOIN users u ON u.id=x.user_id JOIN resources r ON r.id=x.resource_id LEFT JOIN connections n ON n.access_id=x.id
                 GROUP BY x.id ORDER BY x.id DESC",
                w.sql(),
                if now_only { String::new() } else { format!("LIMIT {}", if recent { RECENT } else { PAST }) }
            ))?;
            let v: Vec<Value> = q
                .query_map(w.values(), |r| {
                    let user: i64 = r.get("user_id")?;
                    Ok(json!({
                        "id": r.get::<_, i64>("id")?, "grant_id": r.get::<_, i64>("grant_id")?, "level": r.get::<_, String>("level")?, "account": r.get::<_, String>("account")?,
                        "status": r.get::<_, String>("status")?, "error": r.get::<_, String>("error")?,
                        "started_at": r.get::<_, i64>("started_at")?, "expires_at": r.get::<_, i64>("expires_at")?, "ended_at": r.get::<_, Option<i64>>("ended_at")?,
                        "user": { "id": user, "name": r.get::<_, String>("user")?, "email": r.get::<_, String>("email")? }, "mine": user == u.id,
                        "resource": { "id": r.get::<_, i64>("resource_id")?, "name": r.get::<_, String>("resource")?, "kind": r.get::<_, String>("kind")?, "brand": r.get::<_, String>("brand")? },
                        "connections": r.get::<_, i64>("connections")?, "open": r.get::<_, i64>("open")?, "bytes": r.get::<_, i64>("bytes")?,
                        "recordings": r.get::<_, i64>("recordings")?, "recording": r.get::<_, Option<i64>>("recording")?,
                    }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}

// ---- starting

#[derive(Deserialize)]
pub struct Use {
    grant_id: i64,
    #[serde(default)]
    ssh_key: String,
}

/// What it takes to use a grant now.
struct Ready {
    item: resources::Item,
    level: String,
    otp: bool,
    until: i64,
}
fn usable(c: &Connection, u: &User, grant: i64) -> ApiResult<Ready> {
    let (resource, level, status, otp, end): (i64, String, String, bool, Option<i64>) =
        c.query_row("SELECT resource_id,level,status,otp,expires_at FROM grants WHERE id=? AND user_id=?", (grant, u.id), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
    let now = now_ms();
    if status != "active" || end.is_some_and(|e| e <= now) {
        return Err(AppError::no("This access is over. Ask for it again"));
    }
    let item = resources::by_id(c, resource)?;
    if item.gone {
        return Err(AppError::bad("The agent doesn't guard this anymore"));
    }
    if !item.info.levels.contains(&level) || !valid_level(&level) {
        return Err(AppError::bad(format!("{} doesn't offer {level} anymore", item.name)));
    }
    let running: i64 = c.query_row("SELECT COUNT(*) FROM access WHERE grant_id=? AND status IN ('starting','active')", [grant], |r| r.get(0))?;
    if running >= 5 {
        return Err(AppError::Conflict("You already use this five times at once. End one first".into()));
    }
    // Also when the grant has no end, one use of it does.
    let max = if item.info.max_minutes > 0 { item.info.max_minutes.min(MAX_ACCESS_MINUTES) } else { MAX_ACCESS_MINUTES };
    Ok(Ready { level, otp, until: (now + max * 60_000).min(end.unwrap_or(i64::MAX)), item })
}

pub async fn start(State(app): State<AppState>, u: User, Json(b): Json<Use>) -> ApiResult<Json<Value>> {
    let (grant, user) = (b.grant_id, u.clone());
    let r = app.db.read(move |c| usable(c, &user, grant)).await?;
    if r.item.info.kind == Kind::Ssh && b.ssh_key.is_empty() {
        return Err(AppError::bad(format!("For a server, use the command line: pintu ssh {}", r.item.name)));
    }
    if !app.links.lock().contains_key(&r.item.agent) {
        return Err(AppError::Conflict(format!("The agent that guards {} is not connected", r.item.name)));
    }
    if r.otp {
        app.confirm(&u, true).await?;
    }
    let who = u.clone();
    // Looked at again, because the grant could have ended while the code was typed.
    let (id, r) = app
        .db
        .write(move |c| {
            let r = usable(c, &who, grant)?;
            c.execute(
                "INSERT INTO access(grant_id,user_id,resource_id,level,status,started_at,expires_at,session) VALUES(?,?,?,?,'starting',?,?,?)",
                (grant, who.id, r.item.id, &r.level, now_ms(), r.until, if who.via == Via::Cli { &who.session } else { "" }),
            )?;
            Ok((c.last_insert_rowid(), r))
        })
        .await?;
    let answer = json!({ "id": id, "expires_at": r.until, "resource": { "name": r.item.name, "kind": r.item.info.kind }, "direct": r.item.info.direct });
    // From here on it finishes by itself, also when the person closes the page: an account must not be left half made.
    let made = tokio::spawn(make(app, u, id, r, b.ssh_key)).await.map_err(|e| AppError::Internal(e.to_string()))??;
    let mut answer = answer;
    answer["credentials"] = json!(made);
    Ok(Json(answer))
}

/// Have the agent make the account, and write down how that went.
async fn make(app: AppState, u: User, id: i64, r: Ready, ssh_key: String) -> ApiResult<Credentials> {
    let agent = r.item.agent;
    let (tx, rx) = oneshot::channel();
    app.starting.lock().insert(id, (agent, tx));
    app.stops.lock().insert(id, watch::channel(false).0);
    let s = Start { access: id, resource: r.item.key, level: r.level.clone(), handle: pintu_core::handle(&u.email), email: u.email.clone(), expires_at: r.until, ssh_key };
    let sent = app.links.lock().get(&agent).is_some_and(|l| l.tx.send(ToAgent::Start(s)).is_ok());
    let made: Result<Credentials, String> = if sent {
        match tokio::time::timeout(Duration::from_secs(25), rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("the agent lost its connection".into()),
            Err(_) => Err("the agent took too long".into()),
        }
    } else {
        Err("the agent is not connected".into())
    };
    app.starting.lock().remove(&id);
    let (result, who, what, until) = (made.clone(), u.who(), format!("{} on {}", r.level, r.item.name), r.until);
    let live = app
        .db
        .write(move |c| match result {
            Ok(cr) => {
                // It may have been ended while it was made.
                let live = turn(c, id, Turn::Active { account: &cr.username })?;
                if live {
                    let account = if cr.username.is_empty() { String::new() } else { format!(", as {}", cr.username) };
                    audit::add(c, &who, "access.start", On::Access(id), format!("Started {what} until {}{account}", utc(until)))?;
                }
                Ok(live)
            }
            Err(e) => {
                if turn(c, id, Turn::Failed(&e))? {
                    audit::add(c, &who, "access.failed", On::Access(id), format!("Could not start {what}: {e}"))?;
                }
                Ok(false)
            }
        })
        .await;
    // Also when the database didn't take it: then nobody will ever use this account.
    if !matches!(live, Ok(true)) {
        finish(&app, agent, id);
    }
    app.changed();
    match (live?, made) {
        (true, Ok(c)) => Ok(c),
        (_, Err(e)) => Err(AppError::Conflict(format!("Could not make the access: {e}"))),
        (false, Ok(_)) => Err(AppError::no("This access was ended")),
    }
}

fn utc(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default()
}

// ---- ending

/// Close what is open, and have the agent take the account away.
fn finish(app: &AppState, agent: i64, access: i64) {
    app.cut(access);
    if let Some(l) = app.links.lock().get(&agent) {
        let _ = l.tx.send(ToAgent::End { access });
    }
}

pub async fn end(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let agent = app
        .db
        .write(move |c| {
            let (user, name, resource, agent, thing): (i64, String, String, i64, i64) =
                c.query_row("SELECT x.user_id,u.name,r.name,r.agent_id,r.id FROM access x JOIN resources r ON r.id=x.resource_id JOIN users u ON u.id=x.user_id WHERE x.id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
            if user != u.id && u.role != Role::Admin && !workspaces::looks_after(&u, &People::load(c)?, user, thing) {
                return Err(AppError::NotFound);
            }
            if !turn(c, id, Turn::Ending)? {
                return Ok(None);
            }
            audit::add(c, &u.who(), "access.end", On::Access(id), if user == u.id { format!("Ended their access to {resource}") } else { format!("Ended the access of {name} to {resource}") })?;
            Ok(Some(agent))
        })
        .await?;
    if let Some(agent) = agent {
        finish(&app, agent, id);
        app.changed();
    }
    Ok(Json(json!({})))
}

/// What still runs or waits to be cleaned up on something that is about to be removed here.
pub struct Leftovers {
    all: Vec<(i64, i64)>,
    accounts: Vec<String>,
}
pub fn leftovers(c: &Connection, which: &str, id: i64) -> ApiResult<Leftovers> {
    let mut q = c.prepare(&format!("SELECT x.id,r.agent_id,r.kind,x.account,r.name,u.name FROM access x JOIN resources r ON r.id=x.resource_id JOIN users u ON u.id=x.user_id WHERE x.status IN ('starting','active','ending') AND {which}"))?;
    let rows: Vec<(i64, i64, String, String, String, String)> = q.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<Result<_, _>>()?;
    let mut out = Leftovers { all: vec![], accounts: vec![] };
    for (id, agent, kind, account, resource, user) in rows {
        out.all.push((id, agent));
        // Servers, logs and ports have no accounts that could stay behind.
        if serde_json::from_value::<Kind>(json!(kind)).is_ok_and(|k| k.has_accounts()) {
            out.accounts.push(if account.is_empty() { format!("one of {user} on {resource}") } else { format!("{account} on {resource}") });
        }
    }
    Ok(out)
}
impl Leftovers {
    pub fn allow(&self, force: bool) -> ApiResult<()> {
        if self.accounts.is_empty() || force {
            return Ok(());
        }
        Err(AppError::Need("leftovers", format!("These accounts were not removed yet: {}. End them while the agent is connected. If it never comes back, remove it anyway and delete the accounts by hand", self.accounts.join(", "))))
    }
    /// For the audit log, because after this nobody else remembers them.
    pub fn text(&self) -> String {
        if self.accounts.is_empty() { String::new() } else { format!(". These accounts may still be there: {}", self.accounts.join(", ")) }
    }
    pub fn cut(&self, app: &AppState) {
        for (id, agent) in &self.all {
            finish(app, *agent, *id);
        }
    }
}

const GRANT_OVER: &str = "g.status='active' AND g.expires_at<=?";
const REQUEST_OVER: &str = "status='pending' AND expires_at<=?";
/// Its time or its reason is over. Signing out on a computer also ends what was started there.
const ACCESS_OVER: &str = "x.status IN ('starting','active') AND (x.expires_at<=?1 OR g.status<>'active' OR u.removed=1 OR r.gone=1
    OR (x.session<>'' AND NOT EXISTS(SELECT 1 FROM sessions s WHERE s.token_hash=x.session AND s.expires_at>?1)))";
const ACCESS_AND_WHY: &str = "access x JOIN grants g ON g.id=x.grant_id JOIN users u ON u.id=x.user_id JOIN resources r ON r.id=x.resource_id";

/// End everything whose time or reason is over: expired grants, removed people, resources that are gone.
pub async fn sweep(app: &AppState) -> ApiResult<()> {
    // Nearly always there is nothing to do, and then nobody has to wait for it.
    let due: bool = app
        .db
        .read(|c| {
            let sql = format!("SELECT EXISTS(SELECT 1 FROM grants g WHERE {}) OR EXISTS(SELECT 1 FROM requests WHERE {}) OR EXISTS(SELECT 1 FROM {ACCESS_AND_WHY} WHERE {ACCESS_OVER})", GRANT_OVER.replace('?', "?1"), REQUEST_OVER.replace('?', "?1"));
            Ok(c.prepare_cached(&sql)?.query_row([now_ms()], |r| r.get(0))?)
        })
        .await?;
    if !due {
        return Ok(());
    }
    let (over, news) = app
        .db
        .write(|c| {
            let (now, mut news) = (now_ms(), vec![]);
            let mut q = c.prepare_cached(&format!("SELECT g.id,g.user_id,g.level,r.name,u.name FROM grants g JOIN resources r ON r.id=g.resource_id JOIN users u ON u.id=g.user_id WHERE {GRANT_OVER}"))?;
            let list: Vec<(i64, i64, String, String, String)> = q.query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
            for (id, user, level, resource, name) in list {
                grants::end(c, "expired", "id=?", &[&id])?;
                audit::add(c, &Who::pintu(), "grant.expire", On::Grant(id), format!("The time of {name} for {level} on {resource} is over"))?;
                news.push(Message::to(user, "Your access has ended", format!("Your time for {level} on {resource} is over."), "/"));
            }
            let mut q = c.prepare_cached(&format!("SELECT id FROM requests WHERE {REQUEST_OVER}"))?;
            let late: Vec<i64> = q.query_map([now], |r| r.get(0))?.collect::<Result<_, _>>()?;
            for id in late {
                requests::close(c, id, "expired")?;
                audit::add(c, &Who::pintu(), "request.expire", On::Request(id), format!("Nobody decided about request {id} in time"))?;
            }
            let mut q = c.prepare_cached(&format!("SELECT x.id,r.agent_id FROM {ACCESS_AND_WHY} WHERE {ACCESS_OVER}"))?;
            let over: Vec<(i64, i64)> = q.query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            for (id, _) in &over {
                turn(c, *id, Turn::Ending)?;
            }
            Ok((over, news))
        })
        .await?;
    for (id, agent) in over {
        finish(app, agent, id);
    }
    notify::send(app, news);
    app.changed();
    Ok(())
}

pub async fn keep_time(app: AppState) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    // After a pause, once is enough.
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Err(e) = sweep(&app).await {
            tracing::error!("{e}");
        }
    }
}
