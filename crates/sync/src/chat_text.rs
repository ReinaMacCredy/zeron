use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::Duration;

use loro::LoroDoc;
use rusqlite::{Connection, DatabaseName, OptionalExtension, params};
use zeron_doc::{EntryProse, MessageRole};

use crate::store::{Delta, DocsStore, StoreError, is_sqlite_busy, store_blocking};
use crate::store_recovery::is_corruption;

// Not a `.sqlite3` name: an update backs those up, and this file can always be rebuilt.
const FILE: &str = "chat-text.cache";
const LAYOUT: i64 = 2;
const TABLES: [&str; 2] = ["prose", "summaries"];
const BUSY_TIMEOUT: Duration = Duration::from_millis(250);
const JOURNAL_SIZE_LIMIT_BYTES: i64 = 4 * 1024 * 1024;
const SUBAGENT_MARK: &str = "--sub--";

const LORO_MAGIC: &[u8] = b"loro";
const HEAD_BYTES: usize = 64;

/// Names a stored document by its content: a Loro blob opens with a checksum
/// of the rest. `saved_at` would cost a walk over every page of the blob, and
/// two saves can share a millisecond.
fn stored_key(
    head: &[u8],
    len: usize,
    deltas: i64,
    newest: Option<(i64, &[u8])>,
) -> Option<Vec<u8>> {
    if !head.starts_with(LORO_MAGIC) {
        return None;
    }
    let mut key = head[..head.len().min(HEAD_BYTES)].to_vec();
    key.extend((len as u64).to_le_bytes());
    if let Some((ordinal, bytes)) = newest {
        key.extend(deltas.to_le_bytes());
        key.extend(ordinal.to_le_bytes());
        key.extend((bytes.len() as u64).to_le_bytes());
        key.extend(&bytes[..bytes.len().min(HEAD_BYTES)]);
    }
    Some(key)
}

pub(crate) fn key_of(base: &[u8], deltas: &[Delta]) -> Option<Vec<u8>> {
    let newest = deltas
        .last()
        .map(|delta| (delta.ordinal, delta.bytes.as_slice()));
    stored_key(base, base.len(), deltas.len() as i64, newest)
}

/// `None` while an edit is not committed: the version would not name it.
fn version_of(doc: &LoroDoc) -> Option<Vec<u8>> {
    (doc.get_pending_txn_len() == 0 && !doc.is_detached()).then(|| doc.state_frontiers().encode())
}

