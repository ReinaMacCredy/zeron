use std::sync::{Mutex, PoisonError};

use zeron_doc::{DocError, REGISTRY_DOC_ID, RegistryDoc};

use crate::store::{DocsStore, StoreError};

const DELTA_MIN_BUDGET: usize = 1024 * 1024;
const DELTA_ROWS: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum RegistrySaveError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Doc(#[from] DocError),
}

pub fn load_registry(
    store: &DocsStore,
    device_id: &str,
) -> Result<Option<RegistryDoc>, RegistrySaveError> {
    let Some((base, chain, tail)) = store.load_row_deltas(REGISTRY_DOC_ID)? else {
        return Ok(None);
    };
    let (doc, clean) = RegistryDoc::from_saved(&base, &chain, &tail, device_id)?;
    if !clean {
        tracing::warn!("registry deltas stop early; the next save is whole");
    }
    Ok(Some(doc))
}

struct Base {
    token: u64,
    base_bytes: usize,
    delta_bytes: usize,
    delta_rows: usize,
    generation: u64,
}

pub struct RegistrySaved {
    pub bytes: usize,
    pub whole: bool,
}

/// Saves a [`RegistryDoc`] as one whole row and, after it, only the rows each save changed.
#[derive(Default)]
pub struct RegistrySaver {
    base: Mutex<Option<Base>>,
}

impl RegistrySaver {
    pub fn deltas_outstanding(&self) -> bool {
        self.lock_base()
            .as_ref()
            .is_some_and(|base| base.delta_rows > 0)
    }

    /// Returns with everything `doc` held at the call on disk. The doc is locked while its bytes
    /// are taken, not while they are written; `base` stays locked through both, since a load
    /// applies the deltas in the order they were written.
    pub fn save(
        &self,
        store: &DocsStore,
        doc: &Mutex<RegistryDoc>,
        compact: bool,
    ) -> Result<RegistrySaved, RegistrySaveError> {
        let mut base = self.lock_base();
        let mut save = {
            let mut doc = lock(doc);
            if let Some(base) = base.as_ref()
                && base.generation == doc.generation()
                && (!compact || base.delta_rows == 0)
            {
                return Ok(RegistrySaved {
                    bytes: 0,
                    whole: false,
                });
            }
            let room = base.as_ref().is_some_and(|base| {
                base.delta_bytes < base.base_bytes.max(DELTA_MIN_BUDGET)
                    && base.delta_rows < DELTA_ROWS
            });
            doc.take_save(compact || !room)?
        };
        if !save.whole
            && let Some(base) = base.as_mut()
        {
            match store.append_row_delta(REGISTRY_DOC_ID, base.token, &save.bytes) {
                Ok(true) => {
                    base.delta_bytes += save.bytes.len();
                    base.delta_rows += 1;
                    base.generation = save.generation;
                    return Ok(RegistrySaved {
                        bytes: save.bytes.len(),
                        whole: false,
                    });
                }
                Ok(false) => {
                    let mut doc = lock(doc);
                    doc.put_back(save);
                    save = doc.take_save(true)?;
                }
                Err(err) => {
                    lock(doc).put_back(save);
                    return Err(err.into());
                }
            }
        }
        match store.save_snapshot_base(REGISTRY_DOC_ID, &save.bytes) {
            Ok(token) => {
                *base = Some(Base {
                    token,
                    base_bytes: save.bytes.len(),
                    delta_bytes: 0,
                    delta_rows: 0,
                    generation: save.generation,
                });
                Ok(RegistrySaved {
                    bytes: save.bytes.len(),
                    whole: true,
                })
            }
            Err(err) => {
                lock(doc).put_back(save);
                Err(err.into())
            }
        }
    }

    fn lock_base(&self) -> std::sync::MutexGuard<'_, Option<Base>> {
        self.base.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn lock(doc: &Mutex<RegistryDoc>) -> std::sync::MutexGuard<'_, RegistryDoc> {
    doc.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> zeron_proto::Device {
        serde_json::from_value(serde_json::json!({ "id": id, "name": name, "platform": "macos" }))
            .unwrap()
    }

