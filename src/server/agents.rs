//! Agents call in, prove who they are with their own key, and stay connected.

use super::audit::{self, On, Who};
use super::auth::{Admin, Ip, Overseer};
use super::error::{ApiResult, AppError};
use super::access::{self, Turn};
use super::resources::Force;
use super::{grants, recordings, requests, AppState, Link};
use axum::extract::ws::{Message as Frame, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use pintu_core::proto::{self, valid_level, valid_name, FromAgent, Kind, Resource, ToAgent, MAX_RESOURCES};
use pintu_core::wire::PING_EVERY;
use pintu_core::{now_ms, random_token, sha256_hex};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub async fn list(State(app): State<AppState>, _: Overseer) -> ApiResult<Json<Value>> {
    let online = app.online();
    app.db
        .read(move |c| {
            let mut q = c.prepare("SELECT a.id,a.name,a.version,a.last_seen_at,a.created_at,(SELECT COUNT(*) FROM resources WHERE agent_id=a.id AND gone=0),(SELECT COUNT(*) FROM access x JOIN resources r ON r.id=x.resource_id WHERE r.agent_id=a.id AND x.status='active') FROM agents a ORDER BY a.name")?;
            let v: Vec<Value> = q
                .query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "version": r.get::<_, String>(2)?, "last_seen_at": r.get::<_, Option<i64>>(3)?, "created_at": r.get::<_, i64>(4)?, "resources": r.get::<_, i64>(5)?, "active": r.get::<_, i64>(6)?, "online": online.contains(&r.get(0)?) })))?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}

pub async fn token(State(app): State<AppState>, Admin(u): Admin) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let token = random_token();
    let hash = sha256_hex(&token);
    app.db
        .write(move |c| {
            c.execute("DELETE FROM join_tokens WHERE expires_at<?", [now_ms()])?;
            c.execute("INSERT INTO join_tokens(token_hash,expires_at) VALUES(?,?)", (hash, now_ms() + 3_600_000))?;
            audit::add(c, &u.who(), "agent.token", On::Nothing, "Made a token for a new agent")
        })
        .await?;
    Ok(Json(json!({ "token": token, "server": app.base_url(), "platform": super::assets::platform().trim_start_matches("pintu-") })))
}

#[derive(Deserialize)]
pub struct Join {
    token: String,
    name: String,
    public_key: String,
}
pub async fn join(State(app): State<AppState>, Ip(ip): Ip, Json(b): Json<Join>) -> ApiResult<Json<Value>> {
    app.slow_down(&ip)?;
    if !valid_name(&b.name) || hex::decode(&b.public_key).map(|k| k.len()) != Ok(32) {
        return Err(AppError::bad("Choose a name with small letters, digits and -"));
    }
    let id = app
        .db
        .write(move |c| {
            // The token first, so a stranger doesn't learn which names there are. It stays good when the name is taken.
            if c.execute("DELETE FROM join_tokens WHERE token_hash=? AND expires_at>?", (sha256_hex(&b.token), now_ms()))? == 0 {
                return Err(AppError::bad("This token was already used, or is too old. Make a new one under Agents"));
            }
            if c.query_row("SELECT EXISTS(SELECT 1 FROM agents WHERE name=?)", [&b.name], |r| r.get(0))? {
                return Err(AppError::Conflict(format!("There already is an agent called {}. Choose another name with --name", b.name)));
            }
            c.execute("INSERT INTO agents(name,public_key,created_at) VALUES(?,?,?)", (&b.name, b.public_key.to_lowercase(), now_ms()))?;
            let id = c.last_insert_rowid();
            audit::add(c, &Who { ip, ..Who::agent(&b.name) }, "agent.join", On::Nothing, format!("The agent {} joined", b.name))?;
            Ok(id)
        })
        .await?;
    app.changed();
    Ok(Json(json!({ "id": id })))
}

pub async fn remove(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Query(f): Query<Force>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let left = app
        .db
        .write(move |c| {
            let name: String = c.query_row("SELECT name FROM agents WHERE id=?", [id], |r| r.get(0))?;
            let left = access::leftovers(c, "r.agent_id=?", id)?;
            left.allow(f.force)?;
            c.execute("DELETE FROM agents WHERE id=?", [id])?;
            audit::add(c, &u.who(), "agent.remove", On::Nothing, format!("Removed the agent {name}, with everything it guarded{}", left.text()))?;
            Ok(left)
        })
        .await?;
    left.cut(&app);
    // Its connection ends too, because nobody can send it anything anymore.
    app.links.lock().remove(&id);
    app.changed();
    Ok(Json(json!({})))
}

