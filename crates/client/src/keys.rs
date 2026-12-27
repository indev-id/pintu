//! An ssh key for one access. It never leaves this computer, and is deleted when the access ends.

use anyhow::Result;
use ssh_key::private::Ed25519Keypair;
use ssh_key::{LineEnding, PrivateKey};
use std::path::{Path, PathBuf};

pub struct Key(PrivateKey);

pub struct Files {
    dir: PathBuf,
}

impl Key {
    pub fn new() -> Key {
        Key(PrivateKey::from(Ed25519Keypair::from_seed(&pintu_core::random_bytes())))
    }
    pub fn public(&self) -> Result<String> {
        Ok(self.0.public_key().to_openssh()?)
    }
    /// `name` is what the host keys are filed under, so they don't get mixed up with others on 127.0.0.1.
    pub fn save(&self, access: i64, name: &str, certificate: &str, host_keys: &[String]) -> Result<Files> {
        let all = crate::config::dir().join("ssh");
        clear(&all);
        let f = Files { dir: all.join(access.to_string()) };
        crate::config::write_private(&f.key(), self.0.to_openssh(LineEnding::LF)?.as_bytes())?;
        // There is none where the agent stands in between to record. It knows the key by itself.
        if !certificate.is_empty() {
            crate::config::write_private(&f.dir.join("key-cert.pub"), format!("{certificate}\n").as_bytes())?;
        }
        let known: String = host_keys.iter().filter(|k| !k.contains(['\n', '\r'])).map(|k| format!("{name} {k}\n")).collect();
        crate::config::write_private(&f.known(), known.as_bytes())?;
        Ok(f)
    }
}

/// What a crash or a power cut left behind. No access lasts this long, so nobody uses it anymore.
fn clear(all: &Path) {
    let old = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 86_400));
    for e in std::fs::read_dir(all).into_iter().flatten().flatten().filter(old) {
        let _ = std::fs::remove_dir_all(e.path());
    }
}

impl Default for Key {
    fn default() -> Self {
        Self::new()
    }
}

impl Files {
    pub fn key(&self) -> PathBuf {
        self.dir.join("key")
    }
    fn known(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }
    /// The arguments for ssh, scp or sftp.
    pub fn options(&self, name: &str) -> Vec<String> {
        let strict = std::fs::metadata(self.known()).is_ok_and(|m| m.len() > 0);
        let path = |p: &Path| p.display().to_string();
        vec![
            "-i".into(),
            path(&self.key()),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
            "-o".into(),
            format!("HostKeyAlias={name}"),
            "-o".into(),
            format!("UserKnownHostsFile=\"{}\"", path(&self.known())),
            "-o".into(),
            format!("StrictHostKeyChecking={}", if strict { "yes" } else { "accept-new" }),
        ]
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