    fn name(doc: &RegistryDoc, id: &str) -> Option<String> {
        doc.read_devices()
            .unwrap()
            .into_iter()
            .find(|d| d.id == id)
            .map(|d| d.name)
    }

    #[test]
    fn a_whole_snapshot_from_an_older_build_loads_and_later_saves_hold_only_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        let mut rows = RegistryDoc::new("phone");
        rows.set_local_only(true);
        for n in 0..200 {
            rows.upsert_device(&device(&format!("d{n}"), "Mac"))
                .unwrap();
        }
        let mut old = RegistryDoc::from_bytes(&rows.to_bytes().unwrap(), "phone").unwrap();
        old.rename_device("d3", "Unsent").unwrap();
        store
            .save_snapshot(REGISTRY_DOC_ID, &old.to_bytes().unwrap())
            .unwrap();

        let doc = Mutex::new(load_registry(&store, "phone").unwrap().unwrap());
        assert_eq!(doc.lock().unwrap().pending_len(), 1);
        assert_eq!(name(&doc.lock().unwrap(), "d3").as_deref(), Some("Unsent"));
        let saver = RegistrySaver::default();
        assert!(saver.save(&store, &doc, false).unwrap().whole);
        assert_eq!(
            saver.save(&store, &doc, false).unwrap().bytes,
            0,
            "nothing changed"
        );
        doc.lock().unwrap().rename_device("d7", "Renamed").unwrap();
        doc.lock()
            .unwrap()
            .upsert_device(&device("new", "Laptop"))
            .unwrap();
        let saved = saver.save(&store, &doc, false).unwrap();
        assert!(!saved.whole && saved.bytes < 2_000, "{} bytes", saved.bytes);
        let loaded = load_registry(&store, "phone").unwrap().unwrap();
        assert_eq!(name(&loaded, "new").as_deref(), Some("Laptop"));
        assert_eq!(name(&loaded, "d7").as_deref(), Some("Renamed"));
        assert_eq!(name(&loaded, "d199").as_deref(), Some("Mac"));
        assert_eq!(loaded.pending_len(), 3);
    }

    #[test]
    fn the_list_is_free_while_a_save_is_written_and_a_failed_save_is_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        let mut rows = RegistryDoc::new("mac");
        rows.set_local_only(true);
        for n in 0..20 {
            rows.upsert_device(&device(&format!("d{n}"), "Mac"))
                .unwrap();
        }
        let doc = Mutex::new(rows);
        let saver = RegistrySaver::default();
        saver.save(&store, &doc, false).unwrap();
        let rename = |id: &str| doc.lock().unwrap().rename_device(id, "Renamed").unwrap();
        let on_disk = |id: &str| name(&load_registry(&store, "mac").unwrap().unwrap(), id).unwrap();
        let other = rusqlite::Connection::open(store.path()).unwrap();

        for (compact, during, after) in [(false, "d0", "d1"), (true, "d2", "d3")] {
            rename(during);
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            std::thread::scope(|scope| {
                let saving = scope.spawn(|| saver.save(&store, &doc, compact).unwrap());
                while saver.base.try_lock().is_ok() {
                    std::thread::yield_now();
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
                rename(after);
                assert!(!saving.is_finished(), "the disk was not held");
                other.execute_batch("COMMIT").unwrap();
                assert_eq!(saving.join().unwrap().whole, compact);
            });
            assert_eq!(
                (on_disk(during).as_str(), on_disk(after).as_str()),
                ("Renamed", "Mac")
            );
            saver.save(&store, &doc, false).unwrap();
            assert_eq!(on_disk(after), "Renamed");
        }

        other
            .execute_batch(
                "CREATE TRIGGER full BEFORE INSERT ON row_deltas
                 BEGIN SELECT RAISE(FAIL, 'disk full'); END;",
            )
            .unwrap();
        rename("d4");
        assert!(saver.save(&store, &doc, false).is_err());
        rename("d5");
        other.execute_batch("DROP TRIGGER full").unwrap();
        assert!(!saver.save(&store, &doc, false).unwrap().whole);
        assert_eq!(
            (on_disk("d4").as_str(), on_disk("d5").as_str()),
            ("Renamed", "Renamed")
        );
    }
}
