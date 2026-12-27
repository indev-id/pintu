//! Asking for access, and saying yes or no.

use super::audit::{self, On, Who};
use super::auth::{Role, User};
use super::db::{Js, Where};
use super::error::{ApiResult, AppError};
use super::grants::{self, lasts, plain_note, Scope, PAST};
use super::notify::{self, About, Message};
use super::resources::{self, BRAND};
use super::rules::{People, Progress, Rule, Step};
use super::{crypto, App, AppState};
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use pintu_core::{fmt_minutes, now_ms, random_text};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

/// How long people have to decide.
const WAIT_MS: i64 = 86_400_000;
const CODE_TRIES: i64 = 5;

struct Req {
    id: i64,
    user: i64,
    resource: i64,
    level: String,
    minutes: Option<i64>,
    reason: String,
    status: String,
    /// As it was when they asked. Changing the rule later changes nothing for this request.
    rule: Rule,
    misses: i64,
    via: String,
    created_at: i64,
    expires_at: i64,
    decided_at: Option<i64>,
    resource_name: String,
    kind: String,
    brand: String,
}
fn load(c: &Connection, id: i64) -> ApiResult<Req> {
    let sql = format!("SELECT q.*,r.name AS resource,r.kind,{BRAND} AS brand FROM requests q JOIN resources r ON r.id=q.resource_id WHERE q.id=?");
    Ok(c.prepare_cached(&sql)?.query_row([id], |r| {
        Ok(Req {
            id: r.get("id")?,
            user: r.get("user_id")?,
            resource: r.get("resource_id")?,
            level: r.get("level")?,
            minutes: r.get("minutes")?,
            reason: r.get("reason")?,
            status: r.get("status")?,
            rule: r.get::<_, Js<_>>("rule")?.0,
            misses: r.get("code_misses")?,
            via: r.get("via")?,
            created_at: r.get("created_at")?,
            expires_at: r.get("expires_at")?,
            decided_at: r.get("decided_at")?,
            resource_name: r.get("resource")?,
            kind: r.get("kind")?,
            brand: r.get("brand")?,
        })
    })?)
}
/// One that can still be decided.
fn pending(c: &Connection, id: i64) -> ApiResult<Req> {
    let r = load(c, id)?;
    match r.status() {
        "pending" => Ok(r),
        "expired" => Err(AppError::Conflict("This request waited too long. Ask again".into())),
        s => Err(AppError::Conflict(format!("This request is already {s}"))),
    }
}

impl Req {
    /// The one in the database can be a moment behind.
    fn status(&self) -> &str {
        if self.status == "pending" && self.expires_at <= now_ms() { "expired" } else { &self.status }
    }
    /// Who said yes, and in which level.
    fn given(&self, c: &Connection) -> ApiResult<Vec<(usize, i64)>> {
        let mut q = c.prepare_cached("SELECT step,user_id FROM approvals WHERE request_id=? AND decision='yes' ORDER BY id")?;
        let v = q.query_map([self.id], |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }
    fn progress<'a>(&'a self, people: &'a People, given: &'a [(usize, i64)]) -> Progress<'a> {
        Progress::new(&self.rule.steps, people, self.user, given)
    }
    fn what(&self) -> String {
        format!("{} on {}, {}", self.level, self.resource_name, lasts(self.minutes))
    }
    fn link(&self) -> String {
        format!("/requests/{}", self.id)
    }
}

