//! How AI assistants talk to pintu: the Model Context Protocol, over plain HTTP. What they can do is in `tools`.
//!
//! There are two ways to speak it, and both work at this one address. Since 2026-07-28 every message says by itself which
//! version it speaks. Before that, a program said it once at the start, in a handshake. pintu keeps nothing between two
//! messages either way, so there are no sessions.

use super::auth::Ip;
use super::error::AppError;
use super::tokens::{self, Assistant};
use super::{assets, tools, App, AppState};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use serde_json::{json, Map, Value};

const NOW: &str = "2026-07-28";
/// With a handshake, the newest first.
const BEFORE: [&str; 2] = ["2025-11-25", "2025-06-18"];
const META: &str = "io.modelcontextprotocol";
/// How long a program may keep the list of tools before it asks again.
const KEEP_MS: i64 = 300_000;

/// The numbers for what can go wrong. The first five are those of JSON-RPC, the other two belong to MCP.
const NOT_JSON: i64 = -32700;
const NOT_A_REQUEST: i64 = -32600;
const NO_METHOD: i64 = -32601;
const BAD_PARAMS: i64 = -32602;
const TROUBLE: i64 = -32603;
const HEADERS_DIFFER: i64 = -32020;
const OTHER_VERSION: i64 = -32022;

/// Why there is no result.
struct Refusal {
    status: StatusCode,
    code: i64,
    text: String,
    data: Option<Value>,
}
impl Refusal {
    fn new(status: StatusCode, code: i64, text: impl Into<String>) -> Refusal {
        Refusal { status, code, text: text.into(), data: None }
    }
    fn bad(code: i64, text: impl Into<String>) -> Refusal {
        Refusal::new(StatusCode::BAD_REQUEST, code, text)
    }
    fn version(asked: &str) -> Refusal {
        let known: Vec<&str> = [NOW].into_iter().chain(BEFORE).collect();
        Refusal { data: Some(json!({ "supported": known, "requested": asked })), ..Refusal::bad(OTHER_VERSION, "Unsupported protocol version") }
    }
    /// `id` is the number of the message, when it could be read.
    fn answer(self, id: Option<Value>) -> Response {
        let mut e = json!({ "code": self.code, "message": self.text });
        if let Some(d) = self.data {
            e["data"] = d;
        }
        let mut body = json!({ "jsonrpc": "2.0", "error": e });
        if let Some(id) = id {
            body["id"] = id;
        }
        let mut r = (self.status, Json(body)).into_response();
        let h = r.headers_mut();
        match self.status {
            StatusCode::UNAUTHORIZED => h.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"pintu\"")),
            StatusCode::TOO_MANY_REQUESTS => h.insert(header::RETRY_AFTER, HeaderValue::from_static("60")),
            _ => None,
        };
        r
    }
}

fn text<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok()).map(str::trim)
}

/// A web page elsewhere must not reach a pintu inside through someone's browser. Programs don't send an origin. Only the
/// address in the settings counts: a page can make its own name point to pintu, and then the Host header says that name.
fn from_elsewhere(app: &App, h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN) else { return false };
    let place = |url: &str| url.split_once("://").map(|(_, rest)| rest.split('/').next().unwrap_or("").to_ascii_lowercase());
    let from = origin.to_str().ok().and_then(place);
    from.is_none() || from != place(&app.base_url())
}

