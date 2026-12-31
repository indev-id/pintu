//! The way to files at a provider that can't make a key for one person, or only slowly. The agent keeps the real key.
//! People get one that opens nothing but this: a small S3 in here, at the other end of the tunnel. It checks every request
//! and passes it on under the key of the agent. What isn't known to be harmless isn't passed on.

use super::config::Guarded;
use super::journal::Entry;
use super::s3::{self, percent, pieces, unpercent, Key, Provider, Signer};
use anyhow::{Context, Result};
use base64::Engine;
use futures_util::{future::BoxFuture, FutureExt, StreamExt};
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full, Limited, StreamBody};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response, StatusCode};
use pintu_core::proto::{Credentials, Start};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

type Body = UnsyncBoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>;

/// Lists of files to delete, or of parts to put together. The longest that S3 allows fit in.
const LIST: usize = 8 << 20;
/// One piece of an upload that comes in signed pieces. Programs send 1 MB or less.
const PIECE: usize = 16 << 20;
/// What the agent holds of all uploads of one access at the same time. Everything else goes straight through.
const ROOM: usize = 32 << 20;
/// Someone who sends nothing for so long has gone away.
const IDLE: Duration = Duration::from_secs(60);
/// The first lines of a request, with all their headers.
const HEAD: usize = 64 << 10;
/// How far the clock of a computer may be off. The same as at AWS.
const CLOCK: i64 = 15 * 60;

// ---- what the agent does with it

/// The key that someone gets. Nothing has to be written down for it: whoever has the key of the agent can work it out
/// again, so it goes on working when the agent is started again.
fn secret(state: &Path, access: i64, account: &str, expires_at: i64) -> Result<String> {
    let seed = super::seed(&state.join("agent.key"))?;
    Ok(hex::encode(s3::mac(&seed, &format!("pintu files\n{access}\n{account}\n{expires_at}"))))
}

fn real(r: &Guarded) -> Result<Key> {
    let (endpoint, region) = s3::behind(r);
    Ok(Key { id: r.filled(&r.key)?, secret: r.filled(&r.secret)?, endpoint, region })
}

/// Does the key of the agent open the bucket?
async fn ready(r: &Guarded) -> Result<()> {
    s3::settle(r, &real(r)?, Instant::now()).await.context("the agent can't open the bucket").map(|_| ())
}

pub async fn open(r: &Guarded, s: &Start, account: &str, state: &Path, c: &mut Credentials) -> Result<()> {
    ready(r).await?;
    (c.access_key, c.password) = (account.into(), secret(state, s.access, account, s.expires_at)?);
    // No endpoint: it is where the tunnel begins, and only the computer of that person knows where that is.
    (c.database, c.folder, c.region) = (r.bucket.clone(), r.folder.clone(), s3::behind(r).1);
    Ok(())
}

pub async fn check(r: &Guarded) -> Result<String> {
    ready(r).await?;
    Ok("opens the bucket. People go through this agent, which keeps the key".into())
}

/// One connection of someone. Ends when they hang up, or when whoever called this stops waiting for it.
pub async fn serve(io: tokio::io::DuplexStream, r: &Guarded, e: &Entry, state: &Path) -> Result<()> {
    let door = Arc::new(Door::new(r, e, secret(state, e.access, &e.account, e.expires_at)?)?);
    let service = hyper::service::service_fn(move |q| {
        let door = door.clone();
        async move { Ok::<_, std::convert::Infallible>(door.answer(q).await) }.boxed()
    });
    // Someone who hangs up in the middle is nothing to complain about.
    if let Err(e) = hyper::server::conn::http1::Builder::new().max_buf_size(HEAD).serve_connection(hyper_util::rt::TokioIo::new(io), service).await {
        tracing::debug!("access: {e}");
    }
    Ok(())
}

/// Connections to the provider are used again, also by the next connection of someone.
fn web(r: &Guarded) -> Result<reqwest::Client> {
    static OPEN: LazyLock<parking_lot::Mutex<HashMap<String, (Guarded, reqwest::Client)>>> = LazyLock::new(Default::default);
    let mut open = OPEN.lock();
    if let Some((_, c)) = open.get(&r.name).filter(|(known, _)| known == r) {
        return Ok(c.clone());
    }
    let c = s3::web(r)?.tcp_keepalive(Duration::from_secs(30)).build()?;
    open.insert(r.name.clone(), (r.clone(), c.clone()));
    Ok(c)
}

// ---- no

/// The answer to what isn't possible, the way S3 says it.
#[derive(Debug)]
struct No(StatusCode, &'static str, String);

fn no(why: impl Into<String>) -> No {
    No(StatusCode::FORBIDDEN, "AccessDenied", why.into())
}
fn bad(why: impl Into<String>) -> No {
    No(StatusCode::BAD_REQUEST, "InvalidRequest", why.into())
}

fn body(text: impl Into<Bytes>) -> Body {
    Full::new(text.into()).map_err(|e| match e {}).boxed_unsync()
}
fn xml(status: StatusCode, inside: String) -> Response<Body> {
    let mut a = Response::new(body(format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{inside}")));
    *a.status_mut() = status;
    a.headers_mut().insert("content-type", HeaderValue::from_static("application/xml"));
    a
}

/// An upload that doesn't add up. It comes back out of the program that sends it on.
#[derive(Debug)]
struct Broken(&'static str);
impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Broken {}
const DAMAGED: Broken = Broken("the file arrived damaged: its checksum is another one");

/// Where an error began, if it was with what someone sent.
fn broken<'a>(e: &'a (dyn std::error::Error + 'static)) -> Option<&'a Broken> {
    std::iter::successors(Some(e), |e| e.source()).find_map(|e| e.downcast_ref::<Broken>())
}

// ---- what someone wants

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Buckets,
    Look,
    Where,
    List,
    Uploads,
    DeleteMany,
    Get,
    Tags,
    Put,
    Part,
    Begin,
    Finish,
    Parts,
    Abort,
    Delete,
}
use What::*;

impl What {
    fn reads(self) -> bool {
        matches!(self, Buckets | Look | Where | List | Get | Tags)
    }
}

type Query = BTreeMap<String, String>;

/// S3 has many more, like the rights of a file or old versions of it. Those stay closed, whatever the key of the agent may do.
fn wanted(method: &Method, bucket: &str, key: &str, q: &Query) -> Result<What, No> {
    let has = |k: &str| q.contains_key(k);
    let (what, fine): (What, &[&str]) = match (method.as_str(), key.is_empty()) {
        ("GET", _) if bucket.is_empty() => (Buckets, &["max-buckets", "prefix", "continuation-token", "bucket-region"]),
        ("GET", true) if has("location") => (Where, &["location"]),
        ("GET", true) if has("uploads") => (Uploads, &["uploads", "prefix", "delimiter", "max-uploads", "key-marker", "upload-id-marker", "encoding-type"]),
        ("GET", true) => (List, &["list-type", "prefix", "delimiter", "max-keys", "continuation-token", "start-after", "marker", "encoding-type", "fetch-owner"]),
        ("HEAD", true) if !bucket.is_empty() => (Look, &[]),
        ("POST", true) if has("delete") && !bucket.is_empty() => (DeleteMany, &["delete"]),
        ("GET", false) if has("uploadId") => (Parts, &["uploadId", "max-parts", "part-number-marker", "encoding-type"]),
        // The aws command reads them before it copies a large file. Nobody changes them: rules of the bucket can hang on a tag.
        ("GET", false) if has("tagging") => (Tags, &["tagging"]),
        ("GET" | "HEAD", false) => (Get, &["partNumber", "response-content-type", "response-content-language", "response-expires", "response-cache-control", "response-content-disposition", "response-content-encoding"]),
        ("PUT", false) if has("uploadId") && has("partNumber") => (Part, &["uploadId", "partNumber"]),
        ("PUT", false) => (Put, &[]),
        ("POST", false) if has("uploads") => (Begin, &["uploads"]),
        ("POST", false) if has("uploadId") => (Finish, &["uploadId"]),
        ("DELETE", false) if has("uploadId") => (Abort, &["uploadId"]),
        ("DELETE", false) => (Delete, &[]),
        _ => return Err(no("pintu only opens the files in this bucket, not the bucket itself")),
    };
    match q.keys().find(|k| !fine.contains(&k.as_str())) {
        Some(k) => Err(no(format!("pintu doesn't open this part of S3: {}", k.chars().take(40).collect::<String>()))),
        None => Ok(what),
    }
}

/// A path as S3 signs it.
fn way(path: &str) -> String {
    path.split('/').map(percent).collect::<Vec<_>>().join("/")
}
fn line(q: &Query) -> String {
    let mut all: Vec<String> = q.iter().map(|(k, v)| format!("{}={}", percent(k), percent(v))).collect();
    all.sort();
    all.join("&")
}

/// Every part of the query, once. If the provider read another one of two than we do, checking it would mean nothing.
fn query(text: &str) -> Result<Query, No> {
    let mut all = Query::new();
    for part in text.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let read = |s| unpercent(s).and_then(|b| String::from_utf8(b).ok()).ok_or_else(|| bad("the address has characters in it that can't be read"));
        if all.insert(read(k)?, read(v)?).is_some() {
            return Err(bad("the address says the same thing twice"));
        }
    }
    Ok(all)
}

/// Would a program on the way read this name of a file as another one?
fn slippery(key: &str) -> bool {
    key.split('/').any(|x| x == "." || x == "..") || key.contains('\0')
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            c if c.is_control() => out += &format!("&#{};", c as u32),
            c => out.push(c),
        }
    }
    out
}
/// Nothing when there is something in it that we don't know. Then nobody deletes a file with nearly the same name.
fn unesc(s: &str) -> Option<String> {
    let mut parts = s.split('&');
    let mut out = parts.next()?.to_string();
    if s.contains('<') {
        return None;
    }
    for p in parts {
        let (name, rest) = p.split_once(';')?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            n => {
                let n = n.strip_prefix('#')?;
                char::from_u32(match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok()?,
                    None => n.parse().ok()?,
                })?
            }
        });
        out += rest;
    }
    Some(out)
}

