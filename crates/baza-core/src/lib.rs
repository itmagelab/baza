//! # Baza
//!
//! The core library for crate Baza crate
//!

use crate::prelude::*;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
#[cfg(not(target_arch = "wasm32"))]
use core::str;
use exn::ResultExt;
use rand::RngExt;
use serde::{Deserialize, Serialize};
#[cfg(target_arch = "wasm32")]
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
#[cfg(target_arch = "wasm32")]
use std::io;
#[cfg(not(target_arch = "wasm32"))]
use std::io;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use tracing::instrument;
use uuid::Uuid;
use zeroize::Zeroizing;

#[cfg(target_arch = "wasm32")]
use crate::storage::StorageBackend as _;

pub mod r#box;
pub mod bundle;
pub mod container;
pub mod dump;
pub mod error;
pub mod prelude;
#[cfg(all(not(target_arch = "wasm32"), feature = "s3"))]
pub mod s3;
pub mod storage;
pub mod totp;
pub mod utils;

pub const SYSTEM_BOX: &str = "__baza__";
pub const SALT_KEY: &str = "__baza__::auth::salt";
pub const TOTP_KEY: &str = "__baza__::auth::totp";
pub const TTL_SECONDS: u64 = 15;
pub const PASSWORD_DEFAULT_LEN: usize = 12;
pub const DEFAULT_AUTHOR: &str = "Baza";
pub const TOTP_UUID_KEY: &str = "__baza__::auth::totp::uuid";
pub static CONFIG: OnceLock<Config> = OnceLock::new();
static SESSION_KEY: OnceLock<Mutex<Option<Zeroizing<Vec<u8>>>>> = OnceLock::new();
pub type BazaR<T> = Result<T, exn::Exn<error::Error>>;

pub fn is_system_key(key: &str) -> bool {
    let prefix = format!("{}{}", SYSTEM_BOX, Config::get().main.box_delimiter);
    key.starts_with(&prefix)
}

/// System keys stored as raw metadata rather than AES-GCM ciphertext.
///
/// Every other system key (including the TOTP secret) is encrypted with the
/// master key and must be re-encrypted during passphrase migration.
pub fn is_raw_system_key(key: &str) -> bool {
    key == SALT_KEY || key == TOTP_UUID_KEY
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    pub main: MainConfig,
    pub storage: StorageConfig,
    #[cfg(feature = "s3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub s3: Option<S3Config>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MainConfig {
    pub datadir: String,
    pub box_delimiter: String,
    pub bundle_delimiter: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StorageConfig {
    pub r#type: Type,
}

#[cfg(feature = "s3")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3Config {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_style: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Type {
    #[serde(rename = "redb", alias = "Redb")]
    Redb,
}

impl Default for Config {
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let datadir = if cfg!(debug_assertions) {
            "./.baza".to_string()
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            format!("{home}/.baza")
        };
        #[cfg(target_arch = "wasm32")]
        let datadir = ".".to_string();

        Self {
            main: MainConfig {
                datadir,
                box_delimiter: "::".into(),
                bundle_delimiter: ".".into(),
            },
            storage: StorageConfig { r#type: Type::Redb },
            #[cfg(feature = "s3")]
            s3: None,
        }
    }
}

impl Config {
    pub fn get() -> &'static Config {
        CONFIG.get_or_init(Config::default)
    }

    pub fn default_path() -> BazaR<std::path::PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        if cfg!(debug_assertions) {
            return Ok(std::path::PathBuf::from("./.baza/baza.toml"));
        }

        let home = std::env::var("HOME")
            .or_raise(|| error::Error::Message("Failed to get HOME environment variable".into()))?;

        Ok(std::path::PathBuf::from(format!(
            "{home}/.config/baza/baza.toml"
        )))
    }

    pub fn build(path: &Path) -> BazaR<()> {
        let config = if path.exists() {
            let config = fs::read_to_string(path)
                .or_raise(|| error::Error::Message("Failed to read config file".into()))?;
            toml::from_str(&config)
                .or_raise(|| error::Error::Message("Failed to parse config file".into()))?
        } else {
            let config = Config::default();
            let config_str = toml::to_string(&config)
                .or_raise(|| error::Error::Message("Failed to serialize default config".into()))?;
            let parent = path.parent().ok_or_else(|| {
                exn::Exn::new(error::Error::Message(
                    "Failed to determine config parent directory".into(),
                ))
            })?;
            fs::create_dir_all(parent)
                .or_raise(|| error::Error::Message("Failed to create config directory".into()))?;
            fs::write(path, config_str)
                .or_raise(|| error::Error::Message("Failed to write config file".into()))?;
            config
        };

        let _ = CONFIG.set(config);
        Ok(())
    }
}

pub struct Password {
    pub inner: Zeroizing<String>,
}

impl Default for Password {
    fn default() -> Self {
        Password::generate(PASSWORD_DEFAULT_LEN, false, false, false)
    }
}

impl Password {
    pub fn new(s: &str) -> Self {
        Self {
            inner: Zeroizing::new(s.to_owned()),
        }
    }

