//! The server: knows people, rules and grants, and passes connections on. It never learns the passwords that agents use.

mod access;
mod admin;
mod agents;
mod assets;
mod audit;
mod auth;
mod crypto;
mod db;
mod error;
mod faces;
mod grants;
mod limits;
mod mail;
mod mcp;
mod metrics;
mod notify;
mod people;
mod workspaces;
mod recordings;
mod requests;
mod resources;
mod rules;
mod settings;
mod slack;
mod tokens;
mod tools;
mod tunnel;

use anyhow::{Context, Result};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post, put};
use axum::Router;
use clap::Subcommand;
use crypto::Vault;
use db::Db;
use error::AppError;
use pintu_core::proto::{Credentials, ToAgent};
use limits::{Limiter, Proxies};
use parking_lot::{Mutex, RwLock};
use settings::Settings;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

#[derive(clap::Args, Clone)]
pub struct Options {
    /// Where the database and its key are kept.
    #[arg(long, global = true, env = "PINTU_DATA", default_value = "data")]
    pub data: PathBuf,
    /// Address and port to listen on. Put https in front before anyone else can reach it.
    #[arg(long, global = true, env = "PINTU_LISTEN", default_value = "127.0.0.1:3010")]
    pub listen: String,
    /// How people reach pintu, like https://pintu.example.com.
    #[arg(long, global = true, env = "PINTU_URL")]
    pub url: Option<String>,
    /// The proxy in front of pintu, when it isn't on this machine: its address or network, like 10.0.0.5 or 172.16.0.0/12.
    /// Only from there pintu believes who is behind it.
    #[arg(long, global = true, env = "PINTU_PROXY", default_value = "", hide_default_value = true)]
    pub proxy: Proxies,
    /// Serve the web files from this folder while working on them.
    #[arg(long, global = true, hide = true)]
    pub dev_assets: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Start the server. The same as leaving this out.
    Run,
    /// Print the link that makes the first admin.
    SetupLink,
    /// Give someone a link to choose a new password. For when no admin can sign in.
    ResetPassword { email: String },
    /// Check that nobody changed the audit log.
    VerifyAudit,
    /// Write a copy of the database to a new file, also while pintu runs.
    Backup { file: PathBuf },
    /// Does the server answer? For Docker and the installer.
    Healthcheck,
    /// Runs SQL from stdin, for the tests and the demo. Each line is a list: the statement, and then its values.
    #[command(hide = true)]
    Sql,
}

/// A connected agent.
pub struct Link {
    pub serial: u64,
    pub tx: mpsc::UnboundedSender<ToAgent>,
}

type AccessReady = oneshot::Sender<Result<Credentials, String>>;
type StreamReady = oneshot::Sender<Result<axum::extract::ws::WebSocket, String>>;

pub struct App {
    pub opt: Options,
    pub db: Db,
    pub vault: Vault,
    settings: RwLock<Settings>,
    pub links: Mutex<HashMap<i64, Link>>,
    /// Accesses that are being made: which agent, and who waits for it.
    pub starting: Mutex<HashMap<i64, (i64, AccessReady)>>,
    /// Tunnels that wait for the agent to call back, by their one-time token: which agent, and who waits.
    pub streams: Mutex<HashMap<String, (i64, StreamReady)>>,
    /// Closes every connection of an access.
    pub stops: Mutex<HashMap<i64, watch::Sender<bool>>>,
    pub events: broadcast::Sender<()>,
    pub http: reqwest::Client,
    pub mailer: notify::Mailer,
    /// What a stranger can do, by where they are.
    pub by_ip: Limiter,
    /// Passwords for one address: from one place, and from everywhere together.
    pub by_pair: Limiter,
    pub by_email: Limiter,
    pub by_otp: Limiter,
    pub by_code: Limiter,
    pub by_ask: Limiter,
    /// People that a manager brings in, by who does it, and by that and the address.
    pub by_invite: Limiter,
    pub by_letter: Limiter,
    /// Messages of an AI assistant.
    pub by_mcp: Limiter,
}

pub type AppState = Arc<App>;

