//! What people type on their own computer.

use crate::ask;
use anyhow::{bail, ensure, Context, Result};
use clap::Subcommand;
use pintu_client::{config, keys, login, refused, Client};
use pintu_core::proto::LogOptions;
use pintu_core::{fmt_minutes, now_ms, parse_minutes};
use serde_json::{json, Value};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

#[derive(Subcommand)]
pub enum Cmd {
    /// Sign in to your pintu server. You confirm it in the browser.
    Login {
        server: String,
        /// Allow a server without https, on a network that nobody else can listen on.
        #[arg(long)]
        insecure: bool,
    },
    /// Sign out on this computer.
    Logout,
    /// Who you are signed in as.
    Whoami,
    /// What there is, and what you have access to.
    #[command(visible_alias = "ls")]
    List {
        #[arg(long)]
        json: bool,
    },
    /// Ask for access.
    #[command(visible_alias = "ask")]
    Request {
        /// The name, as `pintu list` shows it.
        resource: String,
        /// Like read or write. For a server, the Linux user.
        level: Option<String>,
        /// For how long: 30m, 2h, 3d.
        #[arg(long = "for", value_name = "TIME")]
        time: Option<String>,
        /// Without an end, where the rules allow it.
        #[arg(long, conflicts_with = "time")]
        permanent: bool,
        /// Why you need it. Whoever decides reads it.
        #[arg(long)]
        reason: Option<String>,
        /// Stay until someone decided.
        #[arg(long)]
        wait: bool,
    },
    /// Your requests, and the ones that wait for you.
    Requests {
        #[arg(long)]
        json: bool,
    },
    /// Enter the code that an approver gave you.
    Code { request: i64, code: String },
    /// Say yes to a request.
    Approve {
        request: i64,
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Say no to a request.
    Deny {
        request: i64,
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Open a database or port on this computer, for the program you already use.
    #[command(visible_alias = "tunnel")]
    Connect {
        resource: String,
        /// Which of your accesses, when you have several.
        #[arg(long)]
        level: Option<String>,
        /// The port on this computer.
        #[arg(long)]
        port: Option<u16>,
        /// For programs: print everything as JSON, then keep the tunnel open.
        #[arg(long)]
        json: bool,
        /// A program to start with the access, like: pintu connect orders-db -- psql
        #[arg(last = true)]
        run: Vec<String>,
    },
    /// Sign in to a server.
    Ssh {
        /// The name of the server, or user@name.
        resource: String,
        /// Only open the tunnel and show the settings, for scp, an editor or another program.
        #[arg(long)]
        tunnel: bool,
        #[arg(long)]
        port: Option<u16>,
        /// A command to run there, or more options for ssh.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Read a log.
    Logs {
        resource: String,
        /// Which file, when there are several.
        file: Option<String>,
        /// Keep going as the log grows.
        #[arg(short, long)]
        follow: bool,
        /// How many lines from the end.
        #[arg(short = 'n', long, default_value_t = 100)]
        lines: u32,
    },
    /// What you are using right now.
    Access,
    /// Stop using something. Its account is gone right after.
    End { access: i64 },
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
/// Names and reasons come from other people. A terminal must not obey what is in them.
fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn until(v: &Value) -> String {
    match v.as_i64() {
        Some(t) => format!("{} left", fmt_minutes(((t - now_ms()) / 60_000).max(1))),
        None => "no end".into(),
    }
}

/// Do something, and ask for the one-time code if the server wants one.
async fn confirmed<F, Fut>(c: &Client, f: F) -> Result<Value>
where
    F: Fn(Client) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    let mut r = f(c.clone()).await;
    if let Ok(code) = std::env::var("PINTU_OTP") {
        return match r {
            Err(e) if refused(&e, "otp") => f(c.with_otp(&code)).await,
            r => r,
        };
    }
    let mut first = true;
    for _ in 0..4 {
        match r {
            Err(e) if refused(&e, "otp") => {
                if !first {
                    eprintln!("{e}");
                }
                first = false;
                let code = ask::line("Code from your authenticator app", "")?;
                ensure!(!code.is_empty(), "stopped");
                r = f(c.with_otp(&code)).await;
            }
            r => return r,
        }
    }
    r
}

pub async fn main(cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::Login { server, insecure } => {
            let host = std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "a computer".into());
            let p = login(&server, insecure, &host).await?;
            println!("Open  {}\nEnter {}\n", p.url, p.code);
            open(&p.url);
            println!("Waiting for you to confirm it there…");
            println!("Signed in as {}. Next: pintu list", p.wait().await?.email);
        }
        Cmd::Logout => {
            if let Ok(c) = Client::saved() {
                let _ = c.post("/auth/logout", &json!({})).await;
            }
            config::forget()?;
            println!("Signed out.");
        }
        Cmd::Whoami => {
            let me = Client::saved()?.get("/me").await?;
            ensure!(me["user"].is_object(), "you are signed out. Sign in again with: pintu login");
            println!("{} <{}>, {} at {}", plain(text(&me["user"], "name")), text(&me["user"], "email"), text(&me["user"], "role"), config::load()?.server);
        }
        Cmd::List { json } => {
            let r = Client::saved()?.get("/resources").await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(0);
            }
            if list(&r).is_empty() {
                println!("There is nothing to ask for yet.");
            }
            let rows = list(&r).iter().filter(|x| x["gone"] != true).map(|x| {
                let levels: Vec<&str> = list(&x["levels"]).iter().map(|l| text(l, "name")).collect();
                let have: Vec<String> = list(&x["grants"]).iter().map(|g| format!("{} ({})", text(g, "level"), until(&g["expires_at"]))).collect();
                vec![text(x, "name").into(), text(x, "kind").into(), levels.join(", "), if x["online"] == true { have.join(", ") } else { "not connected".into() }, plain(text(x, "note"))]
            });
            table(["NAME", "KIND", "LEVELS", "YOU HAVE", "NOTE"], rows.collect());
        }
        Cmd::Request { resource, level, time, permanent, reason, wait } => return request(resource, level, time, permanent, reason, wait).await,
        Cmd::Requests { json } => {
            let c = Client::saved()?;
            let (todo, mine) = tokio::try_join!(c.get("/requests?scope=todo"), c.get("/requests?scope=mine"))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&json!({ "todo": todo, "mine": mine }))?);
                return Ok(0);
            }
            let what = |r: &Value| format!("{} on {}", text(r, "level"), text(&r["resource"], "name"));
            let time = |r: &Value| r["minutes"].as_i64().map(fmt_minutes).unwrap_or_else(|| "no end".into());
            if !list(&todo).is_empty() {
                println!("Waiting for you:\n");
                table(["ID", "WHO", "WHAT", "TIME", "REASON"], list(&todo).iter().map(|r| vec![r["id"].to_string(), plain(text(&r["user"], "name")), what(r), time(r), plain(text(r, "reason"))]).collect());
                println!("\nDecide with: pintu approve ID, or pintu deny ID\n");
            }
            if list(&mine).is_empty() {
                println!("You have not asked for anything yet.");
            } else {
                println!("Yours:\n");
                table(["ID", "WHAT", "TIME", "STATUS", "WAITS FOR"], list(&mine).iter().take(20).map(|r| vec![r["id"].to_string(), what(r), time(r), text(r, "status").into(), waits(r)]).collect());
            }
        }
        Cmd::Code { request, code } => {
            let r = Client::saved()?.post(&format!("/requests/{request}/code"), &json!({ "code": code })).await?;
            println!("{}", if r["approved"] == true { "Approved. You have access now." } else { "That counts as one approval. More are needed." });
        }
        Cmd::Approve { request, note } => {
            let c = Client::saved()?;
            let r = c.get(&format!("/requests/{request}")).await?;
            println!(
                "{} <{}> asks for {} on {}, {}.{}",
                plain(text(&r["user"], "name")),
                text(&r["user"], "email"),
                text(&r, "level"),
                text(&r["resource"], "name"),
                r["minutes"].as_i64().map(|m| format!("for {}", fmt_minutes(m))).unwrap_or_else(|| "without an end".into()),
                if text(&r, "reason").is_empty() { String::new() } else { format!("\nReason: {}", plain(text(&r, "reason"))) }
            );
            let r = confirmed(&c, |c| {
                let body = json!({ "note": note });
                async move { c.post(&format!("/requests/{request}/approve"), &body).await }
            })
            .await?;
            println!("{}", if r["status"] == "approved" { "Approved.".into() } else { format!("Your yes counts. Now it waits for {}.", waits(&r)) });
        }
        Cmd::Deny { request, note } => {
            Client::saved()?.post(&format!("/requests/{request}/deny"), &json!({ "note": note })).await?;
            println!("Denied.");
        }
        Cmd::Connect { resource, level, port, json, run } => return connect(resource, level, port, json, run).await,
        Cmd::Ssh { resource, tunnel, port, args } => return ssh(resource, tunnel, port, args).await,
        Cmd::Logs { resource, file, follow, lines } => {
            let c = Client::saved()?;
            let g = grant(&c, &resource, None, Some("logs")).await?;
            let a = confirmed(&c, |c| {
                let id = g.0;
                async move { c.start(id, "").await }
            })
            .await?;
            let id = a["id"].as_i64().context("the server gave a strange answer")?;
            let o = LogOptions { file: file.unwrap_or_default(), lines, follow };
            let screen = std::io::IsTerminal::is_terminal(&std::io::stdout());
            let mut last = 0;
            let write = async |b: &[u8]| {
                let mut out = tokio::io::stdout();
                if screen { out.write_all(&harmless(b, &mut last)).await? } else { out.write_all(b).await? }
                out.flush().await
            };
            let stopped = crate::stopped(true);
            let r = tokio::select! {
                r = c.logs(id, &o, write) => r,
                _ = stopped => Ok(()),
            };
            finish(&c, id).await;
            r?;
        }
        Cmd::Access => {
            let r = Client::saved()?.get("/access?scope=mine").await?;
            if list(&r).is_empty() {
                println!("You are not using anything right now.");
                return Ok(0);
            }
            table(["ID", "WHAT", "ACCOUNT", "TIME", "STATUS"], list(&r).iter().map(|a| vec![a["id"].to_string(), format!("{} on {}", text(a, "level"), text(&a["resource"], "name")), text(a, "account").into(), until(&a["expires_at"]), text(a, "status").into()]).collect());
        }
        Cmd::End { access } => {
            Client::saved()?.end(access).await?;
            println!("Ended.");
        }
    }
    Ok(0)
}

