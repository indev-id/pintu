//! Counting what happened: for everything together, for one resource, or for one person.

use super::auth::{Overseer, User};
use super::db::Where;
use super::error::{ApiResult, AppError};
use super::resources::{self, BRAND};
use super::rules::People;
use super::AppState;
use axum::extract::{Query, State};
use axum::Json;
use pintu_core::now_ms;
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;

const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;

/// What to count, and the days to count in: `tz` is how many minutes the clock of the reader is behind UTC.
#[derive(Clone, Copy, Default)]
struct Window {
    first: i64,
    days: i64,
    tz: i64,
    resource: Option<i64>,
    user: Option<i64>,
}
impl Window {
    /// The last days up to today, where today counts as one.
    fn new(now: i64, days: Option<i64>, tz: Option<i64>) -> Window {
        let (days, tz) = (days.unwrap_or(30).clamp(1, 366), tz.unwrap_or(0).clamp(-14 * 60, 14 * 60));
        Window { first: (now - tz * MINUTE).div_euclid(DAY) - days + 1, days, tz, resource: None, user: None }
    }
    fn from(&self) -> i64 {
        self.first * DAY + self.tz * MINUTE
    }
    fn day(&self, at: i64) -> usize {
        ((at - self.tz * MINUTE).div_euclid(DAY) - self.first).clamp(0, self.days - 1) as usize
    }
}

fn median(mut v: Vec<i64>) -> Option<i64> {
    v.sort_unstable();
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2),
    }
}

impl Window {
    /// Only what this is about, in a table that has both columns.
    fn only(&self) -> Where {
        Where::default().maybe("resource_id=?", self.resource).maybe("user_id=?", self.user)
    }
}

