//! What the server, the agent and the client have in common.

pub mod proto;
pub mod wire;

use rand::Rng;
use sha2::{Digest, Sha256};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::rng().fill_bytes(&mut b);
    b
}

/// 256 random bits as hex.
pub fn random_token() -> String {
    hex::encode(random_bytes::<32>())
}

/// `n` random characters from `alphabet`, each equally likely.
pub fn random_text(n: usize, alphabet: &[u8]) -> String {
    let limit = 256 - 256 % alphabet.len();
    let mut out = String::with_capacity(n);
    while out.len() < n {
        for b in random_bytes::<32>() {
            if (b as usize) < limit && out.len() < n {
                out.push(alphabet[b as usize % alphabet.len()] as char);
            }
        }
    }
    out
}

/// Letters and digits only, so it needs no escaping in an address, a shell or SQL. 32 of them are 190 bits.
pub fn random_password() -> String {
    random_text(32, b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789")
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// "2h", "30m", "3d", "1w" or plain minutes. In minutes.
pub fn parse_minutes(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    let cut = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let n: i64 = s[..cut].parse().ok()?;
    let unit = match s[cut..].trim() {
        "" | "m" | "min" | "mins" | "minutes" | "minute" => 1,
        "h" | "hour" | "hours" => 60,
        "d" | "day" | "days" => 1440,
        "w" | "week" | "weeks" => 10080,
        _ => return None,
    };
    n.checked_mul(unit).filter(|m| *m > 0)
}

pub fn fmt_minutes(m: i64) -> String {
    let (d, h, r) = (m / 1440, m % 1440 / 60, m % 60);
    let parts: Vec<String> = [(d, "day"), (h, "hour"), (r, "minute")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| format!("{n} {w}{}", if *n == 1 { "" } else { "s" }))
        .collect();
    if parts.is_empty() { "0 minutes".into() } else { parts.join(" ") }
}

/// The part of an account name that says whose it is: up to 12 plain characters of the email address.
pub fn handle(email: &str) -> String {
    let h: String = email.split('@').next().unwrap_or("").chars().filter(char::is_ascii_alphanumeric).take(12).collect::<String>().to_ascii_lowercase();
    if h.is_empty() { "user".into() } else { h }
}

/// Checks the address of a pintu server and removes what doesn't belong. Everything that crosses a network is encrypted:
/// plain http only works on this machine, unless `insecure` says otherwise.
pub fn server_url(url: &str, insecure: bool) -> anyhow::Result<String> {
    let url = url.trim().trim_end_matches('/');
    let url = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
    let (scheme, rest) = url.split_once("://").unwrap_or(("", ""));
    let host = rest.split('/').next().unwrap_or("");
    let name = if let Some(v6) = host.strip_prefix('[') { v6.split(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    anyhow::ensure!(!name.is_empty() && !host.contains('@'), "that is not the address of a pintu server: {url}");
    let local = name == "localhost" || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    match scheme {
        "https" => {}
        "http" if local || insecure => {}
        "http" => anyhow::bail!("{url} is not encrypted, so anyone on the way could take over your access. Use https"),
        _ => anyhow::bail!("the address must start with https://"),
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_minutes("2h"), Some(120));
        assert_eq!(parse_minutes("45"), Some(45));
        assert_eq!(parse_minutes("3 days"), Some(4320));
        assert!(parse_minutes("0h").is_none() && parse_minutes("soon").is_none() && parse_minutes("99999999999999999999d").is_none() && parse_minutes("9223372036854775807w").is_none());
        assert_eq!(fmt_minutes(1590), "1 day 2 hours 30 minutes");
    }

    #[test]
    fn plain_http_only_on_this_machine() {
        assert_eq!(server_url("pintu.example.com/", false).unwrap(), "https://pintu.example.com");
        assert!(server_url("http://localhost:3010", false).is_ok() && server_url("http://[::1]:3010", false).is_ok());
        assert!(server_url("http://pintu.example.com", false).is_err() && server_url("http://localhost.evil.com", false).is_err());
        assert!(server_url("http://localhost@evil.com", false).is_err() && server_url("http://10.0.0.1", true).is_ok());
    }

    #[test]
    fn handles_are_plain() {
        assert_eq!(handle("Budi.Santoso-Long.Name@x.id"), "budisantosol");
        assert_eq!(handle("'; DROP@x"), "drop");
        assert_eq!(handle("é@x"), "user");
    }
}