/// See where a request stands. Hands out the grant when everyone needed said yes, and calls the next people if not.
fn advance(c: &Connection, app: &App, r: &Req, people: &People, out: &mut Vec<Message>) -> ApiResult<bool> {
    let given = r.given(c)?;
    let p = r.progress(people, &given);
    let (name, email) = people.all.get(&r.user).map(|x| (x.name.as_str(), x.email.as_str())).unwrap_or_default();
    let Some(step) = p.current() else {
        c.execute("UPDATE requests SET step=? WHERE id=?", (r.rule.steps.len() as i64, r.id))?;
        close(c, r.id, "approved")?;
        grants::insert(c, &grants::New { user: r.user, resource: r.resource, level: &r.level, minutes: r.minutes, otp: r.rule.otp_use, note: &r.reason, request: Some(r.id), ..Default::default() })?;
        audit::add(c, &Who::pintu(), "grant.new", On::Request(r.id), format!("{name} now has {}. Request {}", r.what(), r.id))?;
        let about = About { who: (r.user, name.into(), email.into()), resource: r.resource_name.clone(), brand: r.brand.clone(), facts: grants::facts(&r.level, r.minutes) };
        out.push(Message::to(r.user, "You have access", format!("{}.", r.what()), "/").about(about).command(grants::command(&r.kind, &r.level, &r.resource_name)).shout(format!("{name} got access: {}", r.what())));
        return Ok(true);
    };
    c.execute("UPDATE requests SET step=? WHERE id=?", (step as i64, r.id))?;
    let codes = r.rule.codes && r.misses < CODE_TRIES && app.settings().can_send();
    for id in p.can_approve() {
        let code = if codes { random_text(8, b"0123456789") } else { String::new() };
        // Everyone is asked once. Without a code, the line only says that they were.
        let hash = if codes { app.vault.mac("code", &format!("{}:{id}:{code}", r.id)) } else { String::new() };
        if c.prepare_cached("INSERT OR IGNORE INTO codes(request_id,user_id,hash) VALUES(?,?,?)")?.execute((r.id, id, hash))? == 0 {
            continue;
        }
        let reason = if r.reason.is_empty() { "none given" } else { &r.reason };
        let mut facts = grants::facts(&r.level, r.minutes);
        facts.extend([("Reason", if r.reason.is_empty() { "None given".into() } else { r.reason.clone() }), ("Request", r.id.to_string())]);
        let about = About { who: (r.user, name.into(), email.into()), resource: r.resource_name.clone(), brand: r.brand.clone(), facts };
        let mut m = Message::to(id, format!("{name} asks for {} on {}", r.level, r.resource_name), format!("{name} ({email}) asks for {}.\nReason: {reason}\nRequest {}", r.what(), r.id), r.link()).about(about);
        if codes {
            let left = (r.expires_at - now_ms()) / 60_000;
            m = m.code(notify::Code {
                label: "Your code for this request".into(),
                digits: format!("{} {}", &code[..4], &code[4..]),
                valid: format!("Works once, within {}", fmt_minutes(if left > 120 { (left + 5) / 60 * 60 } else { left.max(1) })),
                yes: format!("Do you agree? Then give {name} this code, by phone or chat. Once they enter it, that counts as your yes. Be sure that it is really them who asks you."),
                no: "You don't agree, or don't know about this? Keep the code to yourself. Without it, nothing happens.".into(),
            });
        }
        out.push(m);
    }
    Ok(false)
}