// ---- headers

/// Passed on as they are. They describe the file, or say which part of it someone wants.
const CARRY: [&str; 11] = ["content-type", "content-language", "content-disposition", "cache-control", "expires", "range", "if-match", "if-none-match", "if-modified-since", "if-unmodified-since", "content-md5"];
const CARRY_AMZ: [&str; 4] = ["x-amz-storage-class", "x-amz-metadata-directive", "x-amz-copy-source-range", "x-amz-server-side-encryption"];
const CARRY_ALL: [&str; 4] = ["x-amz-meta-", "x-amz-copy-source-if-", "x-amz-server-side-encryption-customer-", "x-amz-copy-source-server-side-encryption-customer-"];
/// Only about the way here, or about something that nobody has to know. Sums of a file are checked on each part of the way.
const DROP: [&str; 15] = [
    "x-amz-date", "x-amz-content-sha256", "x-amz-decoded-content-length", "x-amz-trailer", "x-amz-sdk-checksum-algorithm", "x-amz-user-agent", "x-amz-expected-bucket-owner", "x-amz-source-expected-bucket-owner",
    "x-amz-request-payer", "x-amz-mp-object-size", "x-amz-optional-object-attributes", "x-amz-te", "x-amz-api-version", "x-amz-security-token",
    // Notes on a file that only Amazon has. The aws command says with every copy whether it wants them.
    "x-amz-object-annotation-directive",
];

fn carried(h: &HeaderMap) -> Result<BTreeMap<String, String>, No> {
    let mut out = BTreeMap::new();
    for name in h.keys() {
        let n = name.as_str();
        let good = CARRY.contains(&n) || CARRY_AMZ.contains(&n) || CARRY_ALL.iter().any(|p| n.starts_with(p));
        let value = || Ok(h.get_all(name).iter().map(|v| v.to_str().map(str::trim)).collect::<Result<Vec<_>, _>>().map_err(|_| bad(format!("{n} has characters in it that can't be passed on")))?.join(","));
        if good {
            out.insert(n.into(), value()?);
        } else if n == "content-encoding" {
            // This only said how the upload came here.
            let v = value()?.split(',').map(str::trim).filter(|x| *x != "aws-chunked" && !x.is_empty()).collect::<Vec<_>>().join(",");
            if !v.is_empty() {
                out.insert(n.into(), v);
            }
        } else if n == "x-amz-acl" {
            // It is that anyway. Anything else could show the file to the whole world.
            if !["private", "bucket-owner-full-control"].contains(&value()?.as_str()) {
                return Err(no("pintu doesn't let anyone change who may see a file"));
            }
        } else if n.starts_with("x-amz-") && !DROP.contains(&n) && !n.starts_with("x-amz-checksum-") && n != "x-amz-copy-source" {
            return Err(no(format!("pintu doesn't pass this on: {n}")));
        }
    }
    Ok(out)
}

/// Do it only if the file is still the one they know, or isn't there yet. Dropping that would overwrite the work of others.
fn conditions(h: &HeaderMap) -> Result<BTreeMap<String, String>, No> {
    let mut out = carried(h)?;
    out.retain(|k, _| k == "if-match" || k == "if-none-match");
    Ok(out)
}

// ---- the door itself

struct Door {
    r: Guarded,
    access: i64,
    account: String,
    write: bool,
    /// What this person signs with, and what the agent signs with.
    secret: String,
    real: Key,
    host: String,
    web: reqwest::Client,
    room: Arc<Semaphore>,
}

/// Who signed a request, and how.
struct Signed {
    date: String,
    region: String,
    signature: String,
    /// The hash of the body, or the word that stands in its place.
    content: String,
}

/// All connections of one access share it, so nobody can fill the memory of the agent, or take the room of someone else.
fn room(access: i64) -> Arc<Semaphore> {
    static ALL: LazyLock<parking_lot::Mutex<HashMap<i64, Weak<Semaphore>>>> = LazyLock::new(Default::default);
    let mut all = ALL.lock();
    all.retain(|_, r| r.strong_count() > 0);
    if let Some(r) = all.get(&access).and_then(Weak::upgrade) {
        return r;
    }
    let r = Arc::new(Semaphore::new(ROOM));
    all.insert(access, Arc::downgrade(&r));
    r
}

/// Always takes as long, so nobody can feel their way to the right one.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

impl Door {
    fn new(r: &Guarded, e: &Entry, secret: String) -> Result<Door> {
        let real = real(r)?;
        let url = reqwest::Url::parse(&real.endpoint)?;
        let host = format!("{}{}", url.host_str().context("no host")?, url.port().map(|p| format!(":{p}")).unwrap_or_default());
        Ok(Door { r: r.clone(), access: e.access, account: e.account.clone(), write: e.level == "write", secret, real, host, web: web(r)?, room: room(e.access) })
    }

