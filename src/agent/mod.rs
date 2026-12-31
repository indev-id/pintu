//! The guard next to your servers and databases. It calls the pintu server, never the other way around, so nothing
//! has to be opened to the internet. Only the agent knows the passwords that make accounts.

mod config;
mod files;
mod guard;
mod journal;
mod k8s;
mod logs;
mod mongo;
mod mssql;
mod mysql;
mod postgres;
mod redis;
mod relay;
mod s3;
mod sftp;
mod ssh;
mod tape;

use crate::ask;
use anyhow::{bail, ensure, Context, Result};
use clap::Subcommand;
use config::{Config, Guarded};
use futures_util::{SinkExt, StreamExt};
use pintu_core::proto::*;
use pintu_core::wire::{self, Message};
use pintu_core::now_ms;
use journal::{Entry, Journal};
use parking_lot::{Mutex, RwLock};
use ssh::Visitor;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tape::Shelf;
use tokio::sync::{mpsc, watch};

#[derive(clap::Args, Clone)]
pub struct Place {
    /// The settings of the agent.
    #[arg(long, global = true, env = "PINTU_AGENT_CONFIG")]
    config: Option<PathBuf>,
    /// Where the agent keeps its keys and what it has made.
    #[arg(long, global = true, env = "PINTU_AGENT_STATE")]
    state: Option<PathBuf>,
}

/// Where files are, and what may make keys for them.
#[derive(clap::Args, Clone, Default)]
pub struct Storage {
    /// Storage: the bucket.
    #[arg(long)]
    bucket: Option<String>,
    /// Not for r2, spaces and linode: only this folder in it, like 2026/invoices/.
    #[arg(long)]
    folder: Option<String>,
    /// s3, spaces, linode and hetzner: like eu-central-1.
    #[arg(long)]
    region: Option<String>,
    /// r2: the number of the Cloudflare account.
    #[arg(long)]
    account: Option<String>,
    /// r2: eu, us or fedramp, when the bucket was made there.
    #[arg(long)]
    jurisdiction: Option<String>,
    /// s3 and b2: the name of the key that may make others. hetzner and gcs: the access key of this agent. minio and silo: the user of this agent.
    #[arg(long)]
    key: Option<String>,
    /// Storage: its secret, password or token. Asks if you leave it out.
    #[arg(long, env = "PINTU_STORAGE_SECRET", hide_env_values = true)]
    secret: Option<String>,
    /// s3: the policy that no key can go beyond, like arn:aws:iam::123456789012:policy/pintu-boundary.
    #[arg(long)]
    boundary: Option<String>,
    /// When it is not where it usually is: what makes the keys.
    #[arg(long)]
    api: Option<String>,
    /// And what has the files. minio and silo: the address of the server, like https://files.example.com:9000.
    #[arg(long)]
    endpoint: Option<String>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Connect this machine to a pintu server, with the token from Agents → Add agent.
    Join {
        server: String,
        #[arg(long, env = "PINTU_JOIN_TOKEN", hide_env_values = true)]
        token: Option<String>,
        /// How people see this agent. The name of the machine if left out.
        #[arg(long)]
        name: Option<String>,
        /// Allow a server without https, on a network that nobody else can listen on.
        #[arg(long)]
        insecure: bool,
    },
    /// Guard a server, database, bucket, cluster, log or port. Asks for whatever you leave out.
    Add {
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// Databases: how the agent signs in to make accounts. Kubernetes: the address of its API, when this agent doesn't run in the cluster.
        #[arg(long)]
        url: Option<String>,
        /// ssh and tcp: host and port.
        #[arg(long)]
        address: Option<String>,
        /// What people can ask for, separated by commas.
        #[arg(long, value_delimiter = ',')]
        levels: Vec<String>,
        /// Logs: the files.
        #[arg(long, value_delimiter = ',')]
        files: Vec<String>,
        /// Kubernetes: where people may do something, separated by commas. "*" is the whole cluster.
        #[arg(long, value_delimiter = ',')]
        namespaces: Vec<String>,
        /// Kubernetes: a file with the authority of the cluster, when this agent doesn't run in it.
        #[arg(long)]
        ca: Option<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        tls: Option<String>,
        /// ssh: keep what people do there. Asks if you leave it out.
        #[arg(long, num_args = 0..=1, default_missing_value = "true")]
        record: Option<bool>,
        #[command(flatten)]
        storage: Box<Storage>,
        /// Add it even when the check fails.
        #[arg(long)]
        force: bool,
    },
    /// Try every resource and say what is wrong.
    Check,
    /// Let the sshd of this machine accept pintu's certificates. Needs root.
    TrustSsh {
        /// Only print the key, to set it up yourself or on another machine.
        #[arg(long)]
        print: bool,
    },
    /// Do the work. The installer sets this up as a service.
    Run,
}

