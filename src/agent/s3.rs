//! Files in S3 and with others that speak like it. Every access gets a real key of its own, made with the API of the
//! provider, for one bucket. People reach the files by themselves, so the agent only makes these keys and removes them.
//! Where a provider can't do that, or only slowly, people go through the agent instead: see files.rs.

use super::config::{Guarded, Place};
use anyhow::{anyhow, bail, ensure, Context, Result};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use hmac::{Hmac, KeyInit, Mac};
use pintu_core::proto::{Credentials, Kind, Start};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

/// Who has the files. The word is what `kind` says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Provider {
    /// Amazon, and others with the same API for users and keys.
    Aws,
    Cloudflare,
    Backblaze,
    DigitalOcean,
    Linode,
    Hetzner,
    Google,
    /// A server of your own: MinIO, or one that has the same API for keys.
    Own(&'static str),
}
use Provider::*;

/// Do people reach the files through the agent, with a key that only works there?
pub fn through(r: &Guarded) -> bool {
    Kind::THROUGH_AGENT.contains(&r.kind.as_str())
}
/// Where the files are when people go through the agent, and with what name the requests are signed.
pub fn behind(r: &Guarded) -> (String, String) {
    let at = match Provider::of(r) {
        _ if !r.endpoint.is_empty() => r.endpoint.trim_end_matches('/').to_string(),
        Google => "https://storage.googleapis.com".into(),
        _ => format!("https://{}.your-objectstorage.com", r.region),
    };
    (at, if r.region.is_empty() { "auto".into() } else { r.region.clone() })
}

impl Provider {
    pub fn of(r: &Guarded) -> Provider {
        match r.kind.as_str() {
            "r2" => Cloudflare,
            "b2" => Backblaze,
            "spaces" => DigitalOcean,
            "linode" => Linode,
            "hetzner" => Hetzner,
            "gcs" => Google,
            "minio" => Own("MinIO"),
            "silo" => Own("Silo"),
            _ => Aws,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Aws => "AWS",
            Cloudflare => "Cloudflare",
            Backblaze => "Backblaze",
            DigitalOcean => "DigitalOcean",
            Linode => "Linode",
            Hetzner => "Hetzner",
            Google => "Google",
            Own(name) => name,
        }
    }
    /// What makes the keys. With your own server, that is the one that has the files.
    fn api(r: &Guarded) -> &str {
        if !r.api.is_empty() {
            return r.api.trim_end_matches('/');
        }
        match Provider::of(r) {
            Aws => "https://iam.amazonaws.com",
            Cloudflare => "https://api.cloudflare.com/client/v4",
            Backblaze => "https://api.backblazeb2.com",
            DigitalOcean => "https://api.digitalocean.com",
            Linode => "https://api.linode.com",
            Hetzner | Google | Own(_) => r.endpoint.trim_end_matches('/'),
        }
    }
}

// ---- settings

fn plain(s: &str, more: &[u8]) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b))
}

/// The settings go into policies and addresses, so nothing in them may mean anything else there.
pub fn verify(r: &Guarded) -> Result<()> {
    let (p, name) = (Provider::of(r), &r.name);
    ensure!((3..=63).contains(&r.bucket.len()) && plain(&r.bucket, b"-.") && !r.bucket.contains(".."), "{name}: set bucket to the name of the bucket, without s3:// and without a folder");
    if !r.folder.is_empty() {
        ensure!(matches!(p, Aws | Backblaze | Own(_)) || through(r), "{name}: keys of {} are for a whole bucket, so leave folder out", p.name());
        ensure!(r.folder.ends_with('/') && !r.folder.starts_with('/'), "{name}: write folder like 2026/invoices/, with a / at the end only");
        ensure!(!r.folder.split('/').any(|x| x == "." || x == ".."), "{name}: folder can't have . or .. between two /");
        ensure!(r.folder.len() <= 256 && plain(&r.folder, b"/-_.= "), "{name}: folder can have letters, digits, spaces and / - _ . =");
    }
    ensure!(!r.secret.is_empty(), "{name}: set secret to what may make keys at {}", p.name());
    match p {
        Aws | Backblaze | Own(_) => ensure!(!r.key.is_empty(), "{name}: set key to the name of the key that may make others"),
        Hetzner | Google => {
            ensure!(!r.key.is_empty(), "{name}: set key to the access key of the agent at {}", p.name());
            ensure!(r.api.is_empty(), "{name}: pintu makes no keys at {}, so leave api out", p.name());
        }
        Cloudflare => ensure!(r.account.len() == 32 && r.account.bytes().all(|b| b.is_ascii_hexdigit()), "{name}: set account to the number of your Cloudflare account, 32 letters and digits"),
        DigitalOcean | Linode => {}
    }
    if let Some(like) = match p { Aws => Some("eu-central-1"), DigitalOcean => Some("fra1"), Linode => Some("nl-ams"), Hetzner => Some("fsn1"), _ => None } {
        ensure!(!r.region.is_empty(), "{name}: set region, like {like}");
    }
    ensure!(plain(&r.region, b"-"), "{name}: region can have letters, digits and -");
    if let Own(who) = p {
        ensure!(!r.endpoint.is_empty(), "{name}: set endpoint to the address of {who}, like https://files.example.com:9000");
    }
    ensure!(p != Aws || !r.api.is_empty() || !(r.region.starts_with("cn-") || r.region.starts_with("us-gov-")), "{name}: pintu can't make keys in {} yet", r.region);
    ensure!(r.jurisdiction.is_empty() || (p == Cloudflare && ["eu", "us", "fedramp"].contains(&r.jurisdiction.as_str())), "{name}: jurisdiction is only for r2, and is eu, us or fedramp");
    ensure!(r.boundary.is_empty() || (p == Aws && r.boundary.starts_with("arn:aws") && r.boundary.contains(":policy/")), "{name}: boundary is only for s3, and looks like arn:aws:iam::123456789012:policy/pintu-boundary");
    ensure!(r.direct.is_empty(), "{name}: direct is not for buckets, so leave it out");
    for a in [&r.api, &r.endpoint] {
        ensure!(a.is_empty() || a.starts_with("https://") || (a.starts_with("http://") && r.tls == "off"), "{name}: {a} must begin with https://. If only trusted machines are in between, set tls = \"off\"");
    }
    ensure!(r.api.is_empty() || p != Aws || !r.endpoint.is_empty(), "{name}: with api, also set endpoint to the address that has the files");
    Ok(())
}

