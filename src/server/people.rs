//! Teams, people, and the links that let someone in.

use super::audit::{self, On};
use super::auth::{self, Admin, Link, Overseer, Role, LINK_DAYS};
use super::error::{ApiResult, AppError};
use super::notify::{self, Message};
use super::rules::{People, Rules, Sort};
use super::{access, grants, requests, resources, AppState};
use axum::extract::{Path, State};
use axum::Json;
use futures_util::StreamExt;
use pintu_core::now_ms;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};

const DONE: Json<Value> = Json(Value::Null);

// ---- teams

pub async fn teams(State(app): State<AppState>, _: Overseer) -> ApiResult<Json<Value>> {
    app.db
        .read(|c| {
            let mut v: Vec<Value> = People::load(c)?.teams.into_iter().map(|(id, t)| json!({ "id": id, "name": t.name, "members": t.members })).collect();
            v.sort_by_key(|t| t["name"].as_str().unwrap_or("").to_lowercase());
            Ok(Json(json!(v)))
        })
        .await
}
#[derive(Deserialize)]
pub struct EditTeam {
    name: String,
    #[serde(default)]
    members: Vec<i64>,
}
fn save_team(c: &Connection, id: Option<i64>, t: &EditTeam) -> ApiResult<String> {
    let name = auth::name(&t.name)?;
    let id = match id {
        Some(id) => {
            if c.execute("UPDATE teams SET name=? WHERE id=?", (&name, id))? == 0 {
                return Err(AppError::NotFound);
            }
            id
        }
        None => {
            c.execute("INSERT INTO teams(name,created_at) VALUES(?,?)", (&name, now_ms()))?;
            c.last_insert_rowid()
        }
    };
    c.execute("DELETE FROM team_members WHERE team_id=?", [id])?;
    let mut names = vec![];
    for m in &t.members {
        names.push(c.query_row("SELECT name FROM users WHERE id=? AND removed=0", [m], |r| r.get::<_, String>(0)).map_err(|_| AppError::bad("One of these people has left"))?);
        c.execute("INSERT OR IGNORE INTO team_members(team_id,user_id) VALUES(?,?)", (id, m))?;
    }
    Ok(format!("{name}, with {}", if names.is_empty() { "nobody in it".into() } else { names.join(", ") }))
}
pub async fn add_team(State(app): State<AppState>, Admin(u): Admin, Json(t): Json<EditTeam>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    app.db
        .write(move |c| {
            let text = save_team(c, None, &t)?;
            audit::add(c, &u.who(), "team.new", On::Nothing, format!("Made the team {text}"))
        })
        .await?;
    app.changed();
    Ok(DONE)
}
pub async fn edit_team(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(t): Json<EditTeam>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let text = save_team(c, Some(id), &t)?;
            audit::add(c, &u.who(), "team.edit", On::Nothing, format!("Changed the team {text}"))?;
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(DONE)
}
pub async fn remove_team(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let name: String = c.query_row("SELECT name FROM teams WHERE id=?", [id], |r| r.get(0))?;
            if let Some(r) = Rules::load(c)?.list().iter().find(|r| r.steps.iter().any(|s| s.who.iter().any(|n| n.kind == Sort::Team && n.id == id))) {
                return Err(AppError::Conflict(format!("The rule \"{}\" still needs this team", r.name)));
            }
            if let Some(name) = resources::using(c, |i| i.teams.contains(&id))? {
                return Err(AppError::Conflict(format!("{name} is still only for this team")));
            }
            // A request that waits can still name it, from before the rule was changed. It ends with the next tidy-up.
            c.execute("DELETE FROM teams WHERE id=?", [id])?;
            audit::add(c, &u.who(), "team.remove", On::Nothing, format!("Removed the team {name}"))?;
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(DONE)
}

// ---- people