/// 32 secret bytes from a file, made on first use.
fn seed(path: &Path) -> Result<[u8; 32]> {
    match std::fs::read_to_string(path) {
        Ok(s) => hex::decode(s.trim()).ok().and_then(|b| b.try_into().ok()).with_context(|| format!("{} is damaged", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let s = pintu_core::random_bytes::<32>();
            journal::write_private(path, hex::encode(s).as_bytes())?;
            Ok(s)
        }
        Err(e) => Err(e).with_context(|| format!("can't read {}", path.display())),
    }
}

pub async fn main(place: Place, cmd: Cmd) -> Result<()> {
    let config = place.config.unwrap_or_else(config::default_config);
    let state = place.state.unwrap_or_else(config::default_state);
    match cmd {
        Cmd::Join { server, token, name, insecure } => join(&config, &state, server, token, name, insecure).await,
        Cmd::Add { kind, name, url, address, levels, files, namespaces, ca, note, tls, record, storage: s, force } => {
            let given = Guarded { kind: kind.unwrap_or_default(), name: name.unwrap_or_default(), url: url.unwrap_or_default(), address: address.unwrap_or_default(), levels, files, namespaces, tls_ca: ca.unwrap_or_default(), note: note.unwrap_or_default(), tls: tls.unwrap_or_default(),
                bucket: s.bucket.unwrap_or_default(), folder: s.folder.unwrap_or_default(), region: s.region.unwrap_or_default(), account: s.account.unwrap_or_default(), jurisdiction: s.jurisdiction.unwrap_or_default(),
                key: s.key.unwrap_or_default(), secret: s.secret.unwrap_or_default(), boundary: s.boundary.unwrap_or_default(), api: s.api.unwrap_or_default(), endpoint: s.endpoint.unwrap_or_default(), ..Default::default() };
            add(&config, &state, given, record, force).await
        }
        Cmd::Check => check(&config).await,
        Cmd::TrustSsh { print } => {
            if print {
                println!("{}", ssh::authority_public(&state)?);
                return Ok(());
            }
            ssh::trust(&state)
        }
        Cmd::Run => run(config, state).await,
    }
}

async fn join(path: &Path, state: &Path, server: String, token: Option<String>, name: Option<String>, insecure: bool) -> Result<()> {
    let server = pintu_core::server_url(&server, insecure)?;
    let mut c = if path.exists() { Config::load(path)? } else { Config::default() };
    ensure!(c.id == 0, "this agent already belongs to {}. Remove \"id\" from {} to join again", c.server, path.display());
    let token = match token {
        Some(t) => t,
        None => ask::secret("Token from Agents, Add agent")?,
    };
    let host = std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).split('.').next().unwrap_or("").trim().to_lowercase()).unwrap_or_default();
    let name = name.unwrap_or(host);
    ensure!(valid_name(&name), "choose a name with small letters, digits and -, for example: --name prod-1");
    let key = seed(&state.join("agent.key"))?;
    let body = serde_json::json!({ "token": token, "name": name, "public_key": public_key(&key) });
    let joined = pintu_client::Client::new(&server, None)?.post("/agents/join", &body).await?;
    c.id = joined["id"].as_i64().context("the server gave a strange answer")?;
    // The person's own lines and comments stay as they are.
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut text = format!("# pintu agent. Add what it should guard with: pintu agent add\nserver = {}\nid = {}\nname = {}\n", toml::Value::from(server.as_str()), c.id, toml::Value::from(name.as_str()));
    if insecure {
        text += "insecure = true\n";
    }
    if let Some(i) = old.find("[[resource]]") {
        text = format!("{text}\n{}", &old[i..]);
    }
    journal::write_private(path, text.as_bytes())?;
    println!("{name} now belongs to {server}.\nNext, choose what it guards: pintu agent add");
    Ok(())
}