/// What people see of it: the bucket, and the folder.
pub fn shown(r: &Guarded) -> String {
    if r.folder.is_empty() { r.bucket.clone() } else { format!("{}/{}", r.bucket, r.folder) }
}

/// People went through the agent, so nothing was made at the provider and nothing has to be removed there.
pub fn went_through(p: &Place) -> bool {
    p.kind == Kind::S3 && !p.address.contains('#')
}

/// Where the keys are. It says when the settings lead somewhere else, where a key wouldn't be found anymore.
pub fn place(r: &Guarded) -> Place {
    // With MinIO, only the user who made a key can remove it.
    let whose = if matches!(Provider::of(r), Own(_)) { &r.key } else { &r.account };
    if through(r) {
        // The folder too: nothing but the agent keeps people inside of it.
        return Place { kind: Kind::S3, address: behind(r).0, database: shown(r) };
    }
    Place { kind: Kind::S3, address: format!("{}#{whose}", Provider::api(r)), database: r.bucket.clone() }
}

// ---- the three things that every kind can do

pub async fn create(r: &Guarded, s: &Start, account: &str, key: &str, c: &mut Credentials) -> Result<()> {
    let began = Instant::now();
    let k = make(r, account, key, &s.level, s.expires_at).await?;
    // The key is new, so whatever says no may only not know it yet. Better to wait here than to hand out a key that fails.
    settle(r, &k, began + Duration::from_secs(13)).await?;
    (c.access_key, c.password, c.endpoint, c.region) = (k.id, k.secret, k.endpoint, k.region);
    (c.database, c.folder) = (r.bucket.clone(), r.folder.clone());
    Ok(())
}

pub async fn remove(r: &Guarded, account: &str, key: &str) -> Result<()> {
    let h = Http::new(r)?;
    // A provider may not list yet what was made a moment ago, so when nothing is there, look a second time.
    if !take(&h, account, key).await? {
        tokio::time::sleep(Duration::from_secs(2)).await;
        take(&h, account, key).await?;
    }
    Ok(())
}

/// Says whether there was something to remove.
async fn take(h: &Http, account: &str, key: &str) -> Result<bool> {
    let ids = match h.who {
        Aws => return aws_remove(h, account).await,
        Own(_) => return own_remove(h, key).await,
        Cloudflare => cloudflare_ids(h, account).await?,
        DigitalOcean => digitalocean_ids(h, account).await?,
        Linode => linode_ids(h, account).await?,
        Hetzner | Google => return Ok(false),
        Backblaze => {
            let b = Backblazed::enter(h).await?;
            let ids = b.ids(h, account).await?;
            for id in &ids {
                b.call(h, "b2_delete_key", json!({ "applicationKeyId": id })).await?;
            }
            return Ok(!ids.is_empty());
        }
    };
    for id in &ids {
        let path = match h.who {
            Cloudflare => format!("/accounts/{}/tokens/{id}", h.r.account),
            Linode => format!("{LINODE}/keys/{id}"),
            _ => format!("/v2/spaces/keys/{id}"),
        };
        h.ask(h.delete(&path)).await?;
    }
    Ok(!ids.is_empty())
}

/// Only making a key and trying it shows that all of it works: the rights, the bucket and the region.
pub async fn check(r: &Guarded) -> Result<String> {
    // A number by chance and not the time: two agents can try at the same moment, and one would remove the key of the other.
    let number = u64::from_be_bytes(pintu_core::random_bytes()) % 1_000_000_000_000_000;
    let (account, key) = (super::guard::account_name("pintu", "check", "read", number as i64), key_id(r));
    let tried = async {
        let k = make(r, &account, &key, "read", pintu_core::now_ms() + 5 * 60_000).await?;
        // Your own server knows a new key at once, or nearly.
        let patience = if matches!(Provider::of(r), Own(_)) { 5 } else { 20 };
        settle(r, &k, Instant::now() + Duration::from_secs(patience)).await
    };
    let tried = tried.await;
    let gone = remove(r, &account, &key).await;
    let ready = tried?;
    gone.with_context(|| format!("made the key {account} to try it, but can't remove it. Delete it by hand"))?;
    if let (Own(who), false) = (Provider::of(r), ready) {
        bail!("{who} makes keys for the user {}, but they can't open the bucket {}. Is there such a bucket, and does the policy of that user allow it?", r.key, shown(r));
    }
    let mut out = String::from(if ready { "made a key, used it, and removed it" } else { "made a key and removed it, but could not use it in time" });
    if Provider::of(r) == Aws && r.boundary.is_empty() {
        out += ". Without a boundary, whoever finds the key of this agent can give themselves every right in your AWS account";
    }
    if let Own(who) = Provider::of(r) {
        if own_is_admin(&Http::new(r)?).await {
            out += &format!(". The user of this agent is an admin of {who}. One that may only open this bucket is enough, and safer");
        }
    }
    Ok(out)
}

/// A key that was made just now.
pub struct Key {
    pub id: String,
    pub secret: String,
    pub endpoint: String,
    pub region: String,
}

