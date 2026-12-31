//! The agent's own settings. What is in here never leaves this machine, and the server can't widen it.

use anyhow::{bail, ensure, Context, Result};
use pintu_core::proto::{valid_level, valid_name, Kind, Resource, MAX_ACCESS_MINUTES, MAX_RESOURCES};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Where the pintu server is, like https://pintu.example.com.
    pub server: String,
    /// Given by the server when this agent joined.
    pub id: i64,
    pub name: String,
    /// Allow a server without https. Only for a network that nobody else can listen on.
    pub insecure: bool,
    /// Every account that pintu makes starts with this.
    pub prefix: String,
    #[serde(rename = "resource")]
    pub resources: Vec<Guarded>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Guarded {
    pub name: String,
    /// Also "mariadb" and "valkey", which work like mysql and redis, and "r2", "b2", "spaces", "linode", "hetzner", "gcs",
    /// "minio" and "silo", which work like s3.
    pub kind: String,
    /// For databases: how the agent signs in to make accounts. `${NAME}` is replaced by an environment variable.
    /// For Kubernetes: the address of its API. Left out: the cluster that this agent runs in.
    pub url: String,
    /// host:port to connect people to. Databases take it from the url.
    pub address: String,
    pub levels: Vec<String>,
    pub note: String,
    /// "verify" or "off". Left out: off on this machine, verify everywhere else.
    pub tls: String,
    /// A PEM file with the authority that signed the certificate of the database.
    pub tls_ca: String,
    /// Where people may connect without a tunnel. Accounts are then not tied to the address of this agent.
    pub direct: String,
    pub max_minutes: i64,
    /// Postgres, for the level "schema": the role that owns the tables.
    pub owner: String,
    /// Redis: which keys, like "cache:*".
    pub keys: Vec<String>,
    /// Logs: files, with * in the last part.
    pub files: Vec<String>,
    /// ssh to another machine: its public host keys.
    pub host_keys: Vec<String>,
    /// ssh: the address the server sees this agent come from. "any" leaves certificates usable from everywhere.
    pub source_address: String,
    /// ssh: keep what people do there, for the server to have when they are done.
    pub record: bool,
    /// Storage: the bucket, and a folder in it when the rest stays closed.
    pub bucket: String,
    pub folder: String,
    pub region: String,
    /// Storage: what may make other keys. `${NAME}` is replaced here too. Where the provider has only one token, it is the secret.
    pub key: String,
    pub secret: String,
    /// r2: the number of the Cloudflare account.
    pub account: String,
    /// r2: "eu", "us" or "fedramp", when the bucket was made there.
    pub jurisdiction: String,
    /// s3: the policy that no key can ever go beyond.
    pub boundary: String,
    /// Storage that is not where it usually is: what makes the keys, and what has the files.
    pub api: String,
    pub endpoint: String,
    /// Kubernetes: where people may do something. ["*"] is the whole cluster.
    pub namespaces: Vec<String>,
    /// Kubernetes: the namespace for the accounts that pintu makes. Left out: the one of this agent, or "pintu".
    pub home: String,
}

/// Where an account was made. The settings can name another place by the time it has to go.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub kind: Kind,
    pub address: String,
    pub database: String,
}

impl Guarded {
    pub fn place(&self) -> Result<Place> {
        let kind = self.kind()?;
        if kind == Kind::S3 {
            return Ok(super::s3::place(self));
        }
        if kind == Kind::Kubernetes {
            return Ok(Place { kind, address: self.address()?, database: super::k8s::whereabouts(self) });
        }
        Ok(if kind.has_accounts() { Place { kind, address: self.address()?, database: self.database()? } } else { Place { kind, address: String::new(), database: String::new() } })
    }

    /// The longest that one use may last here, whatever the server asks for.
    pub fn longest(&self) -> i64 {
        if self.max_minutes == 0 { MAX_ACCESS_MINUTES } else { self.max_minutes.min(MAX_ACCESS_MINUTES) }
    }

    pub fn kind(&self) -> Result<Kind> {
        Kind::parse(&self.kind).with_context(|| format!("{}: \"{}\" is not a kind that pintu knows", self.name, self.kind))
    }

    pub fn url(&self) -> Result<String> {
        self.filled(&self.url)
    }

    /// With the environment variables in it.
    pub fn filled(&self, text: &str) -> Result<String> {
        let mut out = String::new();
        let mut rest = text;
        while let Some(i) = rest.find("${") {
            let end = rest[i..].find('}').with_context(|| format!("{}: ${{ without }}", self.name))? + i;
            let var = &rest[i + 2..end];
            out += &rest[..i];
            out += &std::env::var(var).with_context(|| format!("{}: the environment variable {var} is not set", self.name))?;
            rest = &rest[end + 1..];
        }
        Ok(out + rest)
    }