fn waits(r: &Value) -> String {
    plain(&list(&r["waiting_for"]).iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" and "))
}

fn table<const N: usize>(head: [&str; N], rows: Vec<Vec<String>>) {
    let mut w = head.map(|h| h.chars().count());
    for r in &rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(c.chars().count());
        }
    }
    let line = |cells: Vec<&str>| {
        let mut s = String::new();
        for (i, c) in cells.iter().enumerate() {
            s += c;
            s += &" ".repeat(w[i] + 2 - c.chars().count());
        }
        println!("{}", s.trim_end());
    };
    if !rows.is_empty() {
        line(head.to_vec());
    }
    rows.iter().for_each(|r| line(r.iter().map(String::as_str).collect()));
}

/// Show a page in the browser, if there is one.
fn open(url: &str) {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let mut c = Command::new("open");
    #[cfg(windows)]
    let mut c = Command::new("explorer");
    #[cfg(not(any(target_os = "macos", windows)))]
    let mut c = Command::new("xdg-open");
    if std::env::var_os("SSH_CONNECTION").is_none() && std::env::var_os("PINTU_NO_BROWSER").is_none() {
        let _ = c.arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

async fn request(resource: String, level: Option<String>, time: Option<String>, permanent: bool, reason: Option<String>, wait: bool) -> Result<i32> {
    let c = Client::saved()?;
    let all = c.get("/resources").await?;
    let r = list(&all).iter().find(|r| text(r, "name").eq_ignore_ascii_case(&resource) && r["gone"] != true).with_context(|| format!("there is no {resource} here. See: pintu list"))?;
    let levels: Vec<&str> = list(&r["levels"]).iter().map(|l| text(l, "name")).collect();
    let level = match level {
        Some(l) => l,
        None if levels.len() == 1 => levels[0].to_string(),
        None => ask::line(&format!("Which level? {}", levels.join(", ")), levels.first().unwrap_or(&""))?,
    };
    let minutes = if permanent {
        None
    } else {
        let t = match time {
            Some(t) => t,
            None => ask::line("For how long?", "2h")?,
        };
        Some(parse_minutes(&t).with_context(|| format!("\"{t}\" is not a time. Say it like 30m, 2h or 3d"))?)
    };
    let reason = match reason {
        Some(r) => r,
        // Nobody has to say it, so a script isn't held up by it either.
        None if std::io::IsTerminal::is_terminal(&std::io::stdin()) => ask::line("Why do you need it? (optional)", "")?,
        None => String::new(),
    };
    let q = c.post("/requests", &json!({ "resource": r["id"], "level": level, "minutes": minutes, "permanent": permanent, "reason": reason })).await?;
    let id = q["id"].as_i64().context("the server gave a strange answer")?;
    let use_it = match text(r, "kind") {
        "ssh" => format!("pintu ssh {}", text(r, "name")),
        "logs" => format!("pintu logs {}", text(r, "name")),
        _ => format!("pintu connect {}", text(r, "name")),
    };
    if r["recorded"] == true {
        println!("What you do there is recorded.");
    }
    if q["status"] == "approved" {
        println!("You have access. Use it with: {use_it}");
        return Ok(0);
    }
    println!("Asked, as request {id}. It waits for {}.", waits(&q));
    if q["code"] == true {
        println!("They got a code by Slack or email. Ask them for it.");
        if wait || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            println!("Enter it with: pintu code {id} CODE");
        } else {
            loop {
                let code = ask::line("Code, or nothing to do it later", "")?;
                if code.is_empty() {
                    println!("Later: pintu code {id} CODE");
                    return Ok(0);
                }
                match c.post(&format!("/requests/{id}/code"), &json!({ "code": code })).await {
                    Ok(r) if r["approved"] == true => {
                        println!("You have access. Use it with: {use_it}");
                        return Ok(0);
                    }
                    Ok(_) => println!("That counts. Now it waits for {}.", waits(&c.get(&format!("/requests/{id}")).await?)),
                    Err(e) => {
                        eprintln!("pintu: {e:#}");
                        let now = c.get(&format!("/requests/{id}")).await?;
                        if now["code"] != true {
                            return Ok(if now["status"] == "approved" { 0 } else { 1 });
                        }
                    }
                }
            }
        }
    }
    if !wait {
        return Ok(0);
    }
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        match text(&c.get(&format!("/requests/{id}")).await?, "status") {
            "pending" => {}
            "approved" => {
                println!("You have access. Use it with: {use_it}");
                return Ok(0);
            }
            s => bail!("the request was {s}"),
        }
    }
}