    async fn answer(&self, q: Request<Incoming>) -> Response<Body> {
        let head = q.method() == Method::HEAD;
        let waits = q.headers().contains_key("expect");
        let (p, sent) = q.into_parts();
        let rest = Sent(Arc::new(parking_lot::Mutex::new((sent, false))));
        let a = self.pass(p, rest.clone()).await;
        if !a.as_ref().is_ok_and(|a| a.status().is_success()) && !(waits && !rest.0.lock().1) {
            // Many programs only listen once they have sent everything. Without this they would never hear what is wrong.
            let _ = tokio::time::timeout(Duration::from_secs(20), rest.throw_away()).await;
        }
        a.unwrap_or_else(|No(status, code, text)| {
            let mut a = xml(status, format!("<Error><Code>{code}</Code><Message>{}</Message></Error>", esc(&text)));
            if head {
                *a.body_mut() = body("");
            }
            a
        })
    }

    async fn pass(&self, p: Parts, sent: Sent) -> Result<Response<Body>, No> {
        let path = unpercent(p.uri.path()).and_then(|b| String::from_utf8(b).ok()).ok_or_else(|| bad("the address has characters in it that can't be read"))?;
        let mut query = query(p.uri.query().unwrap_or_default())?;
        let signed = self.signed(&p, &way(&path), &line(&query))?;
        // Some programs say here what they mean to do. The rest says that too.
        query.remove("x-id");
        let (bucket, key) = path.trim_start_matches('/').split_once('/').unwrap_or((path.trim_start_matches('/'), ""));
        let what = wanted(&p.method, bucket, key, &query)?;
        if what != Buckets && bucket != self.r.bucket {
            return Err(no(format!("this key only opens the bucket {}", self.r.bucket)));
        }
        if !what.reads() && !self.write {
            return Err(no("this access is only for reading"));
        }
        if !key.is_empty() {
            self.inside(key)?;
        }
        if matches!(what, List | Uploads) && !query.get("prefix").map_or("", String::as_str).starts_with(&self.r.folder) {
            return Err(no(format!("this key only opens the folder {}. Set it as the prefix, or as the path to start in", self.r.folder)));
        }
        match what {
            Buckets => Ok(xml(StatusCode::OK, format!("<ListAllMyBucketsResult xmlns=\"{NS}\"><Owner><ID>pintu</ID><DisplayName>pintu</DisplayName></Owner><Buckets><Bucket><Name>{}</Name><CreationDate>2026-01-01T00:00:00.000Z</CreationDate></Bucket></Buckets></ListAllMyBucketsResult>", self.r.bucket))),
            Where => Ok(xml(StatusCode::OK, format!("<LocationConstraint xmlns=\"{NS}\">{}</LocationConstraint>", self.real.region))),
            Look => {
                let mut a = Response::new(body(""));
                if let Ok(region) = HeaderValue::from_str(&self.real.region) {
                    a.headers_mut().insert("x-amz-bucket-region", region);
                }
                Ok(a)
            }
            DeleteMany => self.delete_many(&self.whole(&signed, sent, &p.headers).await?).await,
            Finish => {
                let parts = parts(&self.whole(&signed, sent, &p.headers).await?)?;
                let h = self.only_if(key, &p.headers).await?;
                self.note("wrote", key);
                self.send(p.method, key, &query, h, None, Some((parts.len() as u64, body(parts)))).await
            }
            Put | Part => {
                let mut h = carried(&p.headers)?;
                h.retain(|k, _| k != "if-match" && k != "if-none-match");
                if what == Put {
                    h.extend(self.only_if(key, &p.headers).await?);
                }
                if what == Put {
                    self.note("wrote", key);
                }
                if let Some(from) = p.headers.get("x-amz-copy-source") {
                    h.insert("x-amz-copy-source".into(), self.source(from)?);
                    return self.send(p.method, key, &query, h, None, None).await;
                }
                let (length, content, sent) = self.unpacked(&signed, sent, &p.headers)?;
                if content.is_none() {
                    // It was made for what came here in pieces.
                    h.remove("content-md5");
                }
                self.send(p.method, key, &query, h, content, Some((length, sent))).await
            }
            Delete => {
                let h = self.only_if(key, &p.headers).await?;
                self.note("deleted", key);
                self.send(p.method, key, &query, h, None, None).await
            }
            Get => {
                if p.method == Method::GET {
                    self.note("read", key);
                }
                let mut h = carried(&p.headers)?;
                if Provider::of(&self.r) == Provider::Google {
                    // Otherwise Google unpacks files that are stored packed, and they arrive with another size.
                    h.insert("accept-encoding".into(), "gzip".into());
                }
                self.send(p.method, key, &query, h, None, None).await
            }
            // Google has no tags, and would send the file instead.
            Tags if Provider::of(&self.r) == Provider::Google => Ok(xml(StatusCode::OK, format!("<Tagging xmlns=\"{NS}\"><TagSet></TagSet></Tagging>"))),
            List | Uploads | Begin | Parts | Abort | Tags => {
                let h = if what == Begin { carried(&p.headers)? } else { BTreeMap::new() };
                self.send(p.method, key, &query, h, None, None).await
            }
        }
    }

    /// The conditions to pass on. Google only knows them for reading, and would overwrite the file without a word. So there the
    /// agent looks first. Two people in the same moment could still both get through, which is as close as it gets.
    async fn only_if(&self, key: &str, h: &HeaderMap) -> Result<BTreeMap<String, String>, No> {
        let h = conditions(h)?;
        if h.is_empty() || Provider::of(&self.r) != Provider::Google {
            return Ok(h);
        }
        let a = self.send(Method::HEAD, key, &Query::new(), BTreeMap::new(), None, None).await?;
        let now = match a.status() {
            s if s.is_success() => Some(a.headers().get("etag").and_then(|t| t.to_str().ok()).unwrap_or_default().trim_matches('"').to_string()),
            StatusCode::NOT_FOUND => None,
            s => return Err(No(StatusCode::SERVICE_UNAVAILABLE, "ServiceUnavailable", format!("the agent can't see whether this file is there: Google says {}", s.as_u16()))),
        };
        let is = |list: &str| now.as_ref().is_some_and(|now| list.split(',').map(str::trim).any(|t| t == "*" || t.trim_matches('"') == now));
        if h.get("if-match").is_some_and(|l| !is(l)) || h.get("if-none-match").is_some_and(|l| is(l)) {
            return Err(No(StatusCode::PRECONDITION_FAILED, "PreconditionFailed", "At least one of the conditions you set didn't hold".into()));
        }
        Ok(BTreeMap::new())
    }

    /// For the log of the agent: who did what to which file.
    fn note(&self, did: &str, key: &str) {
        tracing::info!("access {}: {} {did} {:?} in {}", self.access, self.account, key, self.r.name);
    }

    fn inside(&self, key: &str) -> Result<(), No> {
        if slippery(key) {
            return Err(bad("a name with . or .. between two / can't be passed on"));
        }
        if !key.starts_with(&self.r.folder) {
            return Err(no(format!("this key only opens the folder {}", self.r.folder)));
        }
        Ok(())
    }