/// Keep what the agent says it guards.
fn save(c: &Connection, agent: i64, agent_name: &str, list: Vec<Resource>) -> ApiResult<()> {
    let mut keys = vec![];
    let sent = list.len();
    let good: Vec<Resource> = list.into_iter().filter(|r| valid_name(&r.name) && r.levels.iter().all(|l| valid_level(l)) && r.levels.len() <= 20).take(MAX_RESOURCES).collect();
    if good.len() < sent {
        tracing::warn!("{} of the {sent} resources of agent {agent_name} are left out: their names or levels are not allowed, or there are more than {MAX_RESOURCES}", sent - good.len());
    }
    for r in good {
        let r = Resource { note: r.note.chars().take(200).collect(), direct: r.direct.chars().take(200).collect(), ..r };
        let info = serde_json::to_string(&r)?;
        let known: Option<(i64, String, bool)> = c.query_row("SELECT id,kind,gone FROM resources WHERE agent_id=? AND key=?", (agent, &r.name), |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?))).optional()?;
        match known {
            // The same name for another kind is another thing. Old rights must not open it.
            Some((id, kind, _)) if kind != r.kind.as_str() => {
                grants::end(c, "revoked", "resource_id=?", &[&id])?;
                let waiting: Vec<i64> = c.prepare("SELECT id FROM requests WHERE status='pending' AND resource_id=?")?.query_map([id], |x| x.get(0))?.collect::<Result<_, _>>()?;
                for q in waiting {
                    requests::close(c, q, "cancelled")?;
                }
                // New people of a workspace get nothing of it by themselves. Who decides about it stays as it was.
                c.execute("UPDATE workspace_resources SET level='', minutes=NULL WHERE resource_id=?", [id])?;
                c.execute("UPDATE resources SET kind=?, info=?, gone=0 WHERE id=?", (r.kind.as_str(), info, id))?;
                audit::add(c, &Who::agent(agent_name), "resource.kind", On::Resource(id), format!("{} is now {}. Everyone's access to it ended", r.name, r.kind.as_str()))?;
            }
            Some((id, _, gone)) => {
                c.execute("UPDATE resources SET info=?, gone=0 WHERE id=?", (info, id))?;
                if gone {
                    audit::add(c, &Who::agent(agent_name), "resource.back", On::Resource(id), format!("{} is back", r.name))?;
                }
            }
            None => {
                let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM resources WHERE name=?)", [&r.name], |x| x.get(0))?;
                let name = if taken { format!("{}.{agent_name}", r.name) } else { r.name.clone() };
                c.execute("INSERT INTO resources(agent_id,key,name,kind,info,created_at) VALUES(?,?,?,?,?,?)", (agent, &r.name, &name, r.kind.as_str(), info, now_ms()))?;
                audit::add(c, &Who::agent(agent_name), "resource.new", On::Resource(c.last_insert_rowid()), format!("Guards {name} now, {}", r.kind.as_str()))?;
            }
        }
        keys.push(r.name);
    }
    let mut q = c.prepare("SELECT id,key,name FROM resources WHERE agent_id=? AND gone=0")?;
    let all: Vec<(i64, String, String)> = q.query_map([agent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    for (id, _, name) in all.iter().filter(|a| !keys.contains(&a.1)) {
        c.execute("UPDATE resources SET gone=1 WHERE id=?", [id])?;
        audit::add(c, &Who::agent(agent_name), "resource.gone", On::Resource(*id), format!("Doesn't guard {name} anymore"))?;
    }
    Ok(())
}

fn uses(c: &Connection, agent: i64, status: &str) -> ApiResult<Vec<i64>> {
    let mut q = c.prepare_cached("SELECT x.id FROM access x JOIN resources r ON r.id=x.resource_id WHERE r.agent_id=? AND x.status=?")?;
    let v = q.query_map((agent, status), |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

async fn seen(app: &AppState, agent: i64) {
    if let Err(e) = app.db.write(move |c| Ok(c.execute("UPDATE agents SET last_seen_at=? WHERE id=?", (now_ms(), agent))?)).await {
        tracing::error!("{e}");
    }
}

pub async fn connect(State(app): State<AppState>, Ip(ip): Ip, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(1 << 20).on_upgrade(move |ws| async move {
        if let Err(e) = session(app, ws, ip).await {
            tracing::warn!("agent: {e}");
        }
    })
}

fn text(m: &ToAgent) -> Frame {
    Frame::Text(serde_json::to_string(m).unwrap_or_default().into())
}

async fn session(app: AppState, mut ws: WebSocket, ip: String) -> ApiResult<()> {
    let gone = |e: axum::Error| AppError::bad(e.to_string());
    let nonce = random_token();
    ws.send(text(&ToAgent::Challenge { nonce: nonce.clone() })).await.map_err(gone)?;
    let Ok(Some(Ok(Frame::Text(hello)))) = tokio::time::timeout(Duration::from_secs(10), ws.recv()).await else { return Err(AppError::bad(format!("{ip} did not say who it is"))) };
    let Ok(FromAgent::Hello { agent: id, signature, protocol, version, resources }) = serde_json::from_str::<FromAgent>(&hello) else { return Err(AppError::bad(format!("{ip} did not say who it is"))) };
    let known: Option<(String, String)> = app.db.read(move |c| Ok(c.query_row("SELECT name,public_key FROM agents WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)).await?;
    let name = match known {
        Some((name, key)) if proto::verify(&key, &proto::challenge_text(id, &nonce), &signature) => name,
        _ => {
            let _ = ws.send(text(&ToAgent::Refused { reason: "it is not known here. Join again".into() })).await;
            return Err(AppError::bad(format!("refused an unknown agent from {ip}")));
        }
    };
    if protocol != proto::VERSION {
        let _ = ws.send(text(&ToAgent::Refused { reason: format!("the server is version {}, the agent {version}. Update the older one", env!("CARGO_PKG_VERSION")) })).await;
        return Err(AppError::bad(format!("{name} has another version")));
    }
    let n = name.clone();
    let active = app
        .db
        .write(move |c| {
            c.execute("UPDATE agents SET version=?, last_seen_at=? WHERE id=?", (version.chars().take(40).collect::<String>(), now_ms(), id))?;
            save(c, id, &n, resources)?;
            // Whoever waited for these is gone, so nobody knows their passwords.
            c.execute("UPDATE access SET status='ending', error='the agent lost its connection' WHERE status='starting' AND resource_id IN (SELECT id FROM resources WHERE agent_id=?)", [id])?;
            uses(c, id, "active")
        })
        .await?;
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let _ = tx.send(ToAgent::Welcome { active });
    // An older connection of the same agent ends, because its channel closes.
    app.links.lock().insert(id, Link { serial, tx: tx.clone() });
    // Only now, so what someone ends in this very moment is in this list or already in the channel. Twice does no harm.
    let ending = app.db.read(move |c| uses(c, id, "ending")).await;
    for access in ending.as_ref().into_iter().flatten() {
        let _ = tx.send(ToAgent::End { access: *access });
    }
    drop(tx);
    // From here on nothing may leave this function early, because the link has to go when the connection does.
    if let Err(e) = &ending {
        tracing::error!("{e}");
    }
    tracing::info!("agent {name} connected from {ip}");
    if let Err(e) = access::sweep(&app).await {
        tracing::error!("{e}");
    }
    app.changed();
    let (mut out, mut inp) = ws.split();
    let mut ping = tokio::time::interval(PING_EVERY);
    let mut heard = Instant::now();
    let mut noted = Instant::now();
    loop {
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { break };
                if out.send(text(&m)).await.is_err() { break; }
            }
            m = inp.next() => {
                let Some(Ok(m)) = m else { break };
                heard = Instant::now();
                let Frame::Text(t) = m else { if matches!(m, Frame::Close(_)) { break } else { continue } };
                match serde_json::from_str::<FromAgent>(&t) {
                    Ok(m) => if let Err(e) = said(&app, id, &name, m).await { tracing::error!("agent {name}: {e}"); },
                    Err(e) => tracing::warn!("agent {name} said something strange: {e}"),
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > PING_EVERY * 3 || out.send(Frame::Ping(Default::default())).await.is_err() { break; }
                // So it is right within a minute, also after the server itself stopped without a word.
                if noted.elapsed() > Duration::from_secs(60) {
                    noted = Instant::now();
                    seen(&app, id).await;
                }
            }
        }
    }
    let last = {
        let mut links = app.links.lock();
        let mine = links.get(&id).is_some_and(|l| l.serial == serial);
        if mine {
            links.remove(&id);
        }
        mine
    };
    if last {
        // Nobody will answer these anymore.
        app.starting.lock().retain(|_, (agent, _)| *agent != id);
        app.streams.lock().retain(|_, (agent, _)| *agent != id);
        seen(&app, id).await;
        tracing::info!("agent {name} is gone");
        app.changed();
    }
    Ok(())
}

async fn said(app: &AppState, agent: i64, name: &str, m: FromAgent) -> ApiResult<()> {
    match m {
        FromAgent::Started { access, credentials, error } => {
            let mut s = app.starting.lock();
            // An agent only speaks for what it was asked.
            if s.get(&access).is_some_and(|x| x.0 == agent) {
                if let Some((_, tx)) = s.remove(&access) {
                    let _ = tx.send(credentials.ok_or(if error.is_empty() { "the agent did not say why".into() } else { error }));
                }
            }
        }
        FromAgent::Ended { access, error } => {
            let name = name.to_string();
            let (its, changed) = app
                .db
                .write(move |c| {
                    let row: Option<(String, String, String, bool)> = c
                        .query_row("SELECT r.kind,x.account,r.name,x.status='ending' AND x.error<>'' FROM access x JOIN resources r ON r.id=x.resource_id WHERE x.id=? AND r.agent_id=?", (access, agent), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                        .optional()?;
                    // Not one of this agent, so it has nothing to say about it.
                    let Some((kind, account, resource, known)) = row else { return Ok((false, false)) };
                    let account = if serde_json::from_value::<Kind>(json!(kind)).is_ok_and(|k| k.has_accounts()) { account } else { String::new() };
                    if error.is_empty() {
                        let over = access::turn(c, access, Turn::Ended)?;
                        if over {
                            let gone = if account.is_empty() { String::new() } else { format!(". The account {account} is gone") };
                            audit::add(c, &Who::agent(&name), "access.gone", On::Access(access), format!("Access to {resource} is over{gone}"))?;
                        }
                        return Ok((true, over));
                    }
                    let stuck = access::turn(c, access, Turn::Stuck(&error))?;
                    // Once is enough, however often the agent tries. The page Access shows the newest reason.
                    if stuck && !known {
                        let account = if account.is_empty() { "An account".into() } else { format!("The account {account}") };
                        audit::add(c, &Who::agent(&name), "access.stuck", On::Access(access), format!("{account} on {resource} could not be removed: {error}. The agent keeps trying"))?;
                    }
                    Ok((true, stuck))
                })
                .await?;
            if its {
                app.cut(access);
            }
            if changed {
                app.changed();
            }
        }
        FromAgent::Resources { resources } => {
            let n = name.to_string();
            app.db.write(move |c| save(c, agent, &n, resources)).await?;
            access::sweep(app).await?;
            app.changed();
        }
        FromAgent::NoStream { token, error } => {
            let mut s = app.streams.lock();
            if s.get(&token).is_some_and(|x| x.0 == agent) {
                if let Some((_, tx)) = s.remove(&token) {
                    let _ = tx.send(Err(error));
                }
            }
        }
        FromAgent::Recorded(r) => recordings::offered(app, agent, name, r).await?,
        FromAgent::Hello { .. } => {}
    }
    Ok(())
}

/// The agent's side of one tunnel. The token was made for it seconds ago, and works once.
pub async fn stream(State(app): State<AppState>, h: HeaderMap, ws: WebSocketUpgrade) -> ApiResult<Response> {
    let token = h.get("x-pintu-stream").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (_, tx) = app.streams.lock().remove(&token).ok_or(AppError::Unauthorized)?;
    Ok(ws.max_message_size(1 << 20).on_upgrade(move |ws| async move {
        let _ = tx.send(Ok(ws));
    }))
}