/// The grant to use: number, level, resource, kind.
async fn grant(c: &Client, resource: &str, level: Option<&str>, kind: Option<&str>) -> Result<(i64, String, String, String)> {
    let (g, level, name, kind, _) = grant_of(c, resource, level, kind).await?;
    Ok((g, level, name, kind))
}
/// The same, and what it is exactly: a kind like s3 has many brands.
async fn grant_of(c: &Client, resource: &str, level: Option<&str>, kind: Option<&str>) -> Result<(i64, String, String, String, String)> {
    let all = c.get("/resources").await?;
    let r = list(&all).iter().find(|r| text(r, "name").eq_ignore_ascii_case(resource) && r["gone"] != true).with_context(|| format!("there is no {resource} here. See: pintu list"))?;
    let (name, is) = (text(r, "name"), text(r, "kind"));
    match (kind, is) {
        (None, "ssh") => bail!("{name} is a server. Use: pintu ssh {name}"),
        (None, "logs") => bail!("{name} is a log. Use: pintu logs {name}"),
        (Some(k), is) if k != is => bail!("{name} is not one of those, but {is}. Use: pintu connect {name}"),
        _ => {}
    }
    let fits: Vec<&Value> = list(&r["grants"]).iter().filter(|g| level.is_none_or(|l| l == text(g, "level"))).collect();
    let mut levels: Vec<&str> = fits.iter().map(|g| text(g, "level")).collect();
    levels.dedup();
    match levels.as_slice() {
        [] => bail!("you have no access to {name}{}. Ask for it with: pintu request {name}", level.map(|l| format!(" as {l}")).unwrap_or_default()),
        [_] => {}
        many => bail!("you have several: {}. Choose one with {}", many.join(", "), if is == "ssh" { format!("pintu ssh {}@{name}", many[0]) } else { format!("--level {}", many[0]) }),
    }
    // The one that lasts longest.
    let g = fits.iter().max_by_key(|g| g["expires_at"].as_i64().unwrap_or(i64::MAX)).context("no access")?;
    Ok((g["id"].as_i64().unwrap_or(0), text(g, "level").into(), name.into(), is.into(), text(r, "brand").into()))
}