    /// The host and port in the url, or the ones set apart.
    pub fn address(&self) -> Result<String> {
        if !self.address.is_empty() {
            return with_port(&self.address, self.kind()?.port());
        }
        let kind = self.kind()?;
        if kind == Kind::Kubernetes {
            return super::k8s::address(self);
        }
        let url = self.url()?;
        let (scheme, rest) = url.split_once("://").with_context(|| format!("{}: set a url or an address", self.name))?;
        ensure!(!scheme.ends_with("+srv"), "{}: people can't be connected through an address with +srv. Use the host of one server", self.name);
        let rest = rest.split(['/', '?']).next().unwrap_or("");
        let host = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest).split(',').next().unwrap_or("");
        // A socket on this machine lets the agent in without a password, but a new account needs the port.
        if host.is_empty() || host.starts_with("%2F") || host.starts_with("%2f") {
            return Ok(format!("127.0.0.1:{}", kind.port()));
        }
        with_port(host, kind.port())
    }

    pub fn is_local(&self) -> bool {
        let host = self.address().unwrap_or_default();
        let host = host.rsplit_once(':').map(|(h, _)| h.trim_matches(['[', ']']).to_string()).unwrap_or_default();
        host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }

    pub fn use_tls(&self) -> Result<bool> {
        match self.tls.as_str() {
            "" => Ok(!self.is_local()),
            "verify" => Ok(true),
            "off" => Ok(false),
            other => bail!("{}: tls is \"verify\" or \"off\", not \"{other}\"", self.name),
        }
    }

    /// The database that the url names.
    pub fn database(&self) -> Result<String> {
        let kind = self.kind()?;
        if !matches!(kind, Kind::Postgres | Kind::Mysql | Kind::Mssql | Kind::Mongodb) {
            return Ok(String::new());
        }
        let url = self.url()?;
        let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
        let db = rest.split_once('/').map(|(_, p)| p.split('?').next().unwrap_or("")).unwrap_or("");
        ensure!(!db.is_empty(), "{}: the url must end with the name of the database, like /orders", self.name);
        ensure!(!db.contains('%'), "{}: a database name with special characters is not supported", self.name);
        Ok(db.to_string())
    }

    pub fn check(&self) -> Result<Resource> {
        ensure!(valid_name(&self.name), "\"{}\" can't be a name. Use small letters, digits and - only", self.name);
        let kind = self.kind()?;
        ensure!(!self.levels.is_empty(), "{}: set levels, like {:?}", self.name, if kind == Kind::Ssh { &["deploy"][..] } else { kind.levels() });
        for l in &self.levels {
            ensure!(valid_level(l) && (kind == Kind::Ssh || kind.levels().contains(&l.as_str())), "{}: \"{l}\" is not a level of {}", self.name, kind.as_str());
        }
        match kind {
            Kind::Logs => ensure!(!self.files.is_empty() && self.files.iter().all(|f| f.starts_with('/')), "{}: set files, each from the root, like /var/log/nginx/*.log", self.name),
            Kind::S3 => super::s3::verify(self)?,
            Kind::Kubernetes => {
                super::k8s::verify(self)?;
                self.address()?;
            }
            _ => {
                self.address()?;
            }
        }
        self.use_tls()?;
        if self.record {
            ensure!(kind == Kind::Ssh, "{}: only ssh can be recorded", self.name);
            ensure!(self.direct.is_empty(), "{}: what goes past the agent can't be recorded, so choose \"direct\" or \"record\"", self.name);
            ensure!(self.is_local() || !self.host_keys.is_empty(), "{}: to record another machine, the agent has to know it. Set host_keys to the line that this prints: ssh-keyscan -t ed25519 {}", self.name, self.address()?.rsplit_once(':').map_or("", |(h, _)| h));
        }
        ensure!(self.max_minutes >= 0, "{}: max_minutes can't be negative", self.name);
        Ok(Resource { name: self.name.clone(), kind, levels: self.levels.clone(), note: self.note.clone(), database: match kind { Kind::S3 => super::s3::shown(self), Kind::Kubernetes => super::k8s::shown(self), _ => self.database()? }, direct: self.direct.clone(), max_minutes: self.max_minutes, brand: if Kind::BRANDS.contains(&self.kind.as_str()) { self.kind.clone() } else { String::new() }, recorded: self.record })
    }
}

