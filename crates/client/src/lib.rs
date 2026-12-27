//! Everything a person's computer does with pintu: sign in, ask, connect. The CLI is one face of it. An app with a
//! window can be another, and needs nothing that isn't here.

pub mod config;
pub mod keys;

use anyhow::Result;
use pintu_core::proto::LogOptions;
use pintu_core::wire;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::net::TcpListener;

/// What the server said no to. `code` is for programs: "otp" means a one-time code is needed.
#[derive(Debug)]
pub struct Refused {
    pub status: u16,
    pub code: String,
    pub message: String,
}
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Refused {}

pub fn refused(e: &anyhow::Error, code: &str) -> bool {
    e.downcast_ref::<Refused>().is_some_and(|r| r.code == code)
}

#[derive(Clone)]
pub struct Client {
    pub server: String,
    token: Option<String>,
    otp: String,
    http: reqwest::Client,
}

impl Client {
    pub fn new(server: &str, token: Option<String>) -> Result<Client> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(40))
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("pintu/", env!("CARGO_PKG_VERSION")))
            // A redirect could carry the token somewhere else.
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Client { server: server.trim_end_matches('/').into(), token, otp: String::new(), http })
    }

    /// The same, with a one-time code from the authenticator app. For after the server said "otp".
    pub fn with_otp(&self, otp: &str) -> Client {
        Client { otp: otp.chars().filter(|c| c.is_ascii_alphanumeric()).collect(), ..self.clone() }
    }

    /// With the sign-in that this computer remembers.
    pub fn saved() -> Result<Client> {
        let l = config::load()?;
        Client::new(&l.server, Some(l.token))
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.send(self.http.get(format!("{}/api{path}", self.server))).await
    }
    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.send(self.http.post(format!("{}/api{path}", self.server)).json(body)).await
    }

    async fn send(&self, mut req: reqwest::RequestBuilder) -> Result<Value> {
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        if !self.otp.is_empty() {
            req = req.header("x-pintu-otp", &self.otp);
        }
        let res = req.send().await.map_err(|e| anyhow::anyhow!("can't reach {}{}", self.server, if e.is_timeout() { ": it doesn't answer" } else { "" }))?;
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(body);
        }
        let message = match (status.as_u16(), body["error"].as_str()) {
            (401, _) if self.token.is_some() => "you are signed out. Sign in again with: pintu login".to_string(),
            (_, Some(m)) => m.to_string(),
            (s, None) => format!("{} answered {s}. Is that a pintu server?", self.server),
        };
        Err(Refused { status: status.as_u16(), code: body["code"].as_str().unwrap_or("").into(), message }.into())
    }

    /// Start using a grant. The answer holds the credentials, which the server doesn't keep.
    pub async fn start(&self, grant: i64, ssh_key: &str) -> Result<Value> {
        self.post("/access", &json!({ "grant_id": grant, "ssh_key": ssh_key })).await
    }

    pub async fn end(&self, access: i64) -> Result<()> {
        self.post(&format!("/access/{access}/end"), &json!({})).await.map(|_| ())
    }

    async fn open(&self, access: i64, query: &str) -> Result<wire::Ws> {
        let auth = [("authorization", format!("Bearer {}", self.token.as_deref().unwrap_or("")))];
        wire::connect(&self.server, &format!("/api/access/{access}/tunnel{query}"), &auth).await
    }

    /// Carry every connection to `listener` through pintu. Runs until it is dropped. `trouble` hears what goes wrong.
    pub async fn tunnel(&self, access: i64, listener: TcpListener, trouble: impl Fn(String) + Send + Sync + Clone + 'static) -> Result<()> {
        // Dropped together with this function, which closes everything that is still open.
        let mut open = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                conn = listener.accept() => {
                    let (conn, _) = conn?;
                    let _ = conn.set_nodelay(true);
                    let (me, trouble) = (self.clone(), trouble.clone());
                    open.spawn(async move {
                        match me.open(access, "").await {
                            Ok(ws) => if let Some(why) = wire::join(ws, conn).await { trouble(why) },
                            Err(e) => trouble(format!("{e:#}")),
                        }
                    });
                }
                Some(_) = open.join_next() => {}
            }
        }
    }

    /// Read a log. `write` gets each piece of it.
    pub async fn logs(&self, access: i64, o: &LogOptions, mut write: impl AsyncFnMut(&[u8]) -> std::io::Result<()>) -> Result<()> {
        use futures_util::{SinkExt, StreamExt};
        let file: String = o.file.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_./".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let (mut tx, mut rx) = self.open(access, &format!("?file={file}&lines={}&follow={}", o.lines, o.follow)).await?.split();
        let read = async {
            while let Some(m) = rx.next().await {
                match m? {
                    wire::Message::Binary(b) => write(&b).await?,
                    wire::Message::Close(c) => {
                        if let Some(c) = c.filter(|c| !c.reason.is_empty()) {
                            anyhow::bail!("{}", c.reason);
                        }
                        break;
                    }
                    _ => {}
                }
            }
            Ok(())
        };
        // Whoever says nothing for a while counts as gone, also when they are only reading, or paused in `less`.
        let here = async {
            loop {
                tokio::time::sleep(wire::PING_EVERY).await;
                if tx.send(wire::Message::Ping(Default::default())).await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        };
        tokio::select! { r = read => r, _ = here => Ok(()) }
    }
}

/// A sign-in that waits for someone to confirm it in the browser.
pub struct Pending {
    client: Client,
    pub code: String,
    pub url: String,
    device: String,
}

/// The password and the one-time code stay in the browser. This computer only gets a token of its own.
pub async fn login(server: &str, insecure: bool, name: &str) -> Result<Pending> {
    let client = Client::new(&pintu_core::server_url(server, insecure)?, None)?;
    let r = client.post("/cli/start", &json!({ "name": name })).await?;
    let text = |k: &str| r[k].as_str().unwrap_or("").to_string();
    Ok(Pending { code: text("code"), device: text("device"), url: format!("{}/cli", client.server), client })
}

impl Pending {
    pub async fn wait(self) -> Result<config::Login> {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let r = self.client.post("/cli/poll", &json!({ "device": self.device })).await?;
            if let Some(token) = r["token"].as_str() {
                let l = config::Login { server: self.client.server.clone(), token: token.into(), email: r["email"].as_str().unwrap_or("").into() };
                config::save(&l)?;
                return Ok(l);
            }
        }
    }
}