async fn make(r: &Guarded, account: &str, key: &str, level: &str, expires_at: i64) -> Result<Key> {
    let h = Http::new(r)?;
    let p = Provider::of(r);
    let end = chrono::DateTime::from_timestamp_millis(expires_at).context("that is no time")?.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let at = |usual: String| if r.endpoint.is_empty() { usual } else { r.endpoint.trim_end_matches('/').to_string() };
    Ok(match p {
        Aws => {
            let (id, secret) = aws_make(&h, account, level, &end).await?;
            Key { id, secret, endpoint: at(format!("https://s3.{}.amazonaws.com", r.region)), region: r.region.clone() }
        }
        Own(_) => {
            let (id, secret) = own_make(&h, account, key, level, &end).await?;
            Key { id, secret, endpoint: at(String::new()), region: own_region(r).into() }
        }
        Cloudflare => {
            let wanted = if level == "write" { "Workers R2 Storage Bucket Item Write" } else { "Workers R2 Storage Bucket Item Read" };
            let groups = h.ask(h.get(&format!("/accounts/{}/tokens/permission_groups", r.account))).await?;
            let group = list(&groups["result"]).iter().find(|g| g["name"] == wanted).and_then(|g| g["id"].as_str()).with_context(|| format!("Cloudflare has no permission called \"{wanted}\""))?;
            let place = if r.jurisdiction.is_empty() { "default" } else { &r.jurisdiction };
            let bucket = format!("com.cloudflare.edge.r2.bucket.{}_{place}_{}", r.account, r.bucket);
            let ask = json!({ "name": account, "expires_on": end, "policies": [{ "effect": "allow", "resources": { bucket: "*" }, "permission_groups": [{ "id": group }] }] });
            let made = h.ask(h.post(&format!("/accounts/{}/tokens", r.account)).json(&ask)).await?;
            let (id, value) = (word(&made["result"], "id")?, word(&made["result"], "value")?);
            let host = if r.jurisdiction.is_empty() { r.account.clone() } else { format!("{}.{}", r.account, r.jurisdiction) };
            // R2 takes the token as a key like this: its number, and the hash of its value.
            Key { id, secret: pintu_core::sha256_hex(&value), endpoint: at(format!("https://{host}.r2.cloudflarestorage.com")), region: "auto".into() }
        }
        Backblaze => {
            let b = Backblazed::enter(&h).await?;
            let found = b.call(&h, "b2_list_buckets", json!({ "accountId": b.account, "bucketName": r.bucket })).await?;
            let bucket = list(&found["buckets"]).first().and_then(|x| x["bucketId"].as_str()).with_context(|| format!("Backblaze has no bucket called {}", r.bucket))?;
            // With listAllBucketNames, programs that begin with a list of the buckets work too. It opens none of them.
            let mut can = vec!["listAllBucketNames", "listBuckets", "listFiles", "readFiles"];
            if level == "write" {
                can.extend(["writeFiles", "deleteFiles"]);
            }
            let seconds = ((expires_at - pintu_core::now_ms()) / 1000).max(1);
            let mut ask = json!({ "accountId": b.account, "keyName": dashed(account), "capabilities": can, "validDurationInSeconds": seconds, "bucketId": bucket });
            if !r.folder.is_empty() {
                ask["namePrefix"] = json!(r.folder);
            }
            let made = b.call(&h, "b2_create_key", ask).await?;
            // https://s3.eu-central-003.backblazeb2.com
            let region = b.s3.split_once("://s3.").and_then(|(_, x)| x.split('.').next()).unwrap_or("us-east-1").to_string();
            Key { id: word(&made, "applicationKeyId")?, secret: word(&made, "applicationKey")?, endpoint: at(b.s3.clone()), region: if r.region.is_empty() { region } else { r.region.clone() } }
        }
        DigitalOcean => {
            let ask = json!({ "name": account, "grants": [{ "bucket": r.bucket, "permission": if level == "write" { "readwrite" } else { "read" } }] });
            let made = h.ask(h.post("/v2/spaces/keys").json(&ask)).await?;
            Key { id: word(&made["key"], "access_key")?, secret: word(&made["key"], "secret_key")?, endpoint: at(format!("https://{}.digitaloceanspaces.com", r.region)), region: r.region.clone() }
        }
        Linode => {
            // One region can have several addresses, and only the bucket knows which one is its own.
            let bucket = h.ask(h.get(&format!("{LINODE}/buckets/{}/{}", r.region, r.bucket))).await.with_context(|| format!("can't find the bucket {} in {}", r.bucket, r.region))?;
            let host = bucket["s3_endpoint"].as_str().map(String::from).or_else(|| bucket["hostname"].as_str().and_then(|x| x.strip_prefix(&format!("{}.", r.bucket))).map(String::from)).context("Linode doesn't say where the bucket is")?;
            let ask = json!({ "label": account, "bucket_access": [{ "region": r.region, "bucket_name": r.bucket, "permissions": if level == "write" { "read_write" } else { "read_only" } }] });
            let made = h.ask(h.post(&format!("{LINODE}/keys")).json(&ask)).await?;
            // nl-ams-1.linodeobjects.com
            let region = host.split('.').next().unwrap_or(&r.region).to_string();
            Key { id: word(&made, "access_key")?, secret: word(&made, "secret_key")?, endpoint: at(format!("https://{host}")), region }
        }
        Hetzner | Google => bail!("pintu makes no keys at {}", p.name()),
    })
}

