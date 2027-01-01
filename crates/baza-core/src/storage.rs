#[cfg(not(target_arch = "wasm32"))]
pub mod redb;
#[cfg(target_arch = "wasm32")]
pub mod web;

use crate::BazaR;
#[cfg(not(target_arch = "wasm32"))]
use crate::Config;
use async_trait::async_trait;
use exn::ResultExt;

#[cfg(not(target_arch = "wasm32"))]
pub fn storage_dir(dir: &'static str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("{}/data/{}", Config::get().main.datadir, dir))
}

#[cfg(not(target_arch = "wasm32"))]
pub trait StorageBounds: Sync + Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Sync + Send> StorageBounds for T {}

#[cfg(target_arch = "wasm32")]
pub(crate) trait StorageBounds {}
#[cfg(target_arch = "wasm32")]
impl<T> StorageBounds for T {}

#[async_trait(?Send)]
pub trait StorageBackend: StorageBounds {
    async fn is_initialized(&self) -> BazaR<bool>;
    async fn list_keys(&self) -> BazaR<Vec<String>>;
    async fn get_optional(&self, key: &str) -> BazaR<Option<Vec<u8>>>;
    async fn set(&self, key: &str, value: Vec<u8>) -> BazaR<()>;
    async fn remove(&self, key: &str) -> BazaR<()>;