impl App {
    fn open(opt: Options) -> Result<App> {
        std::fs::create_dir_all(&opt.data).with_context(|| format!("can't make the folder {}", opt.data.display()))?;
        #[cfg(unix)]
        std::fs::set_permissions(&opt.data, std::os::unix::fs::PermissionsExt::from_mode(0o700)).with_context(|| format!("{} belongs to someone else", opt.data.display()))?;
        let vault = Vault::open(&opt.data)?;
        audit::init(&vault);
        let (db, was) = Db::open(&opt.data.join("pintu.db"), &vault.file_key(), &|probe| vault.unseal("probe", probe).is_some())?;
        let c = db.direct()?;
        // Since version 5 the end of the audit log has a mark. Only made once, or it would hide what is missing.
        if (1..5).contains(&was) {
            audit::mark_end(&c)?;
        }
        let probe: Option<String> = rusqlite::OptionalExtension::optional(c.query_row("SELECT value FROM settings WHERE key='probe'", [], |r| r.get(0)))?;
        match probe {
            Some(p) => anyhow::ensure!(vault.unseal("probe", &p).is_some(), "this is not the key that {} was made with", opt.data.join("pintu.db").display()),
            None => {
                c.execute("INSERT INTO settings(key,value) VALUES('probe',?)", [vault.seal("probe", "pintu")])?;
            }
        }
        let stored: Option<String> = rusqlite::OptionalExtension::optional(c.query_row("SELECT value FROM settings WHERE key='main'", [], |r| r.get(0)))?;
        let mut s: Settings = stored.map(|v| serde_json::from_str(&v)).transpose()?.unwrap_or_default();
        for (k, v) in s.secrets() {
            *v = vault.unseal(k, v).unwrap_or_default();
        }
        drop(c);
        Ok(App {
            opt,
            db,
            vault,
            settings: RwLock::new(s),
            links: Default::default(),
            starting: Default::default(),
            streams: Default::default(),
            stops: Default::default(),
            events: broadcast::channel(16).0,
            http: reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).build()?,
            by_ip: Limiter::new(60, Duration::from_secs(600)),
            by_pair: Limiter::new(10, Duration::from_secs(600)),
            by_email: Limiter::new(100, Duration::from_secs(600)),
            by_otp: Limiter::new(8, Duration::from_secs(600)),
            by_code: Limiter::new(20, Duration::from_secs(3600)),
            by_ask: Limiter::new(30, Duration::from_secs(3600)),
            by_invite: Limiter::new(100, Duration::from_secs(3600)),
            by_letter: Limiter::new(3, Duration::from_secs(3600)),
            by_mcp: Limiter::new(120, Duration::from_secs(60)),
            mailer: Default::default(),
        })
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    /// Keeps them, with the secrets encrypted. `by` is who changed what, for the audit log.
    pub async fn save_settings(&self, s: Settings, by: Option<(audit::Who, String)>) -> Result<(), AppError> {
        let mut sealed = s.clone();
        for (k, v) in sealed.secrets() {
            *v = self.vault.seal(k, v);
        }
        let json = serde_json::to_string(&sealed)?;
        self.db
            .write(move |c| {
                c.execute("INSERT INTO settings(key,value) VALUES('main',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [json])?;
                by.map_or(Ok(()), |(who, text)| audit::add(c, &who, "settings", audit::On::Nothing, text))
            })
            .await?;
        *self.settings.write() = s;
        Ok(())
    }

    /// The agents that are connected now.
    pub fn online(&self) -> HashSet<i64> {
        self.links.lock().keys().copied().collect()
    }

    /// Close every connection of an access.
    pub fn cut(&self, access: i64) {
        if let Some(s) = self.stops.lock().remove(&access) {
            s.send_replace(true);
        }
    }

    /// Without a slash at the end.
    pub fn base_url(&self) -> String {
        let set = self.settings.read().base_url.clone();
        let url = self.opt.url.clone().filter(|u| !u.is_empty()).or(Some(set).filter(|u| !u.is_empty()));
        url.unwrap_or_else(|| format!("http://{}", self.opt.listen.replace("0.0.0.0", "localhost").replace("[::]", "localhost"))).trim_end_matches('/').to_string()
    }

    /// Something people can see has changed.
    pub fn changed(&self) {
        let _ = self.events.send(());
    }

    /// Known only to whoever can read the key of this server, so no stranger can be the first one here.
    pub fn setup_code(&self) -> String {
        self.vault.mac("setup", "first admin")[..32].to_string()
    }

    fn setup_link(&self) -> String {
        format!("{}/setup#{}", self.base_url(), self.setup_code())
    }
}

pub async fn main(opt: Options, cmd: Option<Cmd>) -> Result<()> {
    if let Some(Cmd::Healthcheck) = cmd {
        let port = opt.listen.rsplit_once(':').map(|(_, p)| p).unwrap_or("3010");
        let host = opt.listen.rsplit_once(':').map(|(h, _)| h).filter(|h| !["", "0.0.0.0", "[::]"].contains(h)).unwrap_or("127.0.0.1");
        let r = reqwest::Client::builder().timeout(Duration::from_secs(4)).build()?.get(format!("http://{host}:{port}/health")).send().await?;
        anyhow::ensure!(r.status().is_success(), "pintu answered {}", r.status());
        return Ok(());
    }
    if !matches!(cmd, None | Some(Cmd::Run)) {
        anyhow::ensure!(opt.data.join("pintu.db").exists(), "there is no pintu.db in {}, or you may not read it. Try sudo, or say where it is with --data", opt.data.display());
    }
    anyhow::ensure!(opt.url.as_deref().is_none_or(|u| u.is_empty() || settings::plain_url(u)), "--url must look like https://pintu.example.com");
    let app = Arc::new(App::open(opt)?);
    match cmd {
        None | Some(Cmd::Run) => run(app).await,
        Some(Cmd::SetupLink) => {
            let n: i64 = app.db.direct()?.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
            anyhow::ensure!(n == 0, "this pintu already has an admin. Sign in at {}", app.base_url());
            println!("{}", app.setup_link());
            Ok(())
        }
        Some(Cmd::ResetPassword { email }) => {
            let token = app.db.write(move |c| auth::reset(c, &audit::Who { name: "command line".into(), ..Default::default() }, &email)).await.map_err(|e| anyhow::anyhow!(if matches!(e, AppError::NotFound) { "nobody here has that email".into() } else { e.to_string() }))?;
            println!("Open this link within {} days to choose a new password. It also turns off the old authenticator app.\n\n{}/join#{token}", auth::LINK_DAYS, app.base_url());
            Ok(())
        }
        Some(Cmd::VerifyAudit) => match app.db.read(audit::verify).await? {
            audit::Verdict::Good { lines, last } => {
                println!("{lines} lines, all untouched.");
                if lines > 0 {
                    println!("The last one is {lines} {last}. Keep that somewhere else, to see later that nobody put an older copy in its place.");
                }
                Ok(())
            }
            audit::Verdict::Changed(id) => anyhow::bail!("line {id} of the audit log doesn't fit. It, or the line before it, was changed or removed"),
            audit::Verdict::Cut { lines } => anyhow::bail!("lines are missing at the end of the audit log, after line {lines}"),
        },
        Some(Cmd::Backup { file }) => {
            anyhow::ensure!(!file.exists(), "{} already exists", file.display());
            pintu_client::config::write_private(&file, b"")?;
            app.db.direct()?.execute("VACUUM INTO ?", [file.to_string_lossy()])?;
            println!("Wrote {}. It is encrypted, so also keep {}, in another place: nothing else opens it.", file.display(), app.opt.data.join("pintu.key").display());
            Ok(())
        }
        Some(Cmd::Sql) => sql(&app),
        Some(Cmd::Healthcheck) => Ok(()),
    }
}

/// Everything or nothing. Answers with a line for each statement: the rows that it gave, and the number of the last new one.
fn sql(app: &App) -> Result<()> {
    use rusqlite::types::{Value, ValueRef};
    let mut c = app.db.direct()?;
    let tx = c.transaction()?;
    for line in std::io::stdin().lines() {
        let all: Vec<serde_json::Value> = serde_json::from_str(&line?)?;
        let (Some(statement), values) = (all.first().and_then(|s| s.as_str()), all.iter().skip(1)) else { anyhow::bail!("each line starts with a statement") };
        let values = values.map(|v| match v {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(b) => Value::Integer(i64::from(*b)),
            serde_json::Value::Number(n) => n.as_i64().map(Value::Integer).unwrap_or(Value::Real(n.as_f64().unwrap_or(0.0))),
            serde_json::Value::String(s) => Value::Text(s.clone()),
            other => Value::Text(other.to_string()),
        });
        let mut q = tx.prepare(statement)?;
        let n = q.column_count();
        let mut rows = q.query(rusqlite::params_from_iter(values))?;
        let mut out: Vec<Vec<serde_json::Value>> = vec![];
        while let Some(r) = rows.next()? {
            let cell = |i| -> Result<serde_json::Value> {
                Ok(match r.get_ref(i)? {
                    ValueRef::Null => serde_json::Value::Null,
                    ValueRef::Integer(n) => n.into(),
                    ValueRef::Real(n) => n.into(),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
                    ValueRef::Blob(b) => hex::encode(b).into(),
                })
            };
            out.push((0..n).map(cell).collect::<Result<_>>()?);
        }
        println!("{}", serde_json::json!({ "rows": out, "id": tx.last_insert_rowid() }));
    }
    Ok(tx.commit()?)
}

async fn run(app: AppState) -> Result<()> {
    // Nobody can be in the middle of anything now.
    app.db.write(|c| Ok(c.execute("UPDATE connections SET closed_at=opened_at WHERE closed_at IS NULL", [])?)).await?;
    let listener = tokio::net::TcpListener::bind(&app.opt.listen).await.with_context(|| format!("can't listen on {}", app.opt.listen))?;
    tracing::info!("pintu {} listens on {}", env!("CARGO_PKG_VERSION"), app.opt.listen);
    let n: i64 = app.db.direct()?.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    if n == 0 {
        tracing::info!("make the first admin here: {}", app.setup_link());
    }
    tokio::spawn(access::keep_time(app.clone()));
    tokio::spawn(slack::listen(app.clone()));
    tokio::spawn(recordings::keep_only_new(app.clone()));
    let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    // Open tunnels and event streams would keep a graceful stop waiting forever.
    let served = axum::serve(listener, service);
    tokio::select! {
        r = served => r?,
        _ = crate::stopped(true) => {}
    }
    Ok(())
}

pub fn router(app: AppState) -> Router {
    let api = Router::new()
        .route("/me", get(auth::me))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/join", post(auth::join))
        .route("/auth/join/look", post(auth::join_look))
        .route("/auth/2fa", post(auth::enroll).delete(auth::unenroll))
        .route("/auth/2fa/confirm", post(auth::enroll_confirm))
        .route("/auth/profile", put(auth::profile))
        .route("/auth/password", put(auth::password))
        .route("/auth/sessions", get(auth::sessions))
        .route("/auth/sessions/{id}", delete(auth::end_session))
        .route("/tokens", get(tokens::list).post(tokens::add))
        .route("/tokens/{id}", delete(tokens::remove))
        .route("/cli/start", post(auth::cli_start))
        .route("/cli/poll", post(auth::cli_poll))
        .route("/cli/look", post(auth::cli_look))
        .route("/cli/confirm", post(auth::cli_confirm))
        .route("/resources", get(resources::list))
        .route("/resources/{id}/deciders", get(resources::deciders))
        .route("/resources/{id}", put(resources::edit).delete(resources::remove))
        .route("/requests", get(requests::list).post(requests::create))
        .route("/requests/history", get(requests::history))
        .route("/requests/history.csv", get(requests::history_csv))
        .route("/requests/{id}", get(requests::one))
        .route("/requests/{id}/approve", post(requests::approve))
        .route("/requests/{id}/deny", post(requests::deny))
        .route("/requests/{id}/cancel", post(requests::cancel))
        .route("/requests/{id}/code", post(requests::code))
        .route("/grants", get(grants::list).post(grants::give))
        .route("/grants/{id}/revoke", post(grants::revoke))
        .route("/access", get(access::list).post(access::start))
        .route("/access/{id}/end", post(access::end))
        .route("/access/{id}/tunnel", get(tunnel::tunnel))
        .route("/recordings", get(recordings::list))
        .route("/recordings/{id}", get(recordings::get))
        .route("/recordings/{id}/cast", get(recordings::cast))
        .route("/agents", get(agents::list))
        .route("/agents/token", post(agents::token))
        .route("/agents/join", post(agents::join))
        .route("/agents/connect", get(agents::connect))
        .route("/agents/stream", get(agents::stream))
        .route("/agents/{id}", delete(agents::remove))
        .route("/rules", get(admin::rules).post(admin::add_rule))
        .route("/rules/{id}", put(admin::edit_rule).delete(admin::remove_rule))
        .route("/teams", get(people::teams).post(people::add_team))
        .route("/teams/{id}", put(people::edit_team).delete(people::remove_team))
        .route("/workspaces", get(workspaces::list).post(workspaces::add))
        .route("/workspaces/{id}", get(workspaces::one).put(workspaces::edit).delete(workspaces::remove))
        .route("/workspaces/{id}/resources", put(workspaces::things))
        .route("/workspaces/{id}/members", post(workspaces::add_members))
        .route("/workspaces/{id}/members/{user}", put(workspaces::edit_member).delete(workspaces::remove_member))
        .route("/workspaces/{id}/people", post(workspaces::add_people))
        .route("/workspaces/{id}/invites/{invite}", delete(workspaces::remove_invite))
        .route("/progress", get(workspaces::progress_of_me))
        .route("/users", get(people::users))
        .route("/users/{id}", put(people::edit_user).delete(people::remove_user))
        .route("/users/{id}/reset", post(people::reset_user))
        .route("/users/{id}/confirm", post(people::confirm_user))
        .route("/invites", get(people::invites).post(people::invite))
        .route("/invites/{id}", delete(people::remove_invite))
        .route("/settings", get(admin::settings).put(admin::save_settings))
        .route("/settings/test", post(admin::test_message))
        .route("/metrics", get(metrics::all))
        .route("/activity", get(metrics::activity))
        .route("/audit", get(admin::audit))
        .route("/audit/verify", get(admin::verify_audit))
        .route("/events", get(tunnel::events))
        .route("/slack/command", post(slack::command))
        .fallback(|| async { AppError::NotFound });
    Router::new()
        .nest("/api", api)
        .route("/mcp", get(mcp::page).post(mcp::post).fallback(mcp::only_post))
        // Programs look here for ways to sign in. There are none but a token, and the web page would only confuse them.
        .route("/.well-known/{*path}", any(|| async { AppError::NotFound }))
        .route("/health", get(|State(app): State<AppState>| async move { app.db.read(|c| Ok(c.query_row("SELECT 1", [], |_| Ok(()))?)).await.map(|_| "ok") }))
        .route("/install.sh", get(assets::installer))
        .route("/download/{file}", get(assets::download))
        .route("/static/{*path}", get(assets::serve))
        .fallback(get(assets::spa))
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(DefaultBodyLimit::max(LARGEST))
        .layer(axum::middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

const LARGEST: usize = 256 * 1024;
/// The same request, with everything in it already here.
async fn whole(req: Request) -> Result<Request, StatusCode> {
    if matches!(*req.method(), Method::GET | Method::HEAD) {
        return Ok(req);
    }
    let (head, body) = req.into_parts();
    let body = tokio::time::timeout(Duration::from_secs(30), axum::body::to_bytes(body, LARGEST)).await.map_err(|_| StatusCode::REQUEST_TIMEOUT)?;
    Ok(Request::from_parts(head, body.map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?.into()))
}

/// Checks and headers that every answer shares.
async fn guard(State(app): State<AppState>, req: Request, next: Next) -> Response {
    let h = req.headers();
    // A page of someone else must not be able to act through the browser of a signed-in person.
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok());
    let changes = !matches!(*req.method(), Method::GET | Method::HEAD) || h.contains_key(header::UPGRADE);
    if changes && h.contains_key(header::COOKIE) {
        let ours = match (get("sec-fetch-site"), get("origin")) {
            (Some(s), _) => s == "same-origin",
            (None, Some(o)) => o.split_once("://").map(|x| x.1) == get("host"),
            (None, None) => false,
        };
        if !ours {
            return AppError::no("This came from another website").into_response();
        }
    }
    let api = req.uri().path().starts_with("/api/") || req.uri().path() == "/mcp";
    // First all of it, and only then who sent it. Or someone could start a request, lose their rights, and finish it later.
    let req = match whole(req).await {
        Ok(r) => r,
        Err(status) => return status.into_response(),
    };
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    let mut set = |k: &'static str, v: &'static str| {
        h.insert(k, HeaderValue::from_static(v));
    };
    set("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'");
    set("x-content-type-options", "nosniff");
    set("x-frame-options", "DENY");
    set("referrer-policy", "no-referrer");
    set("cross-origin-opener-policy", "same-origin");
    if api {
        set("cache-control", "no-store");
    }
    if app.base_url().starts_with("https://") {
        set("strict-transport-security", "max-age=31536000");
    }
    res
}