/// Wait until the key works, for as long as there is time. Says whether it did. An error is one that waiting can't mend.
pub async fn settle(r: &Guarded, k: &Key, until: Instant) -> Result<bool> {
    let h = Http::new(r)?;
    // Inside of Docker, for example, the agent reaches your own server at another address than people do.
    let at = if matches!(h.who, Own(_)) { h.api.as_str() } else { k.endpoint.as_str() };
    let host = at.split_once("://").map(|(_, h)| h).unwrap_or_default();
    let (path, query) = (format!("/{}", r.bucket), format!("list-type=2&max-keys=1&prefix={}", percent(&r.folder)));
    loop {
        let date = now();
        let nothing = hex::encode(Sha256::digest(b""));
        let sign = Signer { id: &k.id, secret: &k.secret, region: &k.region, service: "s3" };
        let auth = sign.header("GET", &path, &query, &[("host", host), ("x-amz-content-sha256", &nothing), ("x-amz-date", &date)], b"");
        let ask = h.web.get(format!("{at}{path}?{query}")).header("x-amz-content-sha256", nothing).header("x-amz-date", date).header("authorization", auth);
        match ask.send().await {
            Ok(a) if a.status().is_success() => return Ok(true),
            Ok(a) => {
                let (status, text) = (a.status(), a.text().await.unwrap_or_default());
                let why = format!("{} says {} about the bucket {}: {}", Provider::of(r).name(), status.as_u16(), r.bucket, tag(&text, "Message").unwrap_or_default());
                ensure!(tag(&text, "Code").as_deref() != Some("NoSuchBucket"), "there is no bucket called {}", r.bucket);
                // Another region, or a clock that is wrong.
                ensure!(status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED || status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS, "{why}");
                if tag(&text, "Code").as_deref() == Some("RequestTimeTooSkewed") {
                    bail!("{why}. Set the clock of this machine");
                }
                // A key that isn't new won't get any better.
                ensure!(!through(r), "{why}");
                if Instant::now() >= until {
                    tracing::warn!("{}: a new key doesn't work yet: {why}", r.name);
                    return Ok(false);
                }
            }
            // People reach it from elsewhere, so it is no reason to refuse them that this machine can't.
            Err(e) => {
                ensure!(!through(r), "can't reach {} at {at}", Provider::of(r).name());
                tracing::warn!("{}: can't reach {at} from here to try the key: {}", r.name, e.without_url());
                return Ok(false);
            }
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
}

// ---- talking to a provider

pub fn web(r: &Guarded) -> Result<reqwest::ClientBuilder> {
    let mut web = Client::builder().connect_timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).https_only(r.tls != "off").user_agent(concat!("pintu/", env!("CARGO_PKG_VERSION")));
    if !r.tls_ca.is_empty() {
        let pem = std::fs::read(&r.tls_ca).with_context(|| format!("can't read {}", r.tls_ca))?;
        for c in reqwest::Certificate::from_pem_bundle(&pem)? {
            web = web.add_root_certificate(c);
        }
    }
    Ok(web)
}

struct Http {
    web: Client,
    who: Provider,
    api: String,
    id: String,
    secret: String,
    r: Guarded,
}

impl Http {
    fn new(r: &Guarded) -> Result<Http> {
        let who = Provider::of(r);
        let web = web(r)?.timeout(Duration::from_secs(10));
        Ok(Http { web: web.build()?, who, api: Provider::api(r).into(), id: r.filled(&r.key)?, secret: r.filled(&r.secret)?, r: r.clone() })
    }
    fn get(&self, path: &str) -> RequestBuilder {
        self.web.get(format!("{}{path}", self.api)).bearer_auth(&self.secret)
    }
    fn post(&self, path: &str) -> RequestBuilder {
        self.web.post(format!("{}{path}", self.api)).bearer_auth(&self.secret)
    }
    fn delete(&self, path: &str) -> RequestBuilder {
        self.web.delete(format!("{}{path}", self.api)).bearer_auth(&self.secret)
    }

    async fn send(&self, q: RequestBuilder) -> Result<(StatusCode, String)> {
        let a = q.send().await.map_err(|e| anyhow!(e.without_url())).with_context(|| format!("can't reach {}", self.who.name()))?;
        let status = a.status();
        Ok((status, a.text().await.map_err(|e| anyhow!(e.without_url()))?))
    }

    /// For those that answer with JSON. What was already gone when it was to be deleted is as good as deleted.
    async fn ask(&self, q: RequestBuilder) -> Result<Value> {
        let q = q.build().map_err(|e| anyhow!(e.without_url()))?;
        let deletes = q.method() == reqwest::Method::DELETE;
        let (status, text) = self.send(RequestBuilder::from_parts(self.web.clone(), q)).await?;
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        if status.is_success() || (deletes && status == StatusCode::NOT_FOUND) {
            return Ok(v);
        }
        let why = v["errors"][0]["message"].as_str().or(v["errors"][0]["reason"].as_str()).or(v["message"].as_str()).unwrap_or("no reason given");
        bail!("{} refuses: {why} ({})", self.who.name(), status.as_u16())
    }
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
/// Was this the last page? Without a total, a page that isn't full is the last one.
fn last(here: &[Value], seen: usize, total: &Value, full: usize) -> bool {
    here.is_empty() || total.as_u64().map_or(here.len() < full, |t| seen as u64 >= t)
}
fn word(v: &Value, k: &str) -> Result<String> {
    v[k].as_str().filter(|s| !s.is_empty()).map(String::from).with_context(|| format!("the provider gave a strange answer, without {k}"))
}
pub fn now() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

// ---- Cloudflare: an account token for one bucket

async fn cloudflare_ids(h: &Http, account: &str) -> Result<Vec<String>> {
    let (mut out, mut seen) = (vec![], 0);
    for page in 1..=200 {
        let v = h.ask(h.get(&format!("/accounts/{}/tokens?per_page=50&page={page}", h.r.account))).await?;
        let here = list(&v["result"]);
        out.extend(here.iter().filter(|t| t["name"] == account).filter_map(|t| t["id"].as_str().map(String::from)));
        seen += here.len();
        if last(here, seen, &v["result_info"]["total_count"], 50) {
            return Ok(out);
        }
    }
    bail!("there are more tokens at Cloudflare than pintu can look through")
}

// ---- DigitalOcean: a Spaces key for one bucket. It has no end of its own, so all depends on removing it

async fn digitalocean_ids(h: &Http, account: &str) -> Result<Vec<String>> {
    let (mut out, mut seen) = (vec![], 0);
    for page in 1..=200 {
        let v = h.ask(h.get(&format!("/v2/spaces/keys?per_page=200&page={page}&name={account}"))).await?;
        let here = list(&v["keys"]);
        out.extend(here.iter().filter(|k| k["name"] == account).filter_map(|k| k["access_key"].as_str().map(String::from)));
        seen += here.len();
        if last(here, seen, &v["meta"]["total"], 200) {
            return Ok(out);
        }
    }
    bail!("there are more keys at DigitalOcean than pintu can look through")
}

// ---- Linode: a key for one bucket. It has no end of its own either

const LINODE: &str = "/v4/object-storage";

async fn linode_ids(h: &Http, account: &str) -> Result<Vec<String>> {
    let (mut out, mut seen) = (vec![], 0);
    for page in 1..=200 {
        let v = h.ask(h.get(&format!("{LINODE}/keys?page_size=500&page={page}"))).await?;
        let here = list(&v["data"]);
        out.extend(here.iter().filter(|k| k["label"] == account).filter_map(|k| k["id"].as_i64()).map(|id| id.to_string()));
        seen += here.len();
        if last(here, seen, &v["results"], 500) {
            return Ok(out);
        }
    }
    bail!("there are more keys at Linode than pintu can look through")
}

// ---- Backblaze: an application key for one bucket

/// Its key names have no _.
fn dashed(account: &str) -> String {
    account.replace('_', "-")
}

struct Backblazed {
    account: String,
    api: String,
    s3: String,
    token: String,
}

impl Backblazed {
    /// Version 3 of the API, because the keys it makes for one bucket can only be removed with that version again.
    async fn enter(h: &Http) -> Result<Backblazed> {
        let v = h.ask(h.web.get(format!("{}/b2api/v3/b2_authorize_account", h.api)).basic_auth(&h.id, Some(&h.secret))).await?;
        let s = &v["apiInfo"]["storageApi"];
        Ok(Backblazed { account: word(&v, "accountId")?, api: word(s, "apiUrl")?, s3: word(s, "s3ApiUrl")?, token: word(&v, "authorizationToken")? })
    }
    async fn call(&self, h: &Http, what: &str, body: Value) -> Result<Value> {
        h.ask(h.web.post(format!("{}/b2api/v3/{what}", self.api)).header("authorization", &self.token).json(&body)).await
    }
    async fn ids(&self, h: &Http, account: &str) -> Result<Vec<String>> {
        let (mut out, mut from) = (vec![], Value::Null);
        for _ in 0..200 {
            let mut ask = json!({ "accountId": self.account, "maxKeyCount": 1000 });
            if from.is_string() {
                ask["startApplicationKeyId"] = from;
            }
            let v = self.call(h, "b2_list_keys", ask).await?;
            out.extend(list(&v["keys"]).iter().filter(|k| k["keyName"] == dashed(account)).filter_map(|k| k["applicationKeyId"].as_str().map(String::from)));
            from = v["nextApplicationKeyId"].clone();
            if !from.is_string() {
                return Ok(out);
            }
        }
        bail!("there are more keys at Backblaze than pintu can look through")
    }
}

// ---- MinIO, and others with its API: a key below the user of the agent, which can never do more than that user

/// The body as MinIO wants it, also with https: locked with the secret of whoever asks. First what the lock was made
/// from, then the text in one piece.
fn locked(secret: &str, text: &[u8]) -> Result<Vec<u8>> {
    // Longer ones would have to come in several pieces.
    ensure!(text.len() <= 16 * 1024, "that is too long for one request");
    let (salt, nonce) = (pintu_core::random_bytes::<32>(), pintu_core::random_bytes::<8>());
    let mut key = [0u8; 32];
    let how = argon2::Params::new(64 * 1024, 1, 4, Some(32)).map_err(|e| anyhow!("{e}"))?;
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, how).hash_password_into(secret.as_bytes(), &salt, &mut key).map_err(|e| anyhow!("{e}"))?;
    let lock = ChaCha20Poly1305::new(&key.into());
    let seal = |number: u8, text: &[u8], tied: &[u8]| {
        let mut n = [0u8; 12];
        n[..8].copy_from_slice(&nonce);
        n[8] = number;
        lock.encrypt(&n.into(), Payload { msg: text, aad: tied }).map_err(|_| anyhow!("can't lock the request"))
    };
    // Every piece is tied to this, and to whether it is the last one.
    let tied = [&[LAST][..], &seal(0, b"", b"")?].concat();
    Ok([&salt[..], &[ARGON2ID_CHACHA20], &nonce, &seal(1, text, &tied)?].concat())
}
const ARGON2ID_CHACHA20: u8 = 1;
const LAST: u8 = 0x80;

/// The id for a new key, where the agent has to choose one. MinIO takes 20 characters, too few for the name of the account,
/// but its console shows that too. By chance, because MinIO lets every key delete others of the same user if it knows
/// their id.
pub fn key_id(r: &Guarded) -> String {
    if !matches!(Provider::of(r), Own(_)) {
        return String::new();
    }
    format!("pintu{}", pintu_core::random_text(15, b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789"))
}
fn own_region(r: &Guarded) -> &str {
    if r.region.is_empty() { "us-east-1" } else { &r.region }
}

async fn own_make(h: &Http, account: &str, id: &str, level: &str, end: &str) -> Result<(String, String)> {
    let secret = pintu_core::random_password();
    let mut rights = policy(&h.r.bucket, &h.r.folder, level, end);
    // Up to October 2025, MinIO let every key make another one without its limits. Only a clear no stopped it.
    if let Some(all) = rights["Statement"].as_array_mut() {
        all.push(json!({ "Effect": "Deny", "Action": ["admin:*"] }));
    }
    // The policy ends to the second. The key itself has to last 15 minutes or more, and the clock there can be ahead by
    // as much, so for a short time it ends later. That only clears it away when nobody else does.
    let gone = (chrono::Utc::now() + chrono::Duration::minutes(31)).format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let ask = json!({ "accessKey": id, "secretKey": secret, "name": account, "expiration": gone.as_str().max(end), "policy": rights });
    let with = h.secret.clone();
    // Making the lock takes a moment on purpose.
    let body = tokio::task::spawn_blocking(move || locked(&with, ask.to_string().as_bytes())).await??;
    own(h, reqwest::Method::PUT, "add-service-account", "", body).await?;
    Ok((id.into(), secret))
}

async fn own_remove(h: &Http, id: &str) -> Result<bool> {
    // The same code also stands for "not allowed", and then the key is still there.
    let unknown = |r: &Refusal| r.status == StatusCode::NOT_FOUND && r.code == "XMinioInvalidIAMCredentials";
    match own(h, reqwest::Method::DELETE, "delete-service-account", &format!("accessKey={}", percent(id)), vec![]).await {
        Err(e) if e.downcast_ref::<Refusal>().is_some_and(unknown) => Ok(false),
        x => x.map(|_| true),
    }
}

async fn own_is_admin(h: &Http) -> bool {
    own(h, reqwest::Method::GET, "list-users", "", vec![]).await.is_ok()
}

async fn own(h: &Http, method: reqwest::Method, what: &str, query: &str, body: Vec<u8>) -> Result<()> {
    let (date, host, path) = (now(), h.api.split_once("://").map(|(_, r)| r).unwrap_or_default(), format!("/minio/admin/v3/{what}"));
    let hash = hex::encode(Sha256::digest(&body));
    let sign = Signer { id: &h.id, secret: &h.secret, region: own_region(&h.r), service: "s3" };
    let auth = sign.header(method.as_str(), &path, query, &[("host", host), ("x-amz-content-sha256", &hash), ("x-amz-date", &date)], &body);
    let q = h.web.request(method, format!("{}{path}?{query}", h.api)).header("x-amz-content-sha256", hash).header("x-amz-date", date).header("authorization", auth).body(body);
    let (status, text) = h.send(q).await?;
    if status.is_success() {
        return Ok(());
    }
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let part = |k: &str| v[k].as_str().map(String::from).or_else(|| tag(&text, k));
    Err(Refusal { who: h.who.name(), status, code: part("Code").unwrap_or_else(|| status.as_u16().to_string()), text: part("Message").unwrap_or_else(|| "no reason given".into()) }.into())
}

// ---- AWS: a user with one key and one policy

/// Its users stay apart from yours, and the agent needs no rights for others.
const PATH: &str = "/pintu/";
const POLICY: &str = "pintu";

/// What the key may do. It ends by itself, also when nobody can remove it in time.
fn policy(bucket: &str, folder: &str, level: &str, end: &str) -> Value {
    let (all, inside) = (format!("arn:aws:s3:::{bucket}"), format!("arn:aws:s3:::{bucket}/{folder}*"));
    let mut files = vec!["s3:GetObject"];
    let mut names = vec!["s3:ListBucket"];
    if level == "write" {
        files.extend(["s3:PutObject", "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"]);
        // This list can't be limited to a folder: AWS would ignore that, and MinIO refuses the policy.
        if folder.is_empty() {
            names.push("s3:ListBucketMultipartUploads");
        }
    }
    let time = json!({ "aws:CurrentTime": end });
    let mut look = json!({ "DateLessThan": time });
    if !folder.is_empty() {
        look["StringLike"] = json!({ "s3:prefix": format!("{folder}*") });
    }
    json!({ "Version": "2012-10-17", "Statement": [
        { "Effect": "Allow", "Action": names, "Resource": all, "Condition": look },
        { "Effect": "Allow", "Action": "s3:GetBucketLocation", "Resource": all, "Condition": { "DateLessThan": time } },
        { "Effect": "Allow", "Action": files, "Resource": inside, "Condition": { "DateLessThan": time } },
    ] })
}

async fn aws_make(h: &Http, account: &str, level: &str, end: &str) -> Result<(String, String)> {
    let mut user = vec![("UserName", account), ("Path", PATH)];
    if !h.r.boundary.is_empty() {
        user.push(("PermissionsBoundary", &h.r.boundary));
    }
    iam(h, "CreateUser", &user).await?;
    let rights = policy(&h.r.bucket, &h.r.folder, level, end).to_string();
    // The user is new, so AWS may not know it everywhere yet.
    patient(h, "PutUserPolicy", &[("UserName", account), ("PolicyName", POLICY), ("PolicyDocument", &rights)]).await?;
    let made = patient(h, "CreateAccessKey", &[("UserName", account)]).await?;
    let part = |k| tag(&made, k).with_context(|| format!("AWS gave a strange answer, without {k}"));
    Ok((part("AccessKeyId")?, part("SecretAccessKey")?))
}

async fn aws_remove(h: &Http, account: &str) -> Result<bool> {
    // The keys first: from then on, the rest is only tidying up.
    let keys = match iam(h, "ListAccessKeys", &[("UserName", account)]).await {
        Err(e) if missing(&e) => return Ok(false),
        x => x?,
    };
    for id in tags(&keys, "AccessKeyId") {
        gone(iam(h, "DeleteAccessKey", &[("UserName", account), ("AccessKeyId", &id)]).await)?;
    }
    gone(iam(h, "DeleteUserPolicy", &[("UserName", account), ("PolicyName", POLICY)]).await)?;
    gone(iam(h, "DeleteUser", &[("UserName", account)]).await)?;
    Ok(true)
}

/// What a provider says no with, like NoSuchEntity.
#[derive(Debug)]
struct Refusal {
    who: &'static str,
    status: StatusCode,
    code: String,
    text: String,
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} refuses: {} ({})", self.who, self.text, self.code)
    }
}
impl std::error::Error for Refusal {}

fn missing(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Refusal>().is_some_and(|r| r.code == "NoSuchEntity")
}
fn gone(r: Result<String>) -> Result<()> {
    match r {
        Err(e) if !missing(&e) => Err(e),
        _ => Ok(()),
    }
}
async fn patient(h: &Http, action: &str, more: &[(&str, &str)]) -> Result<String> {
    for wait in [300, 700, 1500] {
        match iam(h, action, more).await {
            Err(e) if missing(&e) => tokio::time::sleep(Duration::from_millis(wait)).await,
            r => return r,
        }
    }
    iam(h, action, more).await
}

async fn iam(h: &Http, action: &str, more: &[(&str, &str)]) -> Result<String> {
    let form = "application/x-www-form-urlencoded; charset=utf-8";
    let body = [("Action", action), ("Version", "2010-05-08")].iter().chain(more).map(|(k, v)| format!("{k}={}", percent(v))).collect::<Vec<_>>().join("&");
    let (date, host) = (now(), h.api.split_once("://").map(|(_, r)| r).unwrap_or_default());
    // There is one IAM for the whole world, and it goes by this region.
    let sign = Signer { id: &h.id, secret: &h.secret, region: "us-east-1", service: "iam" };
    let auth = sign.header("POST", "/", "", &[("content-type", form), ("host", host), ("x-amz-date", &date)], body.as_bytes());
    let q = h.web.post(format!("{}/", h.api)).header("content-type", form).header("x-amz-date", date).header("authorization", auth).body(body);
    let (status, text) = h.send(q).await?;
    if status.is_success() {
        return Ok(text);
    }
    Err(Refusal { who: h.who.name(), status, code: tag(&text, "Code").unwrap_or_else(|| status.as_u16().to_string()), text: tag(&text, "Message").unwrap_or_else(|| "no reason given".into()) }.into())
}

/// All that stands between <name> and </name>. The answers of AWS are this simple.
fn tags(xml: &str, name: &str) -> Vec<String> {
    pieces(xml, name).into_iter().map(|x| x.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")).collect()
}
/// The same, just as it is written there.
pub fn pieces<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    xml.split(open.as_str()).skip(1).filter_map(|x| x.split_once(close.as_str())).map(|(x, _)| x).collect()
}
pub fn tag(xml: &str, name: &str) -> Option<String> {
    tags(xml, name).into_iter().next()
}

pub fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
/// The other way round. Nothing when a % isn't followed by two digits.
pub fn unpercent(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut rest) = (Vec::with_capacity(s.len()), s.as_bytes());
    while let Some((&b, more)) = rest.split_first() {
        rest = more;
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |i: usize| rest.get(i).and_then(|x| (*x as char).to_digit(16));
        out.push((digit(0)? * 16 + digit(1)?) as u8);
        rest = &rest[2..];
    }
    Some(out)
}