/// How long approved requests waited. The ones that nobody had to approve would only hide the real waiting.
fn waits(c: &Connection, w: &Window, from: i64, to: i64) -> ApiResult<Option<i64>> {
    let f = w.only().and("created_at>=?", from).and("created_at<?", to).fixed("status='approved'").fixed("EXISTS(SELECT 1 FROM approvals a WHERE a.request_id=requests.id)");
    let mut q = c.prepare_cached(&format!("SELECT decided_at-created_at FROM requests {}", f.sql()))?;
    let v = q.query_map(f.values(), |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(median(v))
}

/// The numbers of one line, like a few counts.
fn numbers<const N: usize>(c: &Connection, what: &str, f: &Where) -> ApiResult<[i64; N]> {
    let one = |r: &rusqlite::Row| {
        let mut v = [0; N];
        for (i, x) in v.iter_mut().enumerate() {
            *x = r.get(i)?;
        }
        Ok(v)
    };
    Ok(c.prepare_cached(&format!("SELECT {what} {}", f.sql()))?.query_row(f.values(), one)?)
}

fn count(c: &Connection, w: &Window) -> ApiResult<Value> {
    let (now, from) = (now_ms(), w.from());
    let before = from - w.days * DAY;
    let n = w.days as usize;
    let (mut yes, mut no, mut open, mut uses) = (vec![0i64; n], vec![0i64; n], vec![0i64; n], vec![0i64; n]);
    // Taken back before anyone decided: that says nothing about how things go here.
    let asked = |from: i64, to: i64| w.only().and("created_at>=?", from).and("created_at<?", to).fixed("status<>'cancelled'");
    let f = asked(from, i64::MAX);
    let mut q = c.prepare_cached(&format!("SELECT created_at,status FROM requests {}", f.sql()))?;
    let mut rows = q.query(f.values())?;
    while let Some(r) = rows.next()? {
        let into = match r.get_ref(1)?.as_str().map_err(rusqlite::Error::from)? {
            "approved" => &mut yes,
            "denied" => &mut no,
            _ => &mut open,
        };
        into[w.day(r.get(0)?)] += 1;
    }
    // Monday first, 24 hours each.
    let mut hours = vec![0i64; 7 * 24];
    let mut failed = 0;
    let f = w.only().and("started_at>=?", from);
    let mut q = c.prepare_cached(&format!("SELECT started_at,status='failed' FROM access {}", f.sql()))?;
    let mut rows = q.query(f.values())?;
    while let Some(r) = rows.next()? {
        let at: i64 = r.get(0)?;
        if r.get(1)? {
            failed += 1;
            continue;
        }
        uses[w.day(at)] += 1;
        let local = at - w.tz * MINUTE;
        // The first day that computers count from was a Thursday.
        let weekday = (local.div_euclid(DAY) + 3).rem_euclid(7);
        hours[(weekday * 24 + local.rem_euclid(DAY) / (60 * MINUTE)) as usize] += 1;
    }
    let [bytes] = numbers(c, "COALESCE(SUM(n.sent+n.received),0) FROM access x JOIN connections n ON n.access_id=x.id", &w.only().and("x.started_at>=?", from))?;
    let [in_use, people] = numbers(c, "COUNT(*),COUNT(DISTINCT user_id) FROM access", &w.only().fixed("status IN ('starting','active','ending')"))?;
    let [grants, endless] = numbers(c, "COUNT(*),COUNT(*)-COUNT(expires_at) FROM grants", &w.only().fixed("status='active'").and("(expires_at IS NULL OR expires_at>?)", now))?;
    let [pending] = numbers(c, "COUNT(*) FROM requests", &w.only().fixed("status='pending'").and("expires_at>?", now))?;
    let [asked_before] = numbers(c, "COUNT(*) FROM requests", &asked(before, from))?;
    let [used_before] = numbers(c, "COUNT(*) FROM access", &w.only().and("started_at>=?", before).and("started_at<?", from).fixed("status<>'failed'"))?;
    Ok(json!({
        "first": w.first, "days": w.days,
        "requests": { "approved": yes, "denied": no, "open": open }, "uses": uses, "hours": hours, "failed": failed, "bytes": bytes,
        "wait": waits(c, w, from, i64::MAX)?,
        "before": { "requests": asked_before, "uses": used_before, "wait": waits(c, w, before, from)? },
        "now": { "in_use": in_use, "people": people, "grants": grants, "endless": endless, "pending": pending },
    }))
}

/// The most used first. `key` is the column to count by, and `from` the table that it leads to.
fn top(c: &Connection, w: &Window, key: &str, columns: &str, from: &str, row: impl Fn(&rusqlite::Row) -> rusqlite::Result<Value>) -> ApiResult<Vec<Value>> {
    let (used, asked) = (w.only().and("started_at>=?", w.from()).fixed("status<>'failed'"), w.only().and("created_at>=?", w.from()).fixed("status<>'cancelled'"));
    // Counted in one go each, and not once for every line of the table.
    let mut q = c.prepare_cached(&format!(
        "WITH n AS (SELECT {key} AS id,1 AS used,0 AS asked FROM access {} UNION ALL SELECT {key},0,1 FROM requests {}), s AS (SELECT id,SUM(used) AS uses,SUM(asked) AS requests FROM n GROUP BY id)
         SELECT {columns},s.uses,s.requests FROM s JOIN {from} ON r.id=s.id ORDER BY s.uses DESC, s.requests DESC, r.name LIMIT 8",
        used.sql(),
        asked.sql()
    ))?;
    let values: Vec<_> = used.list().chain(asked.list()).collect();
    let v = q
        .query_map(rusqlite::params_from_iter(values), |r| {
            let mut v = row(r)?;
            (v["uses"], v["requests"]) = (json!(r.get::<_, i64>("uses")?), json!(r.get::<_, i64>("requests")?));
            Ok(v)
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}
fn top_resources(c: &Connection, w: &Window) -> ApiResult<Vec<Value>> {
    top(c, w, "resource_id", &format!("r.id,r.name,r.kind,{BRAND} AS brand"), "resources r", |r| {
        Ok(json!({ "id": r.get::<_, i64>("id")?, "name": r.get::<_, String>("name")?, "kind": r.get::<_, String>("kind")?, "brand": r.get::<_, String>("brand")? }))
    })
}
fn top_people(c: &Connection, w: &Window) -> ApiResult<Vec<Value>> {
    top(c, w, "user_id", "r.id,r.name,r.email", "users r", |r| Ok(json!({ "id": r.get::<_, i64>("id")?, "name": r.get::<_, String>("name")?, "email": r.get::<_, String>("email")? })))
}

/// Someone who decides, and how long each decision took them.
struct Decider {
    id: i64,
    name: String,
    email: String,
    yes: i64,
    no: i64,
    took: Vec<i64>,
}

/// Who decides, and how long that takes them from the moment it is their turn.
fn deciders(c: &Connection, w: &Window) -> ApiResult<Vec<Value>> {
    let mut q = c.prepare_cached(
        "SELECT u.id,u.name,u.email,a.decision,a.at-MAX(q.created_at,COALESCE((SELECT MAX(b.at) FROM approvals b WHERE b.request_id=a.request_id AND b.step<a.step),0))
         FROM approvals a JOIN requests q ON q.id=a.request_id JOIN users u ON u.id=a.user_id WHERE a.at>=? ORDER BY u.name, u.id",
    )?;
    let mut rows = q.query([w.from()])?;
    let mut all: Vec<Decider> = vec![];
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        // They come sorted, so a new person is always at the end.
        if all.last().is_none_or(|d| d.id != id) {
            all.push(Decider { id, name: r.get(1)?, email: r.get(2)?, yes: 0, no: 0, took: vec![] });
        }
        if let Some(d) = all.last_mut() {
            if r.get::<_, String>(3)? == "yes" { d.yes += 1 } else { d.no += 1 }
            d.took.push(r.get(4)?);
        }
    }
    all.sort_by_key(|d| std::cmp::Reverse(d.yes + d.no));
    Ok(all.into_iter().take(8).map(|d| json!({ "id": d.id, "name": d.name, "email": d.email, "yes": d.yes, "no": d.no, "took": median(d.took) })).collect())
}

/// How many of one kind are listed under "Needs a look".
const SAME_KIND: usize = 10;

/// Things that someone should look at.
fn attention(c: &Connection, online: &HashSet<i64>) -> ApiResult<Vec<Value>> {
    let (now, mut out) = (now_ms(), vec![]);
    let mut q = c.prepare_cached("SELECT x.id,x.account,r.name,x.error FROM access x JOIN resources r ON r.id=x.resource_id WHERE x.status='ending' AND x.error<>'' ORDER BY x.id")?;
    for r in q.query_map([], |r| Ok(json!({ "what": "stuck", "account": r.get::<_, String>(1)?, "resource": r.get::<_, String>(2)?, "error": r.get::<_, String>(3)? })))? {
        out.push(r?);
    }
    let mut q = c.prepare_cached("SELECT id,name,last_seen_at,(SELECT COUNT(*) FROM resources r WHERE r.agent_id=a.id AND r.gone=0) FROM agents a ORDER BY name")?;
    for r in q.query_map([], |r| Ok((r.get::<_, i64>(0)?, json!({ "what": "agent", "name": r.get::<_, String>(1)?, "since": r.get::<_, Option<i64>>(2)?, "resources": r.get::<_, i64>(3)? }))))? {
        let (id, v) = r?;
        if !online.contains(&id) {
            out.push(v);
        }
    }
    let mut q = c.prepare_cached("SELECT q.id,u.name,q.level,r.name,q.created_at FROM requests q JOIN users u ON u.id=q.user_id JOIN resources r ON r.id=q.resource_id WHERE q.status='pending' AND q.expires_at>? AND q.created_at<? ORDER BY q.id")?;
    for r in q.query_map((now, now - 4 * 60 * MINUTE), |r| {
        Ok(json!({ "what": "waiting", "id": r.get::<_, i64>(0)?, "user": r.get::<_, String>(1)?, "level": r.get::<_, String>(2)?, "resource": r.get::<_, String>(3)?, "since": r.get::<_, i64>(4)? }))
    })? {
        out.push(r?);
    }
    let mut q = c.prepare_cached(
        "SELECT u.id,u.name,g.level,r.name,COALESCE((SELECT MAX(started_at) FROM access x WHERE x.grant_id=g.id),0) AS used,g.created_at FROM grants g JOIN users u ON u.id=g.user_id JOIN resources r ON r.id=g.resource_id
         WHERE g.status='active' AND g.expires_at IS NULL AND g.created_at<?1 AND used<?1 ORDER BY MAX(used,g.created_at)",
    )?;
    for r in q.query_map([now - 30 * DAY], |r| {
        let used: i64 = r.get(4)?;
        Ok(json!({ "what": "unused", "user_id": r.get::<_, i64>(0)?, "user": r.get::<_, String>(1)?, "level": r.get::<_, String>(2)?, "resource": r.get::<_, String>(3)?, "used": (used > 0).then_some(used), "since": r.get::<_, i64>(5)? }))
    })? {
        out.push(r?);
    }
    let mut q = c.prepare_cached("SELECT id,name FROM users WHERE removed=0 AND totp='' ORDER BY name")?;
    for r in q.query_map([], |r| Ok(json!({ "what": "no_app", "user_id": r.get::<_, i64>(0)?, "user": r.get::<_, String>(1)? })))? {
        out.push(r?);
    }
    Ok(shorten(&out))
}

/// Hundreds of the same kind would hide the rest.
fn shorten(all: &[Value]) -> Vec<Value> {
    let mut short = vec![];
    for same in all.chunk_by(|a, b| a["what"] == b["what"]) {
        short.extend_from_slice(&same[..same.len().min(SAME_KIND)]);
        if same.len() > SAME_KIND {
            short.push(json!({ "what": "more", "kind": same[0]["what"], "count": same.len() - SAME_KIND }));
        }
    }
    short
}

#[derive(Deserialize)]
pub struct Look {
    days: Option<i64>,
    tz: Option<i64>,
    resource: Option<i64>,
    user: Option<i64>,
}

pub async fn all(State(app): State<AppState>, _: Overseer, Query(l): Query<Look>) -> ApiResult<Json<Value>> {
    let online = app.online();
    app.db
        .read(move |c| {
            let w = Window::new(now_ms(), l.days, l.tz);
            let mut v = count(c, &w)?;
            v["resources"] = json!(top_resources(c, &w)?);
            v["people"] = json!(top_people(c, &w)?);
            v["deciders"] = json!(deciders(c, &w)?);
            v["attention"] = json!(attention(c, &online)?);
            Ok(Json(v))
        })
        .await
}

/// One resource or one person. Members only ever see what they did themselves.
pub async fn activity(State(app): State<AppState>, u: User, Query(l): Query<Look>) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let mut w = Window::new(now_ms(), l.days, l.tz);
            (w.resource, w.user) = (l.resource, if u.sees_all() { l.user } else { Some(u.id) });
            if l.user.is_some_and(|id| id != u.id && !u.sees_all()) {
                return Err(AppError::NotFound);
            }
            let mut about = json!({});
            if let Some(id) = l.resource {
                if !resources::by_id(c, id)?.known(c, u.id, &People::load(c)?)? {
                    return Err(AppError::NotFound);
                }
            }
            if let Some(id) = l.user {
                about = c
                    .query_row("SELECT id,name,email,role,totp<>'',created_at,last_login_at,removed,(SELECT name FROM users b WHERE b.id=u.brought_by) FROM users u WHERE id=?", [id], |r| {
                        Ok(json!({
                            "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "email": r.get::<_, String>(2)?, "role": r.get::<_, String>(3)?, "two_factor": r.get::<_, bool>(4)?,
                            "created_at": r.get::<_, i64>(5)?, "last_login_at": r.get::<_, Option<i64>>(6)?, "removed": r.get::<_, bool>(7)?, "brought_by": r.get::<_, Option<String>>(8)?,
                        }))
                    })
                    .optional()?
                    .ok_or(AppError::NotFound)?;
            }
            let mut v = count(c, &w)?;
            v["user"] = about;
            if l.resource.is_none() {
                v["resources"] = json!(top_resources(c, &w)?);
            } else if u.sees_all() {
                v["people"] = json!(top_people(c, &w)?);
            }
            Ok(Json(v))
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_follow_the_clock_of_the_reader() {
        // Friday 25 December 2026, 18:30 UTC is already Saturday in Jakarta, which is 420 minutes ahead.
        let now = 1_798_223_400_000;
        let (utc, jakarta) = (Window::new(now, Some(7), None), Window::new(now, Some(7), Some(-420)));
        assert_eq!(jakarta.first, utc.first + 1);
        assert_eq!(utc.day(now), 6);
        assert_eq!(jakarta.day(now), 6);
        assert_eq!(jakarta.day(jakarta.from()), 0);
        assert_eq!(jakarta.day(jakarta.from() + DAY - 1), 0);
        assert_eq!(jakarta.from() + 420 * MINUTE, jakarta.first * DAY);
    }

    #[test]
    fn nonsense_from_outside_stays_harmless() {
        let w = Window::new(now_ms(), Some(i64::MAX), Some(i64::MIN));
        assert_eq!((w.days, w.tz), (366, -840));
        assert_eq!(Window::new(now_ms(), Some(-5), None).days, 1);
    }

    #[test]
    fn many_of_one_kind_dont_hide_the_rest() {
        let of = |what: &str, n: usize| vec![json!({ "what": what }); n];
        let short = shorten(&[of("agent", 2), of("unused", SAME_KIND + 7), of("no_app", 1)].concat());
        assert_eq!(short.len(), 2 + SAME_KIND + 1 + 1);
        assert_eq!(short[2 + SAME_KIND], json!({ "what": "more", "kind": "unused", "count": 7 }));
        assert_eq!(short.last().unwrap()["what"], "no_app");
        assert_eq!(shorten(&of("agent", SAME_KIND)).len(), SAME_KIND);
    }

    #[test]
    fn the_middle() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![9, 1, 5]), Some(5));
        assert_eq!(median(vec![4, 1, 9, 2]), Some(3));
    }
}