/// After people, teams, projects or resources changed: end the requests that make no sense anymore, and ask whoever can
/// decide now. So nobody waits for someone who left, and nobody gets in through a request from before they lost the right.
pub fn tidy(c: &Connection, app: &App, by: &Who) -> ApiResult<Vec<Message>> {
    let (people, mut out) = (People::load(c)?, vec![]);
    let mut q = c.prepare_cached("SELECT id FROM requests WHERE status='pending' AND expires_at>?")?;
    let open: Vec<i64> = q.query_map([now_ms()], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for id in open {
        let r = load(c, id)?;
        let why = if !may_have(c, &r, &people)? {
            format!("{} is not theirs to ask for anymore", r.resource_name)
        } else if !r.progress(&people, &r.given(c)?).feasible() {
            "nobody is left who could approve it".into()
        } else {
            advance(c, app, &r, &people, &mut out)?;
            continue;
        };
        close(c, id, "cancelled")?;
        audit::add(c, by, "request.cancel", On::Request(id), format!("Request {id} ended, because {why}"))?;
        if people.all.contains_key(&r.user) {
            out.push(Message::to(r.user, "Your request has ended", format!("{}: {why}.", r.what()), r.link()));
        }
    }
    Ok(out)
}
fn may_have(c: &Connection, r: &Req, people: &People) -> ApiResult<bool> {
    Ok(people.all.contains_key(&r.user) && resources::by_id(c, r.resource)?.may_ask(r.user, people))
}

/// The only way that a request ends. Its codes are worth nothing after that.
pub fn close(c: &Connection, id: i64, status: &str) -> ApiResult<()> {
    c.execute("UPDATE requests SET status=?, decided_at=? WHERE id=? AND status='pending'", (status, now_ms(), id))?;
    c.execute("DELETE FROM codes WHERE request_id=?", [id])?;
    Ok(())
}

// ---- asking

pub struct New {
    pub resource: Value,
    pub level: String,
    /// None: without an end.
    pub minutes: Option<i64>,
    pub reason: String,
    pub via: &'static str,
}

/// Returns its number, and whether it was approved right away because nobody has to decide.
pub async fn ask(app: &AppState, u: &User, n: New) -> ApiResult<(i64, bool)> {
    if !app.by_ask.hit(&u.id.to_string()) {
        return Err(AppError::TooMany("That is a lot of requests. Wait an hour".into()));
    }
    let (a, u) = (app.clone(), u.clone());
    let (id, done, out) = app
        .db
        .write(move |c| {
            let mut out = vec![];
            let (id, done) = submit(c, &a, &u, n, &mut out)?;
            Ok((id, done, out))
        })
        .await?;
    notify::send(app, out);
    app.changed();
    Ok((id, done))
}

fn submit(c: &Connection, app: &App, u: &User, n: New, out: &mut Vec<Message>) -> ApiResult<(i64, bool)> {
    let people = People::load(c)?;
    let it = resources::find(c, &n.resource)?;
    if !it.may_ask(u.id, &people) {
        return Err(AppError::bad(if it.known(c, u.id, &people)? { "This is not for you to ask for. An admin can give you more access to it" } else { "There is nothing with that name here" }));
    }
    let level = n.level.trim().to_string();
    it.offers(&level)?;
    let reason: String = n.reason.trim().chars().filter(|c| !c.is_control() || *c == '\n').collect();
    if reason.chars().count() > 500 {
        return Err(AppError::bad("Say why you need it in up to 500 characters"));
    }
    let rule = resources::rule_of(c, &it, &level)?;
    match n.minutes {
        Some(m) if !(5..=rule.max_minutes).contains(&m) => return Err(AppError::bad(format!("Choose between 5 minutes and {}", fmt_minutes(rule.max_minutes)))),
        None if !rule.permanent => return Err(AppError::bad(format!("Access here always ends. Ask for up to {}", fmt_minutes(rule.max_minutes)))),
        _ => {}
    }
    let now = now_ms();
    let twice: Option<i64> = c.query_row("SELECT id FROM requests WHERE user_id=? AND resource_id=? AND level=? AND status='pending' AND expires_at>?", (u.id, it.id, &level, now), |r| r.get(0)).optional()?;
    if let Some(id) = twice {
        return Err(AppError::Conflict(format!("You already asked for this. It waits as request {id}")));
    }
    if !Progress::new(&rule.steps, &people, u.id, &[]).feasible() {
        return Err(AppError::bad(format!("Nobody can approve this for you: the rule \"{}\" needs people who aren't there, or only you. Ask an admin to change it", rule.name)));
    }
    c.execute(
        "INSERT INTO requests(user_id,resource_id,level,minutes,reason,status,rule,via,created_at,expires_at) VALUES(?,?,?,?,?,'pending',?,?,?,?)",
        (u.id, it.id, &level, n.minutes, &reason, serde_json::to_string(&rule)?, n.via, now, now + WAIT_MS),
    )?;
    let r = load(c, c.last_insert_rowid())?;
    let why = if reason.is_empty() { String::new() } else { format!(" Reason: {reason}") };
    audit::add(c, &u.who(), "request.new", On::Request(r.id), format!("Asked for {}. Request {}.{why}", r.what(), r.id))?;
    let done = advance(c, app, &r, &people, out)?;
    if !done {
        out.push(Message::shout_only(format!("{} asks for {}", u.name, r.what()), r.link()));
    }
    Ok((r.id, done))
}

#[derive(Deserialize)]
pub struct Create {
    resource: Value,
    level: String,
    minutes: Option<i64>,
    #[serde(default)]
    permanent: bool,
    #[serde(default)]
    reason: String,
}
pub async fn create(State(app): State<AppState>, u: User, Json(b): Json<Create>) -> ApiResult<Json<Value>> {
    if !b.permanent && b.minutes.is_none() {
        return Err(AppError::bad("Say for how long"));
    }
    let new = New { resource: b.resource, level: b.level, minutes: b.minutes.filter(|_| !b.permanent), reason: b.reason, via: u.via() };
    let (id, _) = ask(&app, &u, new).await?;
    app.db.read(move |c| Ok(Json(view(c, &load(c, id)?, &u, &People::load(c)?, true)?))).await
}

pub async fn cancel(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.db
        .write(move |c| {
            if load(c, id)?.user != u.id {
                return Err(AppError::NotFound);
            }
            pending(c, id)?;
            close(c, id, "cancelled")?;
            audit::add(c, &u.who(), "request.cancel", On::Request(id), format!("Took back request {id}"))
        })
        .await?;
    app.changed();
    Ok(Json(json!({})))
}

// ---- looking

/// With `faces`, everyone who can say yes is listed by name. That is a lot for a list of requests, so only one of them has it.
fn view(c: &Connection, r: &Req, u: &User, people: &People, faces: bool) -> ApiResult<Value> {
    let given = r.given(c)?;
    let p = r.progress(people, &given);
    let person = |id: i64| -> ApiResult<Value> {
        if let Some(x) = people.all.get(&id) {
            return Ok(json!({ "id": id, "name": x.name, "email": x.email }));
        }
        // People who left keep their name in the history.
        Ok(c.prepare_cached("SELECT name,email FROM users WHERE id=?")?.query_row([id], |x| Ok(json!({ "id": id, "name": x.get::<_, String>(0)?, "email": x.get::<_, String>(1)? })))?)
    };
    let open = r.status() == "pending";
    let current = p.current();
    let mut steps = people.flow(&r.rule.steps, Some(r.user), faces);
    for (i, s) in steps.iter_mut().enumerate() {
        (s["done"], s["current"]) = (json!(current.is_none_or(|n| i < n)), json!(open && current == Some(i)));
    }
    let mut q = c.prepare_cached("SELECT step,user_id,decision,via,note,at FROM approvals WHERE request_id=? ORDER BY id")?;
    let mut rows = q.query([r.id])?;
    let mut decisions = vec![];
    while let Some(x) = rows.next()? {
        decisions.push(json!({ "step": x.get::<_, i64>(0)?, "user": person(x.get(1)?)?, "decision": x.get::<_, String>(2)?, "via": x.get::<_, String>(3)?, "note": x.get::<_, String>(4)?, "at": x.get::<_, i64>(5)? }));
    }
    let can = open && p.refuse(u.id).is_none();
    let coded = open && r.user == u.id && r.misses < CODE_TRIES && c.prepare_cached("SELECT EXISTS(SELECT 1 FROM codes WHERE request_id=? AND hash<>'')")?.query_row([r.id], |x| x.get(0))?;
    Ok(json!({
        "id": r.id, "user": person(r.user)?, "resource": { "id": r.resource, "name": r.resource_name, "kind": r.kind, "brand": r.brand }, "level": r.level, "minutes": r.minutes, "reason": r.reason,
        "status": r.status(), "rule": r.rule.name, "via": r.via, "steps": steps, "decisions": decisions, "waiting_for": if open { p.missing() } else { vec![] },
        "created_at": r.created_at, "expires_at": r.expires_at, "decided_at": r.decided_at, "mine": r.user == u.id, "can_approve": can, "otp": can && r.rule.otp_approve && u.needs_code(),
        "can_deny": open && may_deny(r, u, &p), "code": coded,
    }))
}

fn may_deny(r: &Req, u: &User, p: &Progress) -> bool {
    r.user != u.id && (p.can_deny(u.id) || u.role == Role::Admin)
}

/// Which requests this person may see: their own, and the ones where the rule names them.
struct Eyes<'a> {
    user: i64,
    people: &'a People,
    /// Many requests have the same rule, so each text is only looked at once.
    known: HashMap<String, bool>,
}
impl Eyes<'_> {
    fn may_see(&mut self, asked_by: i64, rule: &str) -> ApiResult<bool> {
        if asked_by == self.user || self.people.sees_all(self.user) {
            return Ok(true);
        }
        if let Some(k) = self.known.get(rule) {
            return Ok(*k);
        }
        #[derive(Deserialize)]
        struct Steps {
            steps: Vec<Step>,
        }
        let s: Steps = serde_json::from_str(rule)?;
        // Who asked makes no difference here, because that is someone else.
        let named = Progress::new(&s.steps, self.people, 0, &[]).can_deny(self.user);
        self.known.insert(rule.into(), named);
        Ok(named)
    }
}

