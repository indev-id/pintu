//! Asking for access, and saying yes or no.

use super::audit::{self, On, Who};
use super::auth::{Role, User, Via};
use super::db::{Js, Where};
use super::error::{ApiResult, AppError};
use super::grants::{self, lasts, plain_note, Scope, PAST};
use super::notify::{self, About, Message};
use super::resources::{self, BRAND};
use super::rules::{People, Progress, Rule, Step};
use super::{crypto, workspaces, App, AppState};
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
    /// Someone else who wants them to have it.
    by: Option<i64>,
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
            by: r.get("asked_by")?,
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
        let by = r.by.and_then(|b| people.all.get(&b)).map(|b| b.name.as_str());
        let asks = by.map(|b| format!("{b} asks for {name}:")).unwrap_or_else(|| format!("{name} asks for"));
        let who = by.map(|b| format!("{b} wants {name} ({email}) to have")).unwrap_or_else(|| format!("{name} ({email}) asks for"));
        let mut m = Message::to(id, format!("{asks} {} on {}", r.level, r.resource_name), format!("{who} {}.\nReason: {reason}\nRequest {}", r.what(), r.id), r.link()).about(about);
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

/// After people, teams, workspaces or resources changed: end the requests that make no sense anymore, and ask whoever can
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
            let (id, done) = submit(c, &a, &u, None, n, &mut out)?;
            Ok((id, done, out))
        })
        .await?;
    notify::send(app, out);
    app.changed();
    Ok((id, done))
}

/// May this person give access to someone? Admins may, and managers may in a workspace that has both of them and the thing.
pub fn may_give(u: &User, to: i64, it: &resources::Item, people: &People) -> ApiResult<()> {
    if !people.all.contains_key(&to) {
        return Err(AppError::bad("This person has left"));
    }
    if u.role == Role::Admin || workspaces::looks_after(u, people, to, it.id) { Ok(()) } else { Err(AppError::no("Only admins can give this, and managers of a workspace that both are in")) }
}
/// Why the yes of `by` alone isn't enough for `to`, or nothing when it is.
pub fn enough(rule: &Rule, people: &People, to: i64, by: i64) -> Option<&'static str> {
    let asked = Progress::new(&rule.steps, people, to, &[]);
    let step = asked.current()?;
    match asked.refuse(by) {
        Some(why) => Some(why),
        None => Progress::new(&rule.steps, people, to, &[(step, by)]).current().map(|_| "Others have to say yes too"),
    }
}