    pub fn generate(length: usize, no_latters: bool, no_numbers: bool, no_symbols: bool) -> Self {
        let letters = "abcdefghijklmnopqrstuvwxyz\
                       ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let numbers = "0123456789";
        let symbols = "!@#$%^&*()_-+=<>?";

        let mut charset = String::new();
        if !no_latters {
            charset.push_str(letters);
        }
        if !no_numbers {
            charset.push_str(numbers);
        }
        if !no_symbols {
            charset.push_str(symbols);
        }

        if length == 0 || charset.is_empty() {
            return Self::new("");
        }

        let chars: Vec<char> = charset.chars().collect();
        let mut rng = rand::rng();
        let password: String = (0..length)
            .map(|_| chars[rng.random_range(0..chars.len())])
            .collect();
        Self::new(&password)
    }

    pub fn expose(&self) -> &str {
        self.inner.as_str()
    }

    pub fn as_str(&self) -> String {
        self.inner.to_string()
    }
}

pub fn lock() -> BazaR<()> {
    if SESSION_KEY.get().is_some() {
        set_session_key(None)?;
    }
    Ok(())
}

pub fn set_session_key(key: Option<Vec<u8>>) -> BazaR<()> {
    let mutex = SESSION_KEY.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().map_err(|_| {
        error::Error::SessionKeyPoisoned("unable to acquire key mutex".into())
    })?;
    // Assigning replaces the previous `Zeroizing` value, which wipes it on drop.
    *guard = key.map(Zeroizing::new);
    Ok(())
}

/// Returns the stored KDF salt, if the database has one and storage is healthy.
///
/// Kept for API compatibility. Internal callers use [`stored_salt`], which
/// propagates storage errors instead of silently treating them as "no salt".
pub async fn get_stored_salt() -> Option<Vec<u8>> {
    stored_salt().await.ok().flatten()
}

async fn stored_salt() -> BazaR<Option<Vec<u8>>> {
    storage::with_backend(|backend| backend.get_optional(crate::SALT_KEY)).await
}

/// Returns the stored KDF salt, generating and persisting a new one if absent.
async fn ensure_salt() -> BazaR<Vec<u8>> {
    if let Some(salt) = stored_salt().await? {
        return Ok(salt);
    }
    let mut salt = [0u8; 16];
    rand::rng().fill(&mut salt);
    storage::with_backend(|backend| backend.set(crate::SALT_KEY, salt.to_vec()))
        .await
        .or_raise(|| error::Error::Message("Failed to persist KDF salt".into()))?;
    Ok(salt.to_vec())
}

/// Derives the master key with Argon2id when a salt is stored,
/// falling back to the legacy SHA-256 derivation only when no salt exists.
async fn resolve_key_bytes(passphrase: &str) -> BazaR<Zeroizing<Vec<u8>>> {
    match stored_salt().await? {
        Some(salt) => Ok(Zeroizing::new(
            crate::utils::derive_key_argon2(passphrase, &salt)?.to_vec(),
        )),
        None => {
            tracing::warn!(
                "Weak security: salt not found, falling back to SHA256 key derivation. Please migrate your database."
            );
            Ok(Zeroizing::new(as_hash(passphrase).to_vec()))
        }
    }
}

pub async fn unlock(passphrase: String, totp_code: Option<String>) -> BazaR<()> {
    let initialized = storage::is_initialized().await?;
    let key_bytes = resolve_key_bytes(passphrase.trim()).await?;

    // Temporarily unlock by setting the SESSION_KEY so we can read the database
    set_session_key(Some(key_bytes.as_slice().to_vec()))?;

    if !initialized {
        return Ok(());
    }

    let result = verify_totp(totp_code).await;
    if result.is_err() {
        let _ = lock();
        return result;
    }

    tracing::debug!("Vault unlocked");
    Ok(())
}

async fn totp_uuid_or_default() -> String {
    match storage::get_raw(TOTP_UUID_KEY.to_string()).await {
        Ok(uuid) => uuid,
        Err(_) => "default".to_string(),
    }
}

async fn verify_totp(totp_code: Option<String>) -> BazaR<()> {
    let keys = storage::with_backend(|backend| backend.list_keys()).await?;
    if !keys.iter().any(|key| key == TOTP_KEY) {
        return Ok(());
    }

    let secret_base32 = match storage::read_secret(TOTP_KEY).await {
        Ok(secret) => secret,
        Err(storage::SecretReadError::InvalidPassphrase) => {
            exn::bail!(error::Error::InvalidPassphrase);
        }
        Err(storage::SecretReadError::Other(err)) => return Err(err),
    };

    let code = match totp_code {
        Some(code) => code,
        None => {
            let uuid = totp_uuid_or_default().await;
            exn::bail!(error::Error::TotpRequired(uuid));
        }
    };

    if !totp::verify_code(&secret_base32, &code)? {
        let uuid = totp_uuid_or_default().await;
        exn::bail!(error::Error::InvalidTotp(uuid));
    }

    Ok(())
}

