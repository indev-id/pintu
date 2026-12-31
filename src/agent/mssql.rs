//! Microsoft SQL Server: a login for one access, and a user for it in one database.

use super::config::Guarded;
use anyhow::{anyhow, bail, ensure, Context, Result};
use pintu_core::proto::Start;
use std::time::Duration;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, Row};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type Db = Client<Compat<TcpStream>>;

fn say(e: tiberius::error::Error) -> anyhow::Error {
    match &e {
        tiberius::error::Error::Server(t) => anyhow!("SQL Server says: {}", t.message()),
        _ => anyhow!("{e}"),
    }
}

/// The name and password in the url, where special characters are written like %40.
fn who(r: &Guarded) -> Result<(String, String)> {
    let bad = || anyhow!("{}: the url is not one of SQL Server. Write it like mssql://pintu_admin:password@db.internal/orders", r.name);
    let url = reqwest::Url::parse(&r.url()?).map_err(|_| bad())?;
    let read = |s: &str| super::s3::unpercent(s).and_then(|b| String::from_utf8(b).ok()).ok_or_else(bad);
    let (user, password) = (read(url.username())?, read(url.password().unwrap_or_default())?);
    ensure!(!user.is_empty() && !password.is_empty(), bad());
    Ok((user, password))
}

async fn connect(r: &Guarded) -> Result<Db> {
    let (at, (user, password)) = (r.address()?, who(r)?);
    let (host, port) = at.rsplit_once(':').context("no port")?;
    let mut c = Config::new();
    c.host(host.trim_matches(['[', ']']));
    c.port(port.parse()?);
    c.database(r.database()?);
    c.application_name("pintu");
    c.authentication(AuthMethod::sql_server(user, password));
    if r.use_tls()? {
        c.encryption(EncryptionLevel::Required);
        if !r.tls_ca.is_empty() {
            c.trust_cert_ca(&r.tls_ca);
        }
    } else {
        c.encryption(EncryptionLevel::NotSupported);
    }
    let open = async {
        let tcp = TcpStream::connect(&at).await.context("can't connect to SQL Server")?;
        tcp.set_nodelay(true)?;
        Client::connect(c, tcp.compat_write()).await.map_err(say).context("can't sign in to SQL Server")
    };
    tokio::time::timeout(Duration::from_secs(8), open).await.context("SQL Server doesn't answer")?
}

async fn run(c: &mut Db, sql: &str) -> Result<()> {
    c.simple_query(sql).await.map_err(say)?.into_results().await.map_err(say)?;
    Ok(())
}
async fn rows(c: &mut Db, sql: &str, values: &[&dyn tiberius::ToSql]) -> Result<Vec<Row>> {
    c.query(sql, values).await.map_err(say)?.into_first_result().await.map_err(say)
}

fn ident(s: &str) -> String {
    format!("[{}]", s.replace(']', "]]"))
}
fn literal(s: &str) -> String {
    format!("N'{}'", s.replace('\'', "''"))
}

/// What to run to make an account, in this order. The rights are for this database only. With `schema` that is less of a wall:
/// a trigger or a procedure that someone changes runs with the rights of whoever uses it next. The docs say so.
fn making(account: &str, password: &str, database: &str, level: &str, schemas: &[String]) -> Vec<String> {
    let rights = match level {
        "schema" => "SELECT, INSERT, UPDATE, DELETE, REFERENCES, CREATE TABLE, CREATE VIEW",
        "write" => "SELECT, INSERT, UPDATE, DELETE",
        _ => "SELECT",
    };
    let who = ident(account);
    let mut all = vec![
        // The password is by chance and long, so the rules of Windows for passwords of people only get in the way.
        format!("CREATE LOGIN {who} WITH PASSWORD = {}, DEFAULT_DATABASE = {}, CHECK_POLICY = OFF", literal(password), ident(database)),
        // Their tables belong to the schema and not to them, so the user can go afterwards and the tables stay.
        format!("CREATE USER {who} FOR LOGIN {who} WITH DEFAULT_SCHEMA = [dbo]"),
        format!("GRANT {rights} TO {who}"),
    ];
    if level == "schema" {
        // One by one: with ALTER ANY SCHEMA they could make a schema, own it, and then not be removed.
        all.extend(schemas.iter().map(|s| format!("GRANT ALTER ON SCHEMA::{} TO {who}", ident(s))));
    }
    all
}

