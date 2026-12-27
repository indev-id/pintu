//! /pintu in Slack: look, ask, and enter a code. Approving happens in pintu, where it can be confirmed.

use super::auth::{Role, User};
use super::error::{ApiResult, AppError};
use super::grants;
use super::notify::{self, slack_text};
use super::requests::{self, New};
use super::resources;
use super::rules::People;
use super::{crypto, AppState};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use anyhow::Context;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use pintu_core::{now_ms, wire::Message};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Deserialize)]
struct Slash {
    #[serde(default)]
    text: String,
    user_id: String,
    #[serde(default)]
    team_id: String,
}

pub async fn command(State(app): State<AppState>, h: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let s = app.settings();
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
    let (at, sign) = (get("x-slack-request-timestamp"), get("x-slack-signature"));
    let fresh = at.parse::<i64>().is_ok_and(|t| (now_ms() / 1000 - t).abs() < 300);
    let right = format!("v0={}", crypto::hmac_hex(&s.slack_signing, &[b"v0:", at.as_bytes(), b":", &body]));
    if s.slack_signing.is_empty() || !fresh || !crypto::same(&right, sign) {
        return Err(AppError::Unauthorized);
    }
    let cmd: Slash = serde_urlencoded(&body)?;
    Ok(Json(reply(&app, &cmd).await))
}

async fn reply(app: &AppState, cmd: &Slash) -> Value {
    let text = match answer(app, cmd).await {
        Ok(t) => t,
        Err(AppError::Internal(m)) => {
            tracing::error!("{m}");
            "Something went wrong.".into()
        }
        Err(e) => slack_text(&e.message()),
    };
    json!({ "response_type": "ephemeral", "text": text })
}

/// pintu is often on a private network, where Slack can't call it. So pintu calls Slack and keeps the line open.
/// Slack names this Socket Mode.
pub async fn listen(app: AppState) {
    let mut last = String::new();
    loop {
        let token = app.settings().slack_app_token;
        let mut pause = 1;
        if token.is_empty() {
            last.clear();
        } else {
            match line(&app, &token).await {
                Ok(()) => last.clear(),
                Err(e) => {
                    let e = format!("{e:#}");
                    if e != last {
                        tracing::warn!("no line to Slack, so /pintu doesn't work there: {e}");
                    }
                    (last, pause) = (e, 20);
                }
            }
        }
        // Right away again when someone corrects the settings.
        for _ in 0..pause {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if app.settings().slack_app_token != token {
                break;
            }
        }
    }
}

/// Until Slack closes the line, which it does every few hours, or the settings change.
async fn line(app: &AppState, token: &str) -> anyhow::Result<()> {
    let open = notify::slack(app, token, "apps.connections.open", &json!({})).await?;
    let url = open["url"].as_str().and_then(|u| u.strip_prefix("ws")).context("Slack gave no address")?;
    // Apart, because the path is a ticket that should not end up in a log.
    let host = url.find("://").and_then(|i| url[i + 3..].find('/').map(|n| i + 3 + n)).unwrap_or(url.len());
    let mut ws = pintu_core::wire::connect(&format!("http{}", &url[..host]), &url[host..], &[]).await?;
    tracing::info!("listening for /pintu in Slack");
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(32);
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    let mut heard = std::time::Instant::now();
    loop {
        tokio::select! {
            m = ws.next() => {
                let Some(m) = m else { return Ok(()) };
                heard = std::time::Instant::now();
                let Message::Text(t) = m? else { continue };
                let v: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
                match v["type"].as_str() {
                    Some("disconnect") => return Ok(()),
                    Some("slash_commands") => {
                        let (Some(id), Ok(cmd)) = (v["envelope_id"].as_str().map(String::from), serde_json::from_value::<Slash>(v["payload"].clone())) else { continue };
                        let (app, tx) = (app.clone(), tx.clone());
                        tokio::spawn(async move {
                            let _ = tx.send(json!({ "envelope_id": id, "payload": reply(&app, &cmd).await }).to_string()).await;
                        });
                    }
                    _ => {}
                }
            }
            Some(r) = rx.recv() => ws.send(Message::text(r)).await?,
            // Slack pings all the time. Silence means that the line is dead.
            _ = tick.tick() => if heard.elapsed() > Duration::from_secs(90) || app.settings().slack_app_token != token { return Ok(()) },
        }
    }
}