/// Everything that is the same for every message, whatever it says.
async fn enter(app: &AppState, ip: String, h: &HeaderMap) -> Result<Assistant, Refusal> {
    let no = |status, text: String| Refusal::new(status, NOT_A_REQUEST, text);
    if from_elsewhere(app, h) {
        return Err(no(StatusCode::FORBIDDEN, "This came from another website".into()));
    }
    if !text(h, "content-type").is_some_and(|t| t.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json")) {
        return Err(no(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Send application/json".into()));
    }
    if !app.settings().mcp {
        return Err(no(StatusCode::FORBIDDEN, "An admin turned off MCP for this pintu".into()));
    }
    let who = tokens::assistant(app, h, ip).await.map_err(|e| match e {
        AppError::Unauthorized => no(StatusCode::UNAUTHORIZED, format!("This needs a personal token that is still good. The person can make one at {}/mcp", app.base_url())),
        e => trouble(e),
    })?;
    if !app.by_mcp.hit(&who.user.session) {
        return Err(no(StatusCode::TOO_MANY_REQUESTS, "Too many messages. Wait a minute".into()));
    }
    Ok(who)
}

/// Something that isn't about what was asked.
fn trouble(e: AppError) -> Refusal {
    if let AppError::Internal(m) = &e {
        tracing::error!("{m}");
    }
    let status = match e {
        AppError::Need(..) | AppError::Forbidden(_) => StatusCode::FORBIDDEN,
        AppError::Busy => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    Refusal::new(status, TROUBLE, e.message())
}

pub async fn post(State(app): State<AppState>, Ip(ip): Ip, h: HeaderMap, body: Bytes) -> Response {
    let read = serde_json::from_slice::<Value>(&body);
    let number = read.as_ref().ok().and_then(|m| m.get("id")).filter(|id| id.is_string() || id.is_number()).cloned();
    let who = match enter(&app, ip, &h).await {
        Ok(w) => w,
        Err(r) => return r.answer(number),
    };
    let Ok(message) = read else { return Refusal::bad(NOT_JSON, "That is not JSON").answer(None) };
    let (Some(method), "2.0") = (message["method"].as_str(), message["jsonrpc"].as_str().unwrap_or("")) else {
        return Refusal::bad(NOT_A_REQUEST, "Send one JSON-RPC 2.0 request at a time").answer(number);
    };
    let Some(id) = number else {
        return match message.get("id") {
            // Only for our information, and nothing here depends on it.
            None => StatusCode::ACCEPTED.into_response(),
            Some(_) => Refusal::bad(NOT_A_REQUEST, "The id has to be text or a number").answer(None),
        };
    };
    let empty = Map::new();
    let params = match message.get("params") {
        None => &empty,
        Some(Value::Object(p)) => p,
        Some(_) => return Refusal::bad(BAD_PARAMS, "params has to be an object").answer(Some(id)),
    };
    let done = match speaks_now(&h, method, params) {
        Ok(now) => run(&app, &who, now, method, params).await,
        Err(r) => Err(r),
    };
    match done {
        Ok(result) => Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response(),
        Err(r) => r.answer(Some(id)),
    }
}

/// Does this message speak the version of today, or one with a handshake? The headers have to say the same as the message,
/// because something in between may have read only them.
fn speaks_now(h: &HeaderMap, method: &str, params: &Map<String, Value>) -> Result<bool, Refusal> {
    let meta = params.get("_meta").and_then(Value::as_object);
    let said = meta.and_then(|m| m.get(&format!("{META}/protocolVersion"))).and_then(Value::as_str);
    let header = text(h, "mcp-protocol-version");
    let Some(version) = said else {
        return match header {
            // The one that starts a handshake says its version inside.
            _ if method == "initialize" => Ok(false),
            // Programs from before there was this header.
            None => Ok(false),
            Some(v) if BEFORE.contains(&v) => Ok(false),
            Some(NOW) => Err(Refusal::bad(BAD_PARAMS, format!("_meta has to say {META}/protocolVersion"))),
            Some(v) => Err(Refusal::version(v)),
        };
    };
    let differ = |name: &str, header: Option<&str>, body: &str| match header {
        Some(v) if v == body => Ok(()),
        Some(v) => Err(Refusal::bad(HEADERS_DIFFER, format!("Header mismatch: {name} says '{v}', and the message says '{body}'"))),
        None => Err(Refusal::bad(HEADERS_DIFFER, format!("Header mismatch: {name} is missing"))),
    };
    differ("MCP-Protocol-Version", header, version)?;
    if version != NOW {
        return Err(Refusal::version(version));
    }
    if !meta.and_then(|m| m.get(&format!("{META}/clientCapabilities"))).is_some_and(Value::is_object) {
        return Err(Refusal::bad(BAD_PARAMS, format!("_meta has to say {META}/clientCapabilities")));
    }
    differ("Mcp-Method", text(h, "mcp-method"), method)?;
    if method == "tools/call" {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        differ("Mcp-Name", text(h, "mcp-name").map(plain).as_deref(), name)?;
    }
    Ok(true)
}

/// A header can only hold simple letters. Everything else comes as `=?base64?…?=`.
fn plain(v: &str) -> String {
    let inside = v.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?="));
    let read = inside.and_then(|v| base64::engine::general_purpose::STANDARD.decode(v).ok()).and_then(|b| String::from_utf8(b).ok());
    read.unwrap_or_else(|| v.to_string())
}

async fn run(app: &AppState, who: &Assistant, now: bool, method: &str, params: &Map<String, Value>) -> Result<Value, Refusal> {
    let mut result = match method {
        "initialize" if !now => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = BEFORE.into_iter().find(|v| *v == asked).unwrap_or(BEFORE[0]);
            return Ok(json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": about(app), "instructions": tools::instructions(who) }));
        }
        "ping" if !now => return Ok(json!({})),
        "server/discover" if now => {
            let known: Vec<&str> = [NOW].into_iter().chain(BEFORE).collect();
            json!({ "supportedVersions": known, "capabilities": { "tools": {} }, "instructions": tools::instructions(who), "ttlMs": KEEP_MS, "cacheScope": "private" })
        }
        "tools/list" => {
            // They all fit in one answer, so nobody can have a place to go on from.
            if params.get("cursor").is_some_and(|c| !c.is_null()) {
                return Err(Refusal::new(StatusCode::OK, BAD_PARAMS, "There is no such cursor"));
            }
            let mut v = json!({ "tools": tools::list(who.rights) });
            if now {
                // What is in it depends on the token, so nobody else may get this copy.
                (v["ttlMs"], v["cacheScope"]) = (json!(KEEP_MS), json!("private"));
            }
            v
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").filter(|a| !a.is_null()).cloned().unwrap_or_else(|| json!({}));
            match tools::call(app, who, name, args).await {
                None => return Err(Refusal::new(StatusCode::OK, BAD_PARAMS, format!("Unknown tool: {name}"))),
                // As text too, for programs that don't read the other.
                Some(Ok(v)) => json!({ "content": [{ "type": "text", "text": v.to_string() }], "structuredContent": v, "isError": false }),
                Some(Err(e)) => {
                    if let AppError::Internal(m) = &e {
                        tracing::error!("{m}");
                    }
                    json!({ "content": [{ "type": "text", "text": e.message() }], "isError": true })
                }
            }
        }
        _ => return Err(Refusal::new(if now { StatusCode::NOT_FOUND } else { StatusCode::OK }, NO_METHOD, format!("Method not found: {method}"))),
    };
    if now {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({ format!("{META}/serverInfo"): about(app) });
    }
    Ok(result)
}

fn about(app: &App) -> Value {
    let url = app.base_url();
    json!({
        "name": "pintu", "title": app.settings().site_name, "version": env!("CARGO_PKG_VERSION"), "description": "Temporary access to servers, databases and files", "websiteUrl": url,
        "icons": [{ "src": format!("{url}/static/favicon.svg"), "mimeType": "image/svg+xml", "sizes": ["any"] }],
    })
}

/// The same address in a browser is the page with someone's tokens. A program that wants to listen gets a no: nothing here needs it.
pub async fn page(State(app): State<AppState>, h: HeaderMap) -> Response {
    let mut res = if text(&h, "accept").is_some_and(|a| a.contains("text/html")) { assets::spa(State(app)).await } else { only_post(State(app)).await };
    res.headers_mut().append(header::VARY, HeaderValue::from_static("accept"));
    res
}
pub async fn only_post(State(app): State<AppState>) -> Response {
    let text = format!("AI assistants send their messages here. Open {}/mcp in a browser to connect yours\n", app.base_url());
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")], text).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(headers: &[(&'static str, &str)], method: &str, params: Value) -> Result<bool, i64> {
        let mut h = HeaderMap::new();
        for (k, v) in headers {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        speaks_now(&h, method, params.as_object().unwrap()).map_err(|r| r.code)
    }
    fn meta(version: &str) -> Value {
        json!({ "io.modelcontextprotocol/protocolVersion": version, "io.modelcontextprotocol/clientCapabilities": {} })
    }

    #[test]
    fn both_ways_of_speaking_are_told_apart() {
        assert_eq!(asks(&[], "initialize", json!({ "protocolVersion": "2025-11-25" })), Ok(false));
        assert_eq!(asks(&[("mcp-protocol-version", "2025-06-18")], "tools/list", json!({})), Ok(false));
        assert_eq!(asks(&[], "tools/list", json!({})), Ok(false));
        assert_eq!(asks(&[("mcp-protocol-version", NOW), ("mcp-method", "tools/list")], "tools/list", json!({ "_meta": meta(NOW) })), Ok(true));
        // Its headers without its own words, and versions that nobody knows.
        assert_eq!(asks(&[("mcp-protocol-version", NOW)], "tools/list", json!({})), Err(BAD_PARAMS));
        assert_eq!(asks(&[("mcp-protocol-version", "1900-01-01")], "tools/list", json!({})), Err(OTHER_VERSION));
        assert_eq!(asks(&[("mcp-protocol-version", "2030-01-01"), ("mcp-method", "tools/list")], "tools/list", json!({ "_meta": meta("2030-01-01") })), Err(OTHER_VERSION));
    }

    #[test]
    fn headers_and_message_have_to_agree() {
        let call = |headers: &[(&'static str, &str)]| asks(headers, "tools/call", json!({ "name": "overview", "_meta": meta(NOW) }));
        let good = [("mcp-protocol-version", NOW), ("mcp-method", "tools/call"), ("mcp-name", "overview")];
        assert_eq!(call(&good), Ok(true));
        assert_eq!(call(&[good[0], good[1], ("mcp-name", "=?base64?b3ZlcnZpZXc=?=")]), Ok(true));
        assert_eq!(call(&good[..2]), Err(HEADERS_DIFFER));
        assert_eq!(call(&good[1..]), Err(HEADERS_DIFFER));
        assert_eq!(call(&[good[0], good[2]]), Err(HEADERS_DIFFER));
        assert_eq!(call(&[good[0], good[1], ("mcp-name", "end_access")]), Err(HEADERS_DIFFER));
        assert_eq!(call(&[("mcp-protocol-version", "2025-11-25"), good[1], good[2]]), Err(HEADERS_DIFFER));
        let bare = json!({ "name": "overview", "_meta": { "io.modelcontextprotocol/protocolVersion": NOW } });
        assert_eq!(asks(&good, "tools/call", bare), Err(BAD_PARAMS));
    }
}
