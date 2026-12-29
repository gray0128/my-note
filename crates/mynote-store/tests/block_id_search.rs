use mynote_core::crypto::encrypt_mnb1;
use mynote_core::ids::{BlockId, KeyId, OpId, Ulid, VkekKid};
use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};
use mynote_store::store::{LocalStore, Tier2OpInput};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

fn temp_store_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("mynote-block-id-search-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn search_blocks_locates_exact_ulid_case_insensitively_and_unwraps_daemon_fts_wrapper() {
    let dir = temp_store_dir("exact");
    let mut store = LocalStore::open(&dir).unwrap();
    store.create_buffer("notes", None, "human").unwrap();

    let target = store
        .add_block(
            "scratch",
            "Target block content without its own id",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .unwrap();
    let other_buf = store
        .add_block(
            "notes",
            "Unrelated note inside notes buffer",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .unwrap();

    // Exact uppercase ULID
    let hits = store.search_blocks(&target.block_id, None, 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, target.block_id);

    // Lowercase ULID
    let lower_hits = store
        .search_blocks(&target.block_id.to_ascii_lowercase(), None, 20)
        .unwrap();
    assert_eq!(lower_hits.len(), 1);
    assert_eq!(lower_hits[0].id, target.block_id);

    // Daemon `sanitize_fts5_query` form: `"<ULID>"*`
    let fts_wrapped = format!("\"{}\"*", target.block_id);
    let wrapped_hits = store.search_blocks(&fts_wrapped, None, 20).unwrap();
    assert_eq!(wrapped_hits.len(), 1);
    assert_eq!(wrapped_hits[0].id, target.block_id);

    // Buffer filter respects exact-ID lookup
    let matching_buf = store
        .search_blocks(&target.block_id, Some("scratch"), 20)
        .unwrap();
    assert_eq!(matching_buf.len(), 1);
    assert_eq!(matching_buf[0].id, target.block_id);

    let wrong_buf = store.search_blocks(&target.block_id, Some("notes"), 20).unwrap();
    assert!(wrong_buf.is_empty());

    let notes_hit = store
        .search_blocks(&other_buf.block_id, Some("notes"), 20)
        .unwrap();
    assert_eq!(notes_hit.len(), 1);
    assert_eq!(notes_hit[0].id, other_buf.block_id);

    // limit == 0 returns empty without error
    assert!(store.search_blocks(&target.block_id, None, 0).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn search_blocks_prioritizes_exact_id_and_deduplicates_self_references() {
    let dir = temp_store_dir("dedup");
    let mut store = LocalStore::open(&dir).unwrap();

    let target = store
        .add_block(
            "scratch",
            "Placeholder body",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .unwrap();
    // Target also contains its own ULID inside its content (so FTS5 would match it too).
    store
        .update_block(
            &target.block_id,
            &format!("Self reference {}", target.block_id),
            &target.head_op_ids,
            false,
            "human",
        )
        .unwrap();
    let mention = store
        .add_block(
            "scratch",
            &format!("See related block {}", target.block_id),
            Some("markdown"),
            None,
            "human",
            None,
        )
        .unwrap();

    let hits = store.search_blocks(&target.block_id, None, 20).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].id, target.block_id);
    assert_eq!(hits[1].id, mention.block_id);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn search_blocks_never_leaks_locked_tier2_or_trashed_blocks_by_exact_id() {
    let dir = temp_store_dir("sec");
    let mut store = LocalStore::open(&dir).unwrap();
    let rpk = store.recovery_pk().unwrap();

    // 1. Create a locked Tier 2 block via Vault APIs (zero plaintext in daemon/store).
    let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(1_700_000_000_000, [0x10; 10]));
    let hdr = create_vault_header(
        b"correct-horse-battery",
        &rpk,
        vkek_kid,
        &[0x22; 32],
        [0x11; 16],
        [0x33; 24],
        [0x44; 32],
        [0x55; 24],
        1_700_000_000_000,
    )
    .unwrap();
    let hdr_bytes = rmp_serde::to_vec_named(&hdr).unwrap();
    store.put_vault_header(1, &hdr_bytes).unwrap();
    let unlocked = unlock_vault_with_passphrase(b"correct-horse-battery", &hdr).unwrap();
    let blk_id = BlockId::from_ulid(Ulid::from_parts(1_700_000_001_000, [0xA1; 10]));
    let op_id = OpId::from_ulid(Ulid::from_parts(1_700_000_001_001, [0xA2; 10]));
    let key_id = KeyId::from_ulid(Ulid::from_parts(1_700_000_001_002, [0xA3; 10]));
    let bdek = Zeroizing::new([0x77; 32]);
    let mnb1 = encrypt_mnb1(
        blk_id.as_bytes(),
        op_id,
        key_id,
        &bdek,
        "TOP_SECRET_CANARY_42",
        [0x88; 24],
    )
    .unwrap();
    let mnw1 = unlocked.wrap_bdek(key_id, blk_id, &bdek, [0x99; 24]).unwrap();
    let locked_id = blk_id.to_string();
    let locked = store
        .add_tier2_block(
            &locked_id,
            Tier2OpInput {
                op_id: &op_id.to_string(),
                key_id: &key_id.to_string(),
                mnb1: &mnb1,
                mnw1: Some(&mnw1),
            },
            "scratch",
            "markdown",
            None,
            Some("API Key"),
            "human",
        )
        .unwrap();
    assert_eq!(locked.block_id, locked_id);

    // Neither raw ULID nor daemon-wrapped ULID may return the locked Tier 2 block.
    assert!(store.search_blocks(&locked_id, None, 20).unwrap().is_empty());
    assert!(store
        .search_blocks(&format!("\"{locked_id}\"*"), None, 20)
        .unwrap()
        .is_empty());

    // 2. Delete (trash) a Tier 1 block and verify exact-ID search excludes it.
    let trashed = store
        .add_block("scratch", "Will be trashed", Some("text"), None, "human", None)
        .unwrap();
    store
        .delete_block(&trashed.block_id, Some(&trashed.head_op_ids), "human")
        .unwrap();
    assert!(store
        .search_blocks(&trashed.block_id, None, 20)
        .unwrap()
        .is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
