use baza_core::utils::as_hash;
use baza_core::{lock, migrate, set_session_key, storage, totp, unlock};
use baza_tests::{setup_test_env, TEST_MUTEX};

#[test]
fn migrate_reencrypts_totp_secret_and_keeps_existing_vault_readable() {
    let _lock = TEST_MUTEX.lock().unwrap();
    setup_test_env();

    pollster::block_on(async {
        storage::initialize().expect("Failed to initialize storage");

        // Legacy vault: SHA-256 derivation, no KDF salt stored.
        set_session_key(Some(as_hash("legacy-password").to_vec())).unwrap();
        storage::save_content("box::bundle".into(), "secret".into())
            .await
            .unwrap();
        let (secret, _, _) = totp::enable().await.expect("Failed to enable TOTP");

        migrate("legacy-password".into())
            .await
            .expect("Migration failed");
        lock().unwrap();

        // The vault now requires TOTP and the re-encrypted secret must decrypt.
        assert!(unlock("legacy-password".into(), None).await.is_err());
        let code = totp::get_totp(&secret)
            .unwrap()
            .generate_current()
            .unwrap();
        unlock("legacy-password".into(), Some(code))
            .await
            .expect("Unlock with TOTP failed after migration");
        assert_eq!(
            storage::get_content("box::bundle").await.unwrap(),
            "secret"
        );
    });
}
