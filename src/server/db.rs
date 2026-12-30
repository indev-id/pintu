//! One SQLite file, encrypted as a whole by SQLCipher: every page of it, and of the log of changes next to it.

use super::error::AppError;
use r2d2::{Pool, PooledConnection};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, ParamsFromIter, ToSql, TransactionBehavior};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

type Conns = Pool<SqliteConnectionManager>;

/// SQLite has room for one writer at a time, and for many readers next to it. So whoever only looks never waits for a change.
#[derive(Clone)]
pub struct Db {
    writer: Conns,
    readers: Conns,
}

impl Db {
    /// Also returns the version that the file had, from before it was brought up to date.
    pub fn open(path: &Path, key: &str) -> anyhow::Result<(Self, usize)> {
        if !path.exists() {
            pintu_client::config::write_private(path, b"")?;
        }
        // The key as it is, and not a password that SQLCipher would first have to stretch. It has to come before anything else.
        let key = format!("PRAGMA key = \"x'{key}'\";");
        encrypt(path, &key)?;
        // Say it now, and not after a pool has tried for a while.
        let c = Connection::open(path)?;
        c.execute_batch(&key)?;
        c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())).map_err(|e| anyhow::anyhow!("{} can't be opened. Is this the key that it was made with? ({e})", path.display()))?;
        drop(c);
        let pool = |how: TransactionBehavior, pragmas: &'static str, size: u32| {
            let key = key.clone();
            let mgr = SqliteConnectionManager::file(path).with_init(move |c| {
                c.execute_batch(&key)?;
                c.set_transaction_behavior(how);
                c.set_prepared_statement_cache_capacity(128);
                c.execute_batch(pragmas)
            });
            Pool::builder().max_size(size).min_idle(Some(1)).connection_timeout(WAIT).build(mgr)
        };
        // The write lock from the start: SQLite refuses to upgrade a read once another connection has written.
        let writer = pool(TransactionBehavior::Immediate, "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY;", 1)?;
        let was = migrate(&mut *writer.get()?)?;
        let readers = pool(TransactionBehavior::Deferred, "PRAGMA query_only=ON; PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY;", 8)?;
        Ok((Db { writer, readers }, was))
    }

    /// For the start and the command line, where nobody else waits.
    pub fn direct(&self) -> anyhow::Result<PooledConnection<SqliteConnectionManager>> {
        Ok(self.writer.get()?)
    }

    /// Everything that `f` sees is from the same moment.
    pub async fn read<F, T>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        in_one(self.readers.clone(), f).await
    }

    /// Everything in `f` happens, or nothing does.
    pub async fn write<F, T>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        in_one(self.writer.clone(), f).await
    }
}

/// Up to 0.2.0 the file was a plain one. Makes an encrypted copy, and puts it in its place once it is complete.
fn encrypt(path: &Path, key: &str) -> anyhow::Result<()> {
    let mut start = [0; 16];
    if std::fs::File::open(path)?.read_exact(&mut start).is_err() || &start != b"SQLite format 3\0" {
        return Ok(());
    }
    let new = path.with_extension("db.new");
    // From a time before that stopped halfway.
    if new.exists() {
        std::fs::remove_file(&new)?;
    }
    pintu_client::config::write_private(&new, b"")?;
    let c = Connection::open(path)?;
    // Alone from here on, or changes that someone else makes now would be lost. This also takes in what is still in the log.
    let mode: Result<String, _> = c.execute_batch("PRAGMA busy_timeout=2000; PRAGMA locking_mode=EXCLUSIVE;").and_then(|_| c.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)));
    anyhow::ensure!(mode.is_ok_and(|m| m == "delete"), "{} is in use by another pintu. Stop that one first", path.display());
    c.execute_batch("BEGIN EXCLUSIVE; COMMIT;")?;
    let count = |of: &str| -> rusqlite::Result<Vec<(String, i64)>> {
        let mut q = c.prepare(&format!("SELECT name FROM {of}.sqlite_master WHERE type='table' ORDER BY name"))?;
        let names: Vec<String> = q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        names.into_iter().map(|n| c.query_row(&format!("SELECT COUNT(*) FROM {of}.\"{n}\""), [], |r| r.get(0)).map(|rows| (n, rows))).collect()
    };
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    c.execute(&format!("ATTACH DATABASE ? AS new KEY {}", key.trim_start_matches("PRAGMA key = ").trim_end_matches(';')), [new.to_string_lossy()])?;
    c.query_row("SELECT sqlcipher_export('new')", [], |_| Ok(()))?;
    c.execute_batch(&format!("PRAGMA new.user_version={version};"))?;
    let whole: String = c.query_row("PRAGMA new.integrity_check", [], |r| r.get(0))?;
    anyhow::ensure!(whole == "ok" && count("main")? == count("new")?, "the encrypted copy of {} is not complete, so nothing was changed: {whole}", path.display());
    c.execute_batch("DETACH DATABASE new")?;
    std::fs::File::open(&new)?.sync_all()?;
    std::fs::rename(&new, path)?;
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    tracing::info!("{} is encrypted now", path.display());
    Ok(())
}