    /// The file to copy from has to be one that this person may read.
    fn source(&self, from: &HeaderValue) -> Result<String, No> {
        let from = from.to_str().ok().filter(|f| !f.contains('?')).ok_or_else(|| no("pintu doesn't copy from old versions"))?;
        let from = unpercent(from).and_then(|b| String::from_utf8(b).ok()).ok_or_else(|| bad("the source has characters in it that can't be read"))?;
        let (bucket, key) = from.trim_start_matches('/').split_once('/').unwrap_or_default();
        if bucket != self.r.bucket || key.is_empty() {
            return Err(no(format!("this key only copies inside of the bucket {}", self.r.bucket)));
        }
        self.inside(key)?;
        self.note("copied", key);
        Ok(way(&format!("/{bucket}/{key}")))
    }

    // ---- who asks

    fn signed(&self, p: &Parts, path: &str, query: &str) -> Result<Signed, No> {
        let text = |k: &str| p.headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or_default();
        let wrong = |code, why: &str| No(StatusCode::FORBIDDEN, code, why.into());
        if query.contains("X-Amz-Signature=") {
            return Err(no("links to share don't work through pintu"));
        }
        let auth = text("authorization").strip_prefix("AWS4-HMAC-SHA256 ").ok_or_else(|| no("sign the request with the key from pintu, with version 4"))?;
        let part = |k: &str| auth.split(',').find_map(|x| x.trim().strip_prefix(k)).unwrap_or_default();
        let scope: Vec<&str> = part("Credential=").split('/').collect();
        let [id, day, region, "s3", "aws4_request"] = scope[..] else { return Err(no("the signature isn't one for S3")) };
        if id != self.account {
            return Err(wrong("InvalidAccessKeyId", "This isn't the key of this access. Every access has a new one"));
        }
        let date = text("x-amz-date");
        let at = chrono::NaiveDateTime::parse_from_str(date, "%Y%m%dT%H%M%SZ").map_err(|_| no("the request has no x-amz-date"))?.and_utc().timestamp();
        if (at - pintu_core::now_ms() / 1000).abs() > CLOCK || !date.starts_with(day) || day.len() != 8 {
            return Err(wrong("RequestTimeTooSkewed", "The clock of this computer and the one of the agent are too far apart"));
        }
        let names: Vec<&str> = part("SignedHeaders=").split(';').collect();
        if ["host", "x-amz-date", "x-amz-content-sha256"].iter().any(|n| !names.contains(n)) {
            return Err(no("host, x-amz-date and x-amz-content-sha256 have to be signed"));
        }
        // Each once and in order, as S3 wants it. Otherwise a short request could ask for a lot of work.
        if names.len() > 100 || !names.windows(2).all(|w| w[0] < w[1]) || names.iter().any(|n| !p.headers.contains_key(*n)) {
            return Err(no("the list of signed headers isn't right"));
        }
        if let Some(n) = p.headers.keys().find(|n| n.as_str().starts_with("x-amz-") && !names.contains(&n.as_str())) {
            return Err(no(format!("{n} has to be signed too")));
        }
        let mut lines = Vec::with_capacity(names.len());
        for n in &names {
            let all = p.headers.get_all(*n).iter().map(|v| v.to_str()).collect::<Result<Vec<_>, _>>().map_err(|_| bad(format!("{n} has characters in it that can't be read")))?;
            lines.push((*n, all.iter().map(|v| tidy(v)).collect::<Vec<_>>().join(",")));
        }
        let lines: Vec<(&str, &str)> = lines.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let content = text("x-amz-content-sha256").to_string();
        let signer = Signer { id, secret: &self.secret, region, service: "s3" };
        let signature = signer.signature(p.method.as_str(), path, query, &lines, &content);
        if !same(&signature, part("Signature=")) {
            return Err(wrong("SignatureDoesNotMatch", "The secret key is wrong"));
        }
        Ok(Signed { date: date.into(), region: region.into(), signature, content })
    }

    // ---- what comes with it

    /// How long the file is, the hash to go on with if there is one, and the file itself.
    fn unpacked(&self, s: &Signed, sent: Sent, h: &HeaderMap) -> Result<(u64, Option<String>, Body), No> {
        let number = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        let missing = || No(StatusCode::LENGTH_REQUIRED, "MissingContentLength", "Say how long the file is".into());
        let hash = hex::decode(&s.content).ok().filter(|h| h.len() == 32);
        let whole = hash.is_some() || s.content == "UNSIGNED-PAYLOAD";
        let mut sums = vec![];
        if let Some(hash) = hash {
            sums.push((String::new(), Sum::Sha256(Sha256::new()), Some(hash)));
        }
        let strange = |n: &str| No(StatusCode::NOT_IMPLEMENTED, "NotImplemented", format!("pintu doesn't know this checksum: {n}"));
        for n in h.keys().map(HeaderName::as_str).filter(|n| n.starts_with("x-amz-checksum-") && !["x-amz-checksum-type", "x-amz-checksum-algorithm", "x-amz-checksum-mode"].contains(n)) {
            let want = h.get(n).and_then(|v| base64::engine::general_purpose::STANDARD.decode(v.as_bytes()).ok()).ok_or_else(|| bad(format!("{n} can't be read")))?;
            sums.push((n.into(), Sum::of(n).ok_or_else(|| strange(n))?, Some(want)));
        }
        if !whole {
            for n in h.get("x-amz-trailer").and_then(|v| v.to_str().ok()).unwrap_or_default().split(',').map(|n| n.trim().to_ascii_lowercase()).filter(|n| !n.is_empty()) {
                sums.push((n.clone(), Sum::of(&n).ok_or_else(|| strange(&n))?, None));
            }
        }
        let chain = match s.content.as_str() {
            _ if whole => None,
            "STREAMING-AWS4-HMAC-SHA256-PAYLOAD" | "STREAMING-AWS4-HMAC-SHA256-PAYLOAD-TRAILER" => Some(Chain { secret: self.secret.clone(), region: s.region.clone(), date: s.date.clone(), before: s.signature.clone() }),
            "STREAMING-UNSIGNED-PAYLOAD-TRAILER" => None,
            _ => return Err(No(StatusCode::NOT_IMPLEMENTED, "NotImplemented", "pintu doesn't know this way to send a file".into())),
        };
        let length = number(if whole { "content-length" } else { "x-amz-decoded-content-length" }).ok_or_else(missing)?;
        let pieces = Pieces { sent, whole, held: vec![], chain, open: 0, left: length, after: String::new(), room: self.room.clone() };
        let upload = Upload { pieces, last: None, sums, over: false };
        let all = futures_util::stream::try_unfold(upload, |mut u| async move { Ok::<_, Box<dyn std::error::Error + Send + Sync>>(u.next().await?.map(|b| (Frame::data(b), u))) });
        Ok((length, whole.then(|| s.content.clone()), StreamBody::new(all).boxed_unsync()))
    }

    /// The same for a short list, which has to be here before anything is done with it.
    async fn whole(&self, s: &Signed, sent: Sent, h: &HeaderMap) -> Result<String, No> {
        let (length, _, mut sent) = self.unpacked(s, sent, h)?;
        if length > LIST as u64 {
            return Err(bad("the list is too long"));
        }
        let _room = self.room.acquire_many(length as u32).await.map_err(|_| bad("too much at once"))?;
        // It can't get longer than it said: hyper stops there, and so do the pieces.
        let mut all = vec![];
        while let Some(f) = sent.frame().await {
            let f = f.map_err(|e| bad(broken(&*e).map_or("the list didn't arrive", |b| b.0)))?;
            all.extend_from_slice(f.data_ref().map_or(&[][..], |d| d));
        }
        String::from_utf8(all).map_err(|_| malformed())
    }