fn split_prose(entries: &str, text: &str) -> Option<Vec<EntryProse>> {
    let entries: Vec<(String, MessageRole, i64, usize)> = serde_json::from_str(entries).ok()?;
    let mut rest = text;
    let prose = entries
        .into_iter()
        .map(|(id, role, created_at, len)| {
            let (text, after) = rest.split_at_checked(len)?;
            rest = after;
            Some(EntryProse {
                id,
                role,
                created_at,
                text: text.to_owned(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    rest.is_empty().then_some(prose)
}

fn remove_file(path: &Path) {
    for suffix in ["-wal", "-shm", ""] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(name));
    }
}

fn empty_wal(conn: &Connection) -> rusqlite::Result<()> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

/// The prose and the summaries of chats, kept beside the store so a search or
/// a list of threads need not decode every document. It is a copy: a missing,
/// damaged or outdated row only means the document is read again.
impl DocsStore {
    pub fn chat_prose(&self, doc_id: &str) -> Option<Vec<EntryProse>> {
        if let Some(stored) = self.stored_key(doc_id)
            && let Some(prose) = self.kept_prose("stored", doc_id, &stored)
        {
            return Some(prose);
        }
        let (doc, stored) = self.peek_stored(doc_id).ok().flatten()?;
        let prose = zeron_doc::transcript_prose(&doc);
        if stored.is_some() {
            self.keep_prose(
                doc_id,
                stored.as_deref(),
                &doc.state_frontiers().encode(),
                &prose,
            );
        }
        Some(prose)
    }

    /// [`Self::chat_prose`] of a document that is open, and may be ahead of
    /// what the store holds.
    pub fn open_chat_prose(&self, doc_id: &str, doc: &LoroDoc) -> Vec<EntryProse> {
        let version = version_of(doc);
        if let Some(version) = &version
            && let Some(prose) = self.kept_prose("version", doc_id, version)
        {
            return prose;
        }
        let prose = zeron_doc::transcript_prose(doc);
        if let Some(version) = version
            && version_of(doc).as_ref() == Some(&version)
        {
            self.keep_prose(doc_id, None, &version, &prose);
        }
        prose
    }

    pub fn kept_summary(&self, doc_id: &str) -> Option<serde_json::Value> {
        let stored = self.stored_key(doc_id)?;
        let summary: String = self
            .with_chat_text(false, |conn| {
                conn.prepare_cached(
                    "SELECT summary FROM summaries WHERE doc_id = ?1 AND stored = ?2",
                )?
                .query_row(params![doc_id, stored], |row| row.get(0))
                .optional()
            })
            .flatten()?;
        serde_json::from_str(&summary).ok()
    }

    /// `stored` is the key [`Self::peek_stored`] gave with the document.
    pub fn keep_summary(&self, doc_id: &str, stored: &[u8], summary: &serde_json::Value) {
        self.with_chat_text(true, |conn| {
            if self.stored_key(doc_id).as_deref() != Some(stored) {
                return Ok(());
            }
            conn.prepare_cached(
                "INSERT OR REPLACE INTO summaries (doc_id, stored, summary) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![doc_id, stored, summary.to_string()])
            .map(drop)
        });
    }

    fn stored_key(&self, doc_id: &str) -> Option<Vec<u8>> {
        store_blocking(|| {
            let mut conn = self.snap_conn();
            let read = conn.transaction()?;
            let row: Option<i64> = read
                .prepare_cached("SELECT rowid FROM snapshots WHERE doc_id = ?1")?
                .query_row(params![doc_id], |row| row.get(0))
                .optional()?;
            let Some(row) = row else { return Ok(None) };
            let mut head = [0; HEAD_BYTES];
            let (read_bytes, len) = {
                let mut blob = read.blob_open(DatabaseName::Main, "snapshots", "bytes", row, true)?;
                (blob.read(&mut head)?, blob.len())
            };
            let deltas: i64 = read
                .prepare_cached("SELECT count(*) FROM snapshot_deltas WHERE doc_id = ?1")?
                .query_row(params![doc_id], |row| row.get(0))?;
            let newest: Option<(i64, Vec<u8>)> = if deltas == 0 {
                None
            } else {
                read.prepare_cached(
                    "SELECT ordinal, bytes FROM snapshot_deltas WHERE doc_id = ?1 ORDER BY ordinal DESC LIMIT 1",
                )?
                .query_row(params![doc_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?
            };
            let newest = newest.as_ref().map(|(ordinal, bytes)| (*ordinal, bytes.as_slice()));
            Ok::<_, StoreError>(stored_key(&head[..read_bytes], len, deltas, newest))
        })
        .ok()
        .flatten()
    }

    fn kept_prose(&self, column: &str, doc_id: &str, key: &[u8]) -> Option<Vec<EntryProse>> {
        let (entries, text): (String, String) = self
            .with_chat_text(false, |conn| {
                conn.prepare_cached(&format!(
                    "SELECT entries, text FROM prose WHERE doc_id = ?1 AND {column} = ?2"
                ))?
                .query_row(params![doc_id, key], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
            })
            .flatten()?;
        split_prose(&entries, &text)
    }

    fn keep_prose(
        &self,
        doc_id: &str,
        stored: Option<&[u8]>,
        version: &[u8],
        prose: &[EntryProse],
    ) {
        let entries: Vec<_> = prose
            .iter()
            .map(|entry| (&entry.id, entry.role, entry.created_at, entry.text.len()))
            .collect();
        let Ok(entries) = serde_json::to_string(&entries) else {
            return;
        };
        let text: String = prose.iter().map(|entry| entry.text.as_str()).collect();
        self.with_chat_text(true, |conn| {
            // Asked while this file is locked: a delete takes the document
            // first and its text second, so it either shows here or comes after.
            let current = self.stored_key(doc_id);
            if current.is_none() || (stored.is_some() && current.as_deref() != stored) {
                return Ok(());
            }
            conn.prepare_cached(
                "INSERT OR REPLACE INTO prose (doc_id, stored, version, entries, text) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![doc_id, stored, version, entries, text])
            .map(drop)
        });
    }

    /// A chat's own text and its sub-agents'.
    pub(crate) fn forget_chat_text(&self, doc_id: &str) {
        let forgotten = self.with_chat_text(false, |conn| {
            let mut rows = 0;
            for table in TABLES {
                rows += conn.execute(
                    &format!(
                        "DELETE FROM {table} WHERE doc_id = ?1
                         OR (doc_id > ?1 || '--sub--' AND doc_id < ?1 || '--sub-.')"
                    ),
                    params![doc_id],
                )?;
            }
            if rows > 0 { empty_wal(conn) } else { Ok(()) }
        });
        let path = self.chat_text_path();
        if forgotten.is_none() && path.exists() {
            let mut file = self
                .chat_text
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *file = None;
            remove_file(&path);
        }
    }

    fn chat_text_path(&self) -> PathBuf {
        self.path.with_file_name(FILE)
    }

    fn with_chat_text<T>(
        &self,
        create: bool,
        op: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Option<T> {
        let path = self.chat_text_path();
        let mut file = self
            .chat_text
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if file.is_none() {
            if !create && !path.exists() {
                return None;
            }
            *file = match self.open_chat_text(&path) {
                Ok(conn) => Some(conn),
                Err(StoreError::Sqlite(error)) if is_sqlite_busy(&error) => None,
                Err(error) => {
                    remove_file(&path);
                    let fresh = self.open_chat_text(&path).ok();
                    if fresh.is_some() {
                        tracing::warn!(%error, "chat text: couldn't read the file; started it over");
                    }
                    fresh
                }
            };
        }
        match op(file.as_ref()?) {
            Ok(value) => Some(value),
            Err(error) => {
                if is_corruption(&error) {
                    tracing::warn!(%error, "chat text: the file is damaged; starting it over");
                    *file = None;
                    remove_file(&path);
                }
                None
            }
        }
    }

    fn open_chat_text(&self, path: &Path) -> Result<Connection, StoreError> {
        if !path.exists() {
            std::fs::File::create(path)?;
            std::fs::set_permissions(path, std::fs::metadata(&self.path)?.permissions())?;
        }
        let conn = Connection::open(path).map_err(StoreError::Sqlite)?;
        self.prepare_chat_text(&conn).map_err(StoreError::Sqlite)?;
        Ok(conn)
    }

    fn prepare_chat_text(&self, conn: &Connection) -> rusqlite::Result<()> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "secure_delete", true)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
        let layout: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if layout != LAYOUT {
            for table in TABLES {
                conn.execute_batch(&format!("DROP TABLE IF EXISTS {table}"))?;
            }
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS prose (
                doc_id  TEXT PRIMARY KEY,
                stored  BLOB,
                version BLOB NOT NULL,
                entries TEXT NOT NULL,
                text    TEXT NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS summaries (
                doc_id  TEXT PRIMARY KEY,
                stored  BLOB NOT NULL,
                summary TEXT NOT NULL
             ) STRICT",
        )?;
        conn.pragma_update(None, "user_version", LAYOUT)?;
        let kept = doc_ids(
            conn,
            "SELECT doc_id FROM prose UNION SELECT doc_id FROM summaries",
        )?;
        if kept.is_empty() {
            return Ok(());
        }
        let stored = doc_ids(&self.snap_conn(), "SELECT doc_id FROM snapshots")?;
        let mut gone = kept
            .iter()
            .filter(|id| {
                let chat = id
                    .split_once(SUBAGENT_MARK)
                    .map_or(id.as_str(), |(chat, _)| chat);
                !stored.contains(id.as_str()) || !stored.contains(chat)
            })
            .peekable();
        if gone.peek().is_none() {
            return Ok(());
        }
        for id in gone {
            for table in TABLES {
                conn.execute(
                    &format!("DELETE FROM {table} WHERE doc_id = ?1"),
                    params![id],
                )?;
            }
        }
        empty_wal(conn)
    }
}

fn doc_ids(conn: &Connection, sql: &str) -> rusqlite::Result<HashSet<String>> {
    conn.prepare(sql)?
        .query_map([], |row| row.get(0))?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use loro::ExportMode;
    use zeron_doc::{MessagePart, SessionDoc, SessionMessageEntry};

    fn say(doc: &SessionDoc, id: &str, text: &str) {
        doc.push_message(&SessionMessageEntry {
            id: id.into(),
            role: MessageRole::Assistant,
            parts: vec![MessagePart::Text {
                id: "body".into(),
                text: text.into(),
            }],
            created_at: 7,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
    }

    fn snapshot(doc: &SessionDoc) -> Vec<u8> {
        doc.doc().export(ExportMode::Snapshot).unwrap()
    }

    fn is_kept(store: &DocsStore, id: &str) -> bool {
        store
            .stored_key(id)
            .is_some_and(|key| store.kept_prose("stored", id, &key).is_some())
    }

    fn reads_as_stored(store: &DocsStore, id: &str) {
        let decoded = store
            .peek_doc(id)
            .unwrap()
            .map(|doc| zeron_doc::transcript_prose(&doc));
        assert_eq!(store.chat_prose(id), decoded);
        assert!(is_kept(store, id));
        assert_eq!(store.chat_prose(id), decoded);
    }

    fn on_disk(dir: &Path, words: &str) -> bool {
        [FILE.to_owned(), format!("{FILE}-wal")].iter().any(|name| {
            std::fs::read(dir.join(name)).is_ok_and(|bytes| {
                bytes
                    .windows(words.len())
                    .any(|part| part == words.as_bytes())
            })
        })
    }

    fn keep_summary_of(store: &DocsStore, id: &str) -> serde_json::Value {
        let (doc, stored) = store.peek_stored(id).unwrap().unwrap();
        let summary = SessionDoc::from_doc(doc).thread_summary().unwrap();
        store.keep_summary(id, &stored.unwrap(), &summary);
        assert_eq!(store.kept_summary(id).as_ref(), Some(&summary));
        summary
    }

    #[test]
    fn kept_text_follows_every_change_of_a_chat_and_leaves_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        let doc = SessionDoc::init("chat").unwrap();
        say(&doc, "a", "Tìm lại \0 thread cũ");
        say(&doc, "b", "");
        let base = store
            .save_base_snapshot("chat", &snapshot(&doc), 1, 2)
            .unwrap();
        assert!(!dir.path().join(FILE).exists(), "a save writes no text");
        reads_as_stored(&store, "chat");
        keep_summary_of(&store, "chat");

        let edit = |id: &str, text: &str| {
            let fork = SessionDoc::from_doc(doc.doc().fork());
            say(&fork, id, text);
            fork.doc()
                .export(ExportMode::updates(&doc.doc().oplog_vv()))
                .unwrap()
        };
        let (one, other) = (edit("c", "delta one"), edit("c", "delta two"));
        assert!(store.append_snapshot_delta("chat", base, &one, 2).unwrap());
        assert!(!is_kept(&store, "chat") && store.kept_summary("chat").is_none());
        reads_as_stored(&store, "chat");
        assert_eq!(keep_summary_of(&store, "chat")["lastText"], "delta one");
        store
            .snap_conn()
            .execute("UPDATE snapshot_deltas SET bytes = ?1", params![other])
            .unwrap();
        assert!(
            !is_kept(&store, "chat"),
            "a restored store can reuse an ordinal"
        );
        reads_as_stored(&store, "chat");

        let replaced = SessionDoc::init("chat").unwrap();
        say(&replaced, "a", "first words");
        store.save_snapshot("chat", &snapshot(&replaced)).unwrap();
        reads_as_stored(&store, "chat");
        let saved_at: i64 = store
            .snap_conn()
            .query_row("SELECT saved_at FROM snapshots", [], |row| row.get(0))
            .unwrap();
        let again = SessionDoc::init("chat").unwrap();
        say(&again, "a", "other words");
        store.save_snapshot("chat", &snapshot(&again)).unwrap();
        store
            .snap_conn()
            .execute("UPDATE snapshots SET saved_at = ?1", params![saved_at])
            .unwrap();
        assert!(
            !is_kept(&store, "chat"),
            "two saves can share a millisecond"
        );
        reads_as_stored(&store, "chat");

        let open = SessionDoc::from_doc(store.peek_doc("chat").unwrap().unwrap());
        let version = version_of(open.doc()).unwrap();
        assert!(
            store.kept_prose("version", "chat", &version).is_some(),
            "opened, not changed"
        );
        let live = || {
            assert_eq!(
                store.open_chat_prose("chat", open.doc()),
                zeron_doc::transcript_prose(open.doc())
            );
        };
        live();
        open.doc().get_list("messages").delete(0, 1).unwrap();
        assert!(open.doc().get_pending_txn_len() > 0);
        live();
        open.commit();
        live();
        say(&open, "z", "unsaved words");
        live();
        live();
        assert_eq!(
            store.chat_prose("chat").unwrap()[0].text,
            "other words",
            "the store is behind"
        );

        for id in ["chat--sub--one", "chat-2", "orphan", "orphan--sub--one"] {
            let doc = SessionDoc::init(id).unwrap();
            say(&doc, "a", &format!("{id} zebra"));
            store.save_snapshot(id, &snapshot(&doc)).unwrap();
            reads_as_stored(&store, id);
            keep_summary_of(&store, id);
        }
        assert!(on_disk(dir.path(), "other words") && on_disk(dir.path(), "chat--sub--one zebra"));
        store.delete_snapshot("chat").unwrap();
        assert!(
            !on_disk(dir.path(), "other words") && !on_disk(dir.path(), "chat--sub--one zebra")
        );
        assert!(is_kept(&store, "chat-2") && is_kept(&store, "orphan"));
        store.open_chat_prose("chat", open.doc());
        assert!(
            !on_disk(dir.path(), "unsaved words"),
            "a deleted chat is not kept again"
        );

        store
            .snap_conn()
            .execute("DELETE FROM snapshots WHERE doc_id = 'orphan'", [])
            .unwrap();
        drop(store);
        let store = DocsStore::open(dir.path()).unwrap();
        reads_as_stored(&store, "chat-2");
        assert!(
            !on_disk(dir.path(), "orphan zebra") && !on_disk(dir.path(), "orphan--sub--one zebra")
        );

        drop(store);
        for damage in [&b"not a database"[..], &[0; 9000]] {
            remove_file(&dir.path().join(FILE));
            std::fs::write(dir.path().join(FILE), damage).unwrap();
            reads_as_stored(&DocsStore::open(dir.path()).unwrap(), "chat-2");
        }
        let store = DocsStore::open(dir.path()).unwrap();
        store
            .with_chat_text(true, |conn| conn.execute("UPDATE prose SET text = 'z'", []))
            .unwrap();
        assert_eq!(store.chat_prose("chat-2").unwrap()[0].text, "chat-2 zebra");
    }
}
