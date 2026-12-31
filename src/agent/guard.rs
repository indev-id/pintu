//! Makes accounts and takes them away again, for every kind of resource.

use super::config::Guarded;
use super::{files, k8s, mongo, mssql, mysql, postgres, redis, s3, ssh};
use anyhow::{Context, Result};
use pintu_core::proto::{Credentials, Kind, Start};
use std::time::Duration;

/// The name says whose account it is and which access it belongs to: pintu_budi_read_42.
/// 32 characters are the most that MySQL and Linux take.
pub fn account_name(prefix: &str, handle: &str, level: &str, access: i64) -> String {
    let clean = |s: &str, n: usize| s.chars().filter(char::is_ascii_alphanumeric).take(n).collect::<String>().to_ascii_lowercase();
    let tail = format!("_{}_{access}", clean(level, 6));
    let room = 32usize.saturating_sub(prefix.len() + 1 + tail.len());
    format!("{prefix}_{}{tail}", clean(handle, room.min(12)))
}

/// Whatever happens elsewhere, only accounts that pintu made are ever touched: prefix_person_level_access.
pub fn is_ours(account: &str, access: i64) -> bool {
    let parts: Vec<&str> = account.split('_').collect();
    parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric())) && parts[3] == access.to_string()
}

async fn within<T>(seconds: u64, what: &str, f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(Duration::from_secs(seconds), f).await.with_context(|| format!("{what} took too long"))?
}

/// PostgreSQL refuses changes to the same tables from two sides at once ("tuple concurrently updated"), so accounts there
/// are made and removed one after the other.
async fn turn(r: &Guarded) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>> {
    static TURNS: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>> = std::sync::LazyLock::new(Default::default);
    if r.kind()? != Kind::Postgres {
        return Ok(None);
    }
    let one = TURNS.lock().entry(r.address()?).or_default().clone();
    Ok(Some(one.lock_owned().await))
}

/// There already is an account with this name, from someone else. It is not ours to remove.
#[derive(Debug)]
pub struct Taken(pub String);
impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "there already is an account called {}. If two pintu servers share this place, give one of the agents another prefix", self.0)
    }
}
impl std::error::Error for Taken {}

/// Did it fail only because the answer took too long? Then it can still happen later.
pub fn is_late(e: &anyhow::Error) -> bool {
    e.chain().any(|x| x.is::<tokio::time::error::Elapsed>() || x.downcast_ref::<reqwest::Error>().is_some_and(reqwest::Error::is_timeout))
}

pub async fn create(r: &Guarded, s: &Start, account: &str, key: &str, state: &std::path::Path) -> Result<Credentials> {
    let _turn = tokio::time::timeout(Duration::from_secs(8), turn(r)).await.context("the database is busy with others")??;
    let password = pintu_core::random_password();
    let mut c = Credentials { username: account.into(), password: password.clone(), database: r.database()?, expires_at: s.expires_at, ..Default::default() };
    let made = async {
        match r.kind()? {
            Kind::Postgres => postgres::create(r, s, account, &password).await?,
            Kind::Mysql => mysql::create(r, s, account, &password).await?,
            Kind::Mssql => mssql::create(r, s, account, &password).await?,
            Kind::Mongodb => mongo::create(r, s, account, &password).await?,
            Kind::Redis => redis::create(r, s, account, &password).await?,
            Kind::S3 if s3::through(r) => files::open(r, s, account, state, &mut c).await?,
            Kind::S3 => s3::create(r, s, account, key, &mut c).await?,
            Kind::Kubernetes => k8s::create(r, s, account, &mut c).await?,
            Kind::Ssh => {
                if r.record {
                    // The agent stands in between and signs in by itself. Nobody gets something that sshd would accept too.
                    c.host_keys = vec![super::relay::ready(r, s, state).await?];
                } else {
                    c.certificate = ssh::certificate(r, s, state).await?;
                    c.host_keys = ssh::host_keys(r);
                }
                c.username = s.level.clone();
                c.password.clear();
            }
            Kind::Logs | Kind::Tcp => {
                c.username.clear();
                c.password.clear();
            }
        }
        Ok(())
    };
    within(18, "making the account", made).await?;
    Ok(c)
}

