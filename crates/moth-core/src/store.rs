//! Local mail store (SQLite). The UI only ever reads from here; sync writes.
//!
//! Location: `$XDG_DATA_HOME/moth/moth.db`, else `~/.local/share/moth/moth.db`.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{Address, Folder, Message, MessageId};

/// Version 2 added To, Cc, Reply-To and attachment names; version 3 keeps
/// HTML bodies as Markdown; version 4 never reuses message ids
/// (AUTOINCREMENT), so an id the UI still holds can never name another
/// mail. The store is a cache of the server, so older versions are simply
/// rebuilt.
const SCHEMA_VERSION: i64 = 4;

const SCHEMA: &str = "
CREATE TABLE folders (
    id          INTEGER PRIMARY KEY,
    account     TEXT NOT NULL,
    role        TEXT NOT NULL,
    name        TEXT NOT NULL,
    uidvalidity INTEGER,
    UNIQUE (account, role)
);
CREATE TABLE messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id  INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    uid        INTEGER NOT NULL,
    message_id TEXT,
    from_name  TEXT,
    from_email TEXT NOT NULL,
    to_addrs   TEXT NOT NULL,
    cc_addrs   TEXT NOT NULL,
    reply_to   TEXT NOT NULL,
    attachments TEXT NOT NULL,
    subject    TEXT NOT NULL,
    date       INTEGER NOT NULL,
    seen       INTEGER NOT NULL,
    flagged    INTEGER NOT NULL,
    body       TEXT NOT NULL,
    UNIQUE (folder_id, uid)
);
CREATE INDEX messages_date ON messages(date);
";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("could not determine data directory: neither XDG_DATA_HOME nor HOME is set")]
    NoPath,
    #[error("could not create {path}: {source}")]
    CreateDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database schema version {0} is newer than this Moth supports")]
    TooNew(i64),
}

pub struct Store {
    conn: Connection,
}

/// Sets `path`'s permissions to `mode` (Unix), quietly: a disk that
/// cannot (a shared drive) keeps its own.
pub fn private(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

/// A message as sync hands it to the store.
#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    pub uid: u32,
    pub message_id: Option<String>,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub reply_to: Vec<Address>,
    pub attachments: Vec<String>,
    pub subject: String,
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub body: String,
}

/// Where a stored message lives on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRef {
    pub account: String,
    pub role: Folder,
    pub folder: String,
    pub uidvalidity: Option<u32>,
    pub uid: u32,
}

pub fn role_name(folder: Folder) -> &'static str {
    match folder {
        Folder::Inbox => "inbox",
        Folder::Sent => "sent",
        Folder::Flagged => "flagged",
        Folder::Trash => "trash",
        Folder::Drafts => "drafts",
    }
}

fn role_from_name(name: &str) -> Option<Folder> {
    Folder::ALL.into_iter().find(|f| role_name(*f) == name)
}