/// Give the access back right away instead of letting it run out.
async fn finish(c: &Client, id: i64) {
    if let Err(e) = c.end(id).await {
        eprintln!("pintu: could not end the access early, so it ends by itself: {e:#}");
    }
}

/// Like println, but goes on when nobody reads it. There is an account to clean up afterwards.
macro_rules! tell {
    ($($x:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($x)*);
    }};
}

/// What a program ended with. One that was stopped by a signal has no code, so it gets the one that shells use.
fn code(s: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(n) = std::os::unix::process::ExitStatusExt::signal(&s) {
        return 128 + n;
    }
    s.code().unwrap_or(1)
}

/// Anyone who can get a line into a log could steer the terminal of whoever reads it. So what a terminal would obey is
/// shown instead. `last` is the byte before these.
fn harmless(b: &[u8], last: &mut u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    for &x in b {
        match x {
            b'\n' | b'\t' => out.push(x),
            0..0x20 | 0x7f => out.push(b'?'),
            // The same commands once more, as two bytes of UTF-8.
            0x80..0xa0 if *last == 0xc2 => out.push(0xbf),
            _ => out.push(x),
        }
        *last = x;
    }
    out
}

fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn address(kind: &str, port: u16, user: &str, pass: &str, db: &str) -> String {
    let (at, db) = (format!("{user}:{pass}@127.0.0.1:{port}"), percent(db));
    match kind {
        "postgres" => format!("postgresql://{at}/{db}"),
        "mysql" => format!("mysql://{at}/{db}"),
        // The certificate is made for the name of the server, and not for this computer. Up to there it is the tunnel that is locked.
        "mssql" => format!("sqlserver://{at}?database={db}&encrypt=true&trustServerCertificate=true"),
        "mongodb" => format!("mongodb://{at}/{db}?authSource={db}&directConnection=true"),
        "redis" => format!("redis://{at}"),
        "kubernetes" => format!("https://127.0.0.1:{port}"),
        _ => format!("127.0.0.1:{port}"),
    }
}

