//! What the server and an agent say to each other, as JSON over one WebSocket that the agent opens.
//! Traffic of people goes over separate WebSockets, one per connection, so nothing has to be mixed.

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

/// One use never lasts longer than this, however long someone may come back.
pub const MAX_ACCESS_MINUTES: i64 = 480;
/// How much one agent can guard. More than that is a mistake, or an agent that wants to fill the server up.
pub const MAX_RESOURCES: usize = 200;
/// The most that one recording of a session holds, unpacked.
pub const MAX_RECORDING: usize = 40 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ssh,
    Postgres,
    Mysql,
    /// Microsoft SQL Server.
    Mssql,
    Mongodb,
    Redis,
    Logs,
    /// Files in S3, or with another provider that speaks like it. People reach it by themselves, with a key of their own.
    S3,
    /// What runs in a cluster, with kubectl or any other program that takes a kubeconfig.
    Kubernetes,
    /// Anything else that listens on a port. pintu opens the way, but makes no account.
    Tcp,
}

impl Kind {
    pub const ALL: [Kind; 10] = [Kind::Ssh, Kind::Postgres, Kind::Mysql, Kind::Mssql, Kind::Mongodb, Kind::Redis, Kind::Logs, Kind::S3, Kind::Kubernetes, Kind::Tcp];
    /// Others that work like the first one of their kind, and have a name and a logo of their own.
    pub const BRANDS: [&str; 10] = ["mariadb", "valkey", "r2", "b2", "spaces", "linode", "hetzner", "gcs", "minio", "silo"];
    /// Files that people reach through the agent, because the provider can't make a key for one person, or only slowly.
    pub const THROUGH_AGENT: [&str; 2] = ["hetzner", "gcs"];
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Ssh => "ssh",
            Kind::Postgres => "postgres",
            Kind::Mysql => "mysql",
            Kind::Mssql => "mssql",
            Kind::Mongodb => "mongodb",
            Kind::Redis => "redis",
            Kind::Logs => "logs",
            Kind::S3 => "s3",
            Kind::Kubernetes => "kubernetes",
            Kind::Tcp => "tcp",
        }
    }
    pub fn parse(s: &str) -> Option<Kind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ssh" | "linux" | "server" => Some(Kind::Ssh),
            "postgres" | "postgresql" | "pg" => Some(Kind::Postgres),
            "mysql" | "mariadb" => Some(Kind::Mysql),
            "mssql" | "sqlserver" => Some(Kind::Mssql),
            "mongodb" | "mongo" => Some(Kind::Mongodb),
            "redis" | "valkey" => Some(Kind::Redis),
            "logs" | "log" | "files" => Some(Kind::Logs),
            "s3" | "r2" | "b2" | "spaces" | "linode" | "hetzner" | "gcs" | "minio" | "silo" => Some(Kind::S3),
            "kubernetes" | "k8s" | "k3s" => Some(Kind::Kubernetes),
            "tcp" | "port" => Some(Kind::Tcp),
            _ => None,
        }
    }
    /// Does every use get an account of its own, which has to be removed afterwards?
    pub fn has_accounts(self) -> bool {
        !matches!(self, Kind::Ssh | Kind::Logs | Kind::Tcp)
    }
    /// What someone can be allowed to do. For ssh these are the Linux users to sign in as, which only the agent knows.
    pub fn levels(self) -> &'static [&'static str] {
        match self {
            Kind::Postgres | Kind::Mysql | Kind::Mssql | Kind::Mongodb => &["read", "write", "schema"],
            Kind::Redis | Kind::S3 => &["read", "write"],
            // The roles that every cluster has.
            Kind::Kubernetes => &["view", "edit", "admin"],
            Kind::Logs => &["read"],
            Kind::Tcp => &["connect"],
            Kind::Ssh => &[],
        }
    }
    pub fn port(self) -> u16 {
        match self {
            Kind::Ssh => 22,
            Kind::Postgres => 5432,
            Kind::Mysql => 3306,
            Kind::Mssql => 1433,
            Kind::Mongodb => 27017,
            Kind::Redis => 6379,
            Kind::Kubernetes => 6443,
            Kind::Logs | Kind::S3 | Kind::Tcp => 0,
        }
    }
}

/// Something an agent guards, as everyone may see it. Addresses and passwords stay with the agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resource {
    pub name: String,
    pub kind: Kind,
    pub levels: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub database: String,
    /// Where people can reach it without a tunnel, when the agent's owner says so.
    #[serde(default)]
    pub direct: String,
    /// The longest that one access may last here, whatever the server says.
    #[serde(default)]
    pub max_minutes: i64,
    /// One of `Kind::BRANDS`, when it is not the more common one of its kind.
    #[serde(default)]
    pub brand: String,
    /// What people do there is recorded.
    #[serde(default)]
    pub recorded: bool,
}

/// A recording that the agent has and the server doesn't yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recorded {
    pub access: i64,
    /// Its name, which begins with the number of the access.
    pub key: String,
    /// "terminal", "command" or "files"
    pub kind: String,
    pub command: String,
    pub started_at: i64,
    pub ended_at: i64,
    /// Nothing when it was cut off.
    pub exit: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Start {
    pub access: i64,
    pub resource: String,
    pub level: String,
    /// Who it is for: a short name for the account, and the email address for logs.
    pub handle: String,
    pub email: String,
    pub expires_at: i64,
    #[serde(default)]
    pub ssh_key: String,
}