/// The schemas where people with the level `schema` change tables: every one that our own login can give away.
async fn schemas(c: &mut Db, level: &str) -> Result<Vec<String>> {
    if level != "schema" {
        return Ok(vec![]);
    }
    // From 16384 on they belong to the roles that every database has.
    let sql = "SELECT s.name FROM sys.schemas s WHERE s.schema_id < 16384 AND s.name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest')
        AND (HAS_PERMS_BY_NAME(QUOTENAME(s.name), 'SCHEMA', 'CONTROL') = 1 OR EXISTS (SELECT 1 FROM sys.database_permissions p
            WHERE p.class = 3 AND p.major_id = s.schema_id AND p.grantee_principal_id = USER_ID() AND p.type = 'AL' AND p.state = 'W'))";
    let all: Vec<String> = rows(c, sql, &[]).await?.iter().filter_map(|r| r.get::<&str, _>(0).map(String::from)).collect();
    ensure!(!all.is_empty(), "the login in the url can't let anyone change tables. GRANT ALTER ON SCHEMA::dbo to it WITH GRANT OPTION, and the same for each other schema");
    Ok(all)
}

pub async fn create(r: &Guarded, s: &Start, account: &str, password: &str) -> Result<()> {
    let mut c = connect(r).await?;
    let there = rows(&mut c, "SELECT 1 FROM sys.server_principals WHERE name = @P1", &[&account]).await?;
    if !there.is_empty() {
        return Err(super::guard::Taken(account.into()).into());
    }
    let schemas = schemas(&mut c, &s.level).await?;
    // All of it or nothing. If the connection breaks in between, SQL Server takes it back by itself.
    run(&mut c, "SET XACT_ABORT ON; BEGIN TRANSACTION").await?;
    for sql in making(account, password, &r.database()?, &s.level, &schemas) {
        run(&mut c, &sql).await?;
    }
    run(&mut c, "COMMIT").await?;
    let _ = c.close().await;
    Ok(())
}