pub(crate) fn key() -> BazaR<Zeroizing<Vec<u8>>> {
    let mutex = SESSION_KEY.get_or_init(|| Mutex::new(None));
    let guard = mutex.lock().map_err(|_| {
        error::Error::SessionKeyPoisoned("unable to acquire key mutex".into())
    })?;

    match &*guard {
        Some(key) => Ok(key.clone()),
        None => exn::bail!(error::Error::VaultLocked),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn cleanup_tmp_folder() -> BazaR<()> {
    Ok(())
}

pub async fn migrate(passphrase: String) -> BazaR<()> {
    if !storage::is_initialized().await? {
        exn::bail!(error::Error::Message("Database not initialized".into()));
    }

    // Check if we are already using Argon2
    if stored_salt().await?.is_some() {
        exn::bail!(error::Error::Message(
            "Database is already migrated to Argon2".into()
        ));
    }

    let passphrase = passphrase.trim();
    let key_bytes_old = Zeroizing::new(as_hash(passphrase).to_vec());
    set_session_key(Some(key_bytes_old.to_vec()))?;

    let result = migrate_inner(passphrase, &key_bytes_old).await;
    if result.is_err() {
        // Do not leave the vault unlocked with the old key on failure
        let _ = lock();
    }
    result
}

async fn migrate_inner(passphrase: &str, key_bytes_old: &[u8]) -> BazaR<()> {
    let dump_data = storage::dump().await?;

    let mut salt = [0u8; 16];
    rand::rng().fill(&mut salt);
    let key_bytes_new =
        Zeroizing::new(crate::utils::derive_key_argon2(passphrase, &salt)?.to_vec());

    let mut migrated_data = reencrypt_dump(dump_data, key_bytes_old, &key_bytes_new)?;

    // Add salt to the migrated data
    migrated_data.push((crate::SALT_KEY.to_string(), salt.to_vec()));

    storage::restore(migrated_data).await?;

    set_session_key(Some(key_bytes_new.to_vec()))?;

    Ok(())
}

fn reencrypt_dump(
    dump: Vec<(String, Vec<u8>)>,
    key_old: &[u8],
    key_new: &[u8],
) -> BazaR<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::with_capacity(dump.len() + 1);
    for (key, encrypted_val) in dump {
        // Only raw metadata is copied verbatim. The TOTP secret is a system
        // key, but it is encrypted with the master key and must be rotated.
        if crate::is_raw_system_key(&key) {
            out.push((key, encrypted_val));
            continue;
        }
        let plaintext = crate::decrypt_data(&encrypted_val, key_old).or_raise(|| {
            error::Error::Message(format!(
                "Failed to decrypt key: {} (invalid passphrase?)",
                key
            ))
        })?;
        out.push((key, crate::encrypt_data(&plaintext, key_new)?));
    }
    Ok(out)
}

pub async fn init(passphrase: Option<String>) -> BazaR<String> {
    crate::m("* Initializing Baza database...", crate::MessageType::Info);

    // Create common folders
    #[cfg(not(target_arch = "wasm32"))]
    {
        let datadir = &Config::get().main.datadir;
        crate::m(
            &format!("  [+] Creating directories at: {}", datadir),
            crate::MessageType::Clean,
        );
        fs::create_dir_all(format!("{datadir}/data"))
            .or_raise(|| error::Error::Message("Failed to create data directory".into()))?;
    }

    crate::m(
        "  [+] Initializing database storage...",
        crate::MessageType::Clean,
    );
    storage::initialize()?;

    // Initialize the default key
    crate::m(
        "  [+] Generating master passphrase...",
        crate::MessageType::Clean,
    );
    let passphrase = passphrase.unwrap_or_else(|| Uuid::new_v4().hyphenated().to_string());

    // Make sure a salt is stored before unlocking so that new databases
    // use Argon2 key derivation from the start
    ensure_salt().await?;

    self::unlock(passphrase.clone(), None).await?;

    Ok(passphrase)
}

pub(crate) fn encrypt_data(plaintext: &[u8], key: &[u8]) -> BazaR<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .or_raise(|| error::Error::Message("Failed to initialize cipher".into()))?;
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .or_raise(|| error::Error::Message("Failed to encrypt data".into()))?;
    Ok([nonce_bytes.as_slice(), &ciphertext].concat())
}

#[instrument(skip_all)]
pub(crate) fn decrypt_data(ciphertext: &[u8], key: &[u8]) -> BazaR<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .or_raise(|| error::Error::Message("Failed to initialize cipher".into()))?;
    if ciphertext.len() < 12 {
        exn::bail!(error::Error::Message(
            "Invalid ciphertext: too short".into()
        ));
    }
    let (nonce_bytes, actual_ciphertext) = ciphertext.split_at(12);
    let nonce = Nonce::from_slice(nonce_bytes);
    cipher
        .decrypt(nonce, actual_ciphertext)
        .map_err(|e| exn::Exn::new(e.into()))
}

pub mod qr;