/// How long to wait for a connection before telling people that pintu is busy.
const WAIT: Duration = Duration::from_secs(10);

async fn in_one<F, T>(pool: Conns, f: F) -> Result<T, AppError>
where
    F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let mut conn = pool.get().map_err(|_| AppError::Busy)?;
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

/// Puts a WHERE together from only what was asked for. With "or it is empty" in the SQL itself, no index would help.
#[derive(Default)]
pub struct Where {
    sql: Vec<String>,
    values: Vec<Box<dyn ToSql>>,
}

impl Where {
    /// `sql` has one ? for `value`.
    pub fn and(mut self, sql: &str, value: impl ToSql + 'static) -> Self {
        self.sql.push(sql.into());
        self.values.push(Box::new(value));
        self
    }
    /// Only when there is something to compare with.
    pub fn maybe(self, sql: &str, value: Option<impl ToSql + 'static>) -> Self {
        match value {
            Some(v) => self.and(sql, v),
            None => self,
        }
    }
    pub fn fixed(mut self, sql: &str) -> Self {
        self.sql.push(sql.into());
        self
    }
    pub fn sql(&self) -> String {
        if self.sql.is_empty() { String::new() } else { format!("WHERE {}", self.sql.join(" AND ")) }
    }
    /// In the order that the ? come in.
    pub fn values(&self) -> ParamsFromIter<impl Iterator<Item = &dyn ToSql>> {
        rusqlite::params_from_iter(self.list())
    }
    pub fn list(&self) -> impl Iterator<Item = &dyn ToSql> {
        self.values.iter().map(|v| v.as_ref())
    }
}