/// The newest ones that fit and that this person may see. Also says whether there are more.
fn seen(c: &Connection, u: &User, people: &People, w: &Where, max: usize) -> ApiResult<(Vec<Req>, bool)> {
    let mut eyes = Eyes { user: u.id, people, known: HashMap::new() };
    let mut q = c.prepare_cached(&format!("SELECT q.id,q.user_id,q.rule FROM requests q JOIN resources r ON r.id=q.resource_id JOIN users u ON u.id=q.user_id {} ORDER BY q.id DESC", w.sql()))?;
    let mut rows = q.query(w.values())?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        if !eyes.may_see(r.get(1)?, r.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?)? {
            continue;
        }
        if out.len() == max {
            return Ok((out, true));
        }
        out.push(load(c, r.get(0)?)?);
    }
    Ok((out, false))
}

/// How many requests wait for this person.
pub fn to_decide(c: &Connection, u: &User) -> ApiResult<usize> {
    let people = People::load(c)?;
    let (rows, _) = seen(c, u, &people, &Where::default().and("q.status='pending' AND q.expires_at>?", now_ms()), usize::MAX)?;
    let mut n = 0;
    for r in &rows {
        n += usize::from(r.progress(&people, &r.given(c)?).refuse(u.id).is_none());
    }
    Ok(n)
}