async fn listen(port: Option<u16>, usual: u16) -> Result<TcpListener> {
    if let Some(p) = port {
        return TcpListener::bind(("127.0.0.1", p)).await.with_context(|| format!("port {p} is taken on this computer"));
    }
    // The same port every time, so a saved connection keeps working. Not the usual one, where a local database may be.
    if usual > 0 {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", usual + 10_000)).await {
            return Ok(l);
        }
    }
    Ok(TcpListener::bind("127.0.0.1:0").await?)
}

fn trouble(why: String) {
    eprintln!("pintu: {}", plain(&why));
}

/// A key for a bucket. Mostly people reach the provider by themselves, and there is no tunnel. With `local` they go through
/// the agent instead, and the address is on this computer.
async fn storage(c: Client, (g, level, name, kind): (i64, String, String, String), local: Option<TcpListener>, as_json: bool, run: Vec<String>) -> Result<i32> {
    let here = local.as_ref().map(|l| l.local_addr()).transpose()?.map(|a| format!("http://{a}"));
    let a = confirmed(&c, |c| async move { c.start(g, "").await }).await?;
    let id = a["id"].as_i64().context("the server gave a strange answer")?;
    let cr = &a["credentials"];
    let (key, secret, endpoint, region, bucket, folder) = (text(cr, "access_key"), text(cr, "password"), here.as_deref().unwrap_or(text(cr, "endpoint")), text(cr, "region"), text(cr, "database"), text(cr, "folder"));
    let url = format!("s3://{bucket}/{folder}");
    let end = a["expires_at"].as_i64().unwrap_or(0);
    let stopped = crate::stopped(run.is_empty());
    let work = async {
        if !run.is_empty() {
            let fill = |s: &String| s.replace("{url}", &url).replace("{bucket}", bucket).replace("{folder}", folder).replace("{endpoint}", endpoint).replace("{region}", region);
            let mut cmd = tokio::process::Command::new(&run[0]);
            cmd.args(run[1..].iter().map(fill)).env("PINTU_URL", &url).env("PINTU_BUCKET", bucket).env("PINTU_FOLDER", folder);
            // What the programs of AWS and many others read by themselves.
            cmd.env("AWS_ACCESS_KEY_ID", key).env("AWS_SECRET_ACCESS_KEY", secret).env("AWS_REGION", region).env("AWS_DEFAULT_REGION", region).env("AWS_ENDPOINT_URL_S3", endpoint);
            if here.is_some() {
                // The files are at this computer, and not behind the proxy of the office.
                for name in ["NO_PROXY", "no_proxy"] {
                    let now = std::env::var(name).unwrap_or_default();
                    cmd.env(name, if now.is_empty() { "127.0.0.1".into() } else { format!("{now},127.0.0.1") });
                }
            }
            // These would win over the key.
            for other in ["AWS_SESSION_TOKEN", "AWS_SECURITY_TOKEN", "AWS_PROFILE", "AWS_DEFAULT_PROFILE", "AWS_ENDPOINT_URL"] {
                cmd.env_remove(other);
            }
            return Ok(code(cmd.status().await.with_context(|| format!("can't start {}", run[0]))?));
        }
        if as_json {
            tell!("{}", json!({ "access": id, "resource": name, "kind": kind, "level": level, "access_key": key, "secret_key": secret, "endpoint": endpoint, "region": region, "bucket": bucket, "folder": folder, "url": url, "expires_at": end }));
        } else {
            tell!("This key opens {name}, {level}, {}.\n", until(&a["expires_at"]));
            for (k, v) in [("Access key", key), ("Secret key", secret), ("Endpoint", endpoint), ("Region", region), ("Bucket", bucket), ("Folder", folder)] {
                if !v.is_empty() {
                    tell!("  {k:<12}{v}");
                }
            }
            if here.is_some() {
                tell!("\nThe endpoint is on this computer, so the key works nowhere else. If a program asks, choose path style.");
            }
            tell!("\nLeave this open while you work. Ctrl-C ends the access and the key.\nTo run one command with it: pintu connect {name} -- aws s3 ls {url}");
        }
        tokio::time::sleep(Duration::from_millis((end - now_ms()).max(0) as u64)).await;
        eprintln!("Your time is over.");
        Ok(0)
    };
    let tunnel = async {
        match local {
            Some(l) => c.tunnel(id, l, trouble).await.map(|_| 0),
            None => std::future::pending().await,
        }
    };
    let r = tokio::select! {
        r = work => r,
        r = tunnel => r,
        r = gone(&c, id) => { eprintln!("pintu: {r}"); Ok(1) }
        _ = stopped => Ok(0),
    };
    finish(&c, id).await;
    r
}

