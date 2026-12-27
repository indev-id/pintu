//! PostgreSQL: a role for one access, in one database.

use super::config::Guarded;
use anyhow::{bail, ensure, Context, Result};
use pintu_core::proto::Start;
use std::collections::{BTreeMap, BTreeSet};
use tokio_postgres::{Client, GenericClient, NoTls};

fn say(e: tokio_postgres::Error) -> anyhow::Error {
    match e.as_db_error() {
        Some(d) => anyhow::anyhow!("PostgreSQL says: {}{}", d.message(), d.detail().map(|x| format!(". {}", x.replace('\n', ", "))).unwrap_or_default()),
        None => {
            let mut text = e.to_string();
            let mut cause = std::error::Error::source(&e);
            while let Some(c) = cause {
                text = format!("{text}: {c}");
                cause = c.source();
            }
            anyhow::anyhow!(text)
        }
    }
}

fn tls_config(r: &Guarded) -> Result<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    if r.tls_ca.is_empty() {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    } else {
        use rustls::pki_types::{pem::PemObject, CertificateDer};
        for c in CertificateDer::pem_file_iter(&r.tls_ca).with_context(|| format!("can't read {}", r.tls_ca))? {
            roots.add(c?)?;
        }
    }
    Ok(rustls::ClientConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into()).with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth())
}

async fn connect(r: &Guarded, database: Option<&str>) -> Result<Client> {
    // The timeout of the driver only covers the first packet, not a database that accepts and then says nothing.
    tokio::time::timeout(std::time::Duration::from_secs(8), open(r, database)).await.context("PostgreSQL doesn't answer")?
}

async fn open(r: &Guarded, database: Option<&str>) -> Result<Client> {
    let mut c: tokio_postgres::Config = r.url()?.parse().map_err(|_| anyhow::anyhow!("{}: the url is not one of PostgreSQL", r.name))?;
    c.application_name("pintu").connect_timeout(std::time::Duration::from_secs(8));
    if let Some(d) = database {
        c.dbname(d);
    }
    let client = if r.use_tls()? {
        c.ssl_mode(tokio_postgres::config::SslMode::Require);
        let (client, conn) = c.connect(tokio_postgres_rustls::MakeRustlsConnect::new(tls_config(r)?)).await.map_err(say).context("no encrypted connection. If only trusted machines are in between, set tls = \"off\"")?;
        tokio::spawn(conn);
        client
    } else {
        c.ssl_mode(tokio_postgres::config::SslMode::Disable);
        let (client, conn) = c.connect(NoTls).await.map_err(say)?;
        tokio::spawn(conn);
        client
    };
    // Whatever the server is set to, our own statements mean the same.
    client.batch_execute("SET standard_conforming_strings = on; SET search_path = pg_catalog; SET lock_timeout = '5s'").await.map_err(say)?;
    Ok(client)
}

fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The role that owns the database's tables, for the level "schema". Never one that would open more than this database.
async fn owner(c: &Client, r: &Guarded) -> Result<String> {
    let name: String = if r.owner.is_empty() {
        c.query_one("SELECT pg_get_userbyid(datdba)::text FROM pg_database WHERE datname = current_database()", &[]).await.map_err(say)?.get(0)
    } else {
        r.owner.clone()
    };
    let risky: Option<bool> = c
        .query_opt(
            "SELECT bool_or(p.rolsuper OR p.rolcreaterole OR p.rolreplication OR p.rolbypassrls
                    OR p.rolname IN ('pg_execute_server_program','pg_write_server_files','pg_read_server_files','pg_signal_backend','pg_maintain','pg_read_all_data','pg_write_all_data'))
             FROM pg_roles o JOIN pg_roles p ON pg_has_role(o.oid, p.oid, 'MEMBER') WHERE o.rolname = $1",
            &[&name],
        )
        .await
        .map_err(say)?
        .and_then(|row| row.get(0));
    // A role counts for the whole server, so an account with it could also open every other database where the role has something.
    let others: Vec<String> = c
        .query(
            "SELECT d.datname::text FROM pg_database d WHERE d.datname <> current_database() AND d.datallowconn AND NOT d.datistemplate AND EXISTS(
                SELECT 1 FROM pg_roles o WHERE o.rolname = $1 AND has_database_privilege(o.oid, d.oid, 'CONNECT') AND (pg_has_role(o.oid, d.datdba, 'USAGE') OR EXISTS(
                    SELECT 1 FROM pg_shdepend s WHERE s.dbid = d.oid AND s.refclassid = 'pg_authid'::regclass AND pg_has_role(o.oid, s.refobjid, 'USAGE'))))
             ORDER BY 1",
            &[&name],
        )
        .await
        .map_err(say)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    ensure!(risky != Some(false) || others.is_empty(), "the owner {name} also has things in {}, so the level \"schema\" would open that too. Give each database an owner of its own, or take the way in from everyone: REVOKE CONNECT ON DATABASE {} FROM PUBLIC", others.join(", "), ident(&others[0]));
    match risky {
        Some(false) => Ok(name),
        Some(true) => bail!("the owner {name} is an administrator of the whole server, so the level \"schema\" would give away everything. Let an ordinary role own the tables, and set it as owner"),
        None => bail!("there is no role {name}"),
    }
}

const TABLES: [&str; 4] = ["SELECT", "INSERT", "UPDATE", "DELETE"];
const SEQUENCES: [&str; 2] = ["SELECT", "USAGE"];
const SCHEMAS: &str = "n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'";

/// What the agent can open in this database, like "SELECT ON TABLE public.orders, public.customers".
///
/// One right at a time. PostgreSQL chooses in whose name a right is given by looking at the whole list, and only takes back
/// what was given in the same name. With the same single rights both times, both choices are the same.
struct Rights {
    list: Vec<String>,
    /// Things that the agent has no right to pass on. One of them would make PostgreSQL refuse everything.
    left_out: Vec<String>,
}

impl Rights {
    async fn find(c: &impl GenericClient, tables: &[&str], sequences: &[&str]) -> Result<Rights> {
        let mut found: BTreeMap<(&str, String), Vec<String>> = BTreeMap::new();
        let mut left_out = BTreeSet::new();
        let q = format!("SELECT format('%I', n.nspname), has_schema_privilege(n.oid, 'USAGE WITH GRANT OPTION') FROM pg_namespace n WHERE {SCHEMAS}");
        for r in c.query(&q, &[]).await.map_err(say)? {
            match r.get(1) {
                Some(true) => found.entry(("SCHEMA", "USAGE".into())).or_default().push(r.get(0)),
                _ => drop(left_out.insert(r.get::<_, String>(0))),
            }
        }
        let q = format!(
            "SELECT w.verb, format('%I.%I', n.nspname, c.relname), w.seq,
                    CASE WHEN w.seq THEN has_sequence_privilege(c.oid, w.verb || ' WITH GRANT OPTION') ELSE has_table_privilege(c.oid, w.verb || ' WITH GRANT OPTION') END
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace JOIN unnest($1::text[], $2::bool[]) AS w(verb, seq) ON w.seq = (c.relkind = 'S')
             WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') AND {SCHEMAS} ORDER BY 2"
        );
        let verbs: Vec<&str> = tables.iter().chain(sequences).copied().collect();
        let seq: Vec<bool> = (0..verbs.len()).map(|i| i >= tables.len()).collect();
        for r in c.query(&q, &[&verbs, &seq]).await.map_err(say)? {
            match r.get(3) {
                Some(true) => found.entry((if r.get(2) { "SEQUENCE" } else { "TABLE" }, r.get(0))).or_default().push(r.get(1)),
                _ => drop(left_out.insert(r.get::<_, String>(1))),
            }
        }
        let list = found.into_iter().map(|((what, verb), names)| format!("{verb} ON {what} {}", names.join(", "))).collect();
        Ok(Rights { list, left_out: left_out.into_iter().collect() })
    }

    fn sql(&self, verb: &str, to: &str, role: &str) -> String {
        self.list.iter().map(|r| format!("{verb} {r} {to} {role};")).collect()
    }