/// What someone needs to sign in. Shown once and stored nowhere.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Credentials {
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// For storage this is the bucket, for Kubernetes the namespace to start in.
    #[serde(default)]
    pub database: String,
    /// Storage: the name of the key, which goes with the password. `username` is what the provider calls it in its logs.
    #[serde(default)]
    pub access_key: String,
    /// Kubernetes: the name in the certificate of the cluster, because people reach it at another address.
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub region: String,
    /// Storage: nothing outside of this folder is open.
    #[serde(default)]
    pub folder: String,
    /// ssh: of the person. Kubernetes: of the authority of the cluster, in base64.
    #[serde(default)]
    pub certificate: String,
    /// The public keys of the server, so ssh knows it reached the right one.
    #[serde(default)]
    pub host_keys: Vec<String>,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LogOptions {
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub lines: u32,
    #[serde(default)]
    pub follow: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToAgent {
    /// Sign this to prove who you are.
    Challenge { nonce: String },
    /// These are still wanted. End everything else.
    Welcome { active: Vec<i64> },
    Start(Start),
    End { access: i64 },
    /// Someone connects: open a WebSocket with this token and join it to the resource.
    Open { access: i64, token: String, #[serde(default)] logs: LogOptions },
    /// Open a WebSocket with this token, and send this recording through it.
    Send { key: String, token: String },
    /// The server has this recording now, so the agent can forget it.
    Kept { key: String },
    Refused { reason: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum FromAgent {
    Hello { agent: i64, signature: String, protocol: u32, version: String, #[serde(deserialize_with = "known")] resources: Vec<Resource> },
    Started { access: i64, credentials: Option<Credentials>, #[serde(default)] error: String },
    /// The account is gone. With an error it is locked at most, and the agent keeps trying.
    Ended { access: i64, #[serde(default)] error: String },
    Resources { #[serde(deserialize_with = "known")] resources: Vec<Resource> },
    /// A connection that was asked for with `Open` can't be made.
    NoStream { token: String, error: String },
    /// Someone is done, and this is what they did. Said again until the server has it.
    Recorded(Recorded),
}

/// Leaves out what this version has never heard of, so a newer agent still brings the rest.
fn known<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Resource>, D::Error> {
    Ok(Vec::<serde_json::Value>::deserialize(d)?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

/// What an agent signs. The prefix keeps the signature useless for anything else.
pub fn challenge_text(agent: i64, nonce: &str) -> Vec<u8> {
    format!("pintu agent sign-in v1\n{agent}\n{nonce}").into_bytes()
}

pub fn sign(seed: &[u8; 32], text: &[u8]) -> String {
    use ed25519_dalek::Signer;
    hex::encode(ed25519_dalek::SigningKey::from_bytes(seed).sign(text).to_bytes())
}

pub fn public_key(seed: &[u8; 32]) -> String {
    hex::encode(ed25519_dalek::SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

pub fn verify(public: &str, text: &[u8], signature: &str) -> bool {
    let key = hex::decode(public).ok().and_then(|b| <[u8; 32]>::try_from(b).ok()).and_then(|b| ed25519_dalek::VerifyingKey::from_bytes(&b).ok());
    let sig = hex::decode(signature).ok().and_then(|b| <[u8; 64]>::try_from(b).ok()).map(|b| ed25519_dalek::Signature::from_bytes(&b));
    matches!((key, sig), (Some(k), Some(s)) if k.verify_strict(text, &s).is_ok())
}

/// Names go into account names, commands and file names, so they stay plain.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 48 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')) && s.as_bytes()[0].is_ascii_alphanumeric()
}

/// A Linux user name, or one of the levels of a database.
pub fn valid_level(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && s.as_bytes()[0] != b'-'
}

/// The number of an access and 16 characters of hex. It becomes the name of a file.
pub fn valid_recording_key(s: &str) -> bool {
    s.split_once('-').is_some_and(|(n, x)| n.len() <= 19 && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && x.len() == 16 && x.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_and_brand_has_a_name() {
        assert!(Kind::ALL.iter().all(|k| Kind::parse(k.as_str()) == Some(*k)));
        assert!(Kind::BRANDS.iter().all(|b| Kind::parse(b).is_some_and(|k| k.as_str() != *b)));
    }

    #[test]
    fn something_new_from_a_newer_agent_is_left_out() {
        let say = r#"{"t":"resources","resources":[{"name":"db","kind":"postgres","levels":["read"]},{"name":"x","kind":"quantum","levels":["read"]}]}"#;
        assert!(matches!(serde_json::from_str(say).unwrap(), FromAgent::Resources { resources } if resources.len() == 1 && resources[0].name == "db"));
    }

    #[test]
    fn signatures_only_fit_their_own_challenge() {
        let seed = crate::random_bytes::<32>();
        let (key, sig) = (public_key(&seed), sign(&seed, &challenge_text(3, "abc")));
        assert!(verify(&key, &challenge_text(3, "abc"), &sig));
        assert!(!verify(&key, &challenge_text(4, "abc"), &sig) && !verify(&key, &challenge_text(3, "abd"), &sig));
        assert!(!verify("", b"", "") && !verify(&key, &challenge_text(3, "abc"), &"00".repeat(64)));
    }

    #[test]
    fn names_cant_carry_anything_else() {
        assert!(valid_name("orders-db") && valid_name("web1.prod"));
        for bad in ["", "-x", "a b", "a;b", "A", "../x", "é", &"a".repeat(49)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(valid_recording_key("42-0123456789abcdef") && !valid_recording_key("../42-0123456789abcdef") && !valid_recording_key("42-0123456789abcde/"));
        assert!(valid_level("deploy") && !valid_level("-oProxyCommand") && !valid_level("a b"));
    }
}