const IN_PROJECT: &str = "q.resource_id IN (SELECT resource_id FROM project_resources WHERE project_id=?)";

/// Everything that waits, and the last ones that are decided.
pub async fn list(State(app): State<AppState>, u: User, Query(s): Query<Scope>) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let (people, now) = (People::load(c)?, now_ms());
            let which = || Where::default().maybe("q.user_id=?", (s.scope == "mine").then_some(u.id)).maybe("q.user_id=?", s.user).maybe("q.resource_id=?", s.resource).maybe(IN_PROJECT, s.project);
            let (mut rows, _) = seen(c, &u, &people, &which().and("q.status='pending' AND q.expires_at>?", now), usize::MAX)?;
            if s.scope != "todo" {
                rows.extend(seen(c, &u, &people, &which().and("NOT (q.status='pending' AND q.expires_at>?)", now), PAST)?.0);
            }
            let mut out = vec![];
            for r in &rows {
                let v = view(c, r, &u, &people, false)?;
                if s.scope != "todo" || v["can_approve"] == true {
                    out.push(v);
                }
            }
            Ok(Json(json!(out)))
        })
        .await
}

#[derive(Deserialize)]
pub struct Find {
    #[serde(default)]
    q: String,
    #[serde(default)]
    status: String,
    resource: Option<i64>,
    user: Option<i64>,
    project: Option<i64>,
    from: Option<i64>,
    before: Option<i64>,
    /// How many, up to 500. A page that shows more than one part asks for all of them again when something changed.
    limit: Option<usize>,
}
impl Find {
    fn run(&self, c: &Connection, u: &User, people: &People, max: usize) -> ApiResult<(Vec<Req>, bool)> {
        let mut w = Where::default().maybe("q.id<?", self.before).maybe("q.created_at>=?", self.from).maybe("q.resource_id=?", self.resource).maybe("q.user_id=?", self.user).maybe(IN_PROJECT, self.project);
        let now = now_ms();
        w = match self.status.as_str() {
            "" => w,
            "pending" => w.and("q.status='pending' AND q.expires_at>?", now),
            "expired" => w.and("(q.status='expired' OR (q.status='pending' AND q.expires_at<=?))", now),
            s => w.and("q.status=?", s.to_string()),
        };
        if !self.q.trim().is_empty() {
            w = w.and("q.reason || char(10) || r.name || char(10) || q.level || char(10) || 'request ' || q.id || char(10) || u.name || char(10) || u.email LIKE ? ESCAPE '\\'", super::db::contains(&self.q));
        }
        seen(c, u, people, &w, max)
    }
}

pub async fn history(State(app): State<AppState>, u: User, Query(f): Query<Find>) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let people = People::load(c)?;
            let (rows, more) = f.run(c, &u, &people, f.limit.unwrap_or(50).clamp(1, 500))?;
            let list = rows.iter().map(|r| view(c, r, &u, &people, false)).collect::<Result<Vec<_>, _>>()?;
            Ok(Json(json!({ "list": list, "more": more })))
        })
        .await
}

/// One field of a file for a spreadsheet, which must not take what someone typed for a formula.
fn cell(s: &str) -> String {
    let safe = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() };
    if safe.contains(['"', ',', '\n', '\r']) { format!("\"{}\"", safe.replace('"', "\"\"")) } else { safe }
}