impl Store {
    pub fn default_path() -> Result<PathBuf, StoreError> {
        let env = |key| std::env::var_os(key).filter(|v| !v.is_empty());
        let base = match env("XDG_DATA_HOME") {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(env("HOME").ok_or(StoreError::NoPath)?).join(".local/share"),
        };
        Ok(base.join("moth").join("moth.db"))
    }

    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|source| StoreError::CreateDir {
                path: dir.to_owned(),
                source,
            })?;
            // Mail is private: the folder (and so the database and its
            // journal files) open to you alone.
            private(dir, 0o700);
        }
        let conn = Connection::open(path)?;
        private(path, 0o600);
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // Sync and the UI use separate connections; wait instead of failing.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => {
                conn.execute_batch(SCHEMA)?;
                conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            old if old < SCHEMA_VERSION => {
                conn.execute_batch("DROP TABLE messages; DROP TABLE folders;")?;
                conn.execute_batch(SCHEMA)?;
                conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            SCHEMA_VERSION => {}
            newer => return Err(StoreError::TooNew(newer)),
        }
        Ok(Self { conn })
    }

    /// Records the server folder for a role. If the server's UIDVALIDITY or
    /// the folder itself changed (say the server now reports another trash
    /// folder), the UIDs we stored are meaningless, so the folder is emptied.
    /// Returns the folder id.
    pub fn folder(
        &mut self,
        account: &str,
        role: Folder,
        name: &str,
        uidvalidity: Option<u32>,
    ) -> Result<i64, StoreError> {
        let tx = self.conn.transaction()?;
        let existing: Option<(i64, String, Option<u32>)> = tx
            .query_row(
                "SELECT id, name, uidvalidity FROM folders WHERE account = ?1 AND role = ?2",
                params![account, role_name(role)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let id = match existing {
            Some((id, old_name, old)) => {
                if old != uidvalidity || old_name != name {
                    tx.execute("DELETE FROM messages WHERE folder_id = ?1", [id])?;
                }
                tx.execute(
                    "UPDATE folders SET name = ?2, uidvalidity = ?3 WHERE id = ?1",
                    params![id, name, uidvalidity],
                )?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO folders (account, role, name, uidvalidity) VALUES (?1, ?2, ?3, ?4)",
                    params![account, role_name(role), name, uidvalidity],
                )?;
                tx.last_insert_rowid()
            }
        };
        tx.commit()?;
        Ok(id)
    }

    pub fn uids(&self, folder_id: i64) -> Result<Vec<u32>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT uid FROM messages WHERE folder_id = ?1")?;
        let uids = stmt
            .query_map([folder_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(uids)
    }

    pub fn insert(&mut self, folder_id: i64, messages: &[NewMessage]) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO messages
                    (folder_id, uid, message_id, from_name, from_email, subject, date, seen, flagged, body,
                     to_addrs, cc_addrs, reply_to, attachments)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT (folder_id, uid) DO UPDATE SET seen = excluded.seen, flagged = excluded.flagged",
            )?;
            for m in messages {
                stmt.execute(params![
                    folder_id,
                    m.uid,
                    m.message_id,
                    m.from.name,
                    m.from.email,
                    m.subject,
                    m.date,
                    m.seen,
                    m.flagged,
                    m.body,
                    encode_addresses(&m.to),
                    encode_addresses(&m.cc),
                    encode_addresses(&m.reply_to),
                    m.attachments.join("\n"),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_flags(
        &mut self,
        folder_id: i64,
        flags: &[(u32, bool, bool)],
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE messages SET seen = ?3, flagged = ?4 WHERE folder_id = ?1 AND uid = ?2",
            )?;
            for (uid, seen, flagged) in flags {
                stmt.execute(params![folder_id, uid, seen, flagged])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove(&mut self, folder_id: i64, uids: &[u32]) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM messages WHERE folder_id = ?1 AND uid = ?2")?;
            for uid in uids {
                stmt.execute(params![folder_id, uid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn locate(&self, id: MessageId) -> Result<Option<ServerRef>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT f.account, f.role, f.name, f.uidvalidity, m.uid
                 FROM messages m JOIN folders f ON f.id = m.folder_id
                 WHERE m.id = ?1",
                [id.0 as i64],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<u32>>(3)?,
                        r.get::<_, u32>(4)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.and_then(|(account, role, folder, uidvalidity, uid)| {
            Some(ServerRef {
                account,
                role: role_from_name(&role)?,
                folder,
                uidvalidity,
                uid,
            })
        }))
    }

    pub fn set_seen(&mut self, id: MessageId, seen: bool) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE messages SET seen = ?2 WHERE id = ?1",
            params![id.0 as i64, seen],
        )?;
        Ok(())
    }

    pub fn set_flagged(&mut self, id: MessageId, flagged: bool) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE messages SET flagged = ?2 WHERE id = ?1",
            params![id.0 as i64, flagged],
        )?;
        Ok(())
    }

    /// Drops the mail of accounts that are no longer configured (removed or
    /// renamed), so it does not linger in the list. Returns how many folders
    /// went.
    pub fn keep_accounts(&mut self, names: &[&str]) -> Result<usize, StoreError> {
        let stored: Vec<String> = self
            .conn
            .prepare("SELECT DISTINCT account FROM folders")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut removed = 0;
        for account in stored.iter().filter(|a| !names.contains(&a.as_str())) {
            removed += self
                .conn
                .execute("DELETE FROM folders WHERE account = ?1", [account])?;
        }
        Ok(removed)
    }

    /// Drops a message locally. After a delete it shows up in trash with the
    /// next sync, under the UID the server gives it there.
    pub fn forget(&mut self, id: MessageId) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM messages WHERE id = ?1", [id.0 as i64])?;
        Ok(())
    }

    /// Every stored message, newest first.
    pub fn messages(&self) -> Result<Vec<Message>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, f.account, f.role, m.from_name, m.from_email, m.subject, m.date,
                    m.seen, m.flagged, m.body, m.message_id,
                    m.to_addrs, m.cc_addrs, m.reply_to, m.attachments
             FROM messages m JOIN folders f ON f.id = m.folder_id
             ORDER BY m.date DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let role: String = r.get(2)?;
            Ok((
                role,
                Message {
                    id: MessageId(r.get::<_, i64>(0)? as u64),
                    account: r.get(1)?,
                    folder: Folder::Inbox,
                    from: Address {
                        name: r.get(3)?,
                        email: r.get(4)?,
                    },
                    message_id: r.get(10)?,
                    to: decode_addresses(&r.get::<_, String>(11)?),
                    cc: decode_addresses(&r.get::<_, String>(12)?),
                    reply_to: decode_addresses(&r.get::<_, String>(13)?),
                    attachments: r.get::<_, String>(14)?.lines().map(str::to_owned).collect(),
                    subject: r.get(5)?,
                    date: r.get(6)?,
                    seen: r.get(7)?,
                    flagged: r.get(8)?,
                    body: r.get(9)?,
                },
            ))
        })?;
        let mut messages = Vec::new();
        for row in rows {
            let (role, mut message) = row?;
            let Some(folder) = role_from_name(&role) else {
                continue;
            };
            message.folder = folder;
            messages.push(message);
        }
        Ok(messages)
    }
}