    /// Replaces the entire contents in one logical operation.
    ///
    /// Backends should override this with a native transaction. The default
    /// keeps third-party implementations working but is not atomic.
    async fn replace_all(&self, data: Vec<(String, Vec<u8>)>) -> BazaR<()> {
        let keys = self.list_keys().await?;
        for key in keys {
            self.remove(&key).await?;
        }
        for (key, value) in data {
            self.set(&key, value).await?;
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> BazaR<Vec<u8>> {
        self.get_optional(key)
            .await?
            .ok_or_else(|| crate::error::Error::NotFound(key.to_owned()).into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn with_backend<F, Fut, R>(f: F) -> BazaR<R>
where
    F: FnOnce(&'static dyn StorageBackend) -> Fut,
    Fut: std::future::Future<Output = BazaR<R>>,
{
    let backend: &'static dyn StorageBackend = self::redb::Redb::instance()?;
    f(backend).await
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static WEB_STORAGE: std::cell::Cell<Option<&'static self::web::WebStorage>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(target_arch = "wasm32")]
pub async fn with_backend<F, Fut, R>(f: F) -> BazaR<R>
where
    F: FnOnce(&'static self::web::WebStorage) -> Fut,
    Fut: std::future::Future<Output = BazaR<R>>,
{
    // WASM runs on a single thread and the type alias `Fut` cannot borrow
    // from a temporary, so the handle is created once and kept alive for the
    // program lifetime.
    let backend = match WEB_STORAGE.with(|slot| slot.get()) {
        Some(backend) => backend,
        None => {
            let backend: &'static self::web::WebStorage =
                Box::leak(Box::new(self::web::WebStorage::new().await?));
            WEB_STORAGE.with(|slot| slot.set(Some(backend)));
            backend
        }
    };
    f(backend).await
}

pub fn initialize() -> BazaR<()> {
    #[cfg(not(target_arch = "wasm32"))]
    self::redb::initialize()?;
    Ok(())
}

// --- Public Utility Functions ---

pub async fn is_initialized() -> BazaR<bool> {
    with_backend(|backend| backend.is_initialized()).await
}

pub async fn list_all_keys() -> BazaR<Vec<String>> {
    let keys = with_backend(|backend| backend.list_keys()).await?;
    Ok(keys
        .into_iter()
        .filter(|key| !crate::is_system_key(key))
        .collect())
}

pub async fn get_optional_content(name: &str) -> BazaR<Option<String>> {
    let key = crate::key()?;
    let Some(encrypted) = with_backend(|backend| backend.get_optional(name)).await? else {
        return Ok(None);
    };
    let plaintext = crate::decrypt_data(&encrypted, &key)?;
    String::from_utf8(plaintext)
        .map(Some)
        .map_err(|_| crate::error::Error::Message("Failed to decode utf8".into()).into())
}

pub async fn get_content(name: &str) -> BazaR<String> {
    get_optional_content(name)
        .await?
        .ok_or_else(|| crate::error::Error::NotFound(name.to_owned()).into())
}

pub async fn save_content(name: String, content: String) -> BazaR<()> {
    // Check if vault is unlocked before allowing save
    let key = crate::key()?;
    let encrypted = crate::encrypt_data(content.as_bytes(), &key)?;
    with_backend(|backend| backend.set(&name, encrypted)).await
}

pub async fn get_raw(name: String) -> BazaR<String> {
    let raw = with_backend(|backend| backend.get(&name)).await?;
    String::from_utf8(raw)
        .or_raise(|| crate::error::Error::Message("Failed to decode UTF-8".into()))
}

pub async fn save_raw(name: String, content: String) -> BazaR<()> {
    with_backend(|backend| backend.set(&name, content.into_bytes())).await
}

pub async fn delete_by_name(name: String) -> BazaR<()> {
    with_backend(|backend| backend.remove(&name)).await
}

pub async fn dump() -> BazaR<Vec<(String, Vec<u8>)>> {
    with_backend(|backend| async move {
        let keys = backend.list_keys().await?;
        let mut data = Vec::with_capacity(keys.len());
        for key in keys {
            let Some(value) = backend.get_optional(&key).await? else {
                continue;
            };
            data.push((key, value));
        }
        Ok(data)
    })
    .await
}

pub async fn restore(data: Vec<(String, Vec<u8>)>) -> BazaR<()> {
    // Replacing the whole table through the backend keeps the operation
    // transactional (single Redb write transaction / IndexedDB transaction).
    with_backend(|backend| backend.replace_all(data)).await
}

/// Distinguishes a wrong passphrase from storage or database failures.
pub(crate) enum SecretReadError {
    InvalidPassphrase,
    Other(exn::Exn<crate::error::Error>),
}

/// Reads and decrypts a secret with a typed authentication failure.
pub(crate) async fn read_secret(name: &str) -> Result<String, SecretReadError> {
    let key = crate::key().map_err(SecretReadError::Other)?;
    let encrypted = with_backend(|backend| backend.get(name))
        .await
        .map_err(SecretReadError::Other)?;
    let plaintext =
        crate::decrypt_data(&encrypted, &key).map_err(|_| SecretReadError::InvalidPassphrase)?;
    String::from_utf8(plaintext).map_err(|_| {
        SecretReadError::Other(crate::error::Error::Message("Failed to decode utf8".into()).into())
    })
}

pub async fn search(pattern: String) -> BazaR<()> {
    let keys = list_all_keys().await?;
    let re = regex_lite::Regex::new(&pattern)
        .map_err(|e| crate::error::Error::Message(e.to_string()))?;

    for key in keys {
        if re.is_match(&key) {
            #[cfg(not(target_arch = "wasm32"))]
            crate::m(&key, crate::MessageType::Clean);
            #[cfg(target_arch = "wasm32")]
            tracing::info!("Match: {}", key);
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn copy_to_clipboard(name: String, ttl: u64) -> BazaR<()> {
    use arboard::Clipboard;
    use colored::Colorize;

    let content = get_content(&name).await?;
    let first_line = content.lines().next().unwrap_or("").trim();

    let mut clipboard =
        Clipboard::new().map_err(|e| crate::error::Error::Message(e.to_string()))?;
    clipboard
        .set_text(first_line.to_string())
        .map_err(|e| crate::error::Error::Message(e.to_string()))?;

    println!(
        "{}",
        format!("Copied to clipboard. Will clear in {} seconds.", ttl)
            .bright_yellow()
            .bold()
    );

    std::thread::sleep(std::time::Duration::from_secs(ttl));
    let _ = clipboard.set_text(String::new());
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub async fn copy_to_clipboard(_name: String, _ttl: u64) -> BazaR<()> {
    // Clipboard access in the browser must be triggered by a user gesture.
    Err(crate::error::Error::Message("Use browser APIs directly for clipboard".into()).into())
}

pub async fn delete_database() -> BazaR<()> {
    #[cfg(target_arch = "wasm32")]
    {
        self::web::WebStorage::delete_database().await
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Err(crate::error::Error::Message("Not implemented for this platform".into()).into())
    }
}
