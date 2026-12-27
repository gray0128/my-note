use mynote_core::ids::SmkKid;
use mynote_core::share::{encode_share_config_material, seal_share_config_material, ShareConfigPlaintextV1};
use mynote_store::schema::CURRENT_SCHEMA_VERSION;
use mynote_store::LocalStore;
use rusqlite::Connection;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_data_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("mynote_km_mig_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn existing_v2_db_with_legacy_3_kind_key_material_migrates_for_share_config() {
    let dir = temp_data_dir("v2");
    let db_path = dir.join("mynote.db");
    let orig_keyring_gen: i64;
    let orig_keyring_blob: Vec<u8>;
    {
        let store = LocalStore::open(&dir).expect("initial store open must succeed");
        drop(store);

        let conn = Connection::open(&db_path).unwrap();
        let (gen, blob): (i64, Vec<u8>) = conn
            .query_row(
                "SELECT gen, blob FROM key_material WHERE kind = 'keyring'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        orig_keyring_gen = gen;
        orig_keyring_blob = blob;

        conn.execute_batch(
            "
            BEGIN IMMEDIATE;
            CREATE TABLE key_material_legacy (
                kind           TEXT PRIMARY KEY CHECK (kind IN ('keyring', 'vault_header', 'clip_key')),
                gen            INTEGER NOT NULL,
                blob           BLOB NOT NULL,
                updated_at_ms  INTEGER NOT NULL
            ) STRICT;
            INSERT INTO key_material_legacy (kind, gen, blob, updated_at_ms)
                SELECT kind, gen, blob, updated_at_ms FROM key_material WHERE kind != 'share_config';
            INSERT OR REPLACE INTO key_material_legacy (kind, gen, blob, updated_at_ms)
                VALUES ('clip_key', 2, X'CAFEBABE', 2000);
            DROP TABLE key_material;
            ALTER TABLE key_material_legacy RENAME TO key_material;
            COMMIT;
            ",
        )
        .unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, CURRENT_SCHEMA_VERSION);
    }

    let store = LocalStore::open(&dir).expect("re-opening legacy v2 db must succeed");
    let mat = seal_share_config_material(
        SmkKid::from_bytes([7u8; 16]),
        &[9u8; 32],
        1,
        &ShareConfigPlaintextV1::default(),
        [3u8; 24],
    )
    .unwrap();
    let blob = encode_share_config_material(&mat).unwrap();
    store
        .upsert_share_config_material(1, &blob, 3000)
        .expect("share_config insert must succeed after v2 key_material migration");
    assert_eq!(store.get_share_config_material().unwrap(), Some((1, blob)));
    drop(store);

    let conn = Connection::open(&db_path).unwrap();
    let (keyring_gen, keyring_blob): (i64, Vec<u8>) = conn
        .query_row(
            "SELECT gen, blob FROM key_material WHERE kind = 'keyring'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let clip_gen: i64 = conn
        .query_row("SELECT gen FROM key_material WHERE kind = 'clip_key'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(keyring_gen, orig_keyring_gen);
    assert_eq!(keyring_blob, orig_keyring_blob);
    assert_eq!(clip_gen, 2);

    let _ = std::fs::remove_dir_all(&dir);
}