async fn add(path: &Path, state: &Path, mut r: Guarded, record: Option<bool>, force: bool) -> Result<()> {
    let c = if path.exists() { Config::load(path)? } else { Config::default() };
    if r.kind.is_empty() {
        r.kind = ask::line("What is it? postgres, mysql, mssql, mongodb, redis, ssh, kubernetes, logs, s3, r2, b2, spaces, linode, hetzner, gcs, minio, silo or tcp", "")?;
    }
    let kind = Kind::parse(&r.kind).with_context(|| format!("pintu doesn't know \"{}\"", r.kind))?;
    r.kind = r.kind.trim().to_ascii_lowercase();
    if !Kind::BRANDS.contains(&r.kind.as_str()) {
        r.kind = kind.as_str().into();
    }
    if r.name.is_empty() {
        r.name = ask::line("Name, as people see it, like orders-db", "")?;
    }
    ensure!(c.get(&r.name).is_none(), "there already is a resource called {}", r.name);
    match kind {
        Kind::Logs if r.files.is_empty() => r.files = split(&ask::line("Which files? Separate several with commas", "/var/log/nginx/*.log")?),
        Kind::Ssh if r.address.is_empty() => r.address = ask::usual("Address of the server", "127.0.0.1:22")?,
        Kind::Tcp if r.address.is_empty() => r.address = ask::line("Host and port", "")?,
        Kind::Postgres | Kind::Mysql | Kind::Mssql | Kind::Mongodb | Kind::Redis if r.url.is_empty() => {
            let example = match kind {
                Kind::Mysql => "mysql://pintu_admin:password@127.0.0.1/orders",
                Kind::Mssql => "mssql://pintu_admin:password@127.0.0.1/orders",
                Kind::Mongodb => "mongodb://pintu_admin:password@127.0.0.1/orders?authSource=admin",
                Kind::Redis => "redis://default:password@127.0.0.1",
                _ => "postgres://pintu_admin:password@127.0.0.1/orders",
            };
            eprintln!("How does the agent sign in to make accounts? This stays on this machine.\n  Like {example}");
            r.url = ask::secret("Address")?;
        }
        Kind::S3 => ask_storage(&mut r)?,
        Kind::Kubernetes => ask_cluster(&mut r)?,
        _ => {}
    }
    if r.levels.is_empty() {
        r.levels = match kind {
            Kind::Ssh => split(&ask::line("Which Linux users may people sign in as? Separate several with commas", "")?),
            Kind::Logs | Kind::Tcp => kind.levels().iter().map(|s| s.to_string()).collect(),
            _ => split(&ask::line(&format!("What may people ask for? Choose from {}", kind.levels().join(", ")), &kind.levels()[..2].join(","))?),
        };
    }
    if kind == Kind::Ssh {
        r.record = match record {
            Some(r) => r,
            None => ask::yes("Record what people do there, for admins to look at later?")?,
        };
        if r.record && r.host_keys.is_empty() && !r.is_local() {
            r.host_keys = vec![relay::meet(&r).await?];
            println!("{} shows this host key. Is it the right one? From now on, the agent accepts no other:\n  {}", r.name, r.host_keys[0]);
        }
    }
    r.check()?;
    match guard::check(&r).await {
        Ok(found) => {
            println!("{}: works, {found}", r.name);
            for (name, brand) in [("MariaDB", "mariadb"), ("Valkey", "valkey")] {
                if found.starts_with(name) {
                    r.kind = brand.into();
                }
            }
        }
        Err(e) if force => println!("{}: added, but: {e:#}", r.name),
        Err(e) => bail!("{e:#}\n\nNothing was added. Use --force to add it anyway"),
    }
    let mut block = String::from("\n[[resource]]\n");
    let mut put = |k: &str, v: toml::Value| block += &format!("{k} = {v}\n");
    for (k, v) in [("name", &r.name), ("kind", &r.kind), ("url", &r.url), ("address", &r.address), ("note", &r.note), ("tls", &r.tls), ("tls_ca", &r.tls_ca),
        ("bucket", &r.bucket), ("folder", &r.folder), ("region", &r.region), ("account", &r.account), ("jurisdiction", &r.jurisdiction), ("key", &r.key), ("secret", &r.secret), ("boundary", &r.boundary), ("api", &r.api), ("endpoint", &r.endpoint)] {
        if !v.is_empty() {
            put(k, v.as_str().into());
        }
    }
    put("levels", r.levels.clone().into());
    if !r.files.is_empty() {
        put("files", r.files.clone().into());
    }
    if !r.namespaces.is_empty() {
        put("namespaces", r.namespaces.clone().into());
    }
    if !r.host_keys.is_empty() {
        put("host_keys", r.host_keys.clone().into());
    }
    if r.record {
        put("record", true.into());
    }
    let old = std::fs::read_to_string(path).unwrap_or_default();
    journal::write_private(path, format!("{}\n{block}", old.trim_end()).trim_start().as_bytes())?;
    println!("A running agent picks it up within seconds.");
    if kind == Kind::Ssh {
        println!("\nThe server must accept the certificates of this agent. On this machine:\n  sudo pintu agent trust-ssh\nOn another one, add this line to a file, and name that file with TrustedUserCAKeys in its sshd_config:\n  {}", ssh::authority_public(state)?);
    }
    Ok(())
}

