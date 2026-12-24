use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::Arc;

use crate::store::{DocsStore, StoreError, store_blocking};
use rusqlite::{OptionalExtension, TransactionBehavior, params};

/// What the scheduler asks on every pass, read again only after a commit.
#[derive(Default)]
pub(crate) struct PendingWork {
    outbox: BTreeSet<String>,
    jobs: BTreeMap<String, BTreeMap<String, (i64, String)>>,
}

impl PendingWork {
    fn job(&self, doc: &str, kind: &str) -> Option<&(i64, String)> {
        self.jobs.get(kind)?.get(doc)
    }
}

impl DocsStore {
    fn pending_work(&self) -> Result<Arc<PendingWork>, StoreError> {
        let _ = self.settle_acknowledged();
        let at = self.data_version()?;
        if let Some(work) = self.kept_pending_work(at) {
            return Ok(work);
        }
        let work = self.read(|conn| {
            let mut work = PendingWork::default();
            // Steps from chat to chat through the index: a long outbox is not read row by row.
            let mut docs = conn.prepare_cached(
                "WITH RECURSIVE docs(id) AS (
                    SELECT min(doc_id) FROM chat_outbox
                    UNION ALL
                    SELECT (SELECT min(doc_id) FROM chat_outbox WHERE doc_id > docs.id)
                    FROM docs WHERE docs.id IS NOT NULL
                 ) SELECT id FROM docs WHERE id IS NOT NULL",
            )?;
            for doc in docs.query_map([], |r| r.get(0))? {
                work.outbox.insert(doc?);
            }
            let mut jobs = conn.prepare_cached("SELECT kind,doc_id,version,cursor FROM chat_sync_jobs")?;
            let mut rows = jobs.query([])?;
            while let Some(row) = rows.next()? {
                work.jobs
                    .entry(row.get(0)?)
                    .or_default()
                    .insert(row.get(1)?, (row.get(2)?, row.get(3)?));
            }
            Ok(Arc::new(work))
        })?;
        self.keep_pending_work(at, &work);
        Ok(work)
    }

    pub fn has_pending_chat_updates(&self, doc_id: &str) -> Result<bool, StoreError> {
        Ok(self.pending_work()?.outbox.contains(doc_id))
    }

    pub fn sync_work_counts(&self) -> Result<(u64, u64), StoreError> {
        let _ = self.settle_acknowledged();
        store_blocking(|| {
            Ok(self.conn().query_row(
                "SELECT (SELECT count(*) FROM chat_outbox), (SELECT count(*) FROM chat_sync_jobs)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
    }

    pub fn schedule_sync_job(&self, doc: &str, kind: &str) -> Result<(), StoreError> {
        store_blocking(|| {
            self.retry_conn(|conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute("UPDATE sync_job_clock SET value=value+1 WHERE id=1", [])?;
                tx.execute(
                    "INSERT INTO chat_sync_jobs(doc_id,kind,version) SELECT ?1,?2,value FROM sync_job_clock WHERE id=1
                     ON CONFLICT(doc_id,kind) DO UPDATE SET version=excluded.version,cursor=''",
                    params![doc, kind],
                )?;
                tx.commit()
            })?;
            self.note_sync_jobs_changed();
            Ok(())
        })
    }

    pub fn reconciliation_progress(&self) -> Result<Option<(i64, String)>, StoreError> {
        Ok(self.pending_work()?.job("*", "reconcile").cloned())
    }

    pub fn reconcile_page(&self, version: i64, ids: &[String]) -> Result<(), StoreError> {
        store_blocking(|| {
            let updated = self.retry_conn(|conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let current: Option<i64> = tx
                    .query_row(
                        "SELECT version FROM chat_sync_jobs WHERE doc_id='*' AND kind='reconcile'",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                if current != Some(version) {
                    return Ok(false);
                }
                if let Some(last) = ids.last() {
                    tx.execute("UPDATE sync_job_clock SET value=value+1 WHERE id=1", [])?;
                    for id in ids {
                        tx.execute("INSERT INTO chat_sync_jobs(doc_id,kind,version) SELECT ?1,'wake',value FROM sync_job_clock WHERE id=1 ON CONFLICT(doc_id,kind) DO UPDATE SET version=excluded.version", params![id])?;
                    }
                    tx.execute(
                        "UPDATE chat_sync_jobs SET cursor=?1 WHERE doc_id='*' AND kind='reconcile'",
                        params![last],
                    )?;
                } else {
                    tx.execute(
                        "DELETE FROM chat_sync_jobs WHERE doc_id='*' AND kind='reconcile'",
                        [],
                    )?;
                }
                tx.commit()?;
                Ok(true)
            })?;
            if updated {
                self.note_sync_jobs_changed();
            }
            Ok(())
        })
    }

    pub fn sync_job_version(&self, doc: &str, kind: &str) -> Result<Option<i64>, StoreError> {
        Ok(self.pending_work()?.job(doc, kind).map(|(version, _)| *version))
    }

    pub fn complete_sync_job(&self, doc: &str, kind: &str, version: i64) -> Result<(), StoreError> {
        store_blocking(|| {
            let removed = self.retry_conn(|conn| {
                conn.execute(
                    "DELETE FROM chat_sync_jobs WHERE doc_id=?1 AND kind=?2 AND version=?3",
                    params![doc, kind, version],
                )
            })?;
            if removed > 0 {
                self.note_sync_jobs_changed();
            }
            Ok(())
        })
    }

    pub fn pending_sync_jobs(
        &self,
        kind: &str,
        after: &str,
        limit: usize,
    ) -> Result<Vec<String>, StoreError> {
        store_blocking(|| {
            let conn = self.conn();
            let mut q = conn.prepare("SELECT doc_id FROM chat_sync_jobs WHERE kind=?1 AND doc_id>?2 ORDER BY doc_id LIMIT ?3")?;
            Ok(
                q.query_map(params![kind, after, limit.min(64) as i64], |r| r.get(0))?
                    .collect::<Result<_, _>>()?,
            )
        })
    }

    pub fn pending_viewer_deliveries(
        &self,
        after: &str,
        limit: usize,
    ) -> Result<Vec<String>, StoreError> {
        let _ = self.settle_acknowledged();
        store_blocking(|| {
            let conn = self.conn();
            let mut q = conn.prepare(
                "SELECT doc_id FROM (SELECT doc_id FROM chat_outbox
                  UNION SELECT doc_id FROM chat_sync_jobs WHERE kind='viewer-delivery')
                 WHERE doc_id>?1 ORDER BY doc_id LIMIT ?2",
            )?;
            Ok(
                q.query_map(params![after, limit.min(64) as i64], |r| r.get(0))?
                    .collect::<Result<_, _>>()?,
            )
        })
    }

    pub fn pending_sync_docs(&self, after: &str, limit: usize) -> Result<Vec<String>, StoreError> {
        let work = self.pending_work()?;
        let limit = limit.min(64);
        let after = (Bound::Excluded(after), Bound::Unbounded);
        let wakes = work.jobs.get("wake").into_iter().flat_map(|docs| docs.range::<str, _>(after));
        let page: BTreeSet<&String> = work
            .outbox
            .range::<str, _>(after)
            .take(limit)
            .chain(wakes.map(|(doc, _)| doc).take(limit))
            .collect();
        Ok(page.into_iter().take(limit).cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewer_discovery_retains_acked_wakes_and_pages_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        for n in 0..80 {
            let id = format!("chat-{n:03}");
            store.schedule_sync_job(&id, "viewer-delivery").unwrap();
            store
                .enqueue_chat_update(&id, &format!("batch-{n}"), b"bytes")
                .unwrap();
        }
        store
            .acknowledge_chat_update("chat-000", "batch-0")
            .unwrap();
        drop(store);
        let store = DocsStore::open(dir.path()).unwrap();
        let first = store.pending_viewer_deliveries("", 100).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(first[0], "chat-000", "ACKed rows still owe a wake");
        let last = store
            .pending_viewer_deliveries(first.last().unwrap(), 100)
            .unwrap();
        assert_eq!(last.len(), 16);
        let old = store
            .sync_job_version("chat-000", "viewer-delivery")
            .unwrap()
            .unwrap();
        store
            .schedule_sync_job("chat-000", "viewer-delivery")
            .unwrap();
        store
            .complete_sync_job("chat-000", "viewer-delivery", old)
            .unwrap();
        assert!(
            store
                .sync_job_version("chat-000", "viewer-delivery")
                .unwrap()
                .is_some()
        );
        store.delete_snapshot("chat-000").unwrap();
        assert_eq!(
            store.pending_viewer_deliveries("", 1).unwrap(),
            vec!["chat-001"]
        );
    }

    #[test]
    fn a_pass_with_nothing_new_is_answered_without_the_connection() {
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        store.schedule_sync_job("*", "reconcile").unwrap();
        store.schedule_sync_job("b", "wake").unwrap();
        for (doc, batch) in [("c", "1"), ("a", "2"), ("c", "3")] {
            store.enqueue_chat_update(doc, batch, b"bytes").unwrap();
        }
        let pass = || {
            (
                store.pending_sync_docs("", 4).unwrap(),
                store.pending_sync_docs("a", 1).unwrap(),
                store.sync_job_version("b", "wake").unwrap(),
                store.has_pending_chat_updates("c").unwrap(),
                store.reconciliation_progress().unwrap().is_some(),
            )
        };
        let expected = (vec!["a".into(), "b".into(), "c".into()], vec!["b".into()], Some(2), true, true);
        assert_eq!(pass(), expected);
        std::thread::scope(|scope| {
            let held = store.conn();
            let (answered, answer) = std::sync::mpsc::channel();
            scope.spawn(move || answered.send(pass()).unwrap());
            let answer = answer.recv_timeout(std::time::Duration::from_secs(5));
            drop(held);
            assert_eq!(answer.expect("the pass waited for the connection"), expected);
        });

        store.acknowledge_chat_update("c", "1").unwrap();
        assert!(store.has_pending_chat_updates("c").unwrap());
        store.acknowledge_chat_update("c", "3").unwrap();
        assert!(!store.has_pending_chat_updates("c").unwrap());
        store.delete_snapshot("b").unwrap();
        assert_eq!(store.pending_sync_docs("", 4).unwrap(), ["a"]);
        let other = DocsStore::open(dir.path()).unwrap();
        other.enqueue_chat_update("d", "4", b"bytes").unwrap();
        assert_eq!(store.pending_sync_docs("", 4).unwrap(), ["a", "d"], "another store's row went unseen");
    }

    #[test]
    fn a_reconcile_page_waits_out_another_connections_commit() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(DocsStore::open(dir.path()).unwrap());
        store.schedule_sync_job("*", "reconcile").unwrap();
        let (version, _) = store.reconciliation_progress().unwrap().unwrap();
        let other = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        other.execute_batch("BEGIN IMMEDIATE; UPDATE sync_job_clock SET value = value + 100 WHERE id = 1;").unwrap();
        let paging = {
            let store = store.clone();
            std::thread::spawn(move || store.reconcile_page(version, &["a".into()]))
        };
        std::thread::sleep(std::time::Duration::from_millis(150));
        other.execute_batch("COMMIT;").unwrap();
        paging.join().unwrap().expect("the page failed instead of waiting");
        assert_eq!(store.reconciliation_progress().unwrap(), Some((version, "a".into())));
        assert_eq!(store.pending_sync_docs("", 10).unwrap(), vec!["a"]);
    }

    #[test]
    fn reconciliation_resumes_and_new_requests_fence_old_completion() {
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        store.schedule_sync_job("*", "reconcile").unwrap();
        let (version, _) = store.reconciliation_progress().unwrap().unwrap();
        store
            .reconcile_page(version, &["a".into(), "b".into()])
            .unwrap();
        drop(store);
        let store = DocsStore::open(dir.path()).unwrap();
        assert_eq!(
            store.reconciliation_progress().unwrap(),
            Some((version, "b".into()))
        );
        assert_eq!(store.pending_sync_docs("", 10).unwrap(), vec!["a", "b"]);
        store.schedule_sync_job("*", "reconcile").unwrap();
        store.reconcile_page(version, &[]).unwrap();
        let (newer, cursor) = store.reconciliation_progress().unwrap().unwrap();
        assert!(newer > version);
        assert!(cursor.is_empty());
        store.reconcile_page(newer, &[]).unwrap();
        assert!(store.reconciliation_progress().unwrap().is_none());
    }
    #[test]
    fn work_survives_restart_pages_without_payloads_and_preserves_new_wakes() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = DocsStore::open(dir.path()).unwrap();
            for n in 0..300 {
                store
                    .schedule_sync_job(&format!("chat-{n:04}"), "wake")
                    .unwrap();
            }
            store
                .enqueue_chat_update("outgoing", "batch", b"durable")
                .unwrap();
            store.reject_chat_update("outgoing", "batch").unwrap();
        }
        let store = DocsStore::open(dir.path()).unwrap();
        let mut after = String::new();
        let mut total = 0;
        loop {
            let page = store.pending_sync_docs(&after, 17).unwrap();
            if page.is_empty() {
                break;
            }
            total += page.len();
            after = page.last().unwrap().clone();
        }
        assert_eq!(total, 301);
        let old = store
            .sync_job_version("chat-0000", "wake")
            .unwrap()
            .unwrap();
        store.schedule_sync_job("chat-0000", "wake").unwrap();
        store.complete_sync_job("chat-0000", "wake", old).unwrap();
        assert_eq!(
            store.sync_job_version("chat-0000", "wake").unwrap(),
            Some(301)
        );
        store.complete_sync_job("chat-0000", "wake", 301).unwrap();
        assert_eq!(store.sync_job_version("chat-0000", "wake").unwrap(), None);
        store.schedule_sync_job("chat-0000", "wake").unwrap();
        store.complete_sync_job("chat-0000", "wake", 301).unwrap();
        assert_eq!(
            store.sync_job_version("chat-0000", "wake").unwrap(),
            Some(302)
        );
    }
}