    /// Nothing to open at all is a mistake in the setup. A few things less is worth a word.
    fn say_what_is_missing(&self) -> Result<Option<String>> {
        let Some(first) = self.left_out.first() else { return Ok(None) };
        ensure!(self.list.iter().any(|r| r.contains(" ON TABLE ")), "the user in the url may not pass on its rights to any table here. It needs GRANT … WITH GRANT OPTION, see the guide for PostgreSQL");
        let more = self.left_out.len() - 1;
        Ok(Some(format!("without {first}{}, because the user in the url may not pass on rights to it", if more > 0 { format!(" and {more} more") } else { String::new() })))
    }
}

pub async fn create(r: &Guarded, s: &Start, account: &str, password: &str) -> Result<()> {
    let mut c = connect(r, None).await?;
    let role = ident(account);
    // Hashed here, so the password can't end up in a log of the server.
    let hash = postgres_protocol::password::scram_sha_256(password.as_bytes());
    let owner = if s.level == "schema" { Some(owner(&c, r).await?) } else { None };
    let t = c.transaction().await.map_err(say)?;
    // The end date is a second lock: it holds even when this agent is gone.
    let until: String = t.query_one("SELECT to_char(to_timestamp($1::float8) AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS') || '+00'", &[&(s.expires_at as f64 / 1000.0)]).await.map_err(say)?.get(0);
    t.batch_execute(&format!(
        "CREATE ROLE {role} WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION CONNECTION LIMIT 20 PASSWORD {} VALID UNTIL {}",
        literal(&hash),
        literal(&until)
    ))
    .await
    .map_err(say)?;
    t.batch_execute(&format!("GRANT CONNECT ON DATABASE {} TO {role}", ident(&r.database()?))).await.map_err(say)?;
    if let Some(owner) = owner {
        // New tables then belong to the owner, not to an account that is about to go.
        t.batch_execute(&format!("GRANT {0} TO {role}; ALTER ROLE {role} SET role = {1}", ident(&owner), literal(&owner))).await.map_err(say)?;
    } else {
        let write = s.level == "write";
        let rights = Rights::find(&t, if write { &TABLES } else { &TABLES[..1] }, if write { &SEQUENCES } else { &SEQUENCES[..1] }).await?;
        if let Some(missing) = rights.say_what_is_missing()? {
            tracing::warn!("{account} on {}: {missing}", r.name);
        }
        t.batch_execute(&rights.sql("GRANT", "TO", &role)).await.map_err(say)?;
        if s.level == "read" {
            t.batch_execute(&format!("ALTER ROLE {role} SET default_transaction_read_only = on")).await.map_err(say)?;
        }
    }
    t.commit().await.map_err(say)?;
    let _ = c.batch_execute(&format!("COMMENT ON ROLE {role} IS {}", literal(&format!("pintu access {} for {}, until {until}", s.access, s.email)))).await;
    Ok(())
}