    // ---- to the provider and back

    async fn send(&self, method: Method, key: &str, q: &Query, mut h: BTreeMap<String, String>, content: Option<String>, sent: Option<(u64, Body)>) -> Result<Response<Body>, No> {
        let who = Provider::of(&self.r).name();
        let (path, query) = (way(&format!("/{}{}{key}", self.r.bucket, if key.is_empty() { "" } else { "/" })), line(q));
        let url = reqwest::Url::parse(&format!("{}{path}{}{query}", self.real.endpoint, if query.is_empty() { "" } else { "?" })).map_err(|_| bad("this can't be passed on"))?;
        // What was checked has to be what arrives there, and not something that a library has tidied up.
        if url.path() != path || url.query().unwrap_or_default() != query {
            return Err(bad("this name can't be passed on"));
        }
        let content = content.unwrap_or_else(|| if sent.is_some() { "UNSIGNED-PAYLOAD".into() } else { hex::encode(Sha256::digest(b"")) });
        h.insert("x-amz-content-sha256".into(), content.clone());
        h.insert("x-amz-date".into(), s3::now());
        let tidied: Vec<(&str, String)> = h.iter().filter(|(k, _)| k.starts_with("x-amz-")).map(|(k, v)| (k.as_str(), tidy(v))).collect();
        let lines: Vec<(&str, &str)> = std::iter::once(("host", self.host.as_str())).chain(tidied.iter().map(|(k, v)| (*k, v.as_str()))).collect();
        let signer = Signer { id: &self.real.id, secret: &self.real.secret, region: &self.real.region, service: "s3" };
        let auth = signer.header_for(method.as_str(), &path, &query, &lines, &content);
        let reads = method == Method::GET || method == Method::HEAD;
        let mut ask = self.web.request(method, url).header("authorization", auth);
        for (k, v) in &h {
            ask = ask.header(k, v);
        }
        if let Some((length, sent)) = sent {
            ask = ask.header("content-length", length).body(reqwest::Body::wrap(Shared(parking_lot::Mutex::new(sent))));
        } else if !reads {
            ask = ask.header("content-length", 0);
        }
        let a = ask.send().await.map_err(|e| match broken(&e) {
            Some(b) => No(StatusCode::BAD_REQUEST, if b.0 == DAMAGED.0 { "BadDigest" } else { "IncompleteBody" }, b.0.into()),
            None => {
                let e = e.without_url();
                tracing::warn!("access {}: can't reach {who}: {e}", self.access);
                No(StatusCode::SERVICE_UNAVAILABLE, "ServiceUnavailable", format!("the agent can't reach {who} right now"))
            }
        })?;
        let status = a.status();
        if status.is_redirection() && status != StatusCode::NOT_MODIFIED || status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            // That is about the key of the agent, not about this person.
            let text = Limited::new(reqwest::Body::from(a), 64 << 10).collect().await.map(|b| String::from_utf8_lossy(&b.to_bytes()).into_owned()).unwrap_or_default();
            let why = s3::tag(&text, "Message").or_else(|| s3::tag(&text, "Code")).unwrap_or_default();
            tracing::warn!("access {}: {who} says {} to the agent: {why:?}", self.access, status.as_u16());
            return Err(no(format!("{who} doesn't let the agent do this ({}). Its log says why", status.as_u16())));
        }
        let (p, inside) = hyper::http::Response::<reqwest::Body>::from(a).into_parts();
        let mut out = Response::new(inside.map_err(Into::into).boxed_unsync());
        *out.status_mut() = status;
        for (k, v) in p.headers.iter().filter(|(k, _)| !["connection", "keep-alive", "transfer-encoding", "date", "server", "alt-svc", "set-cookie"].contains(&k.as_str())) {
            out.headers_mut().append(HeaderName::clone(k), v.clone());
        }
        Ok(out)
    }

    /// One by one, because Google can't delete many at once.
    async fn delete_many(&self, list: &str) -> Result<Response<Body>, No> {
        let all = pieces(list, "Object");
        if all.is_empty() || all.len() > 1000 || list.matches("<Object").count() != all.len() {
            return Err(malformed());
        }
        let quiet = pieces(list, "Quiet").first().is_some_and(|q| q.trim() == "true");
        let mut keys = vec![];
        for o in all {
            let [key] = pieces(o, "Key")[..] else { return Err(malformed()) };
            // Something more, like "only this version" or "only if it is still the same", changes what they mean.
            let more = !o.replacen(&format!("<Key>{key}</Key>"), "", 1).trim().is_empty();
            keys.push((unesc(key).ok_or_else(malformed)?, more));
        }
        let one = |(key, more): (String, bool)| -> BoxFuture<'_, String> { async move {
            let done = async {
                if more {
                    return Err(No(StatusCode::NOT_IMPLEMENTED, "NotImplemented", "pintu only deletes a file as it is now, without a version or a condition".into()));
                }
                self.inside(&key)?;
                self.note("deleted", &key);
                let a = self.send(Method::DELETE, &key, &Query::new(), BTreeMap::new(), None, None).await?;
                let status = a.status();
                if status.is_success() || status == StatusCode::NOT_FOUND {
                    return Ok(());
                }
                Err(No(status, "InternalError", format!("the provider says {}", status.as_u16())))
            };
            match done.await {
                Ok(()) if quiet => String::new(),
                Ok(()) => format!("<Deleted><Key>{}</Key></Deleted>", esc(&key)),
                Err(No(_, code, text)) => format!("<Error><Key>{}</Key><Code>{code}</Code><Message>{}</Message></Error>", esc(&key), esc(&text)),
            }
        }.boxed() };
        let all: Vec<_> = keys.into_iter().map(one).collect();
        let said: Vec<String> = futures_util::stream::iter(all).buffered(16).collect().await;
        Ok(xml(StatusCode::OK, format!("<DeleteResult xmlns=\"{NS}\">{}</DeleteResult>", said.concat())))
    }
}

const NS: &str = "http://s3.amazonaws.com/doc/2006-03-01/";

