//! Linux servers: a certificate that opens one account, for one key, for a while. sshd checks it by itself, so there is
//! nothing to remove afterwards.

use super::config::Guarded;
use anyhow::{Context, Result};
use pintu_core::proto::Start;
use serde::{Deserialize, Serialize};
use ssh_key::certificate::{Builder, CertType, Certificate};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{PrivateKey, PublicKey};
use std::path::Path;

/// The key that signs certificates. It is made here and never leaves this machine.
fn authority(state: &Path) -> Result<PrivateKey> {
    let seed = super::seed(&state.join("ssh-authority.key"))?;
    Ok(PrivateKey::from(Ed25519Keypair::from_seed(&seed)))
}

/// What sshd has to trust.
pub fn authority_public(state: &Path) -> Result<String> {
    Ok(format!("{} pintu", authority(state)?.public_key().to_openssh()?))
}

/// Who comes in, as whom, and with which key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visitor {
    pub level: String,
    pub email: String,
    pub ssh_key: String,
}

impl Visitor {
    pub fn new(s: &Start) -> Visitor {
        Visitor { level: s.level.clone(), email: s.email.clone(), ssh_key: s.ssh_key.clone() }
    }
}

/// The certificate that a person brings along.
pub async fn certificate(r: &Guarded, s: &Start, state: &Path) -> Result<String> {
    // It only works from this agent, so a stolen one is worth nothing without the tunnel.
    let source = match r.source_address.as_str() {
        "" => super::guard::dial(r).await?.local_addr()?.ip().to_canonical().to_string(),
        other => other.to_string(),
    };
    Ok(sign(state, &Visitor::new(s), s.access, &source, s.expires_at)?.to_openssh()?)
}

/// `source`: where it may be used from. "any" is everywhere.
pub fn sign(state: &Path, who: &Visitor, access: i64, source: &str, until: i64) -> Result<Certificate> {
    let key = PublicKey::from_openssh(&who.ssh_key).context("ssh needs a key, so use: pintu ssh")?;
    let now = (pintu_core::now_ms() / 1000) as u64;
    let mut b = Builder::new(pintu_core::random_bytes::<32>().to_vec(), key.key_data().clone(), now.saturating_sub(60), (until / 1000) as u64)?;
    b.serial(access as u64)?;
    b.cert_type(CertType::User)?;
    // sshd writes this to its log at every sign-in.
    let email: String = who.email.chars().filter(|c| c.is_ascii_alphanumeric() || "@.-_+".contains(*c)).collect();
    b.key_id(format!("pintu:{email}:{access}"))?;
    b.valid_principal(who.level.clone())?;
    b.extension("permit-pty", "")?;
    if source != "any" {
        b.critical_option("source-address", source)?;
    }
    Ok(b.sign(&authority(state)?)?)
}

/// What the agent shows people when it stands in between to record. Like the authority, it never leaves this machine.
pub fn own_host_key(state: &Path) -> Result<PrivateKey> {
    Ok(PrivateKey::from(Ed25519Keypair::from_seed(&super::seed(&state.join("ssh-host.key"))?)))
}

/// So the first connection doesn't have to be a leap of faith.
pub fn host_keys(r: &Guarded) -> Vec<String> {
    if !r.host_keys.is_empty() || !r.is_local() {
        return r.host_keys.clone();
    }
    ["ed25519", "ecdsa", "rsa"]
        .iter()
        .filter_map(|k| std::fs::read_to_string(format!("/etc/ssh/ssh_host_{k}_key.pub")).ok())
        .map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

/// Teach the sshd of this machine to accept the certificates. Needs root.
pub fn trust(state: &Path) -> Result<()> {
    let public = authority_public(state)?;
    let (key, conf) = (Path::new("/etc/ssh/pintu_authority.pub"), Path::new("/etc/ssh/sshd_config.d/60-pintu.conf"));
    let main = std::fs::read_to_string("/etc/ssh/sshd_config").context("there is no sshd here")?;
    anyhow::ensure!(
        main.lines().any(|l| l.trim_start().to_ascii_lowercase().starts_with("include") && l.contains("sshd_config.d")),
        "sshd here doesn't read /etc/ssh/sshd_config.d. Write the key below to {}, and add this line to /etc/ssh/sshd_config:\n\n  TrustedUserCAKeys {}\n\n{public}",
        key.display(),
        key.display()
    );
    std::fs::write(key, format!("{public}\n")).context("this needs root")?;
    std::fs::write(conf, format!("# Accept the short certificates that pintu signs. Remove this file to stop that.\nTrustedUserCAKeys {}\n", key.display()))?;
    let test = std::process::Command::new("sshd").arg("-t").output().or_else(|_| std::process::Command::new("/usr/sbin/sshd").arg("-t").output());
    if let Ok(o) = test {
        if !o.status.success() {
            let _ = std::fs::remove_file(conf);
            anyhow::bail!("sshd refuses the new setting, so it was taken out again: {}", String::from_utf8_lossy(&o.stderr).trim());
        }
    }
    let reloaded = [["systemctl", "reload", "ssh"], ["systemctl", "reload", "sshd"]].iter().any(|c| std::process::Command::new(c[0]).args(&c[1..]).output().is_ok_and(|o| o.status.success()));
    println!("sshd now accepts the certificates of this agent.{}", if reloaded { "" } else { " Reload sshd to make it count." });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_certificate_opens_one_account_from_one_place() {
        let dir = std::env::temp_dir().join(format!("pintu-ssh-{}", pintu_core::random_token()));
        std::fs::create_dir_all(&dir).unwrap();
        let person = PrivateKey::from(Ed25519Keypair::from_seed(&pintu_core::random_bytes()));
        let r = Guarded { source_address: "10.0.0.9".into(), ..Default::default() };
        let s = Start { access: 7, resource: "web".into(), level: "deploy".into(), handle: "budi".into(), email: "budi@x.id\nroot".into(), expires_at: pintu_core::now_ms() + 60_000, ssh_key: person.public_key().to_openssh().unwrap() };
        let c = ssh_key::Certificate::from_openssh(&certificate(&r, &s, &dir).await.unwrap()).unwrap();
        let ca = PublicKey::from_openssh(&authority_public(&dir).unwrap()).unwrap();
        assert!(c.validate([&ca.fingerprint(Default::default())]).is_ok());
        assert_eq!(c.valid_principals(), ["deploy"]);
        assert_eq!(c.key_id(), "pintu:budi@x.idroot:7");
        assert_eq!(c.critical_options().get("source-address").map(String::as_str), Some("10.0.0.9"));
        assert!(!c.extensions().contains_key("permit-port-forwarding"));
        assert!(c.valid_before() <= (s.expires_at / 1000) as u64);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