fn serde_urlencoded(b: &[u8]) -> ApiResult<Slash> {
    let req = axum::http::Request::builder().uri(format!("/?{}", String::from_utf8_lossy(b))).body(()).map_err(|e| AppError::bad(e.to_string()))?;
    axum::extract::Query::try_from_uri(req.uri()).map(|q| q.0).map_err(|e| AppError::bad(e.to_string()))
}

async fn answer(app: &AppState, cmd: &Slash) -> ApiResult<String> {
    let info = notify::slack(app, &app.settings().slack_token, "users.info", &json!({ "user": cmd.user_id })).await.map_err(|e| AppError::bad(format!("pintu can't look you up in Slack: {e:#}")))?;
    let email = info["user"]["profile"]["email"].as_str().unwrap_or("").to_string();
    // Someone from another company in a shared channel could have any address in their profile.
    let user = &info["user"];
    let at_home = user["team_id"].as_str().is_none_or(|t| cmd.team_id.is_empty() || t == cmd.team_id) || user["enterprise_user"]["teams"].as_array().is_some_and(|t| t.iter().any(|x| *x == cmd.team_id));
    if !at_home || user["is_stranger"] == true || user["is_restricted"] == true || user["deleted"] == true {
        return Err(AppError::no("Only full members of this Slack can use pintu here"));
    }
    let two = app.settings().require_2fa;
    let u: User = app
        .db
        .read(move |c| {
            let r = c.query_row("SELECT id,email,name,role,totp<>'' FROM users WHERE email=? AND removed=0", [&email], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get(4)?))).optional()?;
            let r = r.ok_or_else(|| AppError::no("Nobody in pintu has the email address of your Slack account"))?;
            Ok(User::from_slack(r.0, r.1, r.2, Role::parse(&r.3).ok_or(AppError::Unauthorized)?, r.4))
        })
        .await?;
    if two && !u.two_factor {
        return Err(AppError::no("Sign in to pintu once and set up your authenticator app first"));
    }
    let words: Vec<&str> = cmd.text.split_whitespace().collect();
    match words.as_slice() {
        ["list" | "ls"] => {
            let lines = app
                .db
                .read(move |c| {
                    let people = People::load(c)?;
                    Ok(resources::all(c)?.iter().filter(|i| !i.gone && i.may_ask(u.id, &people)).map(|i| format!("• *{}* ({}): {}", slack_text(&i.name), i.info.kind.as_str(), slack_text(&i.info.levels.join(", ")))).collect::<Vec<_>>())
                })
                .await?;
            Ok(if lines.is_empty() { "There is nothing to ask for yet.".into() } else { lines.join("\n") })
        }
        ["request" | "ask", resource, level, time, reason @ ..] => {
            let minutes = match *time {
                "permanent" => None,
                t => Some(pintu_core::parse_minutes(t).ok_or_else(|| AppError::bad("Say how long like 30m, 2h or 1d"))?),
            };
            let new = New { resource: json!(resource), level: level.to_string(), minutes, reason: reason.join(" "), via: "slack" };
            let (id, done) = requests::ask(app, &u, new).await?;
            if !done {
                return Ok(format!("Asked, as request {id}. If an approver gives you a code, enter it with `/pintu code {id} 12345678`"));
            }
            let (name, level) = (json!(resource), level.to_string());
            let how = app.db.read(move |c| resources::find(c, &name).map(|it| grants::command(it.info.kind.as_str(), &level, &it.name))).await?;
            Ok(format!("You have access. Connect with `{how}`"))
        }
        ["code", id, code @ ..] => {
            let id = id.trim_start_matches('#').parse().map_err(|_| AppError::bad("Like this: /pintu code 42 12345678"))?;
            let done = requests::enter_code(app, &u, id, &code.join("")).await?;
            Ok(if done { "Approved. You have access now.".into() } else { "That counts as one approval. More are needed.".into() })
        }
        _ => Ok("`/pintu list` shows what you can ask for\n`/pintu request orders-db read 2h why you need it` asks for it\n`/pintu code 42 12345678` enters a code that an approver gave you".into()),
    }
}