pub async fn remove(r: &Guarded, account: &str, key: &str, access: i64) -> Result<()> {
    if !r.kind()?.has_accounts() {
        return Ok(());
    }
    anyhow::ensure!(is_ours(account, access), "{account} is not an account of pintu");
    let _turn = turn(r).await?;
    within(15, "removing the account", async {
        match r.kind()? {
            Kind::Postgres => postgres::remove(r, account).await,
            Kind::Mysql => mysql::remove(r, account).await,
            Kind::Mssql => mssql::remove(r, account).await,
            Kind::Mongodb => mongo::remove(r, account).await,
            Kind::Redis => redis::remove(r, account).await,
            // Nothing was made there. Once the access is over, the agent lets nobody through.
            Kind::S3 if s3::through(r) => Ok(()),
            Kind::S3 => s3::remove(r, account, key).await,
            Kind::Kubernetes => k8s::remove(r, account).await,
            // These have no account. Closing the connections is all there is to do.
            Kind::Ssh | Kind::Logs | Kind::Tcp => Ok(()),
        }
    })
    .await
}

/// Can the agent do its work here? Says what it found.
pub async fn check(r: &Guarded) -> Result<String> {
    r.check()?;
    within(40, "the check", async {
        match r.kind()? {
            Kind::Postgres => postgres::check(r).await,
            Kind::Mysql => mysql::check(r).await,
            Kind::Mssql => mssql::check(r).await,
            Kind::Mongodb => mongo::check(r).await,
            Kind::Redis => redis::check(r).await,
            Kind::S3 if s3::through(r) => files::check(r).await,
            Kind::S3 => s3::check(r).await,
            Kind::Kubernetes => k8s::check(r).await,
            Kind::Logs => {
                let n = super::logs::files(r).await.len();
                anyhow::ensure!(n > 0, "no file fits {}, or this user may not read them", r.files.join(", "));
                Ok(format!("{n} file{}", if n == 1 { "" } else { "s" }))
            }
            Kind::Ssh | Kind::Tcp => {
                dial(r).await?;
                Ok("answers".into())
            }
        }
    })
    .await
}

pub async fn dial(r: &Guarded) -> Result<tokio::net::TcpStream> {
    anyhow::ensure!(r.kind()? != Kind::S3, "people reach {} by themselves, with the key they got", r.name);
    let to = r.address()?;
    let s = tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect(&to)).await.with_context(|| format!("{} does not answer", r.name))?;
    let s = s.with_context(|| format!("can't connect to {}", r.name))?;
    s.set_nodelay(true)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_fit_everywhere() {
        assert_eq!(account_name("pintu", "budi", "read", 42), "pintu_budi_read_42");
        assert_eq!(account_name("pintu", "ko-ko'; --", "write", 7), "pintu_koko_write_7");
        let long = account_name("prefix12", "abcdefghijkl", "schema", 123456789012);
        assert!(long.len() <= 32 && long.ends_with("_schema_123456789012"), "{long}");
    }

    #[tokio::test]
    async fn never_removes_what_pintu_did_not_make() {
        let r = Guarded { name: "x".into(), kind: "redis".into(), address: "127.0.0.1:1".into(), levels: vec!["read".into()], ..Default::default() };
        for bad in ["postgres", "root", "pintuadmin", "pintu_admin", "pintu_a\"; DROP_read_1", "pintu_budi_read_2", "pintu__read_1"] {
            assert!(!is_ours(bad, 1), "{bad}");
            assert!(remove(&r, bad, "", 1).await.unwrap_err().to_string().contains("not an account of pintu"), "{bad}");
        }
        assert!(is_ours(&account_name("pintu", "budi", "read", 1), 1));
    }
}