/// What kubectl and other programs need to know about a cluster. A string of JSON is one of YAML too.
fn kubeconfig(server: &str, name: &str, cr: &Value) -> String {
    let q = |s: &str| json!(s).to_string();
    let authority = match text(cr, "certificate") {
        "" => String::new(),
        c => format!("    certificate-authority-data: {}\n", q(c)),
    };
    let start = match text(cr, "database") {
        "" => String::new(),
        n => format!("    namespace: {}\n", q(n)),
    };
    let (name, user) = (q(name), q(text(cr, "username")));
    format!(
        "# Made by pintu for one access. It stops working when that is over.\napiVersion: v1\nkind: Config\ncurrent-context: {name}\nclusters:\n- name: {name}\n  cluster:\n    server: {}\n    tls-server-name: {}\n{authority}contexts:\n- name: {name}\n  context:\n    cluster: {name}\n    user: {user}\n{start}users:\n- name: {user}\n  user:\n    token: {}\n",
        q(server),
        q(text(cr, "endpoint")),
        q(text(cr, "password"))
    )
}

/// The kubeconfig in a file of its own, which goes away with the access. The one that people have already isn't touched.
struct Kubefile {
    path: PathBuf,
    text: String,
}
impl Kubefile {
    /// `alone` is for one command, which must never find the access of another one in there.
    fn write(name: &str, id: i64, alone: bool, text: String) -> Result<Kubefile> {
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
        let at = |file: String| pintu_client::config::dir().join("kube").join(file);
        // Otherwise the same place every time, so a program that was told about it once finds the next one too. Unless
        // another terminal still has it open.
        let usual = at(format!("{safe}.yaml"));
        let path = if alone || Self::in_use(&usual) { at(format!("{safe}-{id}.yaml")) } else { usual };
        pintu_client::config::write_private(&path, text.as_bytes())?;
        Ok(Kubefile { path, text })
    }
    /// Does something still listen where this file points to?
    fn in_use(path: &Path) -> bool {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let port = text.split_once("https://127.0.0.1:").and_then(|(_, r)| r.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u16>().ok());
        port.is_some_and(|p| std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], p).into(), Duration::from_millis(300)).is_ok())
    }
}
impl Drop for Kubefile {
    fn drop(&mut self) {
        // Another terminal may have opened the same cluster since then.
        if std::fs::read_to_string(&self.path).is_ok_and(|t| t == self.text) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

async fn connect(resource: String, level: Option<String>, port: Option<u16>, as_json: bool, run: Vec<String>) -> Result<i32> {
    let c = Client::saved()?;
    let (g, level, name, kind, brand) = grant_of(&c, &resource, level.as_deref(), None).await?;
    if kind == "s3" {
        let through = pintu_core::proto::Kind::THROUGH_AGENT.contains(&brand.as_str());
        ensure!(through || port.is_none(), "this bucket needs no port. Leave --port out");
        let local = if through { Some(listen(port, 9000).await?) } else { None };
        return storage(c, (g, level, name, kind), local, as_json, run).await;
    }
    let usual = pintu_core::proto::Kind::parse(&kind).map(|k| k.port()).unwrap_or(0);
    // First the port, so a one-time code isn't spent on something that can't work.
    let l = listen(port, usual).await?;
    let port = l.local_addr()?.port();
    let a = confirmed(&c, |c| async move { c.start(g, "").await }).await?;
    let id = a["id"].as_i64().context("the server gave a strange answer")?;
    let cr = &a["credentials"];
    let (user, pass, db) = (text(cr, "username"), text(cr, "password"), text(cr, "database"));
    let url = address(&kind, port, user, pass, db);
    let kube = if kind == "kubernetes" { Some(Kubefile::write(&name, id, !run.is_empty(), kubeconfig(&url, &name, cr))) } else { None };
    let kube = match kube.transpose() {
        Ok(k) => k,
        Err(e) => {
            finish(&c, id).await;
            return Err(e);
        }
    };
    let end = a["expires_at"].as_i64().unwrap_or(0);
    let stopped = crate::stopped(run.is_empty());
    let work = async {
        if !run.is_empty() {
            let fill = |s: &String| s.replace("{url}", &url).replace("{port}", &port.to_string()).replace("{user}", user).replace("{password}", pass).replace("{database}", db);
            let mut cmd = tokio::process::Command::new(&run[0]);
            cmd.args(run[1..].iter().map(fill)).env("PINTU_URL", &url).env("PINTU_PORT", port.to_string()).env("PINTU_USER", user).env("PINTU_PASSWORD", pass).env("PINTU_DATABASE", db);
            // The programs read these by themselves. In their arguments, everyone on this computer could see the password.
            if kind == "mysql" {
                cmd.env("MYSQL_PWD", pass);
            }
            if kind == "redis" {
                cmd.env("REDISCLI_AUTH", pass);
            }
            if kind == "postgres" {
                cmd.env("PGHOST", "127.0.0.1").env("PGPORT", port.to_string()).env("PGUSER", user).env("PGPASSWORD", pass).env("PGDATABASE", db);
            }
            if kind == "mssql" {
                cmd.env("SQLCMDSERVER", format!("tcp:127.0.0.1,{port}")).env("SQLCMDUSER", user).env("SQLCMDPASSWORD", pass).env("SQLCMDDBNAME", db);
            }
            if let Some(k) = &kube {
                cmd.env("KUBECONFIG", &k.path);
            }
            return Ok(code(cmd.status().await.with_context(|| format!("can't start {}", run[0]))?));
        }
        if let (Some(k), true) = (&kube, as_json) {
            tell!("{}", json!({ "access": id, "resource": name, "kind": kind, "level": level, "kubeconfig": k.path, "url": url, "username": user, "namespace": db, "expires_at": end }));
        } else if let Some(k) = &kube {
            tell!("{name} is open on this computer, {level}, {}.\n", until(&a["expires_at"]));
            tell!("In another terminal:\n\n  {}\n  kubectl get pods\n", if cfg!(windows) { format!("$env:KUBECONFIG = \"{}\"", k.path.display()) } else { format!("export KUBECONFIG=\"{}\"", k.path.display()) });
            tell!("Lens, k9s and others take the same file. Your own kubeconfig stays as it is.");
            tell!("\nLeave this open while you work. Ctrl-C ends the access.\nTo run one command with it: pintu connect {name} -- kubectl get pods");
        } else if as_json {
            tell!("{}", json!({ "access": id, "resource": name, "kind": kind, "level": level, "host": "127.0.0.1", "port": port, "username": user, "password": pass, "database": db, "url": url, "expires_at": end }));
        } else {
            tell!("{name} is open on this computer, {level}, {}.\n", until(&a["expires_at"]));
            for (k, v) in [("Host", "127.0.0.1"), ("Port", &port.to_string()), ("User", user), ("Password", pass), ("Database", db)] {
                if !v.is_empty() {
                    tell!("  {k:<10}{v}");
                }
            }
            tell!("\n  {url}\n");
            if kind == "mssql" {
                tell!("Turn on \"Trust server certificate\" in your program: the address is this computer, and not the name in the certificate.");
            }
            tell!("Leave this open while you work. Ctrl-C ends the access.");
        }
        tokio::time::sleep(Duration::from_millis((end - now_ms()).max(0) as u64)).await;
        eprintln!("Your time is over.");
        Ok(0)
    };
    let r = tokio::select! {
        r = work => r,
        r = c.tunnel(id, l, trouble) => r.map(|_| 0),
        r = gone(&c, id) => { eprintln!("pintu: {r}"); Ok(1) }
        _ = stopped => Ok(0),
    };
    finish(&c, id).await;
    r
}

/// Notice when someone ends the access, so nobody keeps looking at a dead tunnel.
async fn gone(c: &Client, id: i64) -> &'static str {
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        if let Ok(v) = c.get("/access?scope=mine").await {
            if !list(&v).iter().any(|a| a["id"] == id && a["status"] == "active") {
                return "your access was ended";
            }
        }
    }
}

