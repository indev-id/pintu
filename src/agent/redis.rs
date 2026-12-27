//! Redis and Valkey: an ACL user for one access. Without `ACL SAVE` it also ends when Redis restarts.

use super::config::Guarded;
use anyhow::{ensure, Context, Result};
use pintu_core::proto::Start;
use redis::aio::MultiplexedConnection;

async fn connect(r: &Guarded) -> Result<MultiplexedConnection> {
    let url = r.url()?;
    ensure!(!r.use_tls()? || url.starts_with("rediss://"), "use rediss:// in the url. If only trusted machines are in between, set tls = \"off\"");
    let url = url.replacen("valkey://", "redis://", 1);
    let client = if url.starts_with("rediss://") && !r.tls_ca.is_empty() {
        let ca = std::fs::read(&r.tls_ca).with_context(|| format!("can't read {}", r.tls_ca))?;
        redis::Client::build_with_tls(url, redis::TlsCertificates { client_tls: None, root_cert: Some(ca) })?
    } else {
        redis::Client::open(url)?
    };
    client.get_multiplexed_async_connection().await.context("can't sign in to Redis")
}

fn rules(r: &Guarded, level: &str, password: &str) -> Vec<String> {
    let mut a: Vec<String> = vec!["reset".into(), "on".into(), format!("#{}", pintu_core::sha256_hex(password))];
    if r.keys.is_empty() {
        a.push("~*".into());
    }
    a.extend(r.keys.iter().map(|k| format!("~{k}")));
    a.extend(["+@read", "+@connection"].map(String::from));
    if level == "write" {
        a.extend(["+@write", "+@transaction"].map(String::from));
    }
    // Last, so it takes away what the groups above bring along: FLUSHALL, CONFIG, MIGRATE and the like.
    a.extend(["-@admin", "-@dangerous", "-@scripting", "+info"].map(String::from));
    if !r.keys.is_empty() {
        // These show the names of all keys, also of those that stay closed. A name can be a secret, like session:<token>.
        a.extend(["-scan", "-randomkey"].map(String::from));
    }
    a
}

pub async fn create(r: &Guarded, s: &Start, account: &str, password: &str) -> Result<()> {
    let mut c = connect(r).await?;
    let mut cmd = redis::cmd("ACL");
    cmd.arg("SETUSER").arg(account);
    for a in rules(r, &s.level, password) {
        cmd.arg(a);
    }
    cmd.query_async::<()>(&mut c).await?;
    Ok(())
}

pub async fn remove(r: &Guarded, account: &str) -> Result<()> {
    let mut c = connect(r).await?;
    // Also ends the connections of this user.
    redis::cmd("ACL").arg("DELUSER").arg(account).query_async::<i64>(&mut c).await?;
    Ok(())
}

pub async fn check(r: &Guarded) -> Result<String> {
    let mut c = connect(r).await?;
    let default: Vec<String> = redis::cmd("ACL").arg("LIST").query_async(&mut c).await.context("the user in the url may not make accounts. It needs +acl, and Redis 6 or newer")?;
    let open = default.iter().any(|l| l.starts_with("user default on") && l.contains(" nopass "));
    ensure!(!open, "this Redis lets everyone in without a password, so accounts would change nothing. Set requirepass first");
    let info: String = redis::cmd("INFO").arg("server").query_async(&mut c).await?;
    let version = |name: &str| info.lines().find_map(|l| l.strip_prefix(name)).map(str::trim);
    Ok(match version("valkey_version:") {
        Some(v) => format!("Valkey {v}"),
        None => format!("Redis {}", version("redis_version:").unwrap_or("")),
    })
}
