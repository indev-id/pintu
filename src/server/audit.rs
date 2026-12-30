//! Who did what. Every line carries a fingerprint of itself and the line before, made with the key of this server, so a
//! line that someone changed or took out in the file is noticed. A mark of the last line is kept apart, for the ones at the end.

use super::crypto::Vault;
use super::error::AppError;
use super::resources::BRAND;
use pintu_core::now_ms;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::sync::OnceLock;

static KEY: OnceLock<Vault> = OnceLock::new();

pub fn init(v: &Vault) {
    let _ = KEY.set(v.clone());
}

#[derive(Clone, Debug, Default)]
pub struct Who {
    pub id: Option<i64>,
    pub name: String,
    pub ip: String,
}

impl Who {
    pub fn pintu() -> Who {
        Who { id: None, name: "pintu".into(), ip: String::new() }
    }
    pub fn agent(name: &str) -> Who {
        Who { id: None, name: format!("agent {name}"), ip: String::new() }
    }
}

/// Who or what a line is about, besides the one who did it.
pub enum On {
    Nothing,
    User(i64),
    Resource(i64),
    Workspace(i64),
    /// This person, in this workspace.
    Member(i64, i64),
    Request(i64),
    Grant(i64),
    Access(i64),
}

impl On {
    /// With the names of now, because the log has to make sense after something is renamed or removed.
    fn describe(&self, c: &Connection) -> Result<String, AppError> {
        let user = |id: i64| c.query_row("SELECT id,name FROM users WHERE id=?", [id], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)? })));
        let resource = |id: i64| c.query_row(&format!("SELECT r.id,r.name,r.kind,{BRAND} FROM resources r WHERE r.id=?"), [id], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "brand": r.get::<_, String>(3)? })));
        let workspace = |id: i64| c.query_row("SELECT id,name FROM workspaces WHERE id=?", [id], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)? })));
        // Someone's right to something, wherever that is written down.
        let right = |sql: &str, id: i64| -> Result<Value, AppError> {
            let (u, r, level, request): (i64, i64, String, Option<i64>) = c.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            let mut v = json!({ "user": user(u)?, "resource": resource(r)?, "level": level });
            if let Some(n) = request {
                v["request"] = json!(n);
            }
            Ok(v)
        };
        let v = match *self {
            On::Nothing => return Ok(String::new()),
            On::User(id) => json!({ "user": user(id)? }),
            On::Resource(id) => json!({ "resource": resource(id)? }),
            On::Workspace(id) => json!({ "workspace": workspace(id)? }),
            On::Member(p, u) => json!({ "workspace": workspace(p)?, "user": user(u)? }),
            On::Request(id) => right("SELECT user_id,resource_id,level,id FROM requests WHERE id=?", id)?,
            On::Grant(id) => right("SELECT user_id,resource_id,level,request_id FROM grants WHERE id=?", id)?,
            On::Access(id) => right("SELECT x.user_id,x.resource_id,x.level,g.request_id FROM access x JOIN grants g ON g.id=x.grant_id WHERE x.id=?", id)?,
        };
        Ok(v.to_string())
    }
}

#[allow(clippy::too_many_arguments)]
fn hash(prev: &str, at: i64, id: Option<i64>, who: &str, ip: &str, action: &str, text: &str, about: &str) -> String {
    let mut line = json!([prev, at, id, who, ip, action, text]);
    // Lines from before this existed keep their fingerprint. Emptying it later still changes the line, so that is noticed.
    if let (false, Some(l)) = (about.is_empty(), line.as_array_mut()) {
        l.push(json!(about));
    }
    KEY.get().map(|k| k.mac("audit", &line.to_string())).unwrap_or_default()
}