/// AWS Signature Version 4, which every S3 understands. Headers and the parts of the query come in the order of the alphabet.
pub struct Signer<'a> {
    pub id: &'a str,
    pub secret: &'a str,
    pub region: &'a str,
    pub service: &'a str,
}
pub fn mac(key: &[u8], text: &str) -> [u8; 32] {
    let mut m = Hmac::<Sha256>::new_from_slice(key).unwrap_or_else(|_| unreachable!("any length fits"));
    m.update(text.as_bytes());
    m.finalize().into_bytes().into()
}
impl Signer<'_> {
    fn header(&self, method: &str, path: &str, query: &str, headers: &[(&str, &str)], body: &[u8]) -> String {
        self.header_for(method, path, query, headers, &hex::encode(Sha256::digest(body)))
    }
    /// `content` is the hash of the body, or the word that stands in its place.
    pub fn header_for(&self, method: &str, path: &str, query: &str, headers: &[(&str, &str)], content: &str) -> String {
        let signed = headers.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(";");
        let date = headers.iter().find(|(k, _)| *k == "x-amz-date").map(|(_, v)| *v).unwrap_or_default();
        format!("AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={signed}, Signature={}", self.id, self.scope(date), self.signature(method, path, query, headers, content))
    }
    pub fn signature(&self, method: &str, path: &str, query: &str, headers: &[(&str, &str)], content: &str) -> String {
        let date = headers.iter().find(|(k, _)| *k == "x-amz-date").map(|(_, v)| *v).unwrap_or_default();
        let signed = headers.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(";");
        let lines: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let request = format!("{method}\n{path}\n{query}\n{lines}\n{signed}\n{content}");
        self.seal(date, &format!("AWS4-HMAC-SHA256\n{date}\n{}\n{}", self.scope(date), hex::encode(Sha256::digest(request.as_bytes()))))
    }
    pub fn scope(&self, date: &str) -> String {
        format!("{}/{}/{}/aws4_request", date.split('T').next().unwrap_or_default(), self.region, self.service)
    }
    pub fn seal(&self, date: &str, text: &str) -> String {
        let mut key = mac(format!("AWS4{}", self.secret).as_bytes(), date.split('T').next().unwrap_or_default());
        for part in [self.region, self.service, "aws4_request"] {
            key = mac(&key, part);
        }
        hex::encode(mac(&key, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(kind: &str) -> Guarded {
        Guarded { name: "invoices".into(), kind: kind.into(), bucket: "acme-invoices".into(), region: "eu-central-1".into(), key: "k".into(), secret: "s".into(), account: "0123456789abcdef0123456789abcdef".into(), levels: vec!["read".into()], ..Default::default() }
    }

    /// The example from the documentation of AWS.
    #[test]
    fn signs_like_aws_wants_it() {
        let s = Signer { id: "AKIDEXAMPLE", secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", region: "us-east-1", service: "iam" };
        let h = [("content-type", "application/x-www-form-urlencoded; charset=utf-8"), ("host", "iam.amazonaws.com"), ("x-amz-date", "20150830T123600Z")];
        let auth = s.header("GET", "/", "Action=ListUsers&Version=2010-05-08", &h, b"");
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/iam/aws4_request, SignedHeaders=content-type;host;x-amz-date, "));
        assert!(auth.ends_with("Signature=5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7"), "{auth}");
    }

    #[test]
    fn a_key_opens_its_folder_and_nothing_else() {
        let p = policy("acme", "2026/", "read", "2026-12-28T10:00:00Z");
        let all = p["Statement"].as_array().unwrap();
        assert!(all.iter().all(|s| s["Condition"]["DateLessThan"]["aws:CurrentTime"] == "2026-12-28T10:00:00Z" && s["Effect"] == "Allow"));
        assert_eq!(all[0]["Condition"]["StringLike"]["s3:prefix"], "2026/*");
        assert_eq!(all[2]["Resource"], "arn:aws:s3:::acme/2026/*");
        assert!(!p.to_string().contains("Put") && !p.to_string().contains("Delete"));
        let w = policy("acme", "", "write", "x");
        assert!(w["Statement"][0]["Condition"].get("StringLike").is_none() && w["Statement"][2]["Resource"] == "arn:aws:s3:::acme/*");
        assert!(w.to_string().contains("s3:PutObject\"") && !w.to_string().contains("Acl") && !w.to_string().contains("s3:*"));
        // AWS takes 2048 characters.
        assert!(policy(&"b".repeat(63), &"f/".repeat(128), "write", "2026-12-28T10:00:00Z").to_string().len() < 2048);
    }

    #[test]
    fn settings_cant_widen_a_policy() {
        assert!(["s3", "r2", "b2", "spaces", "linode", "hetzner"].iter().all(|k| verify(&bucket(k)).is_ok()));
        let mut own = bucket("minio");
        assert!(verify(&own).unwrap_err().to_string().contains("address of MinIO"));
        own.endpoint = "https://files.acme.test:9000/".into();
        own.region.clear();
        assert!(verify(&own).is_ok() && Provider::api(&own) == "https://files.acme.test:9000");
        own.endpoint = "http://files.acme.test:9000".into();
        assert!(verify(&own).unwrap_err().to_string().contains("https://"));
        let mut r = bucket("s3");
        for bad in ["", "ab", "acme/*", "acme*", "a..b", "${aws:username}", "s3://acme", "acme\"x"] {
            r.bucket = bad.into();
            assert!(verify(&r).is_err(), "{bad}");
        }
        r.bucket = "acme".into();
        for bad in ["2026", "/2026/", "*/", "${aws:username}/", "a\"b/", "2026/?/"] {
            r.folder = bad.into();
            assert!(verify(&r).is_err(), "{bad}");
        }
        r.folder = "2026/north west/".into();
        assert!(verify(&r).is_ok() && shown(&r) == "acme/2026/north west/");
        r.kind = "r2".into();
        assert!(verify(&r).unwrap_err().to_string().contains("whole bucket"));
        for (kind, change) in [("r2", "account"), ("s3", "region"), ("spaces", "region"), ("b2", "key"), ("r2", "secret")] {
            let mut r = bucket(kind);
            match change { "account" => r.account = "x".into(), "region" => r.region.clear(), "key" => r.key.clear(), _ => r.secret.clear() }
            assert!(verify(&r).is_err(), "{kind} without {change}");
        }
        let mut r = bucket("s3");
        (r.api, r.endpoint) = ("http://10.0.0.5".into(), "https://10.0.0.5".into());
        assert!(verify(&r).is_err());
        r.tls = "off".into();
        assert!(verify(&r).is_ok());
        r.endpoint.clear();
        assert!(verify(&r).is_err());
    }

    /// Opens it again the way MinIO does.
    #[test]
    fn locks_a_request_for_minio() {
        let x = locked("maker-secret", b"{\"name\":\"x\"}").unwrap();
        assert_eq!((x.len(), x[32]), (32 + 1 + 8 + 12 + 16, 1));
        let mut key = [0u8; 32];
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, argon2::Params::new(65536, 1, 4, None).unwrap()).hash_password_into(b"maker-secret", &x[..32], &mut key).unwrap();
        let lock = ChaCha20Poly1305::new(&key.into());
        let nonce = |n: u8| <[u8; 12]>::try_from([&x[33..41], &[n, 0, 0, 0]].concat()).unwrap();
        let tied = [vec![0x80], lock.encrypt(&nonce(0).into(), &b""[..]).unwrap()].concat();
        assert_eq!(lock.decrypt(&nonce(1).into(), Payload { msg: &x[41..], aad: &tied }).unwrap(), b"{\"name\":\"x\"}");
        assert!(locked("s", &[0; 20_000]).is_err());
        let own = bucket("minio");
        assert!(key_id(&own) != key_id(&own) && key_id(&own).len() == 20 && key_id(&bucket("s3")).is_empty());
    }

    #[test]
    fn knows_the_last_page() {
        let page = |n: usize| vec![Value::Null; n];
        assert!(last(&page(0), 0, &Value::Null, 50) && last(&page(7), 57, &Value::Null, 50) && !last(&page(50), 50, &Value::Null, 50));
        // The provider may give fewer at once than asked for.
        assert!(!last(&page(20), 20, &json!(45), 50) && last(&page(5), 45, &json!(45), 50));
    }

    #[test]
    fn reads_the_answers_of_aws() {
        let x = "<A><AccessKeyMetadata><member><AccessKeyId>AK1</AccessKeyId></member><member><AccessKeyId>AK2</AccessKeyId></member></AccessKeyMetadata><Message>a &amp;lt; b</Message></A>";
        assert_eq!(tags(x, "AccessKeyId"), ["AK1", "AK2"]);
        assert_eq!(tag(x, "Message").as_deref(), Some("a &lt; b"));
        assert_eq!(tag(x, "Code"), None);
    }

    #[test]
    fn notices_when_the_keys_are_somewhere_else() {
        let (a, mut b) = (bucket("r2"), bucket("r2"));
        assert!(place(&a) == place(&b));
        b.account = "f".repeat(32);
        assert!(place(&a) != place(&b) && place(&bucket("s3")) != place(&a));
        let (a, mut b) = (bucket("minio"), bucket("minio"));
        b.key = "someone else".into();
        assert!(place(&a) != place(&b));
    }
}