/// One address per line: `email<TAB>name`.
fn encode_addresses(addresses: &[Address]) -> String {
    addresses
        .iter()
        .map(|a| format!("{}\t{}", a.email, a.name.as_deref().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode_addresses(text: &str) -> Vec<Address> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let (email, name) = line.split_once('\t').unwrap_or((line, ""));
            Address {
                email: email.to_owned(),
                name: (!name.is_empty()).then(|| name.to_owned()),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(uid: u32, seen: bool) -> NewMessage {
        NewMessage {
            uid,
            message_id: None,
            from: Address {
                name: Some("Zoe".into()),
                email: "z@x.ch".into(),
            },
            subject: format!("s{uid}"),
            date: uid as i64,
            seen,
            flagged: false,
            body: String::new(),
            ..NewMessage::default()
        }
    }

    #[test]
    fn insert_update_remove() {
        let mut store = Store::open_in_memory().unwrap();
        let inbox = store.folder("a", Folder::Inbox, "INBOX", Some(1)).unwrap();
        store.insert(inbox, &[new(1, false), new(2, true)]).unwrap();
        store.set_flags(inbox, &[(1, true, true)]).unwrap();
        store.remove(inbox, &[2]).unwrap();

        let all = store.messages().unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].seen && all[0].flagged);
        assert_eq!(all[0].folder, Folder::Inbox);
        assert_eq!(store.uids(inbox).unwrap(), [1]);
    }

    #[test]
    fn locate_and_local_changes() {
        let mut store = Store::open_in_memory().unwrap();
        let inbox = store.folder("a", Folder::Inbox, "INBOX", Some(7)).unwrap();
        store.insert(inbox, &[new(42, false)]).unwrap();
        let id = store.messages().unwrap()[0].id;

        let at = store.locate(id).unwrap().unwrap();
        assert_eq!(
            at,
            ServerRef {
                account: "a".into(),
                role: Folder::Inbox,
                folder: "INBOX".into(),
                uidvalidity: Some(7),
                uid: 42,
            }
        );

        store.set_seen(id, true).unwrap();
        store.set_flagged(id, true).unwrap();
        let m = &store.messages().unwrap()[0];
        assert!(m.seen && m.flagged);

        store.forget(id).unwrap();
        assert!(store.messages().unwrap().is_empty());
        assert!(store.locate(id).unwrap().is_none());
    }

    #[test]
    fn unconfigured_accounts_are_dropped() {
        let mut store = Store::open_in_memory().unwrap();
        for account in ["iCloud", "icloud"] {
            let f = store
                .folder(account, Folder::Inbox, "INBOX", Some(1))
                .unwrap();
            store.insert(f, &[new(1, false)]).unwrap();
        }
        assert_eq!(store.keep_accounts(&["icloud"]).unwrap(), 1);
        let left = store.messages().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].account, "icloud");
    }

    #[test]
    fn uidvalidity_change_clears_folder() {
        let mut store = Store::open_in_memory().unwrap();
        let inbox = store.folder("a", Folder::Inbox, "INBOX", Some(1)).unwrap();
        store.insert(inbox, &[new(1, false)]).unwrap();
        assert_eq!(
            store.folder("a", Folder::Inbox, "INBOX", Some(1)).unwrap(),
            inbox
        );
        assert_eq!(store.uids(inbox).unwrap().len(), 1);
        store.folder("a", Folder::Inbox, "INBOX", Some(2)).unwrap();
        assert!(store.uids(inbox).unwrap().is_empty());
    }

    #[test]
    fn message_ids_are_never_reused() {
        let mut store = Store::open_in_memory().unwrap();
        let drafts = store
            .folder("a", Folder::Drafts, "Drafts", Some(1))
            .unwrap();
        store.insert(drafts, &[new(1, false)]).unwrap();
        let old = store.messages().unwrap()[0].id;
        // The newest row goes, then another mail arrives.
        store.forget(old).unwrap();
        let inbox = store.folder("a", Folder::Inbox, "INBOX", Some(1)).unwrap();
        store.insert(inbox, &[new(5, false)]).unwrap();
        let fresh = store.messages().unwrap()[0].id;
        assert_ne!(fresh, old);
        assert!(store.locate(old).unwrap().is_none());
    }

    #[test]
    fn old_schema_is_rebuilt() {
        let path = std::env::temp_dir().join(format!("moth-schema-{}.db", std::process::id()));
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.pragma_update(None, "user_version", 3).unwrap();
        }
        let mut store = Store::open(&path).unwrap();
        let version: i64 = store
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let inbox = store.folder("a", Folder::Inbox, "INBOX", Some(1)).unwrap();
        store.insert(inbox, &[new(1, false)]).unwrap();
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            std::fs::remove_file(format!("{}{suffix}", path.display())).ok();
        }
    }

    #[test]
    fn renamed_folder_clears_role() {
        let mut store = Store::open_in_memory().unwrap();
        let trash = store.folder("a", Folder::Trash, "Trash", Some(1)).unwrap();
        store.insert(trash, &[new(1, false)]).unwrap();
        // Another folder that happens to have the same UIDVALIDITY.
        let again = store
            .folder("a", Folder::Trash, "Deleted Messages", Some(1))
            .unwrap();
        assert_eq!(again, trash);
        assert!(store.uids(trash).unwrap().is_empty());
        assert!(store.messages().unwrap().is_empty());
    }
}