/// Belongs in the same transaction as what it describes, so there is never one without the other.
pub fn add(c: &Connection, w: &Who, action: &str, on: On, text: impl AsRef<str>) -> Result<(), AppError> {
    let (text, at, about) = (text.as_ref(), now_ms(), on.describe(c)?);
    let prev: String = c.query_row("SELECT hash FROM audit ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).optional()?.unwrap_or_default();
    let h = hash(&prev, at, w.id, &w.name, &w.ip, action, text, &about);
    c.execute("INSERT INTO audit(at,user_id,who,ip,action,text,about,hash) VALUES(?,?,?,?,?,?,?,?)", (at, w.id, &w.name, &w.ip, action, text, about, &h))?;
    mark(c, c.last_insert_rowid(), &h)
}

fn end_mark(id: i64, hash: &str) -> String {
    KEY.get().map(|k| k.mac("audit end", &format!("{id} {hash}"))).unwrap_or_default()
}
fn mark(c: &Connection, id: i64, hash: &str) -> Result<(), AppError> {
    c.prepare_cached("INSERT INTO settings(key,value) VALUES('audit_end',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")?.execute([end_mark(id, hash)])?;
    Ok(())
}
/// Once, for a log from before there was a mark.
pub fn mark_end(c: &Connection) -> Result<(), AppError> {
    let last = c.query_row("SELECT id,hash FROM audit ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).optional()?;
    last.map_or(Ok(()), |(id, hash)| mark(c, id, &hash))
}

/// What a look at the whole log found.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// How many lines, and the fingerprint of the last one. Whoever writes that down elsewhere can compare it later.
    Good { lines: i64, last: String },
    /// The first line that doesn't fit.
    Changed(i64),
    /// All of them fit, but there were more.
    Cut { lines: i64 },
}

pub fn verify(c: &Connection) -> Result<Verdict, AppError> {
    let mut q = c.prepare("SELECT id,at,user_id,who,ip,action,text,about,hash FROM audit ORDER BY id")?;
    let mut rows = q.query([])?;
    let (mut prev, mut n) = (String::new(), 0);
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let h = hash(&prev, r.get(1)?, r.get(2)?, &r.get::<_, String>(3)?, &r.get::<_, String>(4)?, &r.get::<_, String>(5)?, &r.get::<_, String>(6)?, &r.get::<_, String>(7)?);
        prev = r.get(8)?;
        if h != prev || id != n + 1 {
            return Ok(Verdict::Changed(id));
        }
        n += 1;
    }
    let marked: Option<String> = c.query_row("SELECT value FROM settings WHERE key='audit_end'", [], |r| r.get(0)).optional()?;
    let whole = match marked {
        Some(m) => super::crypto::same(&m, &end_mark(n, &prev)),
        None => n == 0,
    };
    Ok(if whole { Verdict::Good { lines: n, last: prev } } else { Verdict::Cut { lines: n } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_line_is_noticed_and_old_lines_stay_good() {
        let dir = std::env::temp_dir().join(format!("pintu-audit-{}", hex::encode(pintu_core::random_bytes::<8>())));
        std::fs::create_dir(&dir).unwrap();
        init(&Vault::open(&dir).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        let mut c = Connection::open_in_memory().unwrap();
        super::super::db::migrate(&mut c).unwrap();
        // As a line looked before it said who it is about.
        let h = KEY.get().unwrap().mac("audit", &json!(["", 5, null, "pintu", "", "login", "Signed in"]).to_string());
        c.execute("INSERT INTO audit(at,who,ip,action,text,hash) VALUES(5,'pintu','','login','Signed in',?)", [h]).unwrap();
        c.execute("INSERT INTO users(email,name,password_hash,role,created_at) VALUES('budi@example.com','Budi','','member',0)", []).unwrap();
        add(&c, &Who::pintu(), "user.role", On::User(1), "Made Budi admin").unwrap();
        add(&c, &Who::pintu(), "login", On::Nothing, "Signed in").unwrap();
        assert!(matches!(verify(&c), Ok(Verdict::Good { lines: 3, .. })));

        c.execute_batch("DROP TRIGGER audit_no_update; DROP TRIGGER audit_no_delete").unwrap();
        for about in [r#"{"user":{"id":2,"name":"Cici"}}"#, ""] {
            let was: String = c.query_row("SELECT about FROM audit WHERE id=2", [], |r| r.get(0)).unwrap();
            assert_eq!(was, r#"{"user":{"id":1,"name":"Budi"}}"#);
            c.execute("UPDATE audit SET about=? WHERE id=2", [about]).unwrap();
            assert_eq!(verify(&c).unwrap(), Verdict::Changed(2));
            c.execute("UPDATE audit SET about=? WHERE id=2", [was]).unwrap();
        }
        assert!(matches!(verify(&c), Ok(Verdict::Good { lines: 3, .. })));

        // Everything that is left fits, but the end is missing.
        c.execute("DELETE FROM audit WHERE id=3", []).unwrap();
        assert_eq!(verify(&c).unwrap(), Verdict::Cut { lines: 2 });
        c.execute("DELETE FROM settings WHERE key='audit_end'", []).unwrap();
        assert_eq!(verify(&c).unwrap(), Verdict::Cut { lines: 2 });
        c.execute("DELETE FROM audit", []).unwrap();
        assert!(matches!(verify(&c), Ok(Verdict::Good { lines: 0, .. })));
    }
}