pub async fn history_csv(State(app): State<AppState>, u: User, Query(f): Query<Find>) -> ApiResult<Response> {
    let text = app
        .db
        .read(move |c| {
            let (rows, _) = f.run(c, &u, &People::load(c)?, 20_000)?;
            let time = |ms: Option<i64>| ms.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default();
            let mut who = c.prepare("SELECT name,email FROM users WHERE id=?")?;
            let mut said = c.prepare("SELECT u.name || ' said ' || a.decision FROM approvals a JOIN users u ON u.id=a.user_id WHERE a.request_id=? ORDER BY a.id")?;
            let mut out = String::from("request,asked_at,name,email,resource,kind,level,minutes,reason,status,decided_at,decisions,rule\n");
            for r in rows {
                let (name, email): (String, String) = who.query_row([r.user], |x| Ok((x.get(0)?, x.get(1)?)))?;
                let said: Vec<String> = said.query_map([r.id], |x| x.get(0))?.collect::<Result<_, _>>()?;
                let minutes = r.minutes.map(|m| m.to_string()).unwrap_or_else(|| "no end".into());
                let line = [&r.id.to_string(), &time(Some(r.created_at)), &name, &email, &r.resource_name, &r.brand, &r.level, &minutes, &r.reason, r.status(), &time(r.decided_at), &said.join("; "), &r.rule.name].map(cell);
                out += &line.join(",");
                out.push('\n');
            }
            Ok(out)
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"pintu-requests.csv\"")], text).into_response())
}

pub async fn one(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let (r, people) = (load(c, id)?, People::load(c)?);
            if !u.sees_all() && r.user != u.id && !r.progress(&people, &[]).can_deny(u.id) {
                return Err(AppError::NotFound);
            }
            Ok(Json(view(c, &r, &u, &people, true)?))
        })
        .await
}

// ---- deciding

fn say_yes(c: &Connection, app: &App, r: &Req, person: i64, via: &str, note: &str, out: &mut Vec<Message>) -> ApiResult<bool> {
    let people = People::load(c)?;
    if !may_have(c, r, &people)? {
        return Err(AppError::Conflict(if people.all.contains_key(&r.user) { "This is not theirs to ask for anymore" } else { "The one who asked has left" }.into()));
    }
    let given = r.given(c)?;
    let p = r.progress(&people, &given);
    if let Some(why) = p.refuse(person) {
        return Err(AppError::no(why));
    }
    let step = p.current().unwrap_or(0) as i64;
    c.execute("INSERT INTO approvals(request_id,step,user_id,decision,via,note,at) VALUES(?,?,?,'yes',?,?,?)", (r.id, step, person, via, note, now_ms()))?;
    c.execute("DELETE FROM codes WHERE request_id=? AND user_id=?", (r.id, person))?;
    advance(c, app, r, &people, out)
}