/// A column that holds JSON, read as what it stands for. One that can't be read is an error, never something empty.
pub struct Js<T>(pub T);
impl<T: serde::de::DeserializeOwned> FromSql for Js<T> {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(v.as_str()?).map(Js).map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

/// For `LIKE … ESCAPE '\\'`: anything with these words in it, where % and _ mean themselves.
pub fn contains(words: &str) -> String {
    format!("%{}%", words.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

// Numbers are never given out twice: a rule that names team 3 must not suddenly mean another team.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE users (
  id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL UNIQUE COLLATE NOCASE, name TEXT NOT NULL, password_hash TEXT NOT NULL,
  role TEXT NOT NULL, totp TEXT NOT NULL DEFAULT '', totp_step INTEGER NOT NULL DEFAULT 0, recovery TEXT NOT NULL DEFAULT '[]',
  removed INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, last_login_at INTEGER
);
CREATE TABLE teams (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE, created_at INTEGER NOT NULL);
CREATE TABLE team_members (
  team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  PRIMARY KEY (team_id, user_id)
);
CREATE TABLE sessions (
  token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, kind TEXT NOT NULL, name TEXT NOT NULL,
  ip TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, last_used_at INTEGER NOT NULL,
  confirmed_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE invites (
  id INTEGER PRIMARY KEY, token_hash TEXT NOT NULL UNIQUE, email TEXT NOT NULL UNIQUE COLLATE NOCASE, role TEXT NOT NULL,
  created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL
);
CREATE TABLE cli_logins (
  device_hash TEXT PRIMARY KEY, code TEXT NOT NULL UNIQUE, name TEXT NOT NULL, ip TEXT NOT NULL, user_id INTEGER, expires_at INTEGER NOT NULL
);
CREATE TABLE agents (
  id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE, public_key TEXT NOT NULL UNIQUE, version TEXT NOT NULL DEFAULT '',
  last_seen_at INTEGER, created_at INTEGER NOT NULL
);
CREATE TABLE join_tokens (token_hash TEXT PRIMARY KEY, expires_at INTEGER NOT NULL);
CREATE TABLE rules (
  id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE, steps TEXT NOT NULL, max_minutes INTEGER NOT NULL,
  permanent INTEGER NOT NULL, otp_use INTEGER NOT NULL, otp_approve INTEGER NOT NULL, codes INTEGER NOT NULL, is_default INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE resources (
  id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE, key TEXT NOT NULL, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  kind TEXT NOT NULL, info TEXT NOT NULL, rules TEXT NOT NULL DEFAULT '{}', teams TEXT NOT NULL DEFAULT '[]', gone INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL, UNIQUE (agent_id, key)
);
CREATE TABLE requests (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES users(id), resource_id INTEGER NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  level TEXT NOT NULL, minutes INTEGER, reason TEXT NOT NULL, status TEXT NOT NULL, rule TEXT NOT NULL, step INTEGER NOT NULL DEFAULT 0,
  code_misses INTEGER NOT NULL DEFAULT 0, via TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, decided_at INTEGER
);
CREATE INDEX requests_status ON requests(status);
CREATE TABLE approvals (
  id INTEGER PRIMARY KEY, request_id INTEGER NOT NULL REFERENCES requests(id) ON DELETE CASCADE, step INTEGER NOT NULL,
  user_id INTEGER NOT NULL REFERENCES users(id), decision TEXT NOT NULL, via TEXT NOT NULL, note TEXT NOT NULL, at INTEGER NOT NULL, UNIQUE (request_id, user_id)
);
CREATE TABLE codes (
  request_id INTEGER NOT NULL REFERENCES requests(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  hash TEXT NOT NULL, PRIMARY KEY (request_id, user_id)
);
CREATE TABLE grants (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES users(id), resource_id INTEGER NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  level TEXT NOT NULL, status TEXT NOT NULL, otp INTEGER NOT NULL, request_id INTEGER, given_by INTEGER REFERENCES users(id), note TEXT NOT NULL,
  created_at INTEGER NOT NULL, expires_at INTEGER, ended_at INTEGER
);
CREATE INDEX grants_status ON grants(status);
CREATE TABLE access (
  id INTEGER PRIMARY KEY AUTOINCREMENT, grant_id INTEGER NOT NULL REFERENCES grants(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id),
  resource_id INTEGER NOT NULL REFERENCES resources(id) ON DELETE CASCADE, level TEXT NOT NULL, account TEXT NOT NULL DEFAULT '', status TEXT NOT NULL,
  error TEXT NOT NULL DEFAULT '', started_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, ended_at INTEGER
);
CREATE INDEX access_status ON access(status);
CREATE TABLE connections (
  id INTEGER PRIMARY KEY, access_id INTEGER NOT NULL REFERENCES access(id) ON DELETE CASCADE, ip TEXT NOT NULL,
  opened_at INTEGER NOT NULL, closed_at INTEGER, sent INTEGER NOT NULL DEFAULT 0, received INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX connections_access ON connections(access_id);
CREATE TABLE audit (
  id INTEGER PRIMARY KEY, at INTEGER NOT NULL, user_id INTEGER, who TEXT NOT NULL, ip TEXT NOT NULL, action TEXT NOT NULL, text TEXT NOT NULL, hash TEXT NOT NULL
);
CREATE TRIGGER audit_no_update BEFORE UPDATE ON audit BEGIN SELECT RAISE(ABORT, 'the audit log only grows'); END;
CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit BEGIN SELECT RAISE(ABORT, 'the audit log only grows'); END;
INSERT INTO rules(name,steps,max_minutes,permanent,otp_use,otp_approve,codes,is_default)
  VALUES('Ask an admin','[{"mode":"any","who":[{"kind":"admins","id":0}]}]',480,0,1,1,1,1);
"#, r#"
CREATE INDEX requests_created ON requests(created_at);
CREATE INDEX access_started ON access(started_at);
CREATE INDEX access_grant ON access(grant_id, started_at);
"#, r#"
CREATE TABLE projects (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE, note TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL);
CREATE TABLE project_members (
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  added_at INTEGER NOT NULL, PRIMARY KEY (project_id, user_id)
);
CREATE TABLE project_resources (
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE, resource_id INTEGER NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  level TEXT NOT NULL DEFAULT '', minutes INTEGER, PRIMARY KEY (project_id, resource_id)
);
CREATE INDEX project_resources_resource ON project_resources(resource_id);
ALTER TABLE grants ADD COLUMN project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL;
ALTER TABLE invites ADD COLUMN project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL;
ALTER TABLE invites ADD COLUMN invited_by INTEGER REFERENCES users(id) ON DELETE SET NULL;
"#, r#"
ALTER TABLE audit ADD COLUMN about TEXT NOT NULL DEFAULT '';
"#, r#"
CREATE INDEX requests_user ON requests(user_id);
CREATE INDEX requests_resource ON requests(resource_id);
CREATE INDEX grants_user ON grants(user_id, status);
CREATE INDEX grants_resource ON grants(resource_id, status);
CREATE INDEX grants_project ON grants(project_id);
CREATE INDEX access_user ON access(user_id, started_at);
CREATE INDEX access_resource ON access(resource_id, started_at);
-- The sign-in of the command line that started it. Empty for the ones that were started in the browser.
ALTER TABLE access ADD COLUMN session TEXT NOT NULL DEFAULT '';
"#, r#"
CREATE TABLE recordings (
  id INTEGER PRIMARY KEY AUTOINCREMENT, key TEXT NOT NULL UNIQUE, access_id INTEGER NOT NULL REFERENCES access(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, command TEXT NOT NULL, started_at INTEGER NOT NULL, ended_at INTEGER NOT NULL, exit INTEGER, size INTEGER NOT NULL,
  hash TEXT NOT NULL, data BLOB NOT NULL
);
CREATE INDEX recordings_access ON recordings(access_id);
CREATE INDEX recordings_ended ON recordings(ended_at);
CREATE INDEX recordings_started ON recordings(started_at);
"#, r#"
-- For the tokens of AI assistants: what they may do, and which program they are for.
ALTER TABLE sessions ADD COLUMN scope TEXT NOT NULL DEFAULT '';
ALTER TABLE sessions ADD COLUMN app TEXT NOT NULL DEFAULT '';
"#, r#"
-- What was called a project is a workspace now. It has a stage, like production, and people who run it.
ALTER TABLE projects RENAME TO workspaces;
ALTER TABLE project_members RENAME TO workspace_members;
ALTER TABLE project_resources RENAME TO workspace_resources;
ALTER TABLE workspace_members RENAME COLUMN project_id TO workspace_id;
ALTER TABLE workspace_resources RENAME COLUMN project_id TO workspace_id;
ALTER TABLE grants RENAME COLUMN project_id TO workspace_id;
ALTER TABLE invites RENAME COLUMN project_id TO workspace_id;
DROP INDEX project_resources_resource;
DROP INDEX grants_project;
CREATE INDEX workspace_resources_resource ON workspace_resources(resource_id);
CREATE INDEX workspace_members_user ON workspace_members(user_id);
CREATE INDEX grants_workspace ON grants(workspace_id);
ALTER TABLE workspaces ADD COLUMN stage TEXT NOT NULL DEFAULT '';
ALTER TABLE workspace_members ADD COLUMN manager INTEGER NOT NULL DEFAULT 0;
-- Someone else who started it, because they want this person to have access.
ALTER TABLE requests ADD COLUMN asked_by INTEGER REFERENCES users(id);
-- The face that someone has. Empty until pintu has given them one.
ALTER TABLE users ADD COLUMN face TEXT NOT NULL DEFAULT '';
"#];

/// Returns the version that it started from.
pub(super) fn migrate(c: &mut Connection) -> anyhow::Result<usize> {
    let at: usize = c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    anyhow::ensure!(at <= MIGRATIONS.len(), "this database was used by a newer version of pintu");
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(at) {
        let tx = c.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    #[test]
    fn a_plain_file_becomes_an_encrypted_one() {
        let dir = std::env::temp_dir().join(format!("pintu-db-{}", hex::encode(pintu_core::random_bytes::<8>())));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("pintu.db");
        let mut old = Connection::open(&path).unwrap();
        old.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(())).unwrap();
        migrate(&mut old).unwrap();
        old.execute_batch("INSERT INTO teams(name,created_at) VALUES('Backend',0),('Secret squad',0); DELETE FROM teams WHERE id=2; INSERT INTO audit VALUES(1,0,NULL,'x','','x','x','x','');").unwrap();
        // Someone else still works with it.
        assert!(Db::open(&path, KEY).is_err_and(|e| e.to_string().contains("in use")));
        drop(old);
        // Left behind by a time that stopped halfway.
        std::fs::write(dir.join("pintu.db.new"), b"half").unwrap();
        let (db, was) = Db::open(&path, KEY).unwrap();
        assert_eq!(was, MIGRATIONS.len());
        let c = db.direct().unwrap();
        assert_eq!(c.query_row("SELECT name FROM teams", [], |r| r.get::<_, String>(0)).unwrap(), "Backend");
        // Numbers still go on where they were, and the audit log still only grows.
        c.execute("INSERT INTO teams(name,created_at) VALUES('New',0)", []).unwrap();
        assert_eq!(c.last_insert_rowid(), 3);
        assert!(c.execute("DELETE FROM audit", []).is_err());
        for f in std::fs::read_dir(&dir).unwrap() {
            let raw = std::fs::read(f.unwrap().path()).unwrap();
            assert!(!["SQLite format", "Backend", "CREATE TABLE"].iter().any(|t| raw.windows(t.len()).any(|w| w == t.as_bytes())));
        }
        assert!(!dir.join("pintu.db.new").exists());
        // A backup is as unreadable as the file itself, and opens with the same key.
        c.execute("VACUUM INTO ?", [dir.join("copy.db").to_string_lossy()]).unwrap();
        assert!(!std::fs::read(dir.join("copy.db")).unwrap().starts_with(b"SQLite format"));
        assert_eq!(Db::open(&dir.join("copy.db"), KEY).unwrap().1, MIGRATIONS.len());
        drop(c);
        assert!(Db::open(&path, &KEY.replace("00", "ff")).is_err_and(|e| e.to_string().contains("Is this the key")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn looking_never_waits_and_never_changes() {
        let dir = std::env::temp_dir().join(format!("pintu-db-{}", hex::encode(pintu_core::random_bytes::<8>())));
        std::fs::create_dir(&dir).unwrap();
        let (db, was) = Db::open(&dir.join("pintu.db"), KEY).unwrap();
        assert_eq!(was, 0);
        let count = |c: &Connection| -> Result<i64, AppError> { Ok(c.query_row("SELECT COUNT(*) FROM teams", [], |r| r.get(0))?) };
        let (started, wait) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let (db2, tell) = (db.clone(), started.0);
        let slow = tokio::spawn(async move {
            db2.write(move |c| {
                c.execute("INSERT INTO teams(name,created_at) VALUES('Backend',0)", [])?;
                tell.send(()).unwrap();
                wait.1.recv().unwrap();
                Ok(())
            })
            .await
        });
        tokio::task::spawn_blocking(move || started.1.recv()).await.unwrap().unwrap();
        // While someone writes, others still read, and see how it was before.
        assert_eq!(db.read(count).await.unwrap(), 0);
        wait.0.send(()).unwrap();
        slow.await.unwrap().unwrap();
        assert_eq!(db.read(count).await.unwrap(), 1);
        assert!(db.read(|c| Ok(c.execute("DELETE FROM teams", [])?)).await.is_err());
        // Nothing stays of a change that fails halfway.
        let half = db.write(|c| -> Result<(), AppError> { c.execute("DELETE FROM teams", [])?; Err(AppError::NotFound) }).await;
        assert!(half.is_err() && db.read(count).await.unwrap() == 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