/// `whom` is someone else who should have it. Then the one who asks for them already says yes, as far as the rule wants theirs.
pub fn submit(c: &Connection, app: &App, u: &User, whom: Option<i64>, n: New, out: &mut Vec<Message>) -> ApiResult<(i64, bool)> {
    let people = People::load(c)?;
    let it = resources::find(c, &n.resource)?;
    let user = whom.unwrap_or(u.id);
    let person = people.all.get(&user).ok_or_else(|| AppError::bad("This person has left"))?;
    if !it.may_ask(user, &people) {
        return Err(AppError::bad(match whom {
            Some(_) => format!("Others have to say yes to this too, and {} may not ask for it yet. Add them to a workspace that has it first", person.name),
            None if it.known(c, user, &people)? => "This is not for you to ask for. An admin can give you more access to it".into(),
            None => "There is nothing with that name here".into(),
        }));
    }
    let level = n.level.trim().to_string();
    it.offers(&level)?;
    let reason: String = n.reason.trim().chars().filter(|c| !c.is_control() || *c == '\n').collect();
    if reason.chars().count() > 500 {
        return Err(AppError::bad("Say why you need it in up to 500 characters"));
    }
    let rule = resources::rule_of(c, &it, &level)?;
    if whom.is_none() || u.role != Role::Admin {
        rule.allows(n.minutes)?;
    }
    let now = now_ms();
    let twice: Option<i64> = c.query_row("SELECT id FROM requests WHERE user_id=? AND resource_id=? AND level=? AND status='pending' AND expires_at>?", (user, it.id, &level, now), |r| r.get(0)).optional()?;
    if let Some(id) = twice {
        return Err(AppError::Conflict(if whom.is_some() { format!("{} already waits for this, as request {id}", person.name) } else { format!("You already asked for this. It waits as request {id}") }));
    }
    if !Progress::new(&rule.steps, &people, user, &[]).feasible() {
        if person.brought_by.is_some() {
            return Err(AppError::bad(format!("Nobody can approve this yet. A manager invited {}, so an admin has to confirm {} first", if whom.is_some() { &person.name } else { "you" }, if whom.is_some() { "them" } else { "you" })));
        }
        return Err(AppError::bad(format!("Nobody can approve this: the rule \"{}\" needs people who aren't there, or only you. Ask an admin to change it", rule.name)));
    }
    c.execute(
        "INSERT INTO requests(user_id,asked_by,resource_id,level,minutes,reason,status,rule,via,created_at,expires_at) VALUES(?,?,?,?,?,?,'pending',?,?,?,?)",
        (user, whom.map(|_| u.id), it.id, &level, n.minutes, &reason, serde_json::to_string(&rule)?, u.via.as_str(), now, now + WAIT_MS),
    )?;
    let r = load(c, c.last_insert_rowid())?;
    let why = if reason.is_empty() { String::new() } else { format!(" Reason: {reason}") };
    audit::add(c, &u.who(), "request.new", On::Request(r.id), format!("Asked for {}{}. Request {}.{why}", r.what(), if whom.is_some() { format!(", for {}", person.name) } else { String::new() }, r.id))?;
    let theirs = whom.is_some() && Progress::new(&r.rule.steps, &people, user, &[]).refuse(u.id).is_none();
    let done = if theirs {
        audit::add(c, &u.who(), "request.approve", On::Request(r.id), format!("Approved request {}: {}", r.id, r.what()))?;
        say_yes(c, app, &r, u.id, u.via.as_str(), "", out)?
    } else {
        advance(c, app, &r, &people, out)?
    };
    if !done {
        let what = if whom.is_some() { format!("{} asks for {}, for {}", u.name, r.what(), person.name) } else { format!("{} asks for {}", u.name, r.what()) };
        if whom.is_some() {
            out.push(Message::to(user, format!("{} asked for access for you", u.name), format!("{}. Others still have to say yes.", r.what()), r.link()));
        }
        out.push(Message::shout_only(what, r.link()));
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
    let new = New { resource: b.resource, level: b.level, minutes: b.minutes.filter(|_| !b.permanent), reason: b.reason };
    let (id, _) = ask(&app, &u, new).await?;
    app.db.read(move |c| Ok(Json(view(c, &load(c, id)?, &u, &People::load(c)?, true)?))).await
}

pub async fn cancel(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.db
        .write(move |c| {
            let r = load(c, id)?;
            if r.user != u.id && r.by != Some(u.id) {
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
        "id": r.id, "user": person(r.user)?, "asked_by": r.by.map(person).transpose()?, "resource": { "id": r.resource, "name": r.resource_name, "kind": r.kind, "brand": r.brand }, "level": r.level, "minutes": r.minutes, "reason": r.reason,
        "status": r.status(), "rule": r.rule.name, "via": r.via, "steps": steps, "decisions": decisions, "waiting_for": if open { p.missing() } else { vec![] },
        "created_at": r.created_at, "expires_at": r.expires_at, "decided_at": r.decided_at, "mine": r.user == u.id, "can_cancel": open && (r.user == u.id || r.by == Some(u.id)), "can_approve": can, "otp": can && r.rule.otp_approve && u.needs_code(),
        "can_deny": open && may_deny(r, u, &p), "code": coded,
    }))
}

fn may_deny(r: &Req, u: &User, p: &Progress) -> bool {
    r.user != u.id && (p.can_deny(u.id) || u.role == Role::Admin)
}

/// Which requests this person may see: their own, the ones where the rule names them, and the ones in workspaces they run.
struct Eyes<'a> {
    user: i64,
    /// An assistant doesn't look after a workspace, whoever it works for.
    manager: bool,
    people: &'a People,
    /// Many requests have the same rule, so each text is only looked at once.
    known: HashMap<String, bool>,
}
impl Eyes<'_> {
    fn new<'a>(u: &User, people: &'a People) -> Eyes<'a> {
        Eyes { user: u.id, manager: u.via != Via::Mcp, people, known: HashMap::new() }
    }
    fn may_see(&mut self, whose: i64, by: Option<i64>, thing: i64, rule: &str) -> ApiResult<bool> {
        if whose == self.user || by == Some(self.user) || self.people.sees_all(self.user) || (self.manager && self.people.looks_after(self.user, whose, thing)) {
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
    let mut eyes = Eyes::new(u, people);
    let mut q = c.prepare_cached(&format!("SELECT q.id,q.user_id,q.asked_by,q.resource_id,q.rule FROM requests q JOIN resources r ON r.id=q.resource_id JOIN users u ON u.id=q.user_id {} ORDER BY q.id DESC", w.sql()))?;
    let mut rows = q.query(w.values())?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        if !eyes.may_see(r.get(1)?, r.get(2)?, r.get(3)?, r.get_ref(4)?.as_str().map_err(rusqlite::Error::from)?)? {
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

const IN_WORKSPACE: &str = "q.resource_id IN (SELECT resource_id FROM workspace_resources WHERE workspace_id=?)";

/// Everything that waits, and the last ones that are decided.
pub async fn list(State(app): State<AppState>, u: User, Query(s): Query<Scope>) -> ApiResult<Json<Value>> {
    app.db
        .read(move |c| {
            let (people, now) = (People::load(c)?, now_ms());
            let which = || Where::default().maybe("q.user_id=?", (s.scope == "mine").then_some(u.id)).maybe("q.user_id=?", s.user).maybe("q.resource_id=?", s.resource).maybe(IN_WORKSPACE, s.workspace);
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

#[derive(Default, Deserialize)]
pub struct Find {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub status: String,
    pub resource: Option<i64>,
    pub user: Option<i64>,
    pub workspace: Option<i64>,
    pub from: Option<i64>,
    pub before: Option<i64>,
    /// How many, up to 500. A page that shows more than one part asks for all of them again when something changed.
    pub limit: Option<usize>,
}
impl Find {
    fn run(&self, c: &Connection, u: &User, people: &People, max: usize) -> ApiResult<(Vec<Req>, bool)> {
        let mut w = Where::default().maybe("q.id<?", self.before).maybe("q.created_at>=?", self.from).maybe("q.resource_id=?", self.resource).maybe("q.user_id=?", self.user).maybe(IN_WORKSPACE, self.workspace);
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
            let runs = workspaces::looks_after(&u, &people, r.user, r.resource);
            if !u.sees_all() && r.user != u.id && r.by != Some(u.id) && !runs && !r.progress(&people, &[]).can_deny(u.id) {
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
            say_yes(c, &a, &r, u.id, u.via.as_str(), &plain_note(&b.note), &mut out)?;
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
                (id, p.current().unwrap_or(0) as i64, u.id, u.via.as_str(), &note, now_ms()),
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
