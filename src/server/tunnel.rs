//! The way through the server, from a person to the agent. Also the signal for open pages that something changed.

use super::audit::{self, On};
use super::auth::{User, Via};
use super::error::{ApiResult, AppError};
use super::AppState;
use axum::extract::ws::{CloseFrame, Message as Frame, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::Response;
use futures_util::{SinkExt, Stream, StreamExt};
use pintu_core::proto::{LogOptions, ToAgent};
use pintu_core::{now_ms, random_token};
use std::convert::Infallible;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

/// Of one access, at the same time.
const MAX_CONNECTIONS: i64 = 64;

fn close(why: &str) -> Frame {
    // A close frame has room for 123 bytes.
    let mut n = why.len().min(120);
    while !why.is_char_boundary(n) {
        n -= 1;
    }
    Frame::Close(Some(CloseFrame { code: 1000, reason: why[..n].into() }))
}

pub async fn tunnel(State(app): State<AppState>, u: User, Path(id): Path<i64>, Query(logs): Query<LogOptions>, ws: WebSocketUpgrade) -> ApiResult<Response> {
    if u.via != Via::Cli {
        return Err(AppError::no("Tunnels are for the command line"));
    }
    let ip = u.ip.clone();
    let (agent, conn) = app
        .db
        .write(move |c| {
            let (agent, status, until, resource, session): (i64, String, i64, String, String) = c.query_row(
                "SELECT r.agent_id,x.status,x.expires_at,r.name,x.session FROM access x JOIN resources r ON r.id=x.resource_id WHERE x.id=? AND x.user_id=?",
                (id, u.id),
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            // The one-time code was typed for the computer that started it, not for every one that this person ever signed in.
            if session != u.session {
                return Err(AppError::no("This access was started somewhere else. Start one here"));
            }
            if status != "active" || until <= now_ms() {
                return Err(AppError::no("This access is over"));
            }
            let (open, all): (i64, i64) = c.query_row("SELECT COALESCE(SUM(closed_at IS NULL),0),COUNT(*) FROM connections WHERE access_id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if open >= MAX_CONNECTIONS {
                return Err(AppError::TooMany("Too many connections at once".into()));
            }
            c.execute("INSERT INTO connections(access_id,ip,opened_at) VALUES(?,?,?)", (id, ip, now_ms()))?;
            let conn = c.last_insert_rowid();
            // Programs open many. The first one says it all, and the list of accesses has the rest.
            if all == 0 {
                audit::add(c, &u.who(), "access.connect", On::Access(id), format!("Connected to {resource}"))?;
            }
            Ok((agent, conn))
        })
        .await?;
    let a = app.clone();
    let failed = app.clone();
    Ok(ws
        .max_message_size(1 << 20)
        .on_failed_upgrade(move |_| {
            tokio::spawn(async move { closed(&failed, conn, 0, 0).await });
        })
        .on_upgrade(move |person| async move {
            let (sent, received) = carry(&a, agent, id, person, logs).await;
            closed(&a, conn, sent, received).await;
        }))
}

async fn closed(app: &AppState, conn: i64, sent: i64, received: i64) {
    let r = app.db.write(move |c| Ok(c.execute("UPDATE connections SET closed_at=?, sent=?, received=? WHERE id=?", (now_ms(), sent, received, conn))?)).await;
    if let Err(e) = r {
        tracing::error!("{e}");
    }
    app.changed();
}

/// Have the agent open its side, then pass everything between the two until either is done or the time is over.
async fn carry(app: &AppState, agent: i64, access: i64, mut person: WebSocket, logs: LogOptions) -> (i64, i64) {
    // No entry after a restart of the server, while the access itself goes on.
    let mut stop = app.stops.lock().entry(access).or_insert_with(|| watch::channel(false).0).subscribe();
    let token = random_token();
    let (tx, rx) = oneshot::channel();
    app.streams.lock().insert(token.clone(), (agent, tx));
    let asked = app.links.lock().get(&agent).is_some_and(|l| l.tx.send(ToAgent::Open { access, token: token.clone(), logs }).is_ok());
    let other = if asked { tokio::time::timeout(Duration::from_secs(15), rx).await } else { Ok(Ok(Err("the agent is not connected".into()))) };
    app.streams.lock().remove(&token);
    let other = match other {
        Ok(Ok(Ok(ws))) => ws,
        Ok(Ok(Err(why))) => {
            let _ = person.send(close(&why)).await;
            return (0, 0);
        }
        _ => {
            let _ = person.send(close("the agent did not answer")).await;
            return (0, 0);
        }
    };
    let (mut to_person, mut from_person) = person.split();
    let (mut to_agent, mut from_agent) = other.split();
    let (sent, received) = (AtomicI64::new(0), AtomicI64::new(0));
    // Also notices when one side is gone without saying so, because a ping that nobody answers ends the silence.
    const QUIET: Duration = Duration::from_secs(90);
    let up = async {
        while let Ok(Some(Ok(m))) = tokio::time::timeout(QUIET, from_person.next()).await {
            match m {
                Frame::Binary(b) => {
                    sent.fetch_add(b.len() as i64, Ordering::Relaxed);
                    if to_agent.send(Frame::Binary(b)).await.is_err() {
                        break;
                    }
                }
                Frame::Close(_) => break,
                // Passed on, so the other side knows someone is still there.
                Frame::Ping(_) | Frame::Pong(_) => {
                    if to_agent.send(Frame::Ping(Default::default())).await.is_err() {
                        break;
                    }
                }
                Frame::Text(_) => {}
            }
        }
        let _ = to_agent.send(Frame::Close(None)).await;
    };
    let down = async {
        while let Ok(Some(Ok(m))) = tokio::time::timeout(QUIET, from_agent.next()).await {
            match m {
                Frame::Binary(b) => {
                    received.fetch_add(b.len() as i64, Ordering::Relaxed);
                    if to_person.send(Frame::Binary(b)).await.is_err() {
                        break;
                    }
                }
                Frame::Close(_) => break,
                Frame::Ping(_) => {
                    if to_person.send(Frame::Ping(Default::default())).await.is_err() {
                        break;
                    }
                }
                Frame::Text(_) | Frame::Pong(_) => {}
            }
        }
        let _ = to_person.send(Frame::Close(None)).await;
    };
    let over = tokio::select! {
        _ = up => false,
        _ = down => false,
        _ = stop.wait_for(|s| *s) => true,
    };
    if over {
        let _ = to_agent.send(Frame::Close(None)).await;
        let _ = to_person.send(close("your access has ended")).await;
    }
    (sent.into_inner(), received.into_inner())
}

/// Tells pages that something changed, so they look again. Nothing else, so nothing can leak here.
pub async fn events(State(app): State<AppState>, _u: User) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let start = (app.events.subscribe(), Instant::now());
    let s = futures_util::stream::unfold(start, |(mut rx, next)| async move {
        if let Err(tokio::sync::broadcast::error::RecvError::Closed) = rx.recv().await {
            return None;
        }
        // Many changes at once are one change, and nobody has to hear of more than one in a second.
        tokio::time::sleep_until(next.max(Instant::now() + Duration::from_millis(100))).await;
        Some((Ok(Event::default().data("changed")), (rx.resubscribe(), Instant::now() + Duration::from_secs(1))))
    });
    // The browser comes back by itself, and then has to show again who it is.
    Sse::new(s.take_until(tokio::time::sleep(Duration::from_secs(600)))).keep_alive(KeepAlive::default())
}