/// What is missing to make keys for a bucket. The secret isn't shown while it is typed.
fn ask_storage(r: &mut Guarded) -> Result<()> {
    let ask = |v: &mut String, what: &str, usual: &str| -> Result<()> {
        if v.is_empty() {
            *v = ask::line(what, usual)?;
        }
        Ok(())
    };
    ask(&mut r.bucket, "Name of the bucket", "")?;
    let secret = match r.kind.as_str() {
        "r2" => {
            ask(&mut r.account, "Number of the Cloudflare account", "")?;
            "API token with the permission Account API Tokens Write"
        }
        "spaces" => {
            ask(&mut r.region, "Region, like fra1", "")?;
            "API token that may read, make and delete Spaces keys"
        }
        "linode" => {
            ask(&mut r.region, "Region, like nl-ams", "")?;
            "Personal access token that may read and write Object Storage"
        }
        "hetzner" => {
            ask(&mut r.region, "Location: fsn1, nbg1 or hel1", "")?;
            ask(&mut r.key, "Access key of this agent", "")?;
            "Its secret key"
        }
        "gcs" => {
            ask(&mut r.key, "Access key of this agent, which begins with GOOG", "")?;
            "Its secret"
        }
        "b2" => {
            ask(&mut r.key, "keyID of the key that may make others", "")?;
            "Its applicationKey"
        }
        "minio" | "silo" => {
            ask(&mut r.endpoint, "Its address, as people reach it, like https://files.example.com:9000", "")?;
            ask(&mut r.key, "User of this agent there", "")?;
            "Password of that user"
        }
        _ => {
            ask(&mut r.region, "Region, like eu-central-1", "")?;
            ask(&mut r.key, "Access key ID of the user that may make others", "")?;
            "Its secret access key"
        }
    };
    if r.secret.is_empty() {
        eprintln!("The next one stays on this machine.");
        r.secret = ask::secret(secret)?;
    }
    Ok(())
}

/// Where the cluster is, when this agent isn't in it, and what is open there.
fn ask_cluster(r: &mut Guarded) -> Result<()> {
    if !k8s::here() {
        if r.url.is_empty() {
            r.url = ask::line("Address of its API, like https://10.0.0.5:6443", "")?;
        }
        if r.secret.is_empty() {
            eprintln!("The next one stays on this machine.");
            r.secret = ask::secret("Token of the service account of this agent")?;
        }
    }
    if r.namespaces.is_empty() {
        r.namespaces = split(&ask::line("In which namespaces? Separate several with commas", "")?);
    }
    Ok(())
}

/// Would the account of `e` not be found anymore with these settings?
fn moved(e: &Entry, now: Option<&Guarded>) -> bool {
    match (&e.place, now.map(Guarded::place)) {
        (_, None | Some(Err(_))) => true,
        // Another list of namespaces is still the same cluster, and which ones it was is written down.
        (Some(then), Some(Ok(now))) if then.kind == Kind::Kubernetes => (then.kind, &then.address, k8s::told(&then.database).1) != (now.kind, &now.address, k8s::told(&now.database).1),
        (Some(then), Some(Ok(now))) => *then != now,
        (None, _) => false,
    }
}
/// Does `e` reach something that these settings don't offer anymore?
fn outside(e: &Entry, now: Option<&Guarded>) -> bool {
    moved(e, now) || matches!((&e.place, now), (Some(p), Some(r)) if p.kind == Kind::Kubernetes && k8s::told(&p.database).0.iter().any(|n| !r.namespaces.contains(n)))
}

