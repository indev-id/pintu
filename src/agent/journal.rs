//! Every account is written down before it is made, so a crash can never leave one behind that nobody knows about.

use super::config::Place;
use super::ssh::Visitor;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub access: i64,
    pub resource: String,
    pub account: String,
    #[serde(default)]
    pub level: String,
    /// 0: it is over, and only has to be removed.
    pub expires_at: i64,
    /// The id of its key, where the agent may choose one.
    #[serde(default)]
    pub key: String,
    /// Unknown for what an older version made.
    #[serde(default)]
    pub place: Option<Place>,
    /// ssh with a recording: the agent lets only this one in.
    #[serde(default)]
    pub visitor: Option<Visitor>,
}

pub struct Journal {
    path: PathBuf,
    entries: BTreeMap<i64, Entry>,
}

impl Journal {
    pub fn open(path: PathBuf) -> Result<Journal> {
        let entries = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice::<Vec<Entry>>(&b).with_context(|| format!("{} is damaged", path.display()))?.into_iter().map(|e| (e.access, e)).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e).with_context(|| format!("can't read {}", path.display())),
        };
        Ok(Journal { path, entries })
    }

    pub fn get(&self, access: i64) -> Option<&Entry> {
        self.entries.get(&access)
    }

    pub fn all(&self) -> Vec<Entry> {
        self.entries.values().cloned().collect()
    }

    /// Only what is on the disk counts, so without that nothing may be made.
    pub fn add(&mut self, e: Entry) -> Result<()> {
        let id = e.access;
        self.entries.insert(id, e);
        self.save().inspect_err(|_| {
            self.entries.remove(&id);
        })
    }

    /// From now on it only has to be removed, also after a restart. A full disk must not get in the way of that.
    pub fn over(&mut self, access: i64) {
        if let Some(e) = self.entries.get_mut(&access).filter(|e| e.expires_at != 0) {
            e.expires_at = 0;
            if let Err(x) = self.save() {
                tracing::error!("access {access}: {x:#}");
            }
        }
    }

    pub fn remove(&mut self, access: i64) -> Result<()> {
        self.entries.remove(&access);
        self.save()
    }

    fn save(&self) -> Result<()> {
        write_private(&self.path, &serde_json::to_vec(&self.entries.values().collect::<Vec<_>>())?)
    }
}

/// Replace a file in one step, readable only by its owner.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    pintu_client::config::write_private(path, bytes).with_context(|| format!("can't write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_fails_makes_it_forget_nothing() {
        let dir = std::env::temp_dir().join(format!("pintu-journal-{}", pintu_core::random_token()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |access| Entry { access, resource: "db".into(), account: format!("pintu_a_read_{access}"), level: "read".into(), expires_at: 5, key: String::new(), place: None, visitor: None };
        let mut j = Journal::open(dir.join("accounts.json")).unwrap();
        j.add(entry(1)).unwrap();
        // The folder is gone, and a file is in its place: nothing can be written anymore.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, "").unwrap();
        j.over(1);
        assert_eq!(j.get(1).map(|e| e.expires_at), Some(0));
        assert!(j.add(entry(2)).is_err() && j.get(2).is_none());
        std::fs::remove_file(&dir).unwrap();
    }
}