pub async fn users(State(app): State<AppState>, _: Overseer) -> ApiResult<Json<Value>> {
    app.db
        .read(|c| {
            let mut q = c.prepare_cached(
                "SELECT u.id,u.email,u.name,u.role,u.totp<>'',u.created_at,u.last_login_at,COUNT(g.id),(SELECT name FROM users WHERE id=u.brought_by) FROM users u LEFT JOIN grants g ON g.user_id=u.id AND g.status='active'
                 WHERE u.removed=0 GROUP BY u.id ORDER BY u.name COLLATE NOCASE",
            )?;
            let v: Vec<Value> = q
                .query_map([], |r| {
                    Ok(json!({ "id": r.get::<_, i64>(0)?, "email": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "role": r.get::<_, String>(3)?, "two_factor": r.get::<_, bool>(4)?, "created_at": r.get::<_, i64>(5)?, "last_login_at": r.get::<_, Option<i64>>(6)?, "grants": r.get::<_, i64>(7)?, "brought_by": r.get::<_, Option<String>>(8)? }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}

/// There must always be someone who can undo a mistake.
fn not_the_last(c: &Connection, id: i64) -> ApiResult<()> {
    let others: i64 = c.query_row("SELECT COUNT(*) FROM users WHERE role='admin' AND removed=0 AND id<>?", [id], |r| r.get(0))?;
    if others == 0 { Err(AppError::Conflict("This is the only admin. Make someone else an admin first".into())) } else { Ok(()) }
}

#[derive(Deserialize)]
pub struct EditUser {
    role: String,
}
pub async fn edit_user(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>, Json(b): Json<EditUser>) -> ApiResult<Json<Value>> {
    let role = Role::parse(&b.role).ok_or_else(|| AppError::bad("Choose a role"))?;
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let people = People::load(c)?;
            let who = people.all.get(&id).ok_or(AppError::NotFound)?;
            if who.role == role {
                return Ok(vec![]);
            }
            if role != Role::Admin {
                not_the_last(c, id)?;
            }
            // An admin who gives them a role knows them.
            c.execute("UPDATE users SET role=?, brought_by=NULL WHERE id=?", (role.as_str(), id))?;
            let text = format!("Made {} {}", who.name, role.with_article());
            audit::add(c, &u.who(), "user.role", On::User(id), &text)?;
            let mut out = requests::tidy(c, &a, &u.who())?;
            if role == Role::Admin {
                out.extend(notify::admins(&people, u.id, format!("{} made someone an admin", u.name), format!("{text}. An admin can change the rules and who has access."), "/team"));
            }
            Ok(out)
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(DONE)
}

/// An admin says that someone who was invited by a manager is a real person, and not that manager under another name.
pub async fn confirm_user(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let people = People::load(c)?;
            let who = people.all.get(&id).ok_or(AppError::NotFound)?;
            if who.brought_by.is_none() {
                return Ok(vec![]);
            }
            c.execute("UPDATE users SET brought_by=NULL WHERE id=?", [id])?;
            audit::add(c, &u.who(), "user.confirm", On::User(id), format!("Confirmed that {} is a real person", who.name))?;
            // Someone else can decide now about what waits.
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    app.changed();
    Ok(DONE)
}

pub async fn remove_user(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let a = app.clone();
    let out = app
        .db
        .write(move |c| {
            let (name, email): (String, String) = c.query_row("SELECT name,email FROM users WHERE id=? AND removed=0", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            not_the_last(c, id)?;
            c.execute("UPDATE users SET removed=1, password_hash='', totp='', recovery='[]' WHERE id=?", [id])?;
            for t in ["sessions", "team_members", "workspace_members", "codes", "cli_logins"] {
                c.execute(&format!("DELETE FROM {t} WHERE user_id=?"), [id])?;
            }
            c.execute("DELETE FROM invites WHERE email=?", [email])?;
            grants::end(c, "revoked", "user_id=?", &[&id])?;
            audit::add(c, &u.who(), "user.remove", On::User(id), format!("Removed {name} and ended all their access"))?;
            requests::tidy(c, &a, &u.who())
        })
        .await?;
    notify::send(&app, out);
    // Not in a second, but now.
    access::sweep(&app).await?;
    app.changed();
    Ok(DONE)
}

/// Whoever opens the link becomes this person. So it goes to them and not to the admin, as far as there is a way.
pub async fn reset_user(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.confirm(&u, false).await?;
    let by = u.name.clone();
    let (token, email, mut news) = app
        .db
        .write(move |c| {
            let people = People::load(c)?;
            let who = people.all.get(&id).ok_or(AppError::NotFound)?;
            let news = notify::admins(&people, u.id, format!("{} is resetting the sign-in of {}", u.name, who.name), format!("{} made a link to choose a new password for {} ({}). It also turns off the old authenticator app.", u.name, who.name, who.email), format!("/team/{id}"));
            Ok((auth::reset(c, &u.who(), &who.email)?, who.email.clone(), news))
        })
        .await?;
    let link = format!("/join#{token}");
    let letter = Message::letter("Choose a new password for pintu", format!("{by} made this link for you. It works once, within {LINK_DAYS} days, and also turns off your old authenticator app."), &link, "Choose a new password", format!("You didn't ask for it? Don't open it, and talk to {by}."));
    let link = format!("{}{link}", app.base_url());
    let s = app.settings();
    if !s.smtp_host.is_empty() {
        match notify::mail(&app, &s, &email, &letter).await {
            Ok(()) => {
                notify::send(&app, news);
                return Ok(Json(json!({ "sent": true, "email": email })));
            }
            Err(e) => tracing::warn!("{e:#}"),
        }
    }
    // They should hear about it, also when it wasn't their idea.
    news.push(Message::to(id, "Your sign-in is being reset", format!("{by} made a link to choose a new password for your account. If you didn't ask for that, talk to them."), "/"));
    notify::send(&app, news);
    Ok(Json(json!({ "sent": false, "email": email, "link": link })))
}

/// Links that someone could still use: invitations, and new passwords for people who are already here.
pub async fn invites(State(app): State<AppState>, _: Admin) -> ApiResult<Json<Value>> {
    app.db
        .read(|c| {
            let mut q = c.prepare(&format!(
                "SELECT i.id,i.email,i.role,i.expires_at,(SELECT name FROM workspaces WHERE id=i.workspace_id),(SELECT name FROM users WHERE id=i.invited_by),EXISTS(SELECT 1 FROM users u WHERE u.email=i.email AND u.removed=0)
                 FROM invites i WHERE {} ORDER BY i.id DESC",
                auth::LINK_WORKS
            ))?;
            let v: Vec<Value> = q
                .query_map([now_ms()], |r| {
                    Ok(json!({ "id": r.get::<_, i64>(0)?, "email": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?, "expires_at": r.get::<_, i64>(3)?, "workspace": r.get::<_, Option<String>>(4)?, "by": r.get::<_, Option<String>>(5)?, "reset": r.get::<_, bool>(6)? }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Json(json!(v)))
        })
        .await
}
#[derive(Deserialize)]
pub struct Invite {
    emails: Vec<String>,
    role: String,
    /// The workspace that they start in.
    workspace: Option<i64>,
}
/// Everyone in the list gets a link of their own. Who is already here is left out, and doesn't stop the others.
pub async fn invite(State(app): State<AppState>, Admin(u): Admin, Json(b): Json<Invite>) -> ApiResult<Json<Value>> {
    let role = Role::parse(&b.role).ok_or_else(|| AppError::bad("Choose a role"))?;
    let emails = auth::emails(&b.emails)?;
    app.confirm(&u, false).await?;
    let by = u.name.clone();
    let (made, here, workspace, news) = app
        .db
        .write(move |c| {
            let workspace: Option<String> = match b.workspace {
                Some(p) => Some(c.query_row("SELECT name FROM workspaces WHERE id=?", [p], |r| r.get(0)).map_err(|_| AppError::bad("That workspace doesn't exist anymore"))?),
                None => None,
            };
            let (mut made, mut here) = (vec![], vec![]);
            for email in emails {
                if c.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE email=? AND removed=0)", [&email], |r| r.get(0))? {
                    here.push(email);
                    continue;
                }
                let token = auth::invite(c, &Link { email: &email, role: role.as_str(), workspace: b.workspace, by: Some(u.id) })?;
                audit::add(c, &u.who(), "user.invite", b.workspace.map_or(On::Nothing, On::Workspace), format!("Invited {email} as {}{}", role.as_str(), workspace.as_ref().map(|p| format!(", for the workspace {p}")).unwrap_or_default()))?;
                made.push((email, token));
            }
            if made.is_empty() {
                return Err(AppError::Conflict(if here.len() == 1 { "This person is already here".into() } else { "All of them are already here".into() }));
            }
            let mut news = vec![];
            if role == Role::Admin {
                let list: Vec<&str> = made.iter().map(|m: &(String, String)| m.0.as_str()).collect();
                news = notify::admins(&People::load(c)?, u.id, format!("{} invited a new admin", u.name), format!("{} can join as admin: {}.", if list.len() == 1 { "This person" } else { "These people" }, list.join(", ")), "/team");
            }
            Ok((made, here, workspace, news))
        })
        .await?;
    notify::send(&app, news);
    let whereto = workspace.map(|p| format!(" You start in the workspace {p}.")).unwrap_or_default();
    let out = send_links(&app, &by, &whereto, made).await;
    app.changed();
    Ok(Json(json!({ "invited": out, "here": here })))
}
/// Each address with the token of its link. Whoever gets the answer can pass on a link that couldn't be sent.
pub async fn send_links(app: &AppState, by: &str, whereto: &str, made: Vec<(String, String)>) -> Vec<Value> {
    let settings = app.settings();
    let send = |email: String, token: String| {
        let (app, s, link) = (app.clone(), settings.clone(), format!("/join#{token}"));
        let letter = Message::letter("You are invited to pintu", format!("{by} invited you to pintu, where you ask for access to servers and databases.{whereto}\n\nChoose a password within {LINK_DAYS} days."), &link, "Join pintu", "Open it where you can reach pintu, like in the office or with the VPN.");
        let link = format!("{}{link}", app.base_url());
        async move {
            let sent = notify::mail(&app, &s, &email, &letter).await.map_err(|e| tracing::warn!("{e:#}")).is_ok();
            json!({ "email": email, "link": link, "sent": sent })
        }
    };
    // When the mail server doesn't take the first one, nobody waits for it to refuse a hundred.
    let mut out: Vec<Value> = vec![];
    let mut rest = made.into_iter();
    if !settings.smtp_host.is_empty() {
        if let Some((email, token)) = rest.next() {
            out.push(send(email, token).await);
        }
    }
    if out.first().is_some_and(|x| x["sent"] == true) {
        out.extend(futures_util::stream::iter(rest.map(|(e, t)| send(e, t))).buffered(8).collect::<Vec<_>>().await);
    } else {
        out.extend(rest.map(|(e, t)| json!({ "email": e, "link": format!("{}/join#{t}", app.base_url()), "sent": false })));
    }
    out
}
pub async fn remove_invite(State(app): State<AppState>, Admin(u): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    app.db
        .write(move |c| {
            let email: String = c.query_row("SELECT email FROM invites WHERE id=?", [id], |r| r.get(0))?;
            c.execute("DELETE FROM invites WHERE id=?", [id])?;
            audit::add(c, &u.who(), "user.uninvite", On::Nothing, format!("Took back the link of {email}"))
        })
        .await?;
    app.changed();
    Ok(DONE)
}