fn split(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

async fn check(path: &Path) -> Result<()> {
    let c = Config::load(path)?;
    ensure!(!c.resources.is_empty(), "nothing to guard yet. Start with: pintu agent add");
    let mut bad = 0;
    for r in &c.resources {
        match guard::check(r).await {
            Ok(found) => println!("  ok      {}: {found}", r.name),
            Err(e) => {
                bad += 1;
                println!("  failed  {}: {e:#}", r.name);
            }
        }
    }
    ensure!(bad == 0, "{bad} of {} don't work", c.resources.len());
    Ok(())
}

struct Agent {
    config: RwLock<Config>,
    path: PathBuf,
    state: PathBuf,
    journal: Mutex<Journal>,
    /// One thing at a time for each access, so it can't be removed while it is being made.
    locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
    /// Ends the connections of an access.
    stops: Mutex<HashMap<i64, watch::Sender<bool>>>,
    /// When to try again to remove what couldn't be removed.
    retry: Mutex<HashMap<i64, i64>>,
    out: Mutex<Option<mpsc::UnboundedSender<FromAgent>>>,
    shelf: Arc<Shelf>,
    /// Kept for as long as this program runs.
    _alone: std::fs::File,
}

/// Two agents with the same list of accounts would each write down only their own, and forget those of the other.
fn alone(state: &Path) -> Result<std::fs::File> {
    let path = state.join("lock");
    if !path.exists() {
        journal::write_private(&path, b"")?;
    }
    let f = std::fs::File::open(&path).with_context(|| format!("can't read {}", path.display()))?;
    match f.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => bail!("an agent already runs with {}. Look at it with: systemctl status pintu-agent", state.display()),
        // Some shared folders can't lock. That is no reason to guard nothing.
        Err(std::fs::TryLockError::Error(e)) => tracing::warn!("can't lock {}: {e}", path.display()),
        Ok(()) => {}
    }
    Ok(f)
}

