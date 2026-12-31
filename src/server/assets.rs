//! The web page, compiled into the program, and the program itself for other machines.

use super::{App, AppState};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use std::borrow::Cow;
use tokio::io::AsyncReadExt;
use tokio::sync::OnceCell;

macro_rules! assets {
    ($($path:literal => $mime:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/", $path)) as &[u8], $mime)),*]
    };
}
static ASSETS: &[(&str, &[u8], &str)] = assets! {
    "index.html" => "text/html; charset=utf-8",
    "boot.js" => "text/javascript; charset=utf-8",
    "lib.js" => "text/javascript; charset=utf-8",
    "brand.js" => "text/javascript; charset=utf-8",
    "faces.js" => "text/javascript; charset=utf-8",
    "live.js" => "text/javascript; charset=utf-8",
    "mcp.js" => "text/javascript; charset=utf-8",
    "ui.js" => "text/javascript; charset=utf-8",
    "common.js" => "text/javascript; charset=utf-8",
    "pick.js" => "text/javascript; charset=utf-8",
    "list.js" => "text/javascript; charset=utf-8",
    "flow.js" => "text/javascript; charset=utf-8",
    "signin.js" => "text/javascript; charset=utf-8",
    "scene.js" => "text/javascript; charset=utf-8",
    "search.js" => "text/javascript; charset=utf-8",
    "home.js" => "text/javascript; charset=utf-8",
    "requests.js" => "text/javascript; charset=utf-8",
    "recordings.js" => "text/javascript; charset=utf-8",
    "player.js" => "text/javascript; charset=utf-8",
    "resources.js" => "text/javascript; charset=utf-8",
    "workspaces.js" => "text/javascript; charset=utf-8",
    "access.js" => "text/javascript; charset=utf-8",
    "connect.js" => "text/javascript; charset=utf-8",
    "metrics.js" => "text/javascript; charset=utf-8",
    "audit.js" => "text/javascript; charset=utf-8",
    "rules.js" => "text/javascript; charset=utf-8",
    "agents.js" => "text/javascript; charset=utf-8",
    "team.js" => "text/javascript; charset=utf-8",
    "settings.js" => "text/javascript; charset=utf-8",
    "profile.js" => "text/javascript; charset=utf-8",
    "app.js" => "text/javascript; charset=utf-8",
    "app.css" => "text/css; charset=utf-8",
    "favicon.svg" => "image/svg+xml",
    "icon-180.png" => "image/png",
    "xterm/xterm.mjs" => "text/javascript; charset=utf-8",
    "xterm/xterm.css" => "text/css; charset=utf-8",
    "fonts/inter.woff2" => "font/woff2",
    "logos/apple.svg" => "image/svg+xml",
    "logos/b2.svg" => "image/svg+xml",
    "logos/claude.svg" => "image/svg+xml",
    "logos/codex.svg" => "image/svg+xml",
    "logos/cursor.svg" => "image/svg+xml",
    "logos/gemini.svg" => "image/svg+xml",
    "logos/gcs.svg" => "image/svg+xml",
    "logos/hetzner.svg" => "image/svg+xml",
    "logos/kubernetes.svg" => "image/svg+xml",
    "logos/linode.svg" => "image/svg+xml",
    "logos/mariadb.svg" => "image/svg+xml",
    "logos/mcp.svg" => "image/svg+xml",
    "logos/minio.svg" => "image/svg+xml",
    "logos/mongodb.svg" => "image/svg+xml",
    "logos/mssql.svg" => "image/svg+xml",
    "logos/mysql.svg" => "image/svg+xml",
    "logos/postgres.svg" => "image/svg+xml",
    "logos/r2.svg" => "image/svg+xml",
    "logos/redis.svg" => "image/svg+xml",
    "logos/s3.svg" => "image/svg+xml",
    "logos/silo.svg" => "image/svg+xml",
    "logos/slack.svg" => "image/svg+xml",
    "logos/spaces.svg" => "image/svg+xml",
    "logos/ssh.svg" => "image/svg+xml",
    "logos/valkey.svg" => "image/svg+xml",
    "logos/vscode.svg" => "image/svg+xml",
    "logos/windows.svg" => "image/svg+xml",
};
const INSTALLER: &str = include_str!("../../install.sh");
const RELEASES: &str = "https://github.com/indev-id/pintu/releases/latest/download";

fn read(app: &App, path: &str) -> Option<(Cow<'static, [u8]>, &'static str)> {
    let (_, bytes, mime) = ASSETS.iter().find(|a| a.0 == path)?;
    match &app.opt.dev_assets {
        Some(d) => std::fs::read(d.join(path)).ok().map(|b| (b.into(), *mime)),
        None => Some(((*bytes).into(), mime)),
    }
}

pub async fn serve(State(app): State<AppState>, Path(path): Path<String>, h: HeaderMap) -> Response {
    let Some((bytes, mime)) = read(&app, &path) else { return StatusCode::NOT_FOUND.into_response() };
    // FNV-1a, only to notice a new version.
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    let etag = format!("\"{hash:016x}\"");
    let cache = if path.starts_with("fonts/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    if h.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains(&etag)) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache), (header::ETAG, &etag)], bytes.into_owned()).into_response()
}

pub async fn spa(State(app): State<AppState>) -> Response {
    let (html, mime) = read(&app, "index.html").unwrap_or_default();
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache")], html.into_owned()).into_response()
}

/// The installer, which then fetches the program from here. So agents and people get the same version as the server.
pub async fn installer(State(app): State<AppState>) -> Response {
    ([(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8")], INSTALLER.replace("SERVER=\"\"", &format!("SERVER=\"{}\"", app.base_url()))).into_response()
}

pub fn platform() -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        a => a,
    };
    format!("pintu-{}-{arch}", if cfg!(target_os = "macos") { "darwin" } else { std::env::consts::OS })
}

/// This very program. In pieces, because it is large and many agents may update at the same time.
async fn own(sum: bool) -> std::io::Result<Response> {
    // On Linux this also works after an upgrade replaced the file, when the path doesn't lead to it anymore.
    let path = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe()? };
    let f = tokio::fs::File::open(path).await?;
    if sum {
        static SUM: OnceCell<String> = OnceCell::const_new();
        let hash = SUM.get_or_try_init(|| async {
            use sha2::Digest;
            let mut f = f.into_std().await;
            let hash = tokio::task::spawn_blocking(move || {
                let mut h = sha2::Sha256::new();
                let mut part = vec![0; 1 << 20];
                loop {
                    match std::io::Read::read(&mut f, &mut part)? {
                        0 => return Ok::<_, std::io::Error>(hex::encode(h.finalize())),
                        n => h.update(&part[..n]),
                    }
                }
            });
            hash.await.map_err(std::io::Error::other)?
        });
        return Ok(format!("{}  {}\n", hash.await?, platform()).into_response());
    }
    let size = f.metadata().await?.len();
    let parts = futures_util::stream::try_unfold(f, |mut f| async move {
        let mut part = vec![0; 64 << 10];
        let n = f.read(&mut part).await?;
        part.truncate(n);
        Ok::<_, std::io::Error>((n > 0).then_some((part, f)))
    });
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, size.to_string())], Body::from_stream(parts)).into_response())
}

pub async fn download(Path(file): Path<String>) -> Response {
    if !file.starts_with("pintu-") || !file.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (name, sum) = file.strip_suffix(".sha256").map_or((file.as_str(), false), |n| (n, true));
    if name == platform() {
        match own(sum).await {
            Ok(r) => return r,
            Err(e) => tracing::warn!("can't hand out this program, so it comes from GitHub: {e}"),
        }
    }
    Redirect::temporary(&format!("{RELEASES}/{file}")).into_response()
}