pub async fn remove(r: &Guarded, account: &str) -> Result<()> {
    let mut c = connect(r).await?;
    let mut last = Ok(());
    // What someone was still doing is taken back first, and until that is done SQL Server keeps the login.
    for _ in 0..12 {
        last = take(&mut c, account).await;
        if last.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let _ = c.close().await;
    last
}

async fn take(c: &mut Db, account: &str) -> Result<()> {
    let who = ident(account);
    let known = !rows(c, "SELECT 1 FROM sys.server_principals WHERE name = @P1", &[&account]).await?.is_empty();
    if known {
        run(c, &format!("ALTER LOGIN {who} DISABLE")).await?;
        // A login that is off doesn't end what it has open.
        for row in rows(c, "SELECT CAST(session_id AS int) FROM sys.dm_exec_sessions WHERE original_login_name = @P1", &[&account]).await? {
            if let Some(id) = row.get::<i32, _>(0) {
                match c.simple_query(format!("KILL {id}")).await {
                    Ok(done) => drop(done.into_results().await),
                    // It ended by itself, or is on its way out already. Whether it is gone shows below.
                    Err(e) => tracing::debug!("{e}"),
                }
            }
        }
    }
    if !rows(c, "SELECT 1 FROM sys.database_principals WHERE name = @P1", &[&account]).await?.is_empty() {
        run(c, &format!("DROP USER {who}")).await?;
    }
    if known {
        run(c, &format!("DROP LOGIN {who}")).await?;
    }
    Ok(())
}

pub async fn check(r: &Guarded) -> Result<String> {
    let mut c = connect(r).await?;
    let sql = "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(64)), CAST(SERVERPROPERTY('EngineEdition') AS int),
        HAS_PERMS_BY_NAME(NULL, NULL, 'ALTER ANY LOGIN'), HAS_PERMS_BY_NAME(NULL, NULL, 'ALTER ANY CONNECTION'), HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER STATE')";
    let row = rows(&mut c, sql, &[]).await?.into_iter().next().context("SQL Server gave a strange answer")?;
    let version = row.get::<&str, _>(0).unwrap_or_default().to_string();
    // 5 is Azure SQL Database, where a login belongs to another database and can't be made from here.
    ensure!(row.get::<i32, _>(1) != Some(5), "this is Azure SQL Database, which pintu can't guard yet. SQL Server on a machine or in a container works");
    let has = |i: usize| row.get::<i32, _>(i) == Some(1);
    ensure!(has(2), "the login in the url may not make accounts. GRANT ALTER ANY LOGIN to it, in master");
    ensure!(has(3) && has(4), "the login in the url can't end what people have open. GRANT ALTER ANY CONNECTION, VIEW SERVER STATE to it, in master");
    // Whether it can pass on its rights only shows when it does. Nothing of this stays.
    let account = super::guard::account_name("pintu", "check", "read", (u64::from_be_bytes(pintu_core::random_bytes()) % 1_000_000_000_000_000) as i64);
    if let Some(level) = r.levels.iter().max_by_key(|l| ["read", "write", "schema"].iter().position(|x| x == l)) {
        let schemas = schemas(&mut c, level).await?;
        run(&mut c, "SET XACT_ABORT ON; BEGIN TRANSACTION").await?;
        for sql in making(&account, &pintu_core::random_password(), &r.database()?, level, &schemas) {
            if let Err(e) = run(&mut c, &sql).await {
                let what = sql.split(&ident(&account)).next().unwrap_or_default().trim().trim_end_matches(" TO");
                bail!("the login in the url can't make an account for the level {level}. It fails at \"{what}\". {e}");
            }
        }
        run(&mut c, "ROLLBACK").await?;
    }
    let _ = c.close().await;
    Ok(format!("SQL Server {}", year(&version).unwrap_or(&version)))
}

/// What people call a version.
fn year(version: &str) -> Option<&'static str> {
    Some(match version.split('.').next()? {
        "13" => "2016",
        "14" => "2017",
        "15" => "2019",
        "16" => "2022",
        "17" => "2025",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_passwords_mean_themselves() {
        assert_eq!(ident("a]; DROP TABLE x"), "[a]]; DROP TABLE x]");
        assert_eq!(literal("it's"), "N'it''s'");
        let r = |url: &str| Guarded { name: "x".into(), kind: "mssql".into(), url: url.into(), ..Default::default() };
        assert_eq!(who(&r("mssql://pintu_admin:p%40ss%2Fw%C3%A9@db/orders")).unwrap(), ("pintu_admin".into(), "p@ss/wé".into()));
        assert_eq!(r("mssql://a:b@db.internal/orders").address().unwrap(), "db.internal:1433");
        assert_eq!(r("mssql://a:b@db.internal/orders").database().unwrap(), "orders");
        assert!(who(&r("mssql://db/orders")).is_err() && who(&r("mssql://a@db/orders")).is_err());
    }

    #[test]
    fn each_level_gets_its_rights_and_no_more() {
        let all = |level| making("pintu_budi_read_1", "secret", "orders", level, &["dbo".into(), "a]b".into()]).join("\n");
        assert!(all("read").contains("GRANT SELECT TO [pintu_budi_read_1]") && !all("read").contains("INSERT"));
        assert!(all("write").contains("DELETE TO") && !all("write").contains("CREATE TABLE") && !all("write").contains("SCHEMA::"));
        assert!(all("schema").contains("CREATE TABLE") && all("schema").contains("GRANT ALTER ON SCHEMA::[a]]b] TO") && !all("schema").contains("ANY SCHEMA"));
        assert!(["read", "write", "schema"].iter().all(|l| !all(l).contains("CONTROL") && !all(l).contains("ROLE")));
    }
}
