//! MySQL and MariaDB: a user for one access, in one database.

use super::config::Guarded;
use anyhow::{ensure, Context, Result};
use pintu_core::proto::Start;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, OptsBuilder, SslOpts};

async fn connect(r: &Guarded) -> Result<Conn> {
    let opts = mysql_async::Opts::from_url(&r.url()?.replacen("mariadb://", "mysql://", 1)).map_err(|_| anyhow::anyhow!("{}: the url is not one of MySQL", r.name))?;
    let tls = r.use_tls()?.then(|| {
        let mut o = SslOpts::default();
        if !r.tls_ca.is_empty() {
            o = o.with_root_certs(vec![std::path::PathBuf::from(&r.tls_ca).into()]);
        }
        o
    });
    // A socket is found by itself on this machine, but then the server sees another address than people will have.
    let opts = OptsBuilder::from_opts(opts).ssl_opts(tls).prefer_socket(false);
    Conn::new(opts).await.map_err(|e| anyhow::anyhow!("{e}")).context("can't sign in to MySQL")
}

fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}
/// In a GRANT, _ and % stand for other characters, which would open databases with a similar name.
fn database(s: &str) -> String {
    format!("`{}`", s.replace('`', "``").replace('_', "\\_").replace('%', "\\%"))
}

/// The address that the server sees this agent come from. Accounts only work from there, so only through the tunnel.
async fn from(c: &mut Conn) -> Result<String> {
    let me: String = c.query_first("SELECT USER()").await?.context("MySQL did not say who we are")?;
    Ok(me.rsplit_once('@').map(|(_, h)| h.to_string()).unwrap_or_default())
}

pub async fn create(r: &Guarded, s: &Start, account: &str, password: &str) -> Result<()> {
    let mut c = connect(r).await?;
    let host = if r.direct.is_empty() { from(&mut c).await? } else { "%".into() };
    let user = format!("{}@{}", literal(account), literal(&host));
    // No triggers, events or routines: they would keep running after the account is gone. No views either: those work in
    // the name of whoever made them, so MySQL would not let the account go, and MariaDB would break them.
    let rights = match s.level.as_str() {
        "schema" => "SELECT, INSERT, UPDATE, DELETE, CREATE, ALTER, DROP, INDEX, REFERENCES, SHOW VIEW, CREATE TEMPORARY TABLES, LOCK TABLES",
        "write" => "SELECT, INSERT, UPDATE, DELETE, SHOW VIEW",
        _ => "SELECT, SHOW VIEW",
    };
    c.query_drop(format!("CREATE USER {user} IDENTIFIED BY {} WITH MAX_USER_CONNECTIONS 20", literal(password))).await?;
    if let Err(e) = c.query_drop(format!("GRANT {rights} ON {}.* TO {user}", database(&r.database()?))).await {
        let _ = c.query_drop(format!("DROP USER {user}")).await;
        return Err(e.into());
    }
    let _ = c.disconnect().await;
    Ok(())
}

pub async fn remove(r: &Guarded, account: &str) -> Result<()> {
    let mut c = connect(r).await?;
    let hosts: Vec<String> = c.exec("SELECT Host FROM mysql.user WHERE User = ?", (account,)).await?;
    for h in &hosts {
        let _ = c.query_drop(format!("ALTER USER {}@{} ACCOUNT LOCK", literal(account), literal(h))).await;
    }
    // Dropping a user doesn't end what it has open.
    let mut stays = Ok(());
    let open: Vec<mysql_async::Row> = c.query("SHOW FULL PROCESSLIST").await?;
    for row in open {
        let (id, user): (Option<u64>, Option<String>) = (row.get(0), row.get(1));
        if let (Some(id), Some(true)) = (id, user.map(|u| u == account)) {
            match c.query_drop(format!("KILL {id}")).await {
                // 1094: it ended by itself.
                Err(mysql_async::Error::Server(e)) if e.code == 1094 => {}
                Err(e) => stays = Err(e),
                Ok(()) => {}
            }
        }
    }
    for h in &hosts {
        c.query_drop(format!("DROP USER {}@{}", literal(account), literal(h))).await?;
    }
    let _ = c.disconnect().await;
    stays.context("the account is gone, but a connection of it is still open")
}

pub async fn check(r: &Guarded) -> Result<String> {
    let mut c = connect(r).await?;
    let version: String = c.query_first("SELECT VERSION()").await?.unwrap_or_default();
    let grants: Vec<String> = c.query("SHOW GRANTS").await?;
    let has = |g: &str| grants.iter().any(|l| l.contains(" ON *.* ") && (l.contains("ALL PRIVILEGES") || l.contains(g)));
    ensure!(has("CREATE USER"), "the user in the url may not make accounts. It needs CREATE USER, and GRANT OPTION on {}", r.database()?);
    c.query_drop("SELECT User, Host FROM mysql.user LIMIT 1").await.context("the user in the url can't see which accounts there are, so it could never remove one. GRANT SELECT ON mysql.user to it")?;
    ensure!(has("PROCESS") && ["CONNECTION_ADMIN", "CONNECTION ADMIN", "SUPER"].iter().any(|g| has(g)), "the user in the url can't end what people have open. Give it PROCESS and CONNECTION_ADMIN, or CONNECTION ADMIN on MariaDB");
    let found: Option<String> = c.exec_first("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = ?", (r.database()?,)).await?;
    ensure!(found.is_some(), "there is no database {}", r.database()?);
    let _ = c.disconnect().await;
    Ok(if version.contains("MariaDB") { format!("MariaDB {}", version.split('-').next().unwrap_or("")) } else { format!("MySQL {version}") })
}

#[cfg(test)]
mod tests {
    #[test]
    fn wildcards_in_names_mean_themselves() {
        assert_eq!(super::database("shop_eu"), "`shop\\_eu`");
        assert_eq!(super::literal("a'b\\"), "'a''b\\\\'");
    }
}