async fn ssh(resource: String, tunnel: bool, port: Option<u16>, args: Vec<String>) -> Result<i32> {
    let (user, resource) = match resource.rsplit_once('@') {
        Some((u, r)) => (Some(u.to_string()), r.to_string()),
        None => (None, resource),
    };
    let c = Client::saved()?;
    let (g, user, name, _) = grant(&c, &resource, user.as_deref(), Some("ssh")).await?;
    let l = listen(port, if tunnel { 22 } else { 0 }).await?;
    let port = l.local_addr()?.port();
    let key = keys::Key::new();
    let public = key.public()?;
    let a = confirmed(&c, |c| {
        let public = public.clone();
        async move { c.start(g, &public).await }
    })
    .await?;
    let id = a["id"].as_i64().context("the server gave a strange answer")?;
    let hosts: Vec<String> = list(&a["credentials"]["host_keys"]).iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let alias = format!("pintu-{name}");
    let r = async {
        let files = key.save(id, &alias, text(&a["credentials"], "certificate"), &hosts)?;
        if hosts.is_empty() {
            eprintln!("pintu: the agent doesn't know the keys of this server, so nobody can tell whether it is the right one. An admin can add host_keys to the settings of the agent.");
        }
        let options = files.options(&alias);
        let stopped = crate::stopped(tunnel);
        let work = async {
            if tunnel {
                let shown: Vec<String> = options.iter().map(|o| if o.contains([' ', '"']) { format!("'{o}'") } else { o.clone() }).collect();
                tell!("{name} is open on this computer, as {user}, {}.\n\n  ssh -p {port} {} {user}@127.0.0.1\n", until(&a["expires_at"]), shown.join(" "));
                tell!("The same options work for scp and sftp, with -P {port} instead of -p.\nLeave this open while you work. Ctrl-C ends the access.");
                tokio::time::sleep(Duration::from_millis((a["expires_at"].as_i64().unwrap_or(0) - now_ms()).max(0) as u64)).await;
                eprintln!("Your time is over.");
                return Ok(0);
            }
            Ok(code(tokio::process::Command::new("ssh").args(&options).args(["-p", &port.to_string(), "-l", &user, "127.0.0.1"]).args(&args).status().await.context("there is no ssh on this computer")?))
        };
        tokio::select! {
            r = work => r,
            r = c.tunnel(id, l, trouble) => r.map(|_| 0),
            _ = stopped => Ok(0),
        }
    }
    .await;
    finish(&c, id).await;
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses_for_every_program() {
        assert_eq!(super::address("postgres", 15432, "pintu_a_read_1", "pw", "my db"), "postgresql://pintu_a_read_1:pw@127.0.0.1:15432/my%20db");
        assert_eq!(super::address("mongodb", 1, "u", "p", "shop"), "mongodb://u:p@127.0.0.1:1/shop?authSource=shop&directConnection=true");
        assert_eq!(super::address("tcp", 8080, "", "", ""), "127.0.0.1:8080");
    }
    #[test]
    fn a_log_cant_steer_the_terminal() {
        let mut last = 0;
        assert_eq!(super::harmless("ok\té\x1b]0;x\x07\r\n".as_bytes(), &mut last), "ok\té?]0;x??\n".as_bytes());
        // Also when the two bytes come apart.
        let mut out = super::harmless(b"a\xc2", &mut last);
        out.extend(super::harmless(b"\x9bb", &mut last));
        assert_eq!(String::from_utf8(out).unwrap(), "a\u{bf}b");
    }
    #[test]
    fn a_name_cant_steer_the_terminal() {
        assert_eq!(super::plain("a\x1b[2Jb\n"), "a [2Jb ");
    }
}