fn malformed() -> No {
    No(StatusCode::BAD_REQUEST, "MalformedXML", "This list can't be read".into())
}
/// Without spaces around it, and with one where there are several.
fn tidy(v: &str) -> String {
    v.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// The list of parts, written anew with only what every provider knows.
fn parts(list: &str) -> Result<String, No> {
    let mut out = format!("<CompleteMultipartUpload xmlns=\"{NS}\">");
    let all = pieces(list, "Part");
    if all.is_empty() || all.len() > 10_000 {
        return Err(malformed());
    }
    for p in all {
        let (number, tag) = (pieces(p, "PartNumber"), pieces(p, "ETag"));
        let (Some(number), Some(tag)) = (number.first().and_then(|n| n.trim().parse::<u32>().ok()), tag.first().and_then(|t| unesc(t))) else { return Err(malformed()) };
        out += &format!("<Part><PartNumber>{number}</PartNumber><ETag>{}</ETag></Part>", esc(&tag));
    }
    Ok(out + "</CompleteMultipartUpload>")
}

/// What someone sends, and whether anyone has looked at it. Kept here too, for what is left of it after a no.
#[derive(Clone)]
struct Sent(Arc<parking_lot::Mutex<(Incoming, bool)>>);
impl Sent {
    async fn throw_away(mut self) {
        let mut seen = 0;
        while let Some(Ok(f)) = self.frame().await {
            seen += f.data_ref().map_or(0, |d| d.len());
            if seen > 64 << 20 {
                return;
            }
        }
    }
}
impl hyper::body::Body for Sent {
    type Data = Bytes;
    type Error = Box<dyn std::error::Error + Send + Sync>;
    fn poll_frame(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let mut inside = self.0.lock();
        inside.1 = true;
        std::pin::Pin::new(&mut inside.0).poll_frame(cx).map_err(Into::into)
    }
}

/// The library wants a body that several threads could look at. Only one ever does.
struct Shared(parking_lot::Mutex<Body>);
impl hyper::body::Body for Shared {
    type Data = Bytes;
    type Error = Box<dyn std::error::Error + Send + Sync>;
    fn poll_frame(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        std::pin::Pin::new(self.get_mut().0.get_mut()).poll_frame(cx)
    }
}

// ---- uploads that come in pieces, each with its length and mostly with a signature

struct Chain {
    secret: String,
    region: String,
    date: String,
    before: String,
}
impl Chain {
    fn holds(&mut self, piece: &[u8], signature: &str) -> bool {
        let s = Signer { id: "", secret: &self.secret, region: &self.region, service: "s3" };
        let text = format!("AWS4-HMAC-SHA256-PAYLOAD\n{}\n{}\n{}\n{}\n{}", self.date, s.scope(&self.date), self.before, hex::encode(Sha256::digest(b"")), hex::encode(Sha256::digest(piece)));
        let right = s.seal(&self.date, &text);
        let good = same(&right, signature);
        self.before = right;
        good
    }
}

struct Pieces<B> {
    sent: B,
    /// It isn't in pieces at all, and only has to go through here.
    whole: bool,
    held: Vec<u8>,
    chain: Option<Chain>,
    /// So much is missing of a piece without a signature. Those go on as they come, however long they are.
    open: usize,
    /// So much of the file is still missing.
    left: u64,
    /// What came after the last piece.
    after: String,
    room: Arc<Semaphore>,
}
impl<B: hyper::body::Body<Data = Bytes> + Unpin> Pieces<B> {
    /// Nothing when there is no more.
    async fn frame(&mut self) -> Result<Option<Bytes>, Broken> {
        match tokio::time::timeout(IDLE, self.sent.frame()).await {
            Ok(Some(Ok(f))) => Ok(Some(f.into_data().unwrap_or_default())),
            Ok(None) => Ok(None),
            _ => Err(Broken("the file ended too early")),
        }
    }
    async fn more(&mut self) -> Result<(), Broken> {
        let new = self.frame().await?.ok_or(Broken("the file ended too early"))?;
        self.held.extend_from_slice(&new);
        Ok(())
    }
    async fn take(&mut self, n: usize) -> Result<Vec<u8>, Broken> {
        while self.held.len() < n {
            self.more().await?;
        }
        let rest = self.held.split_off(n);
        Ok(std::mem::replace(&mut self.held, rest))
    }
    async fn line_end(&mut self) -> Result<(), Broken> {
        if self.take(2).await? != b"\r\n" {
            return Err(Broken("the file came in pieces that can't be read"));
        }
        Ok(())
    }

    /// What comes next, and with a signature only once that is right. Nothing after the end.
    async fn next(&mut self) -> Result<Option<Bytes>, Broken> {
        if self.whole {
            return self.frame().await;
        }
        if self.open > 0 {
            return self.part().await.map(Some);
        }
        let end = loop {
            if let Some(i) = self.held.windows(2).take(1024).position(|w| w == b"\r\n") {
                break i;
            }
            if self.held.len() > 1024 {
                return Err(Broken("the file came in pieces that can't be read"));
            }
            self.more().await?;
        };
        let head = String::from_utf8(self.take(end + 2).await?).map_err(|_| Broken("the file came in pieces that can't be read"))?;
        let (size, more) = head.trim_end().split_once(';').unwrap_or((head.trim_end(), ""));
        let size = usize::from_str_radix(size, 16).ok().filter(|n| self.chain.is_none() || *n <= PIECE).ok_or(Broken("the file came in pieces that are too large"))?;
        self.left = self.left.checked_sub(size as u64).ok_or(Broken("the file is longer than it said"))?;
        if size > 0 && self.chain.is_none() {
            self.open = size;
            return self.part().await.map(Some);
        }
        let mut piece = vec![];
        if size > 0 {
            let room = self.room.clone();
            let _room = room.acquire_many(size as u32).await.map_err(|_| Broken("too much at once"))?;
            self.held.reserve_exact((size + 2).saturating_sub(self.held.len()));
            piece = self.take(size).await?;
            self.line_end().await?;
        }
        if let Some(c) = &mut self.chain {
            if !c.holds(&piece, more.strip_prefix("chunk-signature=").unwrap_or_default()) {
                return Err(Broken("a piece of the file arrived with a wrong signature"));
            }
        }
        if size > 0 {
            return Ok(Some(piece.into()));
        }
        if self.left > 0 {
            return Err(Broken("the file ended too early"));
        }
        // After the last piece come sums of the file.
        while let Some(new) = self.frame().await? {
            self.held.extend_from_slice(&new);
            if self.held.len() > 16 << 10 {
                return Err(Broken("the file is longer than it said"));
            }
        }
        self.after = String::from_utf8_lossy(&std::mem::take(&mut self.held)).into_owned();
        Ok(None)
    }

    async fn part(&mut self) -> Result<Bytes, Broken> {
        while self.held.is_empty() {
            self.more().await?;
        }
        let part = self.take(self.open.min(self.held.len())).await?;
        self.open -= part.len();
        if self.open == 0 {
            self.line_end().await?;
        }
        Ok(part.into())
    }
}

/// A file on its way to the provider. The last part of it waits here until everything adds up. Without that part the provider
/// throws the rest away, so nothing damaged takes the place of a good file.
struct Upload<B> {
    pieces: Pieces<B>,
    last: Option<Bytes>,
    /// What to add up, and what has to come out. When that isn't known yet, it comes at the end under this name.
    sums: Vec<(String, Sum, Option<Vec<u8>>)>,
    over: bool,
}
impl<B: hyper::body::Body<Data = Bytes> + Unpin> Upload<B> {
    async fn next(&mut self) -> Result<Option<Bytes>, Broken> {
        while !self.over {
            let Some(new) = self.pieces.next().await? else {
                self.over = true;
                let said = |name: &str| self.pieces.after.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).and_then(|(_, v)| base64::engine::general_purpose::STANDARD.decode(v.trim()).ok());
                for (name, sum, want) in self.sums.drain(..) {
                    if want.or_else(|| said(&name)) != Some(sum.end()) {
                        return Err(DAMAGED);
                    }
                }
                break;
            };
            if new.is_empty() {
                continue;
            }
            for (_, sum, _) in &mut self.sums {
                sum.add(&new);
            }
            if let Some(b) = self.last.replace(new) {
                return Ok(Some(b));
            }
        }
        Ok(self.last.take())
    }
}

