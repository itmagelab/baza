use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use async_trait::async_trait;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};

use crate::error::Error;
use crate::storage::StorageBackend;
use crate::{BazaR, Config};

const DIR: &str = "redb";
const TABLE: TableDefinition<&str, Vec<u8>> = TableDefinition::new("passwords");

pub struct Redb {
    path: PathBuf,
    db: Mutex<Option<Database>>,
}

fn db_error(error: impl Into<Error>) -> exn::Exn<Error> {
    exn::Exn::new(error.into())
}

impl Redb {
    fn new() -> BazaR<Self> {
        let folder = PathBuf::from(format!("{}/data/{}", Config::get().main.datadir, DIR));
        std::fs::create_dir_all(&folder).map_err(db_error)?;
        Ok(Self {
            path: folder.join("db.redb"),
            db: Mutex::new(None),
        })
    }

    pub(crate) fn instance() -> BazaR<&'static Self> {
        if let Some(instance) = INSTANCE.get() {
            return Ok(instance);
        }
        let instance = Self::new()?;
        let _ = INSTANCE.set(instance);
        INSTANCE
            .get()
            .ok_or_else(|| db_error(Error::Message("Redb instance unavailable".into())))
    }

    fn lock_db(&self) -> BazaR<MutexGuard<'_, Option<Database>>> {
        self.db
            .lock()
            .map_err(|e| db_error(Error::Message(format!("Redb mutex poisoned: {e}"))))
    }

    fn with_db<R>(&self, f: impl FnOnce(&Database) -> BazaR<R>) -> BazaR<R> {
        let mut guard = self.lock_db()?;
        if guard.is_none() {
            let db = Database::open(&self.path).map_err(db_error)?;
            *guard = Some(db);
        }
        let db = guard
            .as_ref()
            .ok_or_else(|| db_error(Error::Message("Redb database is not open".into())))?;
        f(db)
    }

    fn recreate(&self) -> BazaR<()> {
        // Drop the cached handle before removing the file, otherwise a stale
        // descriptor would keep pointing at the old database.
        *self.lock_db()? = None;

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(db_error)?;
        }

        if self.path.exists() {
            std::fs::remove_file(&self.path).map_err(db_error)?;
        }

        let db = Database::create(&self.path).map_err(db_error)?;
        let write_txn = db.begin_write().map_err(db_error)?;
        {
            let _table = write_txn.open_table(TABLE).map_err(db_error)?;
        }
        write_txn.commit().map_err(db_error)?;

        *self.lock_db()? = Some(db);
        Ok(())
    }
}

pub fn initialize() -> BazaR<()> {
    Redb::instance()?.recreate()
}

#[async_trait(?Send)]
impl StorageBackend for Redb {
    async fn is_initialized(&self) -> BazaR<bool> {
        Ok(Path::new(&self.path).exists())
    }

    async fn list_keys(&self) -> BazaR<Vec<String>> {
        self.with_db(|db| {
            let read_txn = db.begin_read().map_err(db_error)?;
            let table = read_txn.open_table(TABLE).map_err(db_error)?;

            let mut keys = Vec::new();
            for result in table.iter().map_err(db_error)? {
                let (key, _) = result.map_err(db_error)?;
                keys.push(key.value().to_string());
            }
            Ok(keys)
        })
    }

    async fn get_optional(&self, key: &str) -> BazaR<Option<Vec<u8>>> {
        self.with_db(|db| {
            let read_txn = db.begin_read().map_err(db_error)?;
            let table = read_txn.open_table(TABLE).map_err(db_error)?;
            Ok(table.get(key).map_err(db_error)?.map(|value| value.value()))
        })
    }

    async fn set(&self, key: &str, value: Vec<u8>) -> BazaR<()> {
        self.with_db(|db| {
            let write_txn = db.begin_write().map_err(db_error)?;
            {
                let mut table = write_txn.open_table(TABLE).map_err(db_error)?;
                table.insert(key, value).map_err(db_error)?;
            }
            write_txn.commit().map_err(db_error)?;
            Ok(())
        })
    }

    async fn remove(&self, key: &str) -> BazaR<()> {
        self.with_db(|db| {
            let write_txn = db.begin_write().map_err(db_error)?;
            {
                let mut table = write_txn.open_table(TABLE).map_err(db_error)?;
                table.remove(key).map_err(db_error)?;
            }
            write_txn.commit().map_err(db_error)?;
            Ok(())
        })
    }

    async fn replace_all(&self, data: Vec<(String, Vec<u8>)>) -> BazaR<()> {
        self.with_db(|db| {
            let write_txn = db.begin_write().map_err(db_error)?;
            {
                let mut table = write_txn.open_table(TABLE).map_err(db_error)?;

                let keys = {
                    let mut keys = Vec::new();
                    for result in table.iter().map_err(db_error)? {
                        let (key, _) = result.map_err(db_error)?;
                        keys.push(key.value().to_string());
                    }
                    keys
                };

                for key in keys {
                    table.remove(key.as_str()).map_err(db_error)?;
                }
                for (key, value) in data {
                    table.insert(key.as_str(), value).map_err(db_error)?;
                }
            }
            write_txn.commit().map_err(db_error)?;
            Ok(())
        })
    }
}

static INSTANCE: OnceLock<Redb> = OnceLock::new();
