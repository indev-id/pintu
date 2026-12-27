//! Where this computer keeps its sign-in.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Login {
    pub server: String,
    pub token: String,
    pub email: String,
}

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PINTU_HOME") {
        return d.into();
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.unwrap_or_else(|| ".".into()).join("pintu")
}

pub fn load() -> Result<Login> {
    let p = dir().join("login.json");
    let b = std::fs::read(&p).ok().context("you are not signed in. Start with: pintu login https://your-pintu-server")?;
    serde_json::from_slice(&b).with_context(|| format!("{} is damaged. Sign in again", p.display()))
}

pub fn save(l: &Login) -> Result<()> {
    write_private(&dir().join("login.json"), &serde_json::to_vec_pretty(l)?)
}

pub fn forget() -> Result<()> {
    match std::fs::remove_file(dir().join("login.json")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// With sudo the new file would belong to root, and the service that needs it could not read it anymore.
/// So it goes to whoever had the old one, or to the owner of the folder.
#[cfg(unix)]
fn keep_owner(new: &std::fs::File, path: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Some(old) = std::fs::metadata(path).ok().or_else(|| std::fs::metadata(path.parent()?).ok()) else { return };
    if new.metadata().is_ok_and(|m| m.uid() == 0 && old.uid() != 0) {
        let _ = std::os::unix::fs::fchown(new, Some(old.uid()), Some(old.gid()));
    }
}

/// Replace a file in one step. Only its owner can read it, from the first byte on.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent() {
        if !d.exists() {
            std::fs::create_dir_all(d)?;
            #[cfg(unix)]
            std::fs::set_permissions(d, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
    }
    let mut name = path.file_name().context("not a file")?.to_os_string();
    name.push(format!(".{}", hex(&pintu_core::random_bytes::<6>())));
    let tmp = path.with_file_name(name);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let done: std::io::Result<()> = (|| {
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        #[cfg(unix)]
        keep_owner(&f, path);
        std::fs::rename(&tmp, path)?;
        // Without this, a power cut can still bring the old file back.
        #[cfg(unix)]
        if let Some(d) = path.parent() {
            let _ = std::fs::File::open(if d.as_os_str().is_empty() { Path::new(".") } else { d }).and_then(|d| d.sync_all());
        }
        Ok(())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(done?)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
