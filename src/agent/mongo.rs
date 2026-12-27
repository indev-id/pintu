//! MongoDB: a user for one access, in one database.

use super::config::Guarded;
use anyhow::{ensure, Context, Result};
use pintu_core::proto::Start;
use mongodb::bson::{doc, Document};
use mongodb::options::{ClientOptions, Tls};
use mongodb::Client;
use std::time::Duration;

async fn connect(r: &Guarded) -> Result<Client> {
    let mut o = ClientOptions::parse(r.url()?).await.context("the url is not one of MongoDB")?;
    ensure!(!r.use_tls()? || matches!(o.tls, Some(Tls::Enabled(_))), "add tls=true to the url. If only trusted machines are in between, set tls = \"off\"");
    if let (false, Some(Tls::Enabled(t))) = (r.tls_ca.is_empty(), &mut o.tls) {
        t.ca_file_path = Some((&r.tls_ca).into());
    }
    o.server_selection_timeout = Some(Duration::from_secs(8));
    o.connect_timeout = Some(Duration::from_secs(8));
    o.app_name = Some("pintu".into());
    Ok(Client::with_options(o)?)
}

/// The address that the server sees this agent come from.
async fn from(c: &Client) -> Result<String> {
    let me = c.database("admin").run_command(doc! { "whatsmyuri": 1 }).await?;
    let you = me.get_str("you").context("MongoDB did not say where we come from")?;
    Ok(you.rsplit_once(':').map(|(h, _)| h.trim_matches(['[', ']']).to_string()).unwrap_or_default())
}

pub async fn create(r: &Guarded, s: &Start, account: &str, password: &str) -> Result<()> {
    let c = connect(r).await?;
    let name = r.database()?;
    let roles: Vec<Document> = match s.level.as_str() {
        "schema" => vec![doc! { "role": "readWrite", "db": &name }, doc! { "role": "dbAdmin", "db": &name }],
        "write" => vec![doc! { "role": "readWrite", "db": &name }],
        _ => vec![doc! { "role": "read", "db": &name }],
    };
    let mut cmd = doc! { "createUser": account, "pwd": password, "roles": roles, "customData": { "pintu": s.access, "for": &s.email } };
    if r.direct.is_empty() {
        cmd.insert("authenticationRestrictions", vec![doc! { "clientSource": [from(&c).await?] }]);
    }
    c.database(&name).run_command(cmd).await?;
    c.shutdown().await;
    Ok(())
}

pub async fn remove(r: &Guarded, account: &str) -> Result<()> {
    let c = connect(r).await?;
    let name = r.database()?;
    if let Err(e) = c.database(&name).run_command(doc! { "dropUser": account }).await {
        // 11: there is no such user, so it is already gone.
        let gone = matches!(&*e.kind, mongodb::error::ErrorKind::Command(x) if x.code == 11);
        if !gone {
            return Err(e.into());
        }
    }
    let ended = end_sessions(&c, account, &name).await;
    c.shutdown().await;
    ended.context("the account is gone, but what it was doing may still run")
}

async fn end_sessions(c: &Client, account: &str, database: &str) -> Result<()> {
    c.database("admin").run_command(doc! { "killAllSessions": [{ "user": account, "db": database }] }).await?;
    Ok(())
}

pub async fn check(r: &Guarded) -> Result<String> {
    let c = connect(r).await?;
    let v = c.database("admin").run_command(doc! { "buildInfo": 1 }).await.context("can't sign in to MongoDB")?;
    c.database(&r.database()?).run_command(doc! { "usersInfo": 1 }).await.context("the user in the url may not make accounts. Give it the role userAdmin on this database, or userAdminAnyDatabase")?;
    let me = c.database("admin").run_command(doc! { "connectionStatus": 1 }).await?;
    let signed_in = me.get_document("authInfo").and_then(|a| a.get_array("authenticatedUsers")).is_ok_and(|u| !u.is_empty());
    ensure!(signed_in, "this MongoDB lets everyone in without a password, so accounts would change nothing. Turn on authorization first");
    // Tried with a name that nobody has.
    end_sessions(&c, "pintu_check", &r.database()?).await.context("the user in the url may not end what people are doing. Give it the role hostManager")?;
    c.shutdown().await;
    Ok(format!("MongoDB {}", v.get_str("version").unwrap_or("")))
}
