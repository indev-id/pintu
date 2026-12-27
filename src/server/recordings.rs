//! What people did on servers, as the agents wrote it down. It comes in when someone is done, is kept encrypted for as long
//! as the settings say, and every look at it is in the audit log.

use super::audit::{self, On, Who};
use super::auth::User;
use super::db::{contains, Where};
use super::error::{ApiResult, AppError};
use super::resources::BRAND;
use super::AppState;
use axum::extract::ws::{Message as Frame, WebSocket};
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use pintu_core::proto::{valid_recording_key, Recorded, ToAgent, MAX_RECORDING};
use pintu_core::{now_ms, random_token, sha256_hex};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Read;
use std::time::Duration;
use tokio::sync::{oneshot, Semaphore};

const DAY: i64 = 86_400_000;
/// Text shrinks a lot, so nothing honest comes near this.
const MAX_PACKED: usize = 24 * 1024 * 1024;
/// How many come in at once, over all agents.
static ROOM: Semaphore = Semaphore::const_new(3);
/// What is on its way. An agent says it again until the server has it.
static COMING: parking_lot::Mutex<Option<HashSet<String>>> = parking_lot::Mutex::new(None);

struct Coming(String);
impl Coming {
    fn new(key: &str) -> Option<Coming> {
        COMING.lock().get_or_insert_default().insert(key.into()).then(|| Coming(key.into()))
    }
}
impl Drop for Coming {
    fn drop(&mut self) {
        COMING.lock().get_or_insert_default().remove(&self.0);
    }
}

/// An agent has a recording. Take it, unless it is here already.
pub async fn offered(app: &AppState, agent: i64, name: &str, r: Recorded) -> ApiResult<()> {
    if !valid_recording_key(&r.key) || !r.key.starts_with(&format!("{}-", r.access)) || !["terminal", "command", "files"].contains(&r.kind.as_str()) {
        return Err(AppError::bad("a recording that makes no sense"));
    }
    let (access, key) = (r.access, r.key.clone());
    let (its, here): (bool, bool) = app
        .db
        .read(move |c| {
            // An agent only speaks for what it guards.
            let its = c.query_row("SELECT EXISTS(SELECT 1 FROM access x JOIN resources r ON r.id=x.resource_id WHERE x.id=? AND r.agent_id=? AND r.kind='ssh')", (access, agent), |r| r.get(0))?;
            Ok((its, c.query_row("SELECT EXISTS(SELECT 1 FROM recordings WHERE key=?)", [key], |r| r.get(0))?))
        })
        .await?;
    if !its {
        return Err(AppError::bad(format!("the recording {} belongs to an access that isn't known here, so it stays with the agent", r.key)));
    }
    if here {
        tell(app, agent, ToAgent::Kept { key: r.key });
        return Ok(());
    }
    let Some(coming) = Coming::new(&r.key) else { return Ok(()) };
    let (app, name) = (app.clone(), name.to_string());
    tokio::spawn(async move {
        let key = r.key.clone();
        match take(&app, agent, &name, r).await {
            Ok(()) => {
                tell(&app, agent, ToAgent::Kept { key });
                app.changed();
            }
            Err(e) => tracing::warn!("the recording {key} of agent {name} did not arrive: {e}"),
        }
        drop(coming);
    });
    Ok(())
}

fn tell(app: &AppState, agent: i64, m: ToAgent) -> bool {
    app.links.lock().get(&agent).is_some_and(|l| l.tx.send(m).is_ok())
}

