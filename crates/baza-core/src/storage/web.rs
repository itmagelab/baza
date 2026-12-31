use async_trait::async_trait;
use rexie::{Rexie, TransactionMode};
use wasm_bindgen::JsValue;

use super::StorageBackend;
use crate::error::Error;
use crate::BazaR;

const DB_NAME: &str = "baza";
const STORE_NAME: &str = "passwords";

/// IndexedDB-backed storage for the browser build.
///
/// A fresh handle is created per operation. This keeps the backend free of
/// `unsafe` `Send`/`Sync` implementations and works on the single-threaded
/// WASM runtime.
pub struct WebStorage {
    rexie: Rexie,
}

fn web_error(error: impl std::fmt::Display) -> exn::Exn<Error> {
    exn::Exn::new(Error::Message(error.to_string()))
}

impl WebStorage {
    pub(crate) async fn new() -> BazaR<Self> {
        let rexie = Rexie::builder(DB_NAME)
            .version(1)
            .add_object_store(rexie::ObjectStore::new(STORE_NAME))
            .build()
            .await
            .map_err(web_error)?;

        Ok(Self { rexie })
    }

    pub async fn delete_database() -> BazaR<()> {
        let instance = Self::new().await?;
        instance.replace_all(Vec::new()).await
    }
}

#[async_trait(?Send)]
impl StorageBackend for WebStorage {
    async fn is_initialized(&self) -> BazaR<bool> {
        let transaction = self
            .rexie
            .transaction(&[STORE_NAME], TransactionMode::ReadOnly)
            .map_err(web_error)?;

        let store = transaction.store(STORE_NAME).map_err(web_error)?;

        let keys = store
            .get_all_keys(None, Some(1))
            .await
            .map_err(web_error)?;

        Ok(!keys.is_empty())
    }

    async fn list_keys(&self) -> BazaR<Vec<String>> {
        let transaction = self
            .rexie
            .transaction(&[STORE_NAME], TransactionMode::ReadOnly)
            .map_err(web_error)?;

        let store = transaction.store(STORE_NAME).map_err(web_error)?;

        let keys = store
            .get_all_keys(None, None)
            .await
            .map_err(web_error)?;

        Ok(keys
            .into_iter()
            .filter_map(|key| key.as_string())
            .collect())
    }

    async fn get_optional(&self, key: &str) -> BazaR<Option<Vec<u8>>> {
        let transaction = self
            .rexie
            .transaction(&[STORE_NAME], TransactionMode::ReadOnly)
            .map_err(web_error)?;

        let store = transaction.store(STORE_NAME).map_err(web_error)?;

        let js_key = JsValue::from_str(key);
        let js_value = store.get(js_key).await.map_err(web_error)?;

        let Some(js_value) = js_value else {
            return Ok(None);
        };
        if js_value.is_null() || js_value.is_undefined() {
            return Ok(None);
        }

        let data: Vec<u8> = serde_wasm_bindgen::from_value(js_value).map_err(web_error)?;
        Ok(Some(data))
    }

    async fn set(&self, key: &str, value: Vec<u8>) -> BazaR<()> {
        let transaction = self
            .rexie
            .transaction(&[STORE_NAME], TransactionMode::ReadWrite)
            .map_err(web_error)?;

        let store = transaction.store(STORE_NAME).map_err(web_error)?;

        let js_value = serde_wasm_bindgen::to_value(&value).map_err(web_error)?;
        let js_key = JsValue::from_str(key);

        store
            .put(&js_value, Some(&js_key))
            .await
            .map_err(web_error)?;

        transaction.done().await.map_err(web_error)?;
        Ok(())
    }

    async fn remove(&self, key: &str) -> BazaR<()> {
        let transaction = self
            .rexie
            .transaction(&[STORE_NAME], TransactionMode::ReadWrite)
            .map_err(web_error)?;

        let store = transaction.store(STORE_NAME).map_err(web_error)?;

        let js_key = JsValue::from_str(key);
        store.delete(js_key).await.map_err(web_error)?;

        transaction.done().await.map_err(web_error)?;
        Ok(())
    }

    async fn replace_all(&self, data: Vec<(String, Vec<u8>)>) -> BazaR<()> {
        let keys = self.list_keys().await?;
        let transaction = self
            .rexie
            .transaction(&[STORE_NAME], TransactionMode::ReadWrite)
            .map_err(web_error)?;

        let store = transaction.store(STORE_NAME).map_err(web_error)?;

        for key in keys {
            store
                .delete(JsValue::from_str(&key))
                .await
                .map_err(web_error)?;
        }
        for (key, value) in data {
            let js_value = serde_wasm_bindgen::to_value(&value).map_err(web_error)?;
            store
                .put(&js_value, Some(&JsValue::from_str(&key)))
                .await
                .map_err(web_error)?;
        }

        transaction.done().await.map_err(web_error)?;
        Ok(())
    }
}