pub async fn remove(r: &Guarded, account: &str) -> Result<()> {
    let c = connect(r, None).await?;
    let role = ident(account);
    let Some(row) = c.query_opt("SELECT oid FROM pg_roles WHERE rolname = $1", &[&account]).await.map_err(say)? else { return Ok(()) };
    let oid: u32 = row.get(0);
    // First nobody can come in, then everyone inside goes, and only then the cleaning.
    c.batch_execute(&format!("ALTER ROLE {role} NOLOGIN")).await.map_err(say)?;
    // Without being a superuser, these need the agent to be a member. A superuser needs nothing.
    let _ = c.batch_execute(&format!("GRANT {role} TO CURRENT_USER")).await;
    c.execute("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usesysid = $1", &[&oid]).await.map_err(say)?;
    let _ = c.batch_execute(&format!("REVOKE CONNECT ON DATABASE {} FROM {role}", ident(&r.database()?))).await;
    if let Err(e) = c.batch_execute(&Rights::find(&c, &TABLES, &SEQUENCES).await?.sql("REVOKE", "FROM", &role)).await.map_err(say) {
        tracing::debug!("{account}: {e:#}");
    }
    // Whatever else there is: things it made, and rights that others gave it.
    let places = c
        .query(
            "SELECT d.datname::text, bool_or(s.deptype = 'o') FROM pg_shdepend s JOIN pg_database d ON d.oid = CASE WHEN s.dbid = 0 THEN (SELECT oid FROM pg_database WHERE datname = current_database()) ELSE s.dbid END
             WHERE s.refclassid = 'pg_authid'::regclass AND s.refobjid = $1 GROUP BY 1",
            &[&oid],
        )
        .await
        .map_err(say)?;
    for p in &places {
        let (db, owns): (String, bool) = (p.get(0), p.get(1));
        let there = connect(r, Some(&db)).await?;
        if owns {
            // Kept, but with a role that may do nothing. Giving it to the owner of the database would let someone
            // leave a function behind that runs with the owner's rights.
            let name = format!("{}_leftovers", account.split('_').next().unwrap_or("pintu"));
            let keeper = ident(&name);
            if there.query_opt("SELECT 1 FROM pg_roles WHERE rolname = $1", &[&name]).await.map_err(say)?.is_none() {
                there.batch_execute(&format!("CREATE ROLE {keeper} NOLOGIN")).await.map_err(say)?;
            }
            let _ = there.batch_execute(&format!("GRANT {keeper} TO CURRENT_USER")).await;
            // PostgreSQL only gives things to a role that may make some in the same place. So it may, for this one moment.
            let places = there
                .query_one(
                    &format!(
                        "SELECT (SELECT 'SCHEMA ' || string_agg(format('%I', n.nspname), ', ') FROM pg_namespace n WHERE {SCHEMAS} AND has_schema_privilege(n.oid, 'CREATE WITH GRANT OPTION')),
                                (SELECT 'DATABASE ' || format('%I', current_database()) WHERE has_database_privilege(current_database(), 'CREATE WITH GRANT OPTION'))"
                    ),
                    &[],
                )
                .await
                .map_err(say)?;
            let places: Vec<String> = [places.get::<_, Option<String>>(0), places.get(1)].into_iter().flatten().collect();
            let may = |verb: &str, to: &str| places.iter().map(|p| format!("{verb} CREATE ON {p} {to} {keeper};")).collect::<String>();
            there.batch_execute(&format!("{} REASSIGN OWNED BY {role} TO {keeper}; {}", may("GRANT", "TO"), may("REVOKE", "FROM"))).await.map_err(say)?;
            tracing::warn!("{account} left something behind in {db}. It now belongs to {name}");
        }
        there.batch_execute(&format!("DROP OWNED BY {role}")).await.map_err(say)?;
    }
    c.batch_execute(&format!("DROP ROLE {role}")).await.map_err(say)?;
    Ok(())
}

pub async fn check(r: &Guarded) -> Result<String> {
    let c = connect(r, None).await?;
    let row = c.query_one("SELECT current_setting('server_version_num')::int, rolsuper, rolcreaterole FROM pg_roles WHERE rolname = current_user", &[]).await.map_err(say)?;
    let (version, superuser, createrole): (i32, bool, bool) = (row.get(0), row.get(1), row.get(2));
    ensure!(version >= 120000, "PostgreSQL {} is too old. pintu needs 12 or newer", version / 10000);
    ensure!(superuser || createrole, "the user in the url may not make accounts. Give it CREATEROLE, or use a superuser");
    if r.levels.iter().any(|l| l == "schema") {
        owner(&c, r).await?;
    }
    let write = r.levels.iter().any(|l| l == "write");
    let missing = if write || r.levels.iter().any(|l| l == "read") { Rights::find(&c, if write { &TABLES } else { &TABLES[..1] }, if write { &SEQUENCES } else { &SEQUENCES[..1] }).await?.say_what_is_missing()? } else { None };
    Ok(format!("PostgreSQL {}{}", version / 10000, missing.map(|m| format!(", {m}")).unwrap_or_default()))
}