async fn take(app: &AppState, agent: i64, name: &str, r: Recorded) -> ApiResult<()> {
    let _room = ROOM.acquire().await.map_err(|e| AppError::Internal(e.to_string()))?;
    let (token, (tx, rx)) = (random_token(), oneshot::channel());
    app.streams.lock().insert(token.clone(), (agent, tx));
    let came = async {
        if !tell(app, agent, ToAgent::Send { key: r.key.clone(), token: token.clone() }) {
            return Err(AppError::bad("the agent is gone"));
        }
        let ws = tokio::time::timeout(Duration::from_secs(20), rx).await.map_err(|_| AppError::bad("the agent did not send it"))?;
        let ws = ws.map_err(|_| AppError::bad("the agent is gone"))?.map_err(AppError::bad)?;
        tokio::time::timeout(Duration::from_secs(300), receive(ws)).await.map_err(|_| AppError::bad("it took too long"))?
    }
    .await;
    app.streams.lock().remove(&token);
    let (packed, name) = (came?, name.to_string());
    let vault = app.vault.clone();
    // Reading and encrypting it can take a moment, so not while everyone else waits for the database.
    let (size, hash, sealed, command) = tokio::task::spawn_blocking(move || {
        let text = unpack(&packed)?;
        let place = format!("recording:{}", r.key);
        Ok::<_, AppError>((text.len() as i64, sha256_hex(&text), vault.seal_bytes(&place, &packed), (vault.seal(&place, &r.command), r)))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;
    let (command, r) = command;
    app.db
        .write(move |c| {
            c.execute(
                "INSERT INTO recordings(key,access_id,kind,command,started_at,ended_at,exit,size,hash,data) VALUES(?,?,?,?,?,?,?,?,?,?)",
                (&r.key, r.access, &r.kind, command, r.started_at, r.ended_at.max(r.started_at), r.exit, size, &hash, sealed),
            )?;
            let (user, resource): (String, String) = c.query_row("SELECT u.name,r.name FROM access x JOIN users u ON u.id=x.user_id JOIN resources r ON r.id=x.resource_id WHERE x.id=?", [r.access], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let long = (r.ended_at - r.started_at).max(0) / 1000;
            // With its fingerprint, so a recording that is changed later doesn't fit the log anymore.
            audit::add(c, &Who::agent(&name), "recording.new", On::Access(r.access), format!("Recorded what {user} did on {resource}, {}:{:02} long. Fingerprint {hash}", long / 60, long % 60))
        })
        .await
}

async fn receive(mut ws: WebSocket) -> ApiResult<Vec<u8>> {
    let mut all = vec![];
    loop {
        match ws.recv().await {
            Some(Ok(Frame::Binary(b))) => {
                if all.len() + b.len() > MAX_PACKED {
                    return Err(AppError::bad("it is too large"));
                }
                all.extend_from_slice(&b);
            }
            Some(Ok(Frame::Close(_))) => return Ok(all),
            Some(Ok(_)) => {}
            _ => return Err(AppError::bad("the connection broke off")),
        }
    }
}

fn unpack(packed: &[u8]) -> ApiResult<String> {
    let mut z = flate2::bufread::GzDecoder::new(packed);
    let mut text = String::new();
    let strange = |_| AppError::bad("it can't be read");
    let n = z.by_ref().take(MAX_RECORDING as u64 + 1).read_to_string(&mut text).map_err(strange)?;
    if n > MAX_RECORDING || !z.into_inner().is_empty() || !text.starts_with("{\"version\":2,") {
        return Err(AppError::bad("it is not a recording"));
    }
    Ok(text)
}

// ---- looking at them

#[derive(Deserialize)]
pub struct Look {
    before: Option<i64>,
    #[serde(default)]
    q: String,
    user: Option<i64>,
    resource: Option<i64>,
    access: Option<i64>,
    #[serde(default)]
    kind: String,
    from: Option<i64>,
    /// How many, up to 500.
    limit: Option<i64>,
}

const ONE: &str = "n.id,n.key,n.access_id,n.kind,n.command,n.started_at,n.ended_at,n.exit,n.size,n.hash,x.level,x.user_id,u.name AS user,u.email,r.id AS resource_id,r.name AS resource,r.kind AS resource_kind";
const FROM: &str = "recordings n JOIN access x ON x.id=n.access_id JOIN users u ON u.id=x.user_id JOIN resources r ON r.id=x.resource_id";

fn one(app: &AppState, r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let (key, command): (String, String) = (r.get("key")?, r.get("command")?);
    Ok(json!({
        "id": r.get::<_, i64>("id")?, "access": r.get::<_, i64>("access_id")?, "kind": r.get::<_, String>("kind")?, "command": app.vault.unseal(&format!("recording:{key}"), &command).unwrap_or_default(),
        "started_at": r.get::<_, i64>("started_at")?, "ended_at": r.get::<_, i64>("ended_at")?, "exit": r.get::<_, Option<i64>>("exit")?, "size": r.get::<_, i64>("size")?, "hash": r.get::<_, String>("hash")?,
        "level": r.get::<_, String>("level")?, "user": { "id": r.get::<_, i64>("user_id")?, "name": r.get::<_, String>("user")?, "email": r.get::<_, String>("email")? },
        "resource": { "id": r.get::<_, i64>("resource_id")?, "name": r.get::<_, String>("resource")?, "kind": r.get::<_, String>("resource_kind")?, "brand": r.get::<_, String>("brand")? },
    }))
}

pub async fn list(State(app): State<AppState>, u: User, Query(l): Query<Look>) -> ApiResult<Json<Value>> {
    let a = app.clone();
    app.db
        .read(move |c| {
            let w = Where::default()
                .maybe("x.user_id=?", (!u.sees_all()).then_some(u.id))
                // One that was handed over late still belongs to the time when it was made.
                .maybe("(n.started_at,n.id)<(SELECT started_at,id FROM recordings WHERE id=?)", l.before)
                .maybe("n.started_at>=?", l.from)
                .maybe("n.access_id=?", l.access)
                .maybe("x.user_id=?", l.user)
                .maybe("x.resource_id=?", l.resource)
                .maybe("n.kind=?", (!l.kind.is_empty()).then_some(l.kind))
                .maybe("u.name || char(10) || u.email || char(10) || r.name || char(10) || x.level LIKE ? ESCAPE '\\'", (!l.q.trim().is_empty()).then(|| contains(&l.q)));
            let mut q = c.prepare_cached(&format!("SELECT {ONE},{BRAND} AS brand FROM {FROM} {} ORDER BY n.started_at DESC,n.id DESC LIMIT {}", w.sql(), l.limit.unwrap_or(100).clamp(1, 500)))?;
            let v: Vec<Value> = q.query_map(w.values(), |r| one(&a, r))?.collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}

fn find(app: &AppState, c: &Connection, u: &User, id: i64) -> ApiResult<Value> {
    let v = c.prepare_cached(&format!("SELECT {ONE},{BRAND} AS brand FROM {FROM} WHERE n.id=?"))?.query_row([id], |r| one(app, r)).optional()?;
    // Someone else's is as good as not there.
    v.filter(|v| u.sees_all() || v["user"]["id"] == u.id).ok_or(AppError::NotFound)
}

pub async fn get(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let a = app.clone();
    app.db.read(move |c| find(&a, c, &u, id)).await.map(Json)
}

/// The recording itself, as an asciicast that other players read too.
pub async fn cast(State(app): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Response> {
    let (a, who) = (app.clone(), u.clone());
    let (about, text) = app
        .db
        .read(move |c| {
            let about = find(&a, c, &who, id)?;
            let (key, sealed): (String, Vec<u8>) = c.query_row("SELECT key,data FROM recordings WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let packed = a.vault.unseal_bytes(&format!("recording:{key}"), &sealed).ok_or_else(|| AppError::Internal(format!("recording {id} can't be decrypted")))?;
            Ok((about, unpack(&packed)?))
        })
        .await?;
    if about["hash"] != sha256_hex(&text) {
        return Err(AppError::Internal(format!("recording {id} is not what it was")));
    }
    if about["user"]["id"] != u.id {
        let access = about["access"].as_i64().unwrap_or(0);
        let t = format!("Looked at what {} did on {}", about["user"]["name"].as_str().unwrap_or(""), about["resource"]["name"].as_str().unwrap_or(""));
        app.db.write(move |c| audit::add(c, &u.who(), "recording.view", On::Access(access), t)).await?;
    }
    let name = format!("attachment; filename=\"pintu-recording-{id}.cast\"");
    Ok(([(header::CONTENT_TYPE, "application/x-asciicast".to_string()), (header::CONTENT_DISPOSITION, name), (header::CACHE_CONTROL, "no-store".into())], text).into_response())
}

// ---- forgetting them

/// What is older than the settings say goes away.
pub async fn keep_only_new(app: AppState) {
    loop {
        if let Err(e) = forget(&app).await {
            tracing::error!("{e}");
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

async fn forget(app: &AppState) -> ApiResult<()> {
    let days = app.settings().keep_recordings;
    if days == 0 {
        return Ok(());
    }
    let before = now_ms() - days * DAY;
    let old = move |c: &Connection| -> ApiResult<bool> { Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM recordings WHERE ended_at<?)", [before], |r| r.get(0))?) };
    if !app.db.read(old).await? {
        return Ok(());
    }
    app.db
        .write(move |c| {
            let n = c.execute("DELETE FROM recordings WHERE ended_at<?", [before])?;
            audit::add(c, &Who::pintu(), "recording.forget", On::Nothing, format!("Deleted {n} recording{} from more than {days} days ago", if n == 1 { "" } else { "s" }))
        })
        .await?;
    app.changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn packed(text: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        z.write_all(text).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn only_takes_recordings_that_stay_small() {
        let good = packed(b"{\"version\":2,\"width\":80}\n[0.1,\"o\",\"$ \"]\n");
        assert!(unpack(&good).unwrap().ends_with("$ \"]\n"));
        assert!(unpack(&[&good[..], b"more"].concat()).is_err());
        assert!(unpack(&good[..good.len() - 9]).is_err() && unpack(b"").is_err() && unpack(&packed(b"hello")).is_err());
        // A few kilobytes that would fill the memory.
        let mut bomb = b"{\"version\":2,".to_vec();
        bomb.resize(MAX_RECORDING + 1, b' ');
        assert!(unpack(&packed(&bomb)).is_err());
    }
}