fn with_port(host: &str, port: u16) -> Result<String> {
    let has = host.rsplit_once(':').is_some_and(|(h, p)| p.parse::<u16>().is_ok() && (!h.contains(':') || h.ends_with(']')));
    if has {
        return Ok(host.to_string());
    }
    ensure!(port != 0, "\"{host}\" needs a port, like {host}:8080");
    Ok(if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") })
}

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path).with_context(|| format!("can't read {}", path.display()))?;
        let mut c: Config = toml::from_str(&text).with_context(|| format!("{} has a mistake", path.display()))?;
        if c.prefix.is_empty() {
            c.prefix = "pintu".into();
        }
        ensure!(c.prefix.len() <= 8 && c.prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()), "prefix must be up to 8 small letters and digits");
        ensure!(c.resources.len() <= MAX_RESOURCES, "one agent can guard up to {MAX_RESOURCES} things, and this lists {}. Use a second agent for the rest", c.resources.len());
        let mut seen = std::collections::HashSet::new();
        for r in &c.resources {
            r.check()?;
            ensure!(seen.insert(&r.name), "two resources are called {}", r.name);
        }
        Ok(c)
    }

    pub fn get(&self, name: &str) -> Option<&Guarded> {
        self.resources.iter().find(|r| r.name == name)
    }

    pub fn public(&self) -> Vec<Resource> {
        self.resources.iter().filter_map(|r| r.check().ok()).collect()
    }
}

pub fn is_root() -> bool {
    #[cfg(unix)]
    return std::process::Command::new("id").arg("-u").output().is_ok_and(|o| o.stdout.starts_with(b"0\n"));
    #[cfg(not(unix))]
    false
}

pub fn default_config() -> PathBuf {
    let system = PathBuf::from("/etc/pintu/agent.toml");
    if system.exists() || is_root() { system } else { pintu_client::config::dir().join("agent.toml") }
}

pub fn default_state() -> PathBuf {
    let system = PathBuf::from("/var/lib/pintu-agent");
    if system.exists() || is_root() { system } else { pintu_client::config::dir().join("agent") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(kind: &str, url: &str) -> Guarded {
        Guarded { name: "x".into(), kind: kind.into(), url: url.into(), levels: vec!["read".into()], ..Default::default() }
    }

    #[test]
    fn addresses_come_from_the_url() {
        assert_eq!(g("postgres", "postgres://a:p@ss@db.internal/orders").address().unwrap(), "db.internal:5432");
        assert_eq!(g("mongodb", "mongodb://a:b@m1:27018,m2:27019/shop?authSource=admin").address().unwrap(), "m1:27018");
        assert_eq!(g("mysql", "mysql://root@[::1]:3307/shop").address().unwrap(), "[::1]:3307");
        assert_eq!(g("postgres", "postgres://pintu@%2Fvar%2Frun%2Fpostgresql/orders").address().unwrap(), "127.0.0.1:5432");
        assert!(g("mongodb", "mongodb+srv://a:b@cluster0.x.mongodb.net/shop").address().is_err());
        assert_eq!(g("mongodb", "mongodb://m1/shop?authSource=admin").database().unwrap(), "shop");
        assert!(g("postgres", "postgres://db").database().is_err());
    }

    #[test]
    fn only_this_machine_goes_without_tls() {
        assert!(!g("postgres", "postgres://127.0.0.1/x").use_tls().unwrap() && !g("postgres", "postgres://localhost/x").use_tls().unwrap());
        assert!(g("postgres", "postgres://10.0.0.5/x").use_tls().unwrap());
    }

    #[test]
    fn levels_must_fit_the_kind() {
        let mut r = g("redis", "redis://127.0.0.1");
        assert!(r.check().is_ok());
        r.levels = vec!["schema".into()];
        assert!(r.check().is_err());
        r.kind = "ssh".into();
        r.levels = vec!["-oProxyCommand=x".into()];
        assert!(r.check().is_err());
        r.levels = vec!["deploy".into()];
        r.record = true;
        r.address = "127.0.0.1".into();
        assert!(r.check().unwrap().recorded);
        r.address = "10.0.0.5".into();
        assert!(r.check().unwrap_err().to_string().contains("ssh-keyscan -t ed25519 10.0.0.5"));
        r.host_keys = vec!["ssh-ed25519 AAAA".into()];
        assert!(r.check().is_ok());
        r.direct = "web-1.example.com:22".into();
        assert!(r.check().is_err());
    }
}