/// The checksums that programs send with a file. Not every provider knows all of them, so they are checked here.
enum Sum {
    Crc(&'static [u64; 256], u64, usize),
    Sha1(sha1::Sha1),
    Sha256(Sha256),
}
const fn table(poly: u64) -> [u64; 256] {
    let mut all = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (mut x, mut n) = (i as u64, 0);
        while n < 8 {
            x = if x & 1 == 1 { x >> 1 ^ poly } else { x >> 1 };
            n += 1;
        }
        all[i] = x;
        i += 1;
    }
    all
}
static CRC32: [u64; 256] = table(0xEDB8_8320);
static CRC32C: [u64; 256] = table(0x82F6_3B78);
static CRC64: [u64; 256] = table(0x9A6C_9329_AC4B_C9B5);
impl Sum {
    fn of(name: &str) -> Option<Sum> {
        Some(match name.strip_prefix("x-amz-checksum-")? {
            "crc32" => Sum::Crc(&CRC32, u32::MAX as u64, 4),
            "crc32c" => Sum::Crc(&CRC32C, u32::MAX as u64, 4),
            "crc64nvme" => Sum::Crc(&CRC64, u64::MAX, 8),
            "sha1" => Sum::Sha1(sha1::Sha1::new()),
            "sha256" => Sum::Sha256(Sha256::new()),
            _ => return None,
        })
    }
    fn add(&mut self, b: &[u8]) {
        match self {
            Sum::Crc(t, x, _) => *x = b.iter().fold(*x, |x, b| t[((x ^ *b as u64) & 255) as usize] ^ x >> 8),
            Sum::Sha1(h) => h.update(b),
            Sum::Sha256(h) => h.update(b),
        }
    }
    fn end(self) -> Vec<u8> {
        match self {
            Sum::Crc(_, x, n) => (!x).to_be_bytes()[8 - n..].to_vec(),
            Sum::Sha1(h) => h.finalize().to_vec(),
            Sum::Sha256(h) => h.finalize().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door(folder: &str, write: bool) -> Door {
        let r = Guarded { name: "files".into(), kind: "hetzner".into(), bucket: "acme".into(), folder: folder.into(), region: "fsn1".into(), key: "real".into(), secret: "real-secret".into(), levels: vec!["read".into()], ..Default::default() };
        Door { access: 1, account: "pintu_budi_read_1".into(), write, secret: "budis".into(), real: real(&r).unwrap(), host: "fsn1.your-objectstorage.com".into(), web: web(&r).unwrap(), room: room(1), r }
    }
    fn asks(method: &str, address: &str) -> Result<What, No> {
        let (path, q) = address.split_once('?').unwrap_or((address, ""));
        let (bucket, key) = path.trim_start_matches('/').split_once('/').unwrap_or((path.trim_start_matches('/'), ""));
        wanted(&Method::from_bytes(method.as_bytes()).unwrap(), bucket, key, &query(q)?)
    }

    #[test]
    fn only_what_is_known_goes_through() {
        for (method, at, what) in [
            ("GET", "/", Buckets), ("GET", "/acme?list-type=2&prefix=a", List), ("GET", "/acme/?location", Where), ("HEAD", "/acme", Look), ("GET", "/acme?uploads&prefix=", Uploads), ("POST", "/acme?delete", DeleteMany),
            ("GET", "/acme/a.txt", Get), ("GET", "/acme/a.txt?tagging", Tags), ("HEAD", "/acme/a.txt?partNumber=1", Get), ("PUT", "/acme/a.txt", Put), ("PUT", "/acme/a.txt?partNumber=1&uploadId=x", Part), ("POST", "/acme/a.txt?uploads", Begin),
            ("POST", "/acme/a.txt?uploadId=x", Finish), ("GET", "/acme/a.txt?uploadId=x", Parts), ("DELETE", "/acme/a.txt?uploadId=x", Abort), ("DELETE", "/acme/a.txt", Delete),
        ] {
            assert_eq!(asks(method, at).unwrap(), what, "{method} {at}");
        }
        for (method, at) in [
            ("PUT", "/acme"), ("DELETE", "/acme"), ("PUT", "/acme?policy"), ("GET", "/acme?policy"), ("GET", "/acme?acl"), ("PUT", "/acme?acl"), ("GET", "/acme?versions"), ("PUT", "/acme?versioning"), ("GET", "/acme?list-type=2&versions"),
            ("GET", "/acme/a.txt?acl"), ("PUT", "/acme/a.txt?acl"), ("PUT", "/acme/a.txt?tagging"), ("DELETE", "/acme/a.txt?tagging"), ("GET", "/acme?tagging"), ("GET", "/acme/a.txt?tagging&versionId=1"), ("GET", "/acme/a.txt?versionId=1"), ("DELETE", "/acme/a.txt?versionId=1"), ("POST", "/acme"), ("POST", "/acme/a.txt?restore"), ("POST", "/acme/a.txt?select&select-type=2"),
            ("PUT", "/acme/a.txt?uploadId=x"), ("PUT", "/acme/a.txt?partNumber=1"), ("PUT", "/acme/a.txt?retention"), ("OPTIONS", "/acme/a.txt"), ("PUT", "/"), ("POST", "/?delete"), ("HEAD", "/"),
        ] {
            assert!(asks(method, at).is_err(), "{method} {at}");
        }
        assert!(asks("GET", "/acme?prefix=2026/&prefix=").is_err() && asks("GET", "/acme?prefix=a&%70refix=").is_err());
        assert!([Uploads, DeleteMany, Put, Part, Begin, Finish, Parts, Abort, Delete].iter().all(|w| !w.reads()));
    }

    #[test]
    fn a_folder_has_no_way_out() {
        let d = door("2026/", true);
        assert!(d.inside("2026/a.txt").is_ok() && d.inside("2026/a..b/...").is_ok() && d.inside("2026/a//b").is_ok());
        for bad in ["a.txt", "2027/a.txt", "/2026/a.txt", "2026", "2026/../a.txt", "2026/./a.txt", "2026/x/..", "2026/a\0"] {
            assert!(d.inside(bad).is_err(), "{bad}");
        }
        let from = |s: &str| d.source(&HeaderValue::from_str(s).unwrap());
        assert_eq!(from("acme/2026/a%20b.txt").unwrap(), "/acme/2026/a%20b.txt");
        assert_eq!(from("/acme/2026/a+b.txt").unwrap(), "/acme/2026/a%2Bb.txt");
        for bad in ["acme/secret.txt", "other/2026/a.txt", "/acme/2026/%2e%2e/secret.txt", "acme/2026/a.txt?versionId=1", "arn:aws:s3:::acme/2026/a.txt", "acme", ""] {
            assert!(from(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn nothing_opens_a_file_to_the_world() {
        let of = |list: &[(&str, &str)]| carried(&list.iter().map(|(k, v)| (HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap())).collect());
        let good = of(&[("content-type", "text/plain"), ("x-amz-meta-from", "a  b"), ("x-amz-acl", "private"), ("content-encoding", "aws-chunked,gzip"), ("x-amz-checksum-crc32", "x"), ("x-amz-security-token", "old"), ("x-amz-object-annotation-directive", "EXCLUDE"), ("cookie", "x"), ("authorization", "x")]).unwrap();
        assert_eq!(good.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(), ["content-encoding=gzip", "content-type=text/plain", "x-amz-meta-from=a  b"]);
        assert!(of(&[("content-encoding", "aws-chunked")]).unwrap().is_empty());
        for (k, v) in [("x-amz-acl", "public-read"), ("x-amz-grant-read", "uri=x"), ("x-amz-tagging", "a=b"), ("x-amz-object-lock-mode", "COMPLIANCE"), ("x-amz-bypass-governance-retention", "true"), ("x-amz-website-redirect-location", "/x"), ("x-amz-something-new", "1")] {
            assert!(of(&[(k, v)]).is_err(), "{k}");
        }
    }

    #[test]
    fn lists_are_read_strictly() {
        assert_eq!(unesc("a &amp; b&#13;&#xE9;&quot;").as_deref(), Some("a & b\ré\""));
        assert!([unesc("a & b"), unesc("&nbsp;"), unesc("<!-- x -->a"), unesc("&#xD800;")].iter().all(Option::is_none));
        assert_eq!(unesc(&esc("a<b>&\"c\"\r\n")).as_deref(), Some("a<b>&\"c\"\r\n"));
        let p = parts("<CompleteMultipartUpload><Part><ChecksumCRC32>x</ChecksumCRC32><ETag>&quot;abc&quot;</ETag><PartNumber>1</PartNumber></Part></CompleteMultipartUpload>").unwrap();
        assert!(p.contains("<PartNumber>1</PartNumber><ETag>&quot;abc&quot;</ETag>") && !p.contains("Checksum"));
        assert!(parts("<CompleteMultipartUpload></CompleteMultipartUpload>").is_err() && parts("<Part><PartNumber>x</PartNumber><ETag>a</ETag></Part>").is_err());
    }

    /// The example from the documentation of AWS: 65 KB and 1 KB of the letter a.
    #[tokio::test]
    async fn pieces_come_out_whole() {
        let signs = ["ad80c730a21e5b8d04586a2213dd63b9a0e99e0e2307b0ade35a65485a288648", "0055627c9e194cb4542bae2aa5492e3c1575bbb81b612b7d234b86a503ef5497", "b6c6ea8a5354eaf15b3cb7646744f4275b71ea724fed81ceb9323e279d449df9"];
        let sent = |signs: [&str; 3]| [format!("10000;chunk-signature={}\r\n{}\r\n", signs[0], "a".repeat(65536)), format!("400;chunk-signature={}\r\n{}\r\n", signs[1], "a".repeat(1024)), format!("0;chunk-signature={}\r\n\r\n", signs[2])].concat();
        let chain = || Some(Chain { secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(), region: "us-east-1".into(), date: "20130524T000000Z".into(), before: "4f232c4386841ef735655705268965c44a0e4690baa4adea153f7db9fa80a0a9".into() });
        async fn read(text: String, chain: Option<Chain>, left: u64) -> Result<usize, Broken> {
            // In parts of an odd size, the way a network brings them.
            let frames: Vec<_> = text.as_bytes().chunks(777).map(|c| Ok::<_, std::convert::Infallible>(Frame::data(Bytes::copy_from_slice(c)))).collect();
            let mut p = Pieces { sent: StreamBody::new(futures_util::stream::iter(frames)), whole: false, held: vec![], chain, open: 0, left, after: String::new(), room: Arc::new(Semaphore::new(ROOM)) };
            let mut n = 0;
            while let Some(b) = p.next().await? {
                assert!(b.iter().all(|x| *x == b'a'));
                n += b.len();
            }
            Ok(n)
        }
        assert_eq!(read(sent(signs), chain(), 66560).await.unwrap(), 66560);
        assert_eq!(read(sent(["", "", ""]), None, 66560).await.unwrap(), 66560);
        assert!(read(sent([signs[0], signs[0], signs[2]]), chain(), 66560).await.is_err());
        assert!(read(sent([signs[0], signs[1], ""]), chain(), 66560).await.is_err());
        assert!(read(sent(signs), chain(), 66000).await.is_err() && read(sent(signs), chain(), 70000).await.is_err());
        assert!(read("fffffff;x\r\n".into(), None, u64::MAX).await.is_err() && read("a\r\naaa".into(), None, 10).await.is_err() && read("x".repeat(3000), None, 10).await.is_err());
        assert_eq!(read("3\r\naaa\r\n0\r\nx-amz-checksum-crc32:AAAAAA==\r\n\r\n".into(), None, 3).await.unwrap(), 3);
    }

    #[test]
    fn sums_come_out_like_everywhere_else() {
        for (name, want) in [("crc32", "cbf43926"), ("crc32c", "e3069283"), ("crc64nvme", "ae8b14860a799888"), ("sha1", "f7c3bc1d808e04732adf679965ccc34ca7ae3441"), ("sha256", "15e2b0d3c33891ebb0f1ef609ec419420c20e320ce94c65fbc8c3312448eb225")] {
            let mut s = Sum::of(&format!("x-amz-checksum-{name}")).unwrap();
            s.add(b"1234");
            s.add(b"56789");
            assert_eq!(hex::encode(s.end()), want, "{name}");
        }
        assert!(Sum::of("x-amz-checksum-md5").is_none() && Sum::of("x-amz-meta-crc32").is_none());
    }

    #[test]
    fn a_small_request_makes_no_large_work() {
        let d = door("", false);
        let ask = |names: &str, more: &[(&str, &str)]| {
            let h = [("host", "x"), ("x-amz-content-sha256", "UNSIGNED-PAYLOAD"), ("x-amz-date", &s3::now())].map(|(k, v)| (k.to_string(), v.to_string()));
            let q = h.iter().fold(Request::get("/acme"), |q, (k, v)| q.header(k, v));
            let q = more.iter().fold(q, |q, (k, v)| q.header(*k, *v)).header("authorization", format!("AWS4-HMAC-SHA256 Credential=pintu_budi_read_1/{}/fsn1/s3/aws4_request, SignedHeaders={names}, Signature=0", &s3::now()[..8])).body(()).unwrap();
            d.signed(&q.into_parts().0, "/acme", "").map(|_| ()).map_err(|e| e.1)
        };
        let good = "host;x-amz-content-sha256;x-amz-date";
        assert_eq!(ask(good, &[]), Err("SignatureDoesNotMatch"));
        for (names, more) in [(format!("{good};{}", "x;".repeat(20_000)), &[("x", "a")][..]), (format!("{good};x-amz-date"), &[]), (format!("{good};x-not-there"), &[]), (good.into(), &[("x-amz-copy-source", "acme/a")])] {
            assert_eq!(ask(&names, more), Err("AccessDenied"), "{}", names.len());
        }
    }

    #[test]
    fn only_the_key_of_this_access_works() {
        let d = door("", false);
        let ask = |id: &str, secret: &str, date: &str| {
            let h = [("host", "127.0.0.1:19000"), ("x-amz-content-sha256", "UNSIGNED-PAYLOAD"), ("x-amz-date", date)];
            let auth = Signer { id, secret, region: "fsn1", service: "s3" }.header_for("GET", "/acme", "list-type=2", &h, "UNSIGNED-PAYLOAD");
            let q = h.iter().fold(Request::get("/acme?list-type=2"), |q, (k, v)| q.header(*k, *v)).header("authorization", auth).body(()).unwrap();
            d.signed(&q.into_parts().0, "/acme", "list-type=2").map(|_| ()).map_err(|e| e.1)
        };
        assert_eq!(ask("pintu_budi_read_1", "budis", &s3::now()), Ok(()));
        assert_eq!(ask("pintu_budi_read_1", "guess", &s3::now()), Err("SignatureDoesNotMatch"));
        assert_eq!(ask("pintu_budi_read_2", "budis", &s3::now()), Err("InvalidAccessKeyId"));
        assert_eq!(ask("pintu_budi_read_1", "budis", "20260101T000000Z"), Err("RequestTimeTooSkewed"));
    }
}