async fn run(path: PathBuf, state: PathBuf) -> Result<()> {
    // In a cluster nobody is there to join it by hand. Afterwards it knows where it belongs, and the token is used up.
    let joined = path.exists() && Config::load(&path)?.id != 0;
    if let (false, Ok(server)) = (joined, std::env::var("PINTU_JOIN_URL")) {
        let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        join(&path, &state, server, Some(set("PINTU_JOIN_TOKEN").context("set PINTU_JOIN_TOKEN too, from Agents → Add agent")?), set("PINTU_NAME"), set("PINTU_INSECURE").is_some()).await?;
    }
    let config = Config::load(&path)?;
    ensure!(config.id != 0, "this agent doesn't belong to a server yet. Start with: pintu agent join");
    let server = pintu_core::server_url(&config.server, config.insecure)?;
    let key = seed(&state.join("agent.key"))?;
    let agent = Arc::new(Agent {
        _alone: alone(&state)?,
        journal: Mutex::new(Journal::open(state.join("accounts.json"))?),
        config: RwLock::new(config),
        shelf: Shelf::new(&state),
        path,
        state,
        locks: Default::default(),
        stops: Default::default(),
        retry: Default::default(),
        out: Default::default(),
    });
    // The settings can have changed while it was off. What they don't offer anymore ends now.
    {
        let (config, mut journal) = (agent.config.read(), agent.journal.lock());
        for e in journal.all().iter().filter(|e| (!moved(e, config.get(&e.resource)) || e.place.as_ref().is_some_and(s3::went_through)) && outside(e, config.get(&e.resource))) {
            journal.over(e.access);
        }
    }
    // Runs by itself: what has expired goes away, also while the server can't be reached.
    tokio::spawn(agent.clone().clean_up());
    tokio::spawn(agent.clone().watch_config());
    tokio::spawn(agent.clone().hand_over());
    let work = async {
        let mut wait = 1;
        loop {
            let began = std::time::Instant::now();
            match agent.clone().session(&server, &key).await {
                Ok(()) => tracing::info!("the server closed the connection"),
                Err(e) => tracing::warn!("{e:#}"),
            }
            *agent.out.lock() = None;
            wait = if began.elapsed() > Duration::from_secs(60) { 1 } else { (wait * 2).min(30) };
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
    };
    tokio::select! { _ = work => {}, _ = crate::stopped(true) => {} }
    Ok(())
}

impl Agent {
    async fn session(self: Arc<Self>, server: &str, key: &[u8; 32]) -> Result<()> {
        let ws = wire::connect(server, "/api/agents/connect", &[]).await?;
        let (mut tx, mut rx) = ws.split();
        let (out, mut outbox) = mpsc::unbounded_channel::<FromAgent>();
        let mut ping = tokio::time::interval(wire::PING_EVERY);
        let mut heard = std::time::Instant::now();
        loop {
            tokio::select! {
                m = rx.next() => {
                    let Some(m) = m else { return Ok(()) };
                    heard = std::time::Instant::now();
                    let text = match m? { Message::Text(t) => t, Message::Close(_) => return Ok(()), _ => continue };
                    match serde_json::from_str::<ToAgent>(&text) {
                        Ok(ToAgent::Challenge { nonce }) => {
                            let (id, resources) = { let c = self.config.read(); (c.id, c.public()) };
                            let hello = FromAgent::Hello { agent: id, signature: sign(key, &challenge_text(id, &nonce)), protocol: VERSION, version: env!("CARGO_PKG_VERSION").into(), resources };
                            tx.send(Message::Text(serde_json::to_string(&hello)?.into())).await?;
                        }
                        Ok(ToAgent::Refused { reason }) => bail!("the server refuses this agent: {reason}"),
                        Ok(ToAgent::Welcome { active }) => {
                            tracing::info!("connected to {server}, guarding {} resources", self.config.read().resources.len());
                            *self.out.lock() = Some(out.clone());
                            let mine: Vec<i64> = self.journal.lock().all().iter().map(|e| e.access).collect();
                            for access in mine.iter().filter(|a| !active.contains(a)).chain(active.iter().filter(|a| !mine.contains(a))) {
                                tokio::spawn(self.clone().end(*access));
                            }
                            self.shelf.finished.notify_one();
                        }
                        Ok(ToAgent::Start(s)) => {
                            // Locked before anything else is read, so an End that follows waits for it.
                            let lock = self.lock(s.access).try_lock_owned();
                            let me = self.clone();
                            tokio::spawn(async move {
                                let access = s.access;
                                let answer = match lock {
                                    Ok(_held) => me.start(s).await,
                                    Err(_) => Err(anyhow::anyhow!("this access is already being worked on")),
                                };
                                me.tell(match answer {
                                    Ok(c) => FromAgent::Started { access, credentials: Some(c), error: String::new() },
                                    Err(e) => { tracing::warn!("access {access}: {e:#}"); FromAgent::Started { access, credentials: None, error: format!("{e:#}") } }
                                });
                            });
                        }
                        Ok(ToAgent::End { access }) => { tokio::spawn(self.clone().end(access)); }
                        Ok(ToAgent::Open { access, token, logs }) => {
                            let (me, server) = (self.clone(), server.to_string());
                            tokio::spawn(async move {
                                if let Err(e) = me.open(&server, access, &token, logs).await {
                                    me.tell(FromAgent::NoStream { token, error: format!("{e:#}") });
                                }
                            });
                        }
                        Ok(ToAgent::Send { key, token }) => {
                            let (me, server) = (self.clone(), server.to_string());
                            tokio::spawn(async move {
                                if let Err(e) = me.send(&server, &key, &token).await {
                                    tracing::warn!("the recording {key} stays here for now: {e:#}");
                                    me.tell(FromAgent::NoStream { token, error: format!("{e:#}") });
                                }
                            });
                        }
                        Ok(ToAgent::Kept { key }) => self.shelf.remove(&key),
                        Err(e) => tracing::warn!("the server said something this version doesn't understand: {e}"),
                    }
                }
                Some(m) = outbox.recv() => tx.send(Message::Text(serde_json::to_string(&m)?.into())).await?,
                _ = ping.tick() => {
                    ensure!(heard.elapsed() < wire::PING_EVERY * 3, "the server went silent");
                    tx.send(Message::Ping(Default::default())).await?;
                }
            }
        }
    }

    fn tell(&self, m: FromAgent) {
        if let Some(out) = &*self.out.lock() {
            let _ = out.send(m);
        }
    }

    fn lock(&self, access: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().entry(access).or_default().clone()
    }

    async fn start(&self, s: Start) -> Result<Credentials> {
        let (r, prefix) = {
            let c = self.config.read();
            (c.get(&s.resource).with_context(|| format!("this agent doesn't guard {}", s.resource))?.clone(), c.prefix.clone())
        };
        // The server asks, but what is allowed is written here.
        ensure!(r.levels.contains(&s.level), "{} doesn't offer \"{}\"", r.name, s.level);
        ensure!(s.expires_at > now_ms(), "this access is already over");
        ensure!(s.expires_at <= now_ms() + r.longest() * 60_000 + 60_000, "{} allows {} at most", r.name, pintu_core::fmt_minutes(r.longest()));
        ensure!(self.journal.lock().get(s.access).is_none(), "this access was already used");
        let account = guard::account_name(&prefix, &s.handle, &s.level, s.access);
        // What couldn't be removed later isn't made.
        ensure!(!r.kind()?.has_accounts() || guard::is_ours(&account, s.access), "\"{account}\" can't be the name of an account");
        let key = s3::key_id(&r);
        self.journal.lock().add(Entry { access: s.access, resource: r.name.clone(), account: account.clone(), level: s.level.clone(), expires_at: s.expires_at, key: key.clone(), place: Some(r.place()?), visitor: r.record.then(|| Visitor::new(&s)) })?;
        match guard::create(&r, &s, &account, &key, &self.state).await {
            Ok(c) => {
                self.stops.lock().insert(s.access, watch::channel(false).0);
                tracing::info!("access {}: {} on {} for {}", s.access, s.level, r.name, s.email);
                Ok(c)
            }
            Err(e) => {
                if e.is::<guard::Taken>() {
                    self.journal.lock().remove(s.access)?;
                    return Err(e);
                }
                // It may have been made halfway. After waiting in vain it can even appear later, so then look again.
                let late = guard::is_late(&e);
                let gone = guard::remove(&r, &account, &key, s.access).await.is_ok();
                if gone && !late {
                    self.journal.lock().remove(s.access)?;
                } else {
                    self.retry.lock().insert(s.access, now_ms() + if gone { 60_000 } else { 5_000 });
                    self.journal.lock().over(s.access);
                }
                Err(e)
            }
        }
    }

    async fn end(self: Arc<Self>, access: i64) {
        if let Some(stop) = self.stops.lock().remove(&access) {
            stop.send_replace(true);
        }
        let lock = self.lock(access);
        let _held = lock.lock().await;
        // Also one that was only just made.
        if let Some(stop) = self.stops.lock().remove(&access) {
            stop.send_replace(true);
        }
        let entry = self.journal.lock().get(access).cloned();
        let error = match entry {
            None => String::new(),
            Some(e) => match self.take_away(&e).await {
                Ok(()) => {
                    tracing::info!("access {access}: ended, {} is gone", e.account);
                    self.retry.lock().remove(&access);
                    String::new()
                }
                Err(x) => {
                    tracing::error!("access {access}: {} could not be removed: {x:#}", e.account);
                    self.retry.lock().insert(access, now_ms() + 30_000);
                    format!("{x:#}")
                }
            },
        };
        // And one that began while the account was still there.
        if let Some(stop) = self.stops.lock().remove(&access) {
            stop.send_replace(true);
        }
        if error.is_empty() {
            self.locks.lock().remove(&access);
        }
        self.tell(FromAgent::Ended { access, error });
    }

    async fn take_away(&self, e: &Entry) -> Result<()> {
        self.journal.lock().over(e.access);
        if e.place.as_ref().is_none_or(|p| p.kind.has_accounts() && !s3::went_through(p)) {
            let r = self.config.read().get(&e.resource).cloned();
            let mut r = r.with_context(|| format!("{} is no longer in the settings, so its account {} can't be removed. Put it back for a moment", e.resource, e.account))?;
            ensure!(!moved(e, Some(&r)), "{} leads somewhere else now, so its account {} can't be removed. Set it back for a moment", e.resource, e.account);
            if let Some(p) = e.place.as_ref().filter(|p| p.kind == Kind::Kubernetes) {
                r.namespaces = k8s::told(&p.database).0;
            }
            guard::remove(&r, &e.account, &e.key, e.access).await?;
        }
        self.journal.lock().remove(e.access)
    }

    async fn clean_up(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            let now = now_ms();
            let due: Vec<i64> = {
                let retry = self.retry.lock();
                self.journal.lock().all().iter().filter(|e| e.expires_at <= now && retry.get(&e.access).is_none_or(|t| *t <= now)).map(|e| e.access).collect()
            };
            for access in due {
                // Not again before this try is over.
                self.retry.lock().insert(access, now + 60_000);
                tokio::spawn(self.clone().end(access));
            }
        }
    }

    async fn watch_config(self: Arc<Self>) {
        let when = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let mut last = when(&self.path);
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let now = when(&self.path);
            if now == last || now.is_none() {
                continue;
            }
            last = now;
            match Config::load(&self.path) {
                Ok(c) => {
                    let resources = c.public();
                    // What is in use at a place that goes away ends now, while its address is still known.
                    let going: Vec<Entry> = self.journal.lock().all().into_iter().filter(|e| outside(e, c.get(&e.resource))).collect();
                    futures_util::future::join_all(going.iter().map(|e| self.clone().end(e.access))).await;
                    {
                        let mut own = self.config.write();
                        // Who it is and where it belongs only change with a restart.
                        *own = Config { server: own.server.clone(), id: own.id, name: own.name.clone(), insecure: own.insecure, prefix: own.prefix.clone(), resources: c.resources };
                    }
                    tracing::info!("new settings, guarding {} resources", resources.len());
                    self.tell(FromAgent::Resources { resources });
                }
                Err(e) => tracing::error!("the new settings are not used: {e:#}"),
            }
        }
    }

    /// Tells the server about every recording that it doesn't have yet, until it has them.
    async fn hand_over(self: Arc<Self>) {
        loop {
            let _ = tokio::time::timeout(Duration::from_secs(600), self.shelf.finished.notified()).await;
            let shelf = self.shelf.clone();
            for r in tokio::task::spawn_blocking(move || shelf.waiting()).await.unwrap_or_default() {
                self.tell(FromAgent::Recorded(r));
            }
        }
    }

    async fn send(&self, server: &str, key: &str, token: &str) -> Result<()> {
        let (shelf, k) = (self.shelf.clone(), key.to_string());
        let packed = tokio::task::spawn_blocking(move || shelf.packed(&k)).await??;
        let mut ws = wire::connect(server, "/api/agents/stream", &[("x-pintu-stream", token.to_string())]).await?;
        for part in packed.chunks(64 * 1024) {
            ws.send(Message::Binary(part.to_vec().into())).await?;
        }
        ws.close(None).await?;
        // The server closes too when it has everything.
        while let Some(Ok(_)) = ws.next().await {}
        Ok(())
    }

    /// Someone connects. The agent looks by itself whether that access is still alive.
    async fn open(&self, server: &str, access: i64, token: &str, options: LogOptions) -> Result<()> {
        // First ask to be told of the end, and only then look. The other way round it could end in between, and nobody would say so.
        let mut stop = self.stops.lock().entry(access).or_insert_with(|| watch::channel(false).0).subscribe();
        let e = self.journal.lock().get(access).cloned().filter(|e| e.expires_at > now_ms());
        let Some(e) = e else {
            self.stops.lock().remove(&access);
            bail!("this access is over");
        };
        let r = self.config.read().get(&e.resource).cloned().context("this resource is gone")?;
        ensure!(!outside(&e, Some(&r)), "the settings of {} have changed, so this access is over", e.resource);
        let headers = [("x-pintu-stream", token.to_string())];
        let left = Duration::from_millis((e.expires_at - now_ms()).max(0) as u64);
        let work = async {
            if r.kind()? == Kind::Logs {
                logs::stream(&r, options, wire::connect(server, "/api/agents/stream", &headers).await?).await;
            } else if let Some(who) = e.visitor {
                let inside = relay::enter(&r, &who, access, &self.state).await?;
                let ws = wire::connect(server, "/api/agents/stream", &headers).await?;
                let (person, mine) = tokio::io::duplex(64 * 1024);
                // Either one being over ends the other. What was still on its way out gets there first.
                let (_, over) = tokio::join!(wire::join(ws, person), relay::run(mine, inside, &r.name, who, access, &self.state, self.shelf.clone()));
                if let Err(e) = over {
                    tracing::warn!("access {access}: {e:#}");
                }
            } else if s3::through(&r) {
                let ws = wire::connect(server, "/api/agents/stream", &headers).await?;
                let (person, mine) = tokio::io::duplex(256 * 1024);
                let (_, over) = tokio::join!(wire::join(ws, person), files::serve(mine, &r, &e, &self.state));
                over?;
            } else {
                let target = guard::dial(&r).await?;
                wire::join(wire::connect(server, "/api/agents/stream", &headers).await?, target).await;
            }
            Ok(())
        };
        tokio::select! {
            done = work => done,
            _ = stop.wait_for(|s| *s) => Ok(()),
            _ = tokio::time::sleep(left) => Ok(()),
        }
    }
}
