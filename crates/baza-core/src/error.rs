use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Message(String),

    #[error("No such key: {0}")]
    NotFound(String),

    #[error("Invalid passphrase")]
    InvalidPassphrase,

    #[error("Vault is locked. Use '--passphrase' or 'BAZA_PASSPHRASE' env var")]
    VaultLocked,

    #[error("TOTP code required (ID: {0})")]
    TotpRequired(String),

    #[error("Invalid TOTP code (ID: {0})")]
    InvalidTotp(String),

    #[error("Failed to lock key mutex: {0}")]
    SessionKeyPoisoned(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Toml(#[from] toml::ser::Error),

    #[error(transparent)]
    TomlDe(#[from] toml::de::Error),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    WalkDir(#[from] walkdir::Error),

    #[error(transparent)]
    Regex(#[from] regex_lite::Error),

    #[error(transparent)]
    AesGcm(#[from] aes_gcm::Error),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Arboard(#[from] arboard::Error),

    #[error(transparent)]
    StripPrefix(#[from] std::path::StripPrefixError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Env(#[from] std::env::VarError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    RedbDatabase(#[from] redb::DatabaseError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    RedbTransaction(#[from] redb::TransactionError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    RedbTable(#[from] redb::TableError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    RedbStorage(#[from] redb::StorageError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    RedbCommit(#[from] redb::CommitError),

    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Persist(#[from] tempfile::PersistError),

    #[error("{0}")]
    Any(String),
}