#[derive(Deserialize)]
pub struct Decide {
    #[serde(default)]
    note: String,
}
pub async fn approve(State(app): State<AppState>, u: User, Path(id): Path<i64>, Json(b): Json<Decide>) -> ApiResult<Json<Value>> {
    // Look first, so nobody spends a code on something they can't approve.
    let uid = u.id;
    let otp = app
        .db
        .read(move |c| {
            let (r, people) = (pending(c, id)?, People::load(c)?);
            match r.progress(&people, &r.given(c)?).refuse(uid) {
                Some(why) => Err(AppError::no(why)),
                None => Ok(r.rule.otp_approve),
            }
        })
        .await?;
    if otp {
        if !u.two_factor {
            return Err(AppError::Need("enroll", "Approving this needs an authenticator app. Set it up in your profile".into()));
        }
        app.confirm(&u, false).await?;
    }
    let (a, viewer) = (app.clone(), u.clone());
    let (v, out) = app
        .db
        .write(move |c| {
            let r = pending(c, id)?;
            let mut out = vec![];
            audit::add(c, &u.who(), "request.approve", On::Request(id), format!("Approved request {id}: {}", r.what()))?;
            say_yes(c, &a, &r, u.id, u.via(), &plain_note(&b.note), &mut out)?;
            Ok((view(c, &load(c, id)?, &viewer, &People::load(c)?, true)?, out))
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(Json(v))
}

pub async fn deny(State(app): State<AppState>, u: User, Path(id): Path<i64>, Json(b): Json<Decide>) -> ApiResult<Json<Value>> {
    let m = app
        .db
        .write(move |c| {
            let (r, people) = (pending(c, id)?, People::load(c)?);
            let given = r.given(c)?;
            let p = r.progress(&people, &given);
            if !may_deny(&r, &u, &p) {
                return Err(AppError::no("This request is not yours to decide"));
            }
            let note = plain_note(&b.note);
            c.execute(
                "INSERT INTO approvals(request_id,step,user_id,decision,via,note,at) VALUES(?,?,?,'no',?,?,?) ON CONFLICT(request_id,user_id) DO UPDATE SET step=excluded.step, decision='no', via=excluded.via, note=excluded.note, at=excluded.at",
                (id, p.current().unwrap_or(0) as i64, u.id, u.via(), &note, now_ms()),
            )?;
            close(c, id, "denied")?;
            audit::add(c, &u.who(), "request.deny", On::Request(id), format!("Denied request {id}: {}", r.what()))?;
            Ok(Message::to(r.user, format!("{} said no", u.name), format!("{}.{}", r.what(), if note.is_empty() { String::new() } else { format!("\n{note}") }), r.link()))
        })
        .await?;
    notify::send(&app, vec![m]);
    app.changed();
    Ok(Json(json!({})))
}

/// The one who asked enters a code that an approver told them. It counts as the yes of that approver.
pub async fn enter_code(app: &AppState, u: &User, id: i64, code: &str) -> ApiResult<bool> {
    if !app.by_code.hit(&format!("code:{}", u.id)) {
        return Err(AppError::TooMany("Too many codes. Wait an hour".into()));
    }
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    let (a, u) = (app.clone(), u.clone());
    let done = app
        .db
        .write(move |c| {
            if load(c, id)?.user != u.id {
                return Err(AppError::NotFound);
            }
            let r = pending(c, id)?;
            if r.misses >= CODE_TRIES {
                return Err(AppError::TooMany("Too many wrong codes. Take the request back and ask again, then everyone gets a new code".into()));
            }
            let mut q = c.prepare("SELECT user_id,hash FROM codes WHERE request_id=? AND hash<>''")?;
            let all: Vec<(i64, String)> = q.query_map([id], |x| Ok((x.get(0)?, x.get(1)?)))?.collect::<Result<_, _>>()?;
            let hit = all.into_iter().find(|(p, h)| crypto::same(h, &a.vault.mac("code", &format!("{id}:{p}:{code}"))));
            let Some((person, _)) = hit else {
                c.execute("UPDATE requests SET code_misses=code_misses+1 WHERE id=?", [id])?;
                audit::add(c, &u.who(), "request.code.failed", On::Request(id), format!("Entered a wrong code for request {id}"))?;
                if r.misses + 1 >= CODE_TRIES {
                    c.execute("UPDATE codes SET hash='' WHERE request_id=?", [id])?;
                }
                // Not an error here, because that would undo the count.
                return Ok(None);
            };
            let mut out = vec![];
            let name: String = c.query_row("SELECT name FROM users WHERE id=?", [person], |x| x.get(0))?;
            audit::add(c, &u.who(), "request.code", On::Request(id), format!("Entered the code of {name} for request {id}, which counts as their approval"))?;
            let done = say_yes(c, &a, &r, person, "code", "", &mut out)?;
            // So a code that was tricked out of someone doesn't go unnoticed.
            out.push(Message::to(person, "Your code was used", format!("{} used it to approve {} in your name. If you didn't give it to them, tell an admin right away.", u.name, r.what()), r.link()));
            Ok(Some((done, out)))
        })
        .await?;
    app.changed();
    match done {
        Some((done, out)) => {
            notify::send(app, out);
            Ok(done)
        }
        None => Err(AppError::bad("That code is not right")),
    }
}

#[derive(Deserialize)]
pub struct Code {
    code: String,
}
pub async fn code(State(app): State<AppState>, u: User, Path(id): Path<i64>, Json(b): Json<Code>) -> ApiResult<Json<Value>> {
    let approved = enter_code(&app, &u, id, &b.code).await?;
    Ok(Json(json!({ "approved": approved })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reason_is_never_a_formula() {
        assert_eq!(super::cell("=HYPERLINK(\"http://x\",1)"), "\"'=HYPERLINK(\"\"http://x\"\",1)\"");
        assert_eq!(super::cell("+1"), "'+1");
        assert_eq!(super::cell("two\nlines"), "\"two\nlines\"");
        assert_eq!(super::cell("plain"), "plain");
    }
}
