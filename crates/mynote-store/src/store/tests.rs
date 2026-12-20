use super::*;
use mynote_core::crypto::{
    encode_mna1, encode_mnks, ArchiveOpsHeaderV1, ArchivedOpRow, KeySnapshotBodyV1, KeySnapshotHeaderV1,
};
use mynote_core::ids::JournalEpoch;

fn temp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("mynote_store_test_{}_{}", tag, now_ms()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

#[test]
fn crud_idempotency_optimistic_lock_trash_mirror_fts_and_backup_work_end_to_end() {
    let dir = temp_dir("crud");
    let mut store = LocalStore::open(&dir).unwrap();
    let words = store
        .initial_recovery_words
        .clone()
        .expect("24 words on first init");
    assert_eq!(words.split_whitespace().count(), 24);

    // 1. Add block with idempotency key + replay check
    let r1 = store
        .add_block(
            "scratch",
            "{\"hello\":\"world\"}",
            None,
            None,
            "agent:test",
            Some("idem-1"),
        )
        .unwrap();
    assert_eq!(r1.idempotent_replay, None);
    let r1_replay = store
        .add_block(
            "scratch",
            "{\"hello\":\"world\"}",
            None,
            None,
            "agent:test",
            Some("idem-1"),
        )
        .unwrap();
    assert_eq!(r1_replay.block_id, r1.block_id);
    assert_eq!(r1_replay.op_id, r1.op_id);
    assert_eq!(r1_replay.idempotent_replay, Some(true));

    // 2. Verify FTS search and default read-only Markdown mirror
    let hits = store.search_blocks("hello", None, 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].lang, "json");
    let mirror_md = std::fs::read_to_string(dir.join("mirror/scratch.md")).unwrap();
    assert!(mirror_md.contains("\"hello\":\"world\""));

    // 3. Optimistic lock mismatch -> HEAD_MISMATCH with zero side effects
    let bad = store.update_block(
        &r1.block_id,
        "overwritten",
        &["01J00000000000000000000000".into()],
        false,
        "human",
    );
    assert_eq!(bad.unwrap_err().code(), ErrorCode::HeadMismatch);

    // 4. Valid update + delete to trash -> removed from FTS5 & mirror -> restore brings it back!
    let r2 = store
        .update_block(
            &r1.block_id,
            "updated secret canary",
            &r1.head_op_ids,
            false,
            "human",
        )
        .unwrap();
    let del = store
        .delete_block(&r1.block_id, Some(&r2.head_op_ids), "human")
        .unwrap();
    assert!(del.in_trash);
    assert_eq!(del.shred_state, "pending_sync");
    assert!(store.search_blocks("canary", None, 20).unwrap().is_empty());
    let mirror_after_del = std::fs::read_to_string(dir.join("mirror/scratch.md")).unwrap();
    assert!(!mirror_after_del.contains("canary"));
    assert_eq!(
        store.get_block(&r1.block_id).unwrap_err().code(),
        ErrorCode::InTrash
    );
    assert_eq!(store.list_trash().unwrap().len(), 1);

    let restored = store.restore_trash(&r1.block_id, "human").unwrap();
    assert_eq!(restored.block_id, r1.block_id);
    assert_eq!(
        store.get_block(&r1.block_id).unwrap().content.as_deref(),
        Some("updated secret canary")
    );
    assert_eq!(store.search_blocks("canary", None, 20).unwrap().len(), 1);

    // 5. Rotate SMK + verify recovery drill passes with original 24 words!
    let (new_gen, _) = store.rotate_smk().unwrap();
    assert_eq!(new_gen, 2);
    let drill = store.recovery_drill(&words).unwrap();
    assert!(drill.ok);
    assert_eq!(drill.keyring_generations, 2);

    // 6. VACUUM INTO backup produces valid openable SQLite snapshot
    let bak = store.create_auto_backup("2026-11-24").unwrap();
    let bak_conn = Connection::open(&bak).unwrap();
    let cnt: i64 = bak_conn
        .query_row("SELECT COUNT(*) FROM blocks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cnt, 1);

    // 7. Key liveness self-check passes
    let (ok, missing) = store.key_self_check().unwrap();
    assert!(ok && missing.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn locked_block_has_zero_plaintext_in_fts_and_mirror_and_multi_leaf_merge_works() {
    let dir = temp_dir("locked_and_conflict");
    let mut store = LocalStore::open(&dir).unwrap();
    let r1 = store
        .add_block("scratch", "v1 base", Some("text"), None, "human", None)
        .unwrap();
    let blk_id = BlockId::parse(&r1.block_id).unwrap();
    let p1 = OpId::parse(&r1.op_id).unwrap();

    // Inject concurrent remote Tier 1 leaf -> creates 2 leaves!
    let key_id = store.find_active_block_key(blk_id).unwrap();
    let (_, bdek_vec) = store.unwrap_bdek(key_id).unwrap();
    let mut bdek = [0u8; 32];
    bdek.copy_from_slice(&bdek_vec);
    let remote_dev = DeviceId::parse("dev_remote0001").unwrap();
    let op_remote = OpId::from_ulid(store.ulid_gen.next(now_ms() + 10, rand_bytes::<10>().unwrap()));
    let mnb1_r = encrypt_mnb1(
        blk_id.as_bytes(),
        op_remote,
        key_id,
        &bdek,
        "v2 from omarchy",
        rand_bytes::<24>().unwrap(),
    )
    .unwrap();
    let r2 = store
        .update_block(&r1.block_id, "v2 from mac", &r1.head_op_ids, false, "human")
        .unwrap();
    store
        .apply_remote_block_op_for_sync(RemoteBlockOpParams {
            remote_device: remote_dev.clone(),
            block_id: blk_id,
            op_id: op_remote,
            parents: vec![p1],
            op_type: OpType::Update,
            hlc: Hlc::new(now_ms() + 5000, 0, remote_dev.clone()),
            tier: 1,
            key_id,
            new_key_record: None,
            mnb1: mnb1_r,
            public_hint: None,
        })
        .unwrap();
    // Simulate an already-bootstrapped desktop receiving a concurrent peer edit.
    store.set_local_meta("bootstrap_completed", "1").unwrap();

    let detail = store.get_block(&r1.block_id).unwrap();
    assert!(detail.has_conflict);
    assert_eq!(detail.versions.len(), 2);
    // Append rejects multi-leaf block with CONFLICT_PRESENT
    assert_eq!(
        store
            .append_block(&r1.block_id, "more", None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::ConflictPresent
    );

    // Merge both leaves with expected_heads = all leaves -> converges to 1 leaf!
    let merged = store
        .update_block(&r1.block_id, "merged v2", &detail.head_op_ids, false, "human")
        .unwrap();
    assert_eq!(merged.head_op_ids.len(), 1);
    assert!(!store.get_block(&r1.block_id).unwrap().has_conflict);
    let _ = r2;

    // Inject a Tier 2 locked leaf -> FTS5 and mirror must contain ZERO plaintext!
    let locked_blk = store
        .add_block(
            "scratch",
            "SENSITIVE_CANARY_999",
            Some("text"),
            None,
            "human",
            None,
        )
        .unwrap();
    let l_bid = BlockId::parse(&locked_blk.block_id).unwrap();
    let l_p1 = OpId::parse(&locked_blk.op_id).unwrap();
    let l_op = OpId::from_ulid(store.ulid_gen.next(now_ms() + 100, rand_bytes::<10>().unwrap()));
    let l_key = KeyId::from_ulid(store.ulid_gen.next(now_ms() + 100, rand_bytes::<10>().unwrap()));
    let l_krec = KeyRecordV1 {
        v: 1,
        key_id: l_key,
        block_id: l_bid.0,
        tier: 2,
        created_hlc: Hlc::new(now_ms() + 100, 0, remote_dev.clone()).canonical_string(),
        created_by: remote_dev.clone(),
        bdek: vec![0xAA; 93],
    };
    let smk = store.current_smk().unwrap().clone();
    let l_mnr1 = encrypt_mnr1(
        store.current_smk_kid,
        &smk,
        1,
        &l_krec,
        rand_bytes::<24>().unwrap(),
    )
    .unwrap();
    store
        .apply_remote_block_op_for_sync(RemoteBlockOpParams {
            remote_device: remote_dev.clone(),
            block_id: l_bid,
            op_id: l_op,
            parents: vec![l_p1],
            op_type: OpType::Lock,
            hlc: Hlc::new(now_ms() + 9000, 0, remote_dev),
            tier: 2,
            key_id: l_key,
            new_key_record: Some((1, l_mnr1)),
            mnb1: vec![0xBB; 64],
            public_hint: Some("prod token".into()),
        })
        .unwrap();

    let locked_detail = store.get_block(&locked_blk.block_id).unwrap();
    assert!(locked_detail.is_locked);
    assert!(locked_detail.content.is_none());
    assert!(store
        .search_blocks("SENSITIVE_CANARY_999", None, 20)
        .unwrap()
        .is_empty());
    let mirror_md = std::fs::read_to_string(dir.join("mirror/scratch.md")).unwrap();
    assert!(!mirror_md.contains("SENSITIVE_CANARY_999"));
    assert!(mirror_md.contains(&format!("<!-- LOCKED BLOCK: {}", locked_blk.block_id)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_restore_from_archive_directory_rebuilds_database_and_refuses_non_empty_dir() {
    let src_dir = temp_dir("restore_src");
    let arch_dir = temp_dir("restore_arch");
    let dst_dir = temp_dir("restore_dst");

    let mut src = LocalStore::open(&src_dir).unwrap();
    let words = src.initial_recovery_words.clone().unwrap();
    let b1 = src
        .add_block(
            "scratch",
            "archived content #1",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .unwrap();
    src.rotate_smk().unwrap();
    let b2 = src
        .add_block(
            "scratch",
            "archived content #2 after rotation",
            Some("json"),
            None,
            "human",
            None,
        )
        .unwrap();

    // Export MNA1 + latest.mnks to arch_dir simulating R2 download
    std::fs::create_dir_all(arch_dir.join("ops")).unwrap();
    std::fs::create_dir_all(arch_dir.join("keys")).unwrap();
    let mut rows = Vec::new();
    {
        let mut stmt = src
            .conn
            .prepare(
                "SELECT op_id, key_id, device_id, created_at_ms, envelope FROM sync_ops ORDER BY rowid ASC",
            )
            .unwrap();
        for (idx, r) in stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                ))
            })
            .unwrap()
            .enumerate()
        {
            let (op_s, kid_s, dev_s, ts, env) = r.unwrap();
            rows.push(ArchivedOpRow {
                seq: (idx + 1) as i64,
                op_id: OpId::parse(&op_s).unwrap(),
                key_id: kid_s.as_deref().map(KeyId::parse).transpose().unwrap(),
                device_id: DeviceId::parse(dev_s).unwrap(),
                created_at: ts,
                envelope: env,
            });
        }
    }
    let epoch = JournalEpoch::from_random_bytes([7u8; 16]);
    let mna1 = encode_mna1(
        &ArchiveOpsHeaderV1 {
            journal_epoch: epoch,
            from_seq: 1,
            to_seq: rows.len() as i64,
            row_count: rows.len() as u32,
            created_at_ms: now_ms() as i64,
        },
        &rows,
    )
    .unwrap();
    std::fs::write(arch_dir.join("ops/000000000001-000000000004.mna1"), mna1).unwrap();

    let kr = src.current_keyring().unwrap();
    let kt = src.load_key_table().unwrap();
    let records: Vec<KeyRecordRow> = kt.records.values().cloned().collect();
    let mnks = encode_mnks(
        &KeySnapshotHeaderV1 {
            created_at_ms: now_ms() as i64,
            keyring_gen: kr.keyring_gen,
            record_count: records.len() as u32,
        },
        &KeySnapshotBodyV1 {
            keyring: kr,
            vault_header: None,
            records,
            marks: vec![],
        },
    )
    .unwrap();
    std::fs::write(arch_dir.join("keys/latest.mnks"), mnks).unwrap();

    // Pure offline restore into empty dst_dir
    let summary = LocalStore::restore_from_archive_dir(&arch_dir, &words, &dst_dir, false).unwrap();
    assert_eq!(summary.restored_blocks, 2);
    assert_eq!(summary.archive_segments, 1);

    let restored = LocalStore::open(&dst_dir).unwrap();
    assert_eq!(
        restored.get_block(&b1.block_id).unwrap().content.as_deref(),
        Some("archived content #1")
    );
    assert_eq!(
        restored.get_block(&b2.block_id).unwrap().content.as_deref(),
        Some("archived content #2 after rotation")
    );

    // Non-empty target dir MUST be refused!
    let err = LocalStore::restore_from_archive_dir(&arch_dir, &words, &dst_dir, false).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);

    let _ = std::fs::remove_dir_all(&src_dir);
    let _ = std::fs::remove_dir_all(&arch_dir);
    let _ = std::fs::remove_dir_all(&dst_dir);
}

#[test]
fn regression_rotate_smk_is_atomic_and_rolls_back_on_missing_old_smk() {
    let dir = temp_dir("atomic_rotate_rollback");
    let mut store = LocalStore::open(&dir).unwrap();
    let b1 = store
        .add_block("scratch", "important note", Some("text"), None, "human", None)
        .unwrap();
    let orig_smk_kid = store.current_smk_kid;
    let orig_kr_gen = store.current_keyring().unwrap().keyring_gen;

    // Insert a second active block_key wrapped under an unknown SMK to force rotate_smk failure mid-scan
    let bogus_smk_kid = SmkKid::from_ulid(store.ulid_gen.next(now_ms() + 10, [0x44; 10]));
    let bogus_smk = [0x77u8; 32];
    let bogus_key_id = KeyId::from_ulid(store.ulid_gen.next(now_ms() + 11, [0x55; 10]));
    let bogus_krec = KeyRecordV1 {
        v: 1,
        key_id: bogus_key_id,
        block_id: Ulid::ZERO,
        tier: 1,
        created_hlc: store.hlc_clock.tick(now_ms()).canonical_string(),
        created_by: store.device_id.clone(),
        bdek: vec![0x22; 32],
    };
    let bogus_mnr1 = encrypt_mnr1(bogus_smk_kid, &bogus_smk, 1, &bogus_krec, [0x33; 24]).unwrap();
    store
            .conn
            .execute(
                "INSERT INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                 VALUES (?1, ?2, 1, 1, ?3, '', 1, 1)",
                params![bogus_key_id.to_string(), Ulid::ZERO.to_string(), bogus_mnr1],
            )
            .unwrap();

    let err = store
        .rotate_smk()
        .expect_err("rotate must fail on missing old SMK");
    assert_eq!(err.code(), ErrorCode::KeyMissing);
    // Existing keys, keyring_gen, and smk_keyring.local.json MUST remain completely untouched!
    assert_eq!(store.current_smk_kid, orig_smk_kid);
    assert_eq!(store.current_keyring().unwrap().keyring_gen, orig_kr_gen);
    let blk_key = store
        .find_active_block_key(BlockId::parse(&b1.block_id).unwrap())
        .unwrap();
    let wrap_gen: i64 = store
        .conn
        .query_row(
            "SELECT wrap_gen FROM block_keys WHERE key_id = ?1",
            [blk_key.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(wrap_gen, 1, "existing key wrap_gen must not be partially mutated");
    assert_eq!(
        store.get_block(&b1.block_id).unwrap().content.as_deref(),
        Some("important note")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regression_key_self_check_is_strictly_read_only() {
    let dir = temp_dir("readonly_key_self_check");
    let mut store = LocalStore::open(&dir).unwrap();
    store
        .add_block("scratch", "hello readonly", Some("text"), None, "human", None)
        .unwrap();

    // Enforce SQLite query_only=ON: ANY write inside key_self_check() would fail with SQLITE_READONLY!
    store.conn.execute_batch("PRAGMA query_only = ON;").unwrap();
    let (ok, missing) = store
        .key_self_check()
        .expect("key_self_check must perform zero DB writes");
    assert!(ok);
    assert!(missing.is_empty());
    store.conn.execute_batch("PRAGMA query_only = OFF;").unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regression_bootstrap_gate_unreadable_guard_non_empty_dirs_and_tier1_bdek_checks() {
    let dir = temp_dir("bootstrap_and_guards");
    let mut store = LocalStore::open(&dir).unwrap();
    let local_blk = store
        .add_block("scratch", "local offline note", Some("text"), None, "human", None)
        .unwrap();

    // 1. open_for_claim and open_for_recovery_bootstrap MUST refuse already-initialized directory
    let fake_smk = SmkGenerationBytes {
        smk_kid: store.current_smk_kid,
        key: [1u8; 32],
    };
    assert_eq!(
        LocalStore::open_for_claim(
            &dir,
            DeviceId::from_random_bytes([2u8; 10]),
            &[fake_smk],
            "https://relay.test",
            "tok",
            "read-write"
        )
        .err()
        .unwrap()
        .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        LocalStore::open_for_recovery_bootstrap(
            &dir,
            DeviceId::from_random_bytes([3u8; 10]),
            "https://relay.test",
            "tok",
            "read-write",
            1,
            b"kr"
        )
        .err()
        .unwrap()
        .code(),
        ErrorCode::InvalidArgument
    );

    // 2. Bootstrap Gate: while bootstrap_completed == 0, local-only block is editable,
    //    but a remote-synced entity (server_seq IS NOT NULL) is strictly blocked!
    store
        .update_block(
            &local_blk.block_id,
            "local edit ok",
            &local_blk.head_op_ids,
            false,
            "human",
        )
        .expect("pure local entity remains editable before bootstrap");

    store
        .conn
        .execute(
            "UPDATE sync_ops SET server_seq = 1 WHERE entity_id = ?1",
            [&local_blk.block_id],
        )
        .unwrap();
    let detail_after = store.get_block(&local_blk.block_id).unwrap();
    assert_eq!(
        store
            .update_block(
                &local_blk.block_id,
                "blocked",
                &detail_after.head_op_ids,
                false,
                "human"
            )
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .delete_block(&local_blk.block_id, None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_block(&local_blk.block_id, None, None, None, Some("json"), "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );

    // Once bootstrap_completed = 1, mutations succeed again
    store.set_local_meta("bootstrap_completed", "1").unwrap();
    let u2 = store
        .update_block(
            &local_blk.block_id,
            "now bootstrapped",
            &detail_after.head_op_ids,
            false,
            "human",
        )
        .unwrap();

    // 3. Unreadable KEY_UNAVAILABLE block refuses append_block, update_block, and resolve_block_keep (zero "" overwrite!)
    let blk_id = BlockId::parse(&local_blk.block_id).unwrap();
    let key_id = store.find_active_block_key(blk_id).unwrap();
    // Temporarily replace key_record with a record wrapped under an unknown SMK so rematerialize produces KEY_UNAVAILABLE
    let missing_smk = SmkKid::from_ulid(store.ulid_gen.next(now_ms() + 20, [0x99; 10]));
    let missing_mnr1 = encrypt_mnr1(
        missing_smk,
        &[0x88; 32],
        2,
        &KeyRecordV1 {
            v: 1,
            key_id,
            block_id: blk_id.0,
            tier: 1,
            created_hlc: store.hlc_clock.tick(now_ms()).canonical_string(),
            created_by: store.device_id.clone(),
            bdek: vec![0x11; 32],
        },
        [0x44; 24],
    )
    .unwrap();
    store
        .conn
        .execute(
            "UPDATE block_keys SET wrap_gen = 2, key_record = ?1 WHERE key_id = ?2",
            params![missing_mnr1, key_id.to_string()],
        )
        .unwrap();
    store.rematerialize_block(blk_id).unwrap();
    let unreadable = store.get_block(&local_blk.block_id).unwrap();
    assert!(!unreadable.is_locked);
    assert!(unreadable.content.is_none());

    assert_eq!(
        store
            .append_block(&local_blk.block_id, "extra", None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::KeyMissing
    );
    assert_eq!(
        store
            .update_block(&local_blk.block_id, "overwrite", &u2.head_op_ids, false, "human")
            .unwrap_err()
            .code(),
        ErrorCode::KeyMissing
    );
    assert_eq!(
        store
            .resolve_block_keep(&local_blk.block_id, &u2.head_op_ids, &u2.op_id, "human")
            .unwrap_err()
            .code(),
        ErrorCode::KeyMissing
    );

    // 4. unwrap_tier1_bdek rejects Tier 2 key with BlockLocked and malformed BDEK with IntegrityError (no panic!)
    let smk = store.current_smk().unwrap().clone();
    let bad_t2_key = KeyId::from_ulid(store.ulid_gen.next(now_ms() + 30, [0xA1; 10]));
    let bad_t2_mnr1 = encrypt_mnr1(
        store.current_smk_kid,
        &smk,
        1,
        &KeyRecordV1 {
            v: 1,
            key_id: bad_t2_key,
            block_id: blk_id.0,
            tier: 2,
            created_hlc: store.hlc_clock.tick(now_ms()).canonical_string(),
            created_by: store.device_id.clone(),
            bdek: vec![0xAA; 93],
        },
        [0x55; 24],
    )
    .unwrap();
    store
            .conn
            .execute(
                "INSERT INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                 VALUES (?1, ?2, 2, 1, ?3, '', 1, 1)",
                params![bad_t2_key.to_string(), blk_id.to_string(), bad_t2_mnr1],
            )
            .unwrap();
    assert_eq!(
        store.unwrap_tier1_bdek(bad_t2_key).unwrap_err().code(),
        ErrorCode::BlockLocked
    );

    let bad_len_key = KeyId::from_ulid(store.ulid_gen.next(now_ms() + 31, [0xA2; 10]));
    let bad_len_mnr1 = encrypt_mnr1(
        store.current_smk_kid,
        &smk,
        1,
        &KeyRecordV1 {
            v: 1,
            key_id: bad_len_key,
            block_id: blk_id.0,
            tier: 1,
            created_hlc: store.hlc_clock.tick(now_ms()).canonical_string(),
            created_by: store.device_id.clone(),
            bdek: vec![0xBB; 16], // Invalid length (not 32B)
        },
        [0x56; 24],
    )
    .unwrap();
    store
            .conn
            .execute(
                "INSERT INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                 VALUES (?1, ?2, 1, 1, ?3, '', 1, 1)",
                params![bad_len_key.to_string(), blk_id.to_string(), bad_len_mnr1],
            )
            .unwrap();
    assert_eq!(
        store.unwrap_tier1_bdek(bad_len_key).unwrap_err().code(),
        ErrorCode::IntegrityError
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regression_out_of_order_block_op_materializes_when_buffer_arrives_later() {
    let dir_src = temp_dir("ooo_src");
    let dir_dst = temp_dir("ooo_dst");
    let mut src = LocalStore::open(&dir_src).unwrap();
    let buf = src.create_buffer("work", None, "human").unwrap();
    let blk = src
        .add_block("work", "arrived before buffer", Some("text"), None, "human", None)
        .unwrap();

    let snap = src.export_engine_snapshot().unwrap();
    let buf_op = snap
        .ops
        .values()
        .find(|o| o.entity_type == EntityType::Buffer && o.entity_id == buf.id)
        .unwrap()
        .clone();
    let blk_op = snap
        .ops
        .values()
        .find(|o| o.entity_type == EntityType::Block && o.entity_id == blk.block_id)
        .unwrap()
        .clone();
    let buf_krec = snap.keys.records.get(&buf_op.key_id.unwrap()).unwrap().clone();
    let blk_krec = snap.keys.records.get(&blk_op.key_id.unwrap()).unwrap().clone();

    // Destination joins with same SMKs
    let mut dst = LocalStore::open_for_claim(
        &dir_dst,
        DeviceId::from_random_bytes([0xC1; 10]),
        &src.current_smks_for_pairing(),
        "https://relay.test",
        "tok",
        "read-write",
    )
    .unwrap();

    // First install keys
    dst.apply_store_mutations(&[
        StoreMutation::UpsertBlockKey(buf_krec),
        StoreMutation::UpsertBlockKey(blk_krec),
    ])
    .unwrap();
    // Page 1: block op arrives BEFORE its parent buffer op!
    dst.apply_store_mutations(&[StoreMutation::AppendOp(blk_op)])
        .unwrap();
    assert!(dst.get_block(&blk.block_id).is_err());

    // Page 2: parent buffer op arrives -> out-of-order block MUST auto-materialize!
    dst.apply_store_mutations(&[StoreMutation::AppendOp(buf_op)])
        .unwrap();
    assert_eq!(
        dst.get_block(&blk.block_id).unwrap().content.as_deref(),
        Some("arrived before buffer")
    );

    let _ = std::fs::remove_dir_all(&dir_src);
    let _ = std::fs::remove_dir_all(&dir_dst);
}

#[test]
fn sec_01_and_inv_shred_bound_zero_plaintext_in_db_wal_fts_mirror_and_backup() {
    let dir = temp_dir("sec01_shred");
    let mut store = LocalStore::open(&dir).unwrap();
    let canary = "CANARY_SECRET_TOKEN_987654321_XYZ_FORENSIC";
    let blk = store
        .add_block("scratch", canary, Some("text"), None, "human", None)
        .unwrap();
    assert_eq!(store.search_blocks("CANARY_SECRET", None, 10).unwrap().len(), 1);
    let mirror_before = std::fs::read_to_string(dir.join("mirror/scratch.md")).unwrap();
    assert!(mirror_before.contains(canary));

    // 1. Delete block -> enters trash & queues local pending shred mark; mirror & FTS immediately scrubbed
    let del = store.delete_block(&blk.block_id, None, "human").unwrap();
    assert!(del.in_trash);
    assert_eq!(del.shred_state, "pending_sync");
    assert!(store.search_blocks("CANARY_SECRET", None, 10).unwrap().is_empty());

    let snap = store.export_engine_snapshot().unwrap();
    assert_eq!(snap.pending_shred_marks.len(), 1);
    let key_id = snap.pending_shred_marks[0].key_id;

    // 2. Simulate server executing shred after grace period expires
    let mut executed_mark = snap.pending_shred_marks[0].clone();
    executed_mark.state = ShredMarkState::Executed;
    executed_mark.executed_at_ms = Some(now_ms() as i64);
    let summary = store
        .apply_store_mutations(&[
            StoreMutation::UpsertShredMark(executed_mark),
            StoreMutation::ExecuteShred { key_id },
        ])
        .unwrap();
    assert_eq!(summary.executed_shreds, vec![key_id.to_string()]);
    assert_eq!(
        store.get_block(&blk.block_id).unwrap_err().code(),
        ErrorCode::KeyShredded
    );
    assert!(store.list_trash().unwrap().is_empty());

    // 3. Create fresh backup AFTER shred & drop store so WAL/SHM flush cleanly
    let post_shred_backup = store.create_auto_backup("post-shred").unwrap();
    drop(store);

    // 4. Forensic raw-byte scan across mynote.db, .db-wal, .db-shm, mirror, and post-shred backup!
    let needle = canary.as_bytes();
    let mut scan_paths = vec![
        dir.join("mynote.db"),
        dir.join("mynote.db-wal"),
        dir.join("mynote.db-shm"),
        dir.join("mirror/scratch.md"),
        post_shred_backup,
    ];
    for path in scan_paths.drain(..) {
        if path.exists() {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle),
                "SEC-01 / INV-SHRED-BOUND VIOLATION: canary found in {}",
                path.display()
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vault_tier2_roundtrip_rekey_blocked_op_and_recovery_drill_includes_vkek() {
    use mynote_core::ids::VkekKid;
    use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};

    let dir = temp_dir("vault_t2_store");
    let mut store = LocalStore::open(&dir).unwrap();
    let words = store
        .initial_recovery_words
        .clone()
        .expect("24 words on first init");
    let rpk = store.recovery_pk().unwrap();

    // 1. Create VaultHeaderV1 + persist in key_material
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
    let fetched_hdr = store.get_vault_header().unwrap().unwrap();
    assert_eq!(fetched_hdr.gen, 1);

    // 2. Recovery drill MUST verify BOTH SMK keyring AND Vault VKEK!
    let drill = store.recovery_drill(&words).unwrap();
    assert!(drill.ok);
    assert!(drill.includes_vkek);

    // 3. Encrypt Tier 2 block in-memory (simulating WasmVaultSession) -> Daemon/Store NEVER sees plaintext or VKEK
    let unlocked = unlock_vault_with_passphrase(b"correct-horse-battery", &hdr).unwrap();
    let secret_body = "VAULT_SECRET_NEVER_ON_DISK_4242";
    let blk_id = BlockId::from_ulid(Ulid::from_parts(1_700_000_001_000, [0xA1; 10]));
    let op_id = OpId::from_ulid(Ulid::from_parts(1_700_000_001_001, [0xA2; 10]));
    let key_id = KeyId::from_ulid(Ulid::from_parts(1_700_000_001_002, [0xA3; 10]));
    let bdek = Zeroizing::new([0x77; 32]);
    let mnb1 = encrypt_mnb1(blk_id.as_bytes(), op_id, key_id, &bdek, secret_body, [0x88; 24]).unwrap();
    let mnw1 = unlocked.wrap_bdek(key_id, blk_id, &bdek, [0x99; 24]).unwrap();

    let receipt = store
        .add_tier2_block(
            &blk_id.to_string(),
            Tier2OpInput {
                op_id: &op_id.to_string(),
                key_id: &key_id.to_string(),
                mnb1: &mnb1,
                mnw1: Some(&mnw1),
            },
            "scratch",
            "text",
            None,
            Some("prod api key"),
            "human",
        )
        .unwrap();
    assert_eq!(receipt.op_id, op_id.to_string()); // F-01: Daemon reused exact caller op_id!

    // Daemon view returns ciphertext only, zero plaintext!
    let daemon_blk = store.get_block_for_daemon(&blk_id.to_string()).unwrap();
    assert!(daemon_blk.is_locked);
    assert!(daemon_blk.content.is_none());
    assert_eq!(daemon_blk.public_hint.as_deref(), Some("prod api key"));
    assert!(daemon_blk.versions[0].mnb1_b64.is_some());
    assert!(daemon_blk.versions[0].mnw1_b64.is_some());

    // 4. Simulate remote shred execution while local Tier 2 op is still unpushed -> NEEDS_VAULT_REKEY!
    let exec_mark = mynote_core::model::ShredMarkRow {
        mark_id: mynote_core::ids::MarkId::from_ulid(Ulid::from_parts(1_700_000_002_000, [0xB1; 10])),
        key_id,
        seen_seq: 1,
        requested_by: DeviceId::from_random_bytes([0xCC; 10]),
        requested_at_ms: 1_700_000_002_000,
        grace_ms: mynote_core::vault::T_GRACE_DEFAULT_MS,
        not_before_ms: Some(1_700_000_002_000),
        state: ShredMarkState::Executed,
        confirmed_at_ms: None,
        cancelled_by: None,
        executed_at_ms: Some(1_700_000_002_000),
    };
    let sum = store
        .apply_store_mutations(&[
            StoreMutation::UpsertShredMark(exec_mark),
            StoreMutation::ExecuteShred { key_id },
        ])
        .unwrap();
    assert_eq!(sum.needs_vault_rekey, vec![op_id.to_string()]);
    let blocked = store.list_blocked_tier2_ops().unwrap();
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].op_id, op_id.to_string());
    assert!(blocked[0].mnw1_b64.is_some()); // Saved mnw1 before shred so UI can rescue it!

    // 5. Rekey blocked Tier 2 op on fresh key -> unblocks and becomes active again!
    let new_op = OpId::from_ulid(Ulid::from_parts(1_700_000_003_000, [0xD1; 10]));
    let new_key = KeyId::from_ulid(Ulid::from_parts(1_700_000_003_001, [0xD2; 10]));
    let new_bdek = Zeroizing::new([0x66; 32]);
    let new_mnb1 = encrypt_mnb1(
        blk_id.as_bytes(),
        new_op,
        new_key,
        &new_bdek,
        secret_body,
        [0x55; 24],
    )
    .unwrap();
    let new_mnw1 = unlocked
        .wrap_bdek(new_key, blk_id, &new_bdek, [0x44; 24])
        .unwrap();
    store
        .rekey_blocked_tier2_op(
            &op_id.to_string(),
            Tier2OpInput {
                op_id: &new_op.to_string(),
                key_id: &new_key.to_string(),
                mnb1: &new_mnb1,
                mnw1: Some(&new_mnw1),
            },
            "human",
        )
        .unwrap();
    assert!(store.list_blocked_tier2_ops().unwrap().is_empty());

    // 6. Verify ZERO plaintext on disk in SQLite or mirror!
    drop(store);
    let needle = secret_body.as_bytes();
    for rel in ["mynote.db", "mynote.db-wal", "mirror/scratch.md"] {
        let p = dir.join(rel);
        if p.exists() {
            let bytes = std::fs::read(&p).unwrap();
            assert!(!bytes.windows(needle.len()).any(|w| w == needle));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pr38_store_regressions_c2_c3_c5_c7_c8_h6_h8_h9() {
    use mynote_core::crypto::{
        encode_mna1, encode_mnks, ArchiveOpsHeaderV1, ArchivedOpRow, KeySnapshotBodyV1, KeySnapshotHeaderV1,
    };
    use mynote_core::ids::{MarkId, VkekKid};
    use mynote_core::model::{KeyRecordRow, ShredMarkRow};
    use mynote_core::sync::{ShredResultDto, StoreMutation};
    use mynote_core::vault::{create_vault_header, T_GRACE_DEFAULT_MS};

    let dir = temp_dir("pr38_store_regs");
    let mut store = LocalStore::open(&dir).unwrap();
    let words = store.initial_recovery_words.clone().unwrap();
    let rpk = store.recovery_pk().unwrap();

    // --- C2: New device receiving unseen shredded key (key_record: None) + UpsertShredMark must NOT fail FK! ---
    let unseen_kid = KeyId::from_ulid(Ulid::from_parts(1_710_000_000_001, [0xE1; 10]));
    let unseen_mid = MarkId::from_ulid(Ulid::from_parts(1_710_000_000_002, [0xE2; 10]));
    store
        .apply_store_mutations(&[
            StoreMutation::UpsertBlockKey(KeyRecordRow {
                key_id: unseen_kid,
                wrap_gen: 1,
                key_record: None,
                created_at_ms: 1_710_000_000_000,
            }),
            StoreMutation::UpsertShredMark(ShredMarkRow {
                mark_id: unseen_mid,
                key_id: unseen_kid,
                seen_seq: 1,
                requested_by: DeviceId::from_random_bytes([0xEE; 10]),
                requested_at_ms: 1_710_000_000_000,
                grace_ms: T_GRACE_DEFAULT_MS,
                not_before_ms: Some(1_710_000_000_000),
                state: ShredMarkState::Executed,
                confirmed_at_ms: None,
                cancelled_by: None,
                executed_at_ms: Some(1_710_000_000_000),
            }),
        ])
        .expect("C2: unseen shredded key + shred_mark must succeed without FK error");

    // --- C8: collect_trash_action_keys("expedite") MUST ignore ACTIVE blocks and pending_confirm trashed blocks ---
    let active_blk = store
        .add_block("scratch", "still active!", Some("text"), None, "human", None)
        .unwrap();
    let exp = store
        .collect_trash_action_keys("expedite", Some(std::slice::from_ref(&active_blk.block_id)))
        .unwrap();
    assert!(
        exp.block_ids.is_empty() && exp.key_ids.is_empty(),
        "C8: active block must never be expedited"
    );

    // Delete a block and mark its key pending_confirm (server_acked=1) -> expedite MUST exclude it, confirm_pending includes it
    let trash_blk = store
        .add_block("scratch", "pending trash", Some("text"), None, "human", None)
        .unwrap();
    let trash_kid = store
        .collect_entity_unshredded_key_ids(EntityType::Block, &trash_blk.block_id)
        .unwrap()[0];
    let _ = store
        .delete_block(&trash_blk.block_id, Some(&trash_blk.head_op_ids), "human")
        .unwrap();
    store
        .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
            mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_010_000, [0xA1; 10])),
            key_id: trash_kid,
            seen_seq: 1,
            requested_by: store.device_id().clone(),
            requested_at_ms: 1_710_000_010_000,
            grace_ms: T_GRACE_DEFAULT_MS,
            not_before_ms: None,
            state: ShredMarkState::PendingConfirm,
            confirmed_at_ms: None,
            cancelled_by: None,
            executed_at_ms: None,
        })])
        .unwrap();
    let exp2 = store
        .collect_trash_action_keys("expedite", Some(std::slice::from_ref(&trash_blk.block_id)))
        .unwrap();
    assert!(
        exp2.key_ids.is_empty(),
        "C8: pending_confirm block must not be expedited"
    );
    let conf = store
        .collect_trash_action_keys("confirm_pending", Some(std::slice::from_ref(&trash_blk.block_id)))
        .unwrap();
    assert_eq!(conf.key_ids, vec![trash_kid]);

    // --- C3 Path C: MarkShredMarksAcked(Executed) MUST physically nullify block_keys.key_record on disk! ---
    store
        .apply_store_mutations(&[StoreMutation::MarkShredMarksAcked {
            results: vec![ShredResultDto {
                key_id: trash_kid,
                state: ShredMarkState::Executed,
                not_before_ms: None,
            }],
            cancelled_keys: vec![],
        }])
        .unwrap();
    let raw_krec: Option<Vec<u8>> = store
        .conn
        .query_row(
            "SELECT key_record FROM block_keys WHERE key_id = ?1",
            [trash_kid.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        raw_krec.is_none(),
        "C3 Path C: MarkShredMarksAcked(Executed) must physically wipe key_record"
    );

    // --- C5: purge_block_history MUST reject unreadable blocks (KeyMissing) instead of overwriting with "" ---
    let unread_blk = store
        .add_block("scratch", "about to lose key", Some("text"), None, "human", None)
        .unwrap();
    let unread_kid = store
        .collect_entity_unshredded_key_ids(EntityType::Block, &unread_blk.block_id)
        .unwrap()[0];
    // Remove key row locally to simulate missing/unarrived key on an ACTIVE block (shredded=false)
    store
        .conn
        .execute(
            "DELETE FROM block_keys WHERE key_id = ?1",
            [unread_kid.to_string()],
        )
        .unwrap();
    store
        .rematerialize_block(BlockId::parse(&unread_blk.block_id).unwrap())
        .unwrap();
    // H9: key_self_check MUST now report ok == false with unread_kid!
    let (self_ok, self_missing) = store.key_self_check().unwrap();
    assert!(
        !self_ok && self_missing.contains(&unread_kid),
        "H9: key_self_check must fail on unreadable active block (ok={self_ok}, missing={self_missing:?})"
    );
    let purge_err = store
        .purge_block_history(
            &unread_blk.block_id,
            Some(&unread_blk.head_op_ids),
            None,
            T_GRACE_DEFAULT_MS,
            "human",
        )
        .unwrap_err();
    assert_eq!(
        purge_err.code(),
        ErrorCode::KeyMissing,
        "C5: purge_block_history must refuse unreadable block"
    );

    // --- H9: create_auto_backup updates last_local_backup_ms ---
    let backup_path = store.create_auto_backup("h9-test").unwrap();
    assert!(backup_path.exists());
    assert!(store.sync_status().unwrap().last_local_backup_ms.is_some());

    // --- H8: Multi-op offline retiring chain (Create -> Update) collapses into single rekeyed Create preserving metadata ---
    let chain_blk = store
        .add_block("scratch", "chain v1", Some("json"), None, "human", None)
        .unwrap();
    let chain_upd = store
        .update_block(
            &chain_blk.block_id,
            "chain v2 final",
            &chain_blk.head_op_ids,
            false,
            "human",
        )
        .unwrap();
    let old_chain_kid = store
        .collect_entity_unshredded_key_ids(EntityType::Block, &chain_blk.block_id)
        .unwrap()[0];
    let (_, rekeyed_cnt) = store
        .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
            mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_020_000, [0xC1; 10])),
            key_id: old_chain_kid,
            seen_seq: 1,
            requested_by: DeviceId::from_random_bytes([0xDD; 10]),
            requested_at_ms: 1_710_000_020_000,
            grace_ms: T_GRACE_DEFAULT_MS,
            not_before_ms: Some(1_710_000_020_000 + T_GRACE_DEFAULT_MS),
            state: ShredMarkState::Scheduled,
            confirmed_at_ms: None,
            cancelled_by: None,
            executed_at_ms: None,
        })])
        .map(|s| (s.needs_vault_rekey, s.rekeyed_tier1_ops))
        .unwrap();
    assert_eq!(
        rekeyed_cnt, 1,
        "H8: multi-op offline chain must collapse into 1 rekeyed Create"
    );
    let after_chain = store.get_block(&chain_blk.block_id).unwrap();
    assert_eq!(after_chain.content.as_deref(), Some("chain v2 final"));
    assert_eq!(after_chain.lang, "json");
    assert_ne!(after_chain.head_op_ids, chain_upd.head_op_ids);

    // --- H6: restore_from_archive_dir restores VaultHeaderV1 and shred_marks ---
    let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(1_710_000_030_000, [0xF1; 10]));
    let vh = create_vault_header(
        b"archive-vault-pass",
        &rpk,
        vkek_kid,
        &[0x33; 32],
        [0x12; 16],
        [0x13; 24],
        [0x14; 32],
        [0x15; 24],
        1_710_000_030_000,
    )
    .unwrap();
    let vh_bytes = rmp_serde::to_vec_named(&vh).unwrap();
    store.put_vault_header(vh.updated_at_ms, &vh_bytes).unwrap();

    let archive_dir = temp_dir("pr38_archive_h6");
    std::fs::create_dir_all(archive_dir.join("ops/ep1")).unwrap();
    std::fs::create_dir_all(archive_dir.join("keys")).unwrap();
    let snap = store.export_engine_snapshot().unwrap();
    let rows: Vec<ArchivedOpRow> = snap
        .ops
        .values()
        .enumerate()
        .map(|(i, o)| ArchivedOpRow {
            seq: (i + 1) as i64,
            op_id: o.op_id,
            key_id: o.key_id,
            device_id: o.device_id.clone(),
            created_at: o.created_at_ms,
            envelope: o.envelope.clone(),
        })
        .collect();
    let mna1 = encode_mna1(
        &ArchiveOpsHeaderV1 {
            journal_epoch: JournalEpoch::from_random_bytes([0xAB; 16]),
            from_seq: 1,
            to_seq: rows.len() as i64,
            row_count: rows.len() as u32,
            created_at_ms: 1_710_000_030_000,
        },
        &rows,
    )
    .unwrap();
    std::fs::write(archive_dir.join("ops/ep1/000000000001-000000000010.mna1"), mna1).unwrap();
    let kr = store.current_keyring().unwrap();
    let recs: Vec<KeyRecordRow> = snap.keys.records.values().cloned().collect();
    let marks: Vec<ShredMarkRow> = snap.keys.marks.values().cloned().collect();
    let mnks = encode_mnks(
        &KeySnapshotHeaderV1 {
            created_at_ms: 1_710_000_030_000,
            keyring_gen: kr.keyring_gen,
            record_count: recs.len() as u32,
        },
        &KeySnapshotBodyV1 {
            keyring: kr,
            vault_header: Some(vh),
            records: recs,
            marks,
        },
    )
    .unwrap();
    std::fs::write(archive_dir.join("keys/latest.mnks"), mnks).unwrap();

    let restore_dir = temp_dir("pr38_restore_h6");
    let _summary = LocalStore::restore_from_archive_dir(&archive_dir, &words, &restore_dir, false).unwrap();
    let restored = LocalStore::open(&restore_dir).unwrap();
    assert!(
        restored.get_vault_header().unwrap().is_some(),
        "H6: restored store must contain VaultHeaderV1 from latest.mnks"
    );
    let restored_marks = restored.load_shred_marks(true).unwrap();
    assert!(
        restored_marks.iter().any(|m| m.mark_id == unseen_mid),
        "H6: restored store must contain shred_marks from latest.mnks"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&archive_dir);
    let _ = std::fs::remove_dir_all(&restore_dir);
}

#[test]
fn rebase_delete_over_retiring_update_mints_new_op_id_and_converges_with_pre_pitr_peer() {
    use mynote_core::ids::MarkId;
    use mynote_core::model::ShredMarkRow;
    use mynote_core::vault::T_GRACE_DEFAULT_MS;

    let dir = temp_dir("reconcile_pitr_delete_rebase");
    let mut store = LocalStore::open(&dir).unwrap();
    let blk = store
        .add_block("scratch", "init", Some("markdown"), None, "human", None)
        .unwrap();
    let create_oid = OpId::parse(&blk.head_op_ids[0]).unwrap();
    let epoch = JournalEpoch::from_random_bytes([0x11; 16]);
    let init_hlc = store.export_engine_snapshot().unwrap().hlc;
    store
        .apply_store_mutations(&[
            StoreMutation::SetSyncMeta {
                bootstrap_completed: true,
                journal_epoch: Some(epoch),
                last_seq: 1,
                reconciling_epoch: None,
                hlc: init_hlc,
            },
            StoreMutation::MarkOpsSynced {
                epoch,
                acked: vec![mynote_core::sync::AckedOp {
                    op_id: create_oid,
                    seq: 1,
                }],
            },
        ])
        .unwrap();

    let upd = store
        .update_block(&blk.block_id, "pre-pitr-update", &blk.head_op_ids, false, "human")
        .unwrap();
    let upd_oid = OpId::parse(&upd.head_op_ids[0]).unwrap();
    let del = store
        .delete_block(&blk.block_id, Some(&upd.head_op_ids), "human")
        .unwrap();
    let del_oid = OpId::parse(&del.op_id).unwrap();

    // Peer node already pulled `upd` and `del` prior to DO PITR rollback.
    let mut peer_snap = store.export_engine_snapshot().unwrap();

    let kid = store
        .collect_entity_unshredded_key_ids(EntityType::Block, &blk.block_id)
        .unwrap()[0];
    let summary = store
        .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
            mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_050_000, [0xD2; 10])),
            key_id: kid,
            seen_seq: 1,
            requested_by: DeviceId::from_random_bytes([0xEE; 10]),
            requested_at_ms: 1_710_000_050_000,
            grace_ms: T_GRACE_DEFAULT_MS,
            not_before_ms: Some(1_710_000_050_000 + T_GRACE_DEFAULT_MS),
            state: ShredMarkState::Scheduled,
            confirmed_at_ms: None,
            cancelled_by: None,
            executed_at_ms: None,
        })])
        .unwrap();
    assert_eq!(summary.rekeyed_tier1_ops, 1);

    let mut local_snap = store.export_engine_snapshot().unwrap();
    assert!(
        !local_snap.ops.contains_key(&del_oid),
        "rebased delete must mint a fresh op_id rather than mutating del_oid in place"
    );

    // Simulate post-PITR Set-Union convergence where peer also re-pushes `upd` and `del`.
    let local_ops: Vec<_> = local_snap.ops.values().cloned().collect();
    let peer_ops: Vec<_> = peer_snap.ops.values().cloned().collect();
    for op in local_ops {
        peer_snap.apply_mutations(&[StoreMutation::AppendOp(op)]);
    }
    for op in peer_ops {
        local_snap.apply_mutations(&[StoreMutation::AppendOp(op)]);
    }
    peer_snap.keys.merge_from(&local_snap.keys);
    local_snap.keys.merge_from(&peer_snap.keys);

    let bid = BlockId::parse(&blk.block_id).unwrap();
    let local_mat = local_snap.materialize_block_view(bid).unwrap();
    let peer_mat = peer_snap.materialize_block_view(bid).unwrap();
    assert_eq!(local_mat, peer_mat);
    assert_eq!(local_mat.state, BlockState::Trashed);
    assert_eq!(local_mat.leaves.len(), 1);
    assert_ne!(local_mat.leaves[0].op_id, upd_oid);
    assert_ne!(local_mat.leaves[0].op_id, del_oid);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reconcile_outbox_tainted_delete_between_retiring_updates_preserves_frontier_and_converges() {
    use mynote_core::ids::MarkId;
    use mynote_core::model::ShredMarkRow;
    use mynote_core::vault::T_GRACE_DEFAULT_MS;

    let dir = temp_dir("reconcile_tainted_delete_intermediate");
    let peer_dir = temp_dir("reconcile_tainted_delete_peer");
    let mut store = LocalStore::open(&dir).unwrap();
    let blk = store
        .add_block("scratch", "v0", Some("markdown"), None, "human", None)
        .unwrap();

    // Build two concurrent synced branches (`f_a_oid` and `f_conflict_oid`) off `blk.head_op_ids`
    // so omitting either frontier parent during outbox rebase resurrects a stale conflict leaf!
    let mut peer = LocalStore::open(&peer_dir).unwrap();
    let base_snap = store.export_engine_snapshot().unwrap();
    let epoch = JournalEpoch::from_random_bytes([0x22; 16]);
    peer.smks = base_snap.smks.clone();
    peer.current_smk_kid = store.current_smk_kid;
    for kr in base_snap.keys.records.values() {
        peer.apply_store_mutations(&[StoreMutation::UpsertBlockKey(kr.clone())])
            .unwrap();
    }
    for op in base_snap.ops.values() {
        peer.apply_store_mutations(&[StoreMutation::AppendOp(op.clone())])
            .unwrap();
    }
    peer.apply_store_mutations(&[StoreMutation::SetSyncMeta {
        bootstrap_completed: true,
        journal_epoch: Some(epoch),
        last_seq: 2,
        reconciling_epoch: None,
        hlc: base_snap.hlc.clone(),
    }])
    .unwrap();
    peer.rematerialize_all().unwrap();
    let f_a = store
        .update_block(&blk.block_id, "branch-a", &blk.head_op_ids, false, "human")
        .unwrap();
    let f_a_oid = OpId::parse(&f_a.head_op_ids[0]).unwrap();
    let peer_conflict = peer
        .update_block(&blk.block_id, "conflict-branch", &blk.head_op_ids, false, "human")
        .unwrap();
    let f_conflict_oid = OpId::parse(&peer_conflict.head_op_ids[0]).unwrap();
    let peer_snap_init = peer.export_engine_snapshot().unwrap();
    for kr in peer_snap_init.keys.records.values() {
        store
            .apply_store_mutations(&[StoreMutation::UpsertBlockKey(kr.clone())])
            .unwrap();
    }
    store
        .apply_store_mutations(&[StoreMutation::AppendOp(
            peer_snap_init.ops.get(&f_conflict_oid).unwrap().clone(),
        )])
        .unwrap();
    store.rematerialize_all().unwrap();

    let pre_snap = store.export_engine_snapshot().unwrap();
    let acked_base: Vec<mynote_core::sync::AckedOp> = pre_snap
        .ops
        .keys()
        .enumerate()
        .map(|(i, &op_id)| mynote_core::sync::AckedOp {
            op_id,
            seq: (i + 1) as i64,
        })
        .collect();
    store
        .apply_store_mutations(&[
            StoreMutation::SetSyncMeta {
                bootstrap_completed: true,
                journal_epoch: Some(epoch),
                last_seq: acked_base.len() as i64,
                reconciling_epoch: None,
                hlc: pre_snap.hlc,
            },
            StoreMutation::MarkOpsSynced {
                epoch,
                acked: acked_base,
            },
        ])
        .unwrap();

    let u1_heads = vec![f_a_oid.to_string(), f_conflict_oid.to_string()];
    let u1 = store
        .update_block(&blk.block_id, "merged-v1", &u1_heads, false, "human")
        .unwrap();
    let u1_oid = OpId::parse(&u1.head_op_ids[0]).unwrap();
    let k1 = store
        .export_engine_snapshot()
        .unwrap()
        .ops
        .get(&u1_oid)
        .unwrap()
        .key_id
        .unwrap();

    // Snapshot a pre-PITR peer / archive that observed [f_a_oid, f_conflict_oid, u1] BEFORE `d`.
    let mut peer_with_u1 = store.export_engine_snapshot().unwrap();

    let del = store
        .delete_block(&blk.block_id, Some(&u1.head_op_ids), "human")
        .unwrap();
    let del_oid = OpId::parse(&del.op_id).unwrap();
    let restored = store.restore_trash(&blk.block_id, "human").unwrap();
    let leaf_oid = OpId::parse(&restored.head_op_ids[0]).unwrap();

    let summary = store
        .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
            mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_060_000, [0xD3; 10])),
            key_id: k1,
            seen_seq: 2,
            requested_by: DeviceId::from_random_bytes([0xEE; 10]),
            requested_at_ms: 1_710_000_060_000,
            grace_ms: T_GRACE_DEFAULT_MS,
            not_before_ms: Some(1_710_000_060_000 + T_GRACE_DEFAULT_MS),
            state: ShredMarkState::Scheduled,
            confirmed_at_ms: None,
            cancelled_by: None,
            executed_at_ms: None,
        })])
        .unwrap();
    assert_eq!(summary.rekeyed_tier1_ops, 1);

    let mut local_snap = store.export_engine_snapshot().unwrap();
    assert!(!local_snap.ops.contains_key(&u1_oid));
    assert!(!local_snap.ops.contains_key(&del_oid));
    assert!(!local_snap.ops.contains_key(&leaf_oid));

    let push = local_snap.build_pending_push().expect("rekeyed leaf must push");
    assert_eq!(push.ops.len(), 1);
    let new_leaf_oid = push.ops[0].op_id;
    let new_leaf_rec = local_snap.ops.get(&new_leaf_oid).unwrap();
    let expected_parents: BTreeSet<OpId> =
        BTreeSet::from([f_a_oid, f_conflict_oid, u1_oid, del_oid, leaf_oid]);
    let actual_parents: BTreeSet<OpId> = new_leaf_rec.parent_op_ids.iter().copied().collect();
    assert_eq!(actual_parents, expected_parents);

    let bid = BlockId::parse(&blk.block_id).unwrap();
    let local_mat = local_snap.materialize_block_view(bid).unwrap();
    assert_eq!(
        local_mat.leaves.len(),
        1,
        "synced conflict branch F_conflict must NOT resurrect locally"
    );
    assert_eq!(local_mat.leaves[0].op_id, new_leaf_oid);

    // Merge with pre-PITR peer holding u1 (without d): u1 must NOT resurrect!
    for op in local_snap.ops.values().cloned().collect::<Vec<_>>() {
        peer_with_u1.apply_mutations(&[StoreMutation::AppendOp(op)]);
    }
    for op in peer_with_u1.ops.values().cloned().collect::<Vec<_>>() {
        local_snap.apply_mutations(&[StoreMutation::AppendOp(op)]);
    }
    peer_with_u1.keys.merge_from(&local_snap.keys);
    local_snap.keys.merge_from(&peer_with_u1.keys);

    let peer_mat = peer_with_u1.materialize_block_view(bid).unwrap();
    let local_mat_after = local_snap.materialize_block_view(bid).unwrap();
    assert_eq!(local_mat_after, peer_mat);
    assert_eq!(peer_mat.leaves.len(), 1);
    assert_eq!(peer_mat.leaves[0].op_id, new_leaf_oid);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&peer_dir);
}

#[test]
fn reconcile_outbox_non_rekey_chain_over_retiring_ancestor_unblocks_push_and_shred_marks() {
    use mynote_core::ids::{MarkId, VkekKid};
    use mynote_core::model::ShredMarkRow;
    use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase, T_GRACE_DEFAULT_MS};

    let dir = temp_dir("reconcile_non_rekey_chain_over_retiring");
    let mut store = LocalStore::open(&dir).unwrap();
    let blk = store
        .add_block("scratch", "init", Some("markdown"), None, "human", None)
        .unwrap();
    let create_oid = OpId::parse(&blk.head_op_ids[0]).unwrap();
    let epoch = JournalEpoch::from_random_bytes([0x33; 16]);
    let init_snap = store.export_engine_snapshot().unwrap();
    let init_acked: Vec<mynote_core::sync::AckedOp> = init_snap
        .ops
        .keys()
        .enumerate()
        .map(|(i, &op_id)| mynote_core::sync::AckedOp {
            op_id,
            seq: (i + 1) as i64,
        })
        .collect();
    store
        .apply_store_mutations(&[
            StoreMutation::SetSyncMeta {
                bootstrap_completed: true,
                journal_epoch: Some(epoch),
                last_seq: init_acked.len() as i64,
                reconciling_epoch: None,
                hlc: init_snap.hlc,
            },
            StoreMutation::MarkOpsSynced {
                epoch,
                acked: init_acked,
            },
        ])
        .unwrap();

    // Build F_synced -> u1(K1) -> Lock(t2) -> Unlock u2(K2_fresh) -> L(Delete)
    let u1 = store
        .update_block(&blk.block_id, "u1-on-k1", &blk.head_op_ids, false, "human")
        .unwrap();
    let u1_oid = OpId::parse(&u1.head_op_ids[0]).unwrap();
    let k1 = store
        .export_engine_snapshot()
        .unwrap()
        .ops
        .get(&u1_oid)
        .unwrap()
        .key_id
        .unwrap();

    let rpk = store.recovery_pk().unwrap();
    let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(1_710_000_000_000, [0x40; 10]));
    let vh = create_vault_header(
        b"correct-horse-battery-staple",
        &rpk,
        vkek_kid,
        &[0x41; 32],
        [0x42; 16],
        [0x43; 24],
        [0x44; 32],
        [0x45; 24],
        1_710_000_000_000,
    )
    .unwrap();
    store
        .put_vault_header(1, &rmp_serde::to_vec_named(&vh).unwrap())
        .unwrap();
    let vault = unlock_vault_with_passphrase(b"correct-horse-battery-staple", &vh).unwrap();
    let bid = BlockId::parse(&blk.block_id).unwrap();
    let t2_oid = OpId::from_ulid(Ulid::from_parts(1_710_000_010_000, [0x51; 10]));
    let t2_kid = KeyId::from_ulid(Ulid::from_parts(1_710_000_010_001, [0x52; 10]));
    let t2_bdek = [0x53u8; 32];
    let t2_mnw1 = vault.wrap_bdek(t2_kid, bid, &t2_bdek, [0x54; 24]).unwrap();
    let t2_mnb1 = encrypt_mnb1(bid.as_bytes(), t2_oid, t2_kid, &t2_bdek, "locked", [0x55; 24]).unwrap();
    let locked_rcpt = store
        .lock_block_tier2(
            &blk.block_id,
            Tier2OpInput {
                op_id: &t2_oid.to_string(),
                key_id: &t2_kid.to_string(),
                mnb1: &t2_mnb1,
                mnw1: Some(&t2_mnw1),
            },
            &u1.head_op_ids,
            None,
            Some("hint"),
            T_GRACE_DEFAULT_MS,
            "human",
        )
        .unwrap();
    let u2 = store
        .unlock_block_tier1(
            &blk.block_id,
            &locked_rcpt.head_op_ids,
            "unlocked-k2",
            None,
            true,
            "human",
        )
        .unwrap();
    let u2_oid = OpId::parse(&u2.head_op_ids[0]).unwrap();
    let del = store
        .delete_block(&blk.block_id, Some(&u2.head_op_ids), "human")
        .unwrap();
    let del_oid = OpId::parse(&del.op_id).unwrap();

    let mut peer_snap = store.export_engine_snapshot().unwrap();

    let summary = store
        .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
            mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_070_000, [0xD4; 10])),
            key_id: k1,
            seen_seq: 1,
            requested_by: DeviceId::from_random_bytes([0xEE; 10]),
            requested_at_ms: 1_710_000_070_000,
            grace_ms: T_GRACE_DEFAULT_MS,
            not_before_ms: Some(1_710_000_070_000 + T_GRACE_DEFAULT_MS),
            state: ShredMarkState::Scheduled,
            confirmed_at_ms: None,
            cancelled_by: None,
            executed_at_ms: None,
        })])
        .unwrap();
    assert_eq!(summary.rekeyed_tier1_ops, 1);

    let mut local_snap = store.export_engine_snapshot().unwrap();
    assert!(!local_snap.ops.contains_key(&u1_oid));
    assert!(!local_snap.ops.contains_key(&t2_oid));
    assert!(!local_snap.ops.contains_key(&u2_oid));
    assert!(!local_snap.ops.contains_key(&del_oid));

    let push = local_snap
        .build_pending_push()
        .expect("rebased delete over retiring chain must push without deadlock");
    assert_eq!(push.ops.len(), 1);
    assert!(
        !push.shred_marks.is_empty(),
        "entity shred marks must not deadlock"
    );
    let new_del_oid = push.ops[0].op_id;
    let actual_parents: BTreeSet<OpId> = local_snap
        .ops
        .get(&new_del_oid)
        .unwrap()
        .parent_op_ids
        .iter()
        .copied()
        .collect();
    assert_eq!(
        actual_parents,
        BTreeSet::from([create_oid, u1_oid, t2_oid, u2_oid, del_oid])
    );

    for op in local_snap.ops.values().cloned().collect::<Vec<_>>() {
        peer_snap.apply_mutations(&[StoreMutation::AppendOp(op)]);
    }
    for op in peer_snap.ops.values().cloned().collect::<Vec<_>>() {
        local_snap.apply_mutations(&[StoreMutation::AppendOp(op)]);
    }
    assert_eq!(
        local_snap.materialize_block_view(bid).unwrap(),
        peer_snap.materialize_block_view(bid).unwrap()
    );
    assert_eq!(
        local_snap.materialize_block_view(bid).unwrap().state,
        BlockState::Trashed
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reconcile_outbox_marks_retiring_ancestor_of_blocked_tier2_op_without_blocking_sibling_push() {
    use mynote_core::ids::{MarkId, VkekKid};
    use mynote_core::model::ShredMarkRow;
    use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase, T_GRACE_DEFAULT_MS};

    let dir = temp_dir("reconcile_blocked_t2_ancestor_liveness");
    let mut store = LocalStore::open(&dir).unwrap();
    let blk = store
        .add_block("scratch", "v0", Some("markdown"), None, "human", None)
        .unwrap();
    let create_oid = OpId::parse(&blk.head_op_ids[0]).unwrap();
    let k0 = store
        .export_engine_snapshot()
        .unwrap()
        .ops
        .get(&create_oid)
        .unwrap()
        .key_id
        .unwrap();

    let rpk = store.recovery_pk().unwrap();
    let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(1_710_000_000_000, [0x60; 10]));
    let vh = create_vault_header(
        b"correct-horse-battery-staple",
        &rpk,
        vkek_kid,
        &[0x61; 32],
        [0x62; 16],
        [0x63; 24],
        [0x64; 32],
        [0x65; 24],
        1_710_000_000_000,
    )
    .unwrap();
    store
        .put_vault_header(1, &rmp_serde::to_vec_named(&vh).unwrap())
        .unwrap();
    let vault = unlock_vault_with_passphrase(b"correct-horse-battery-staple", &vh).unwrap();
    let bid = BlockId::parse(&blk.block_id).unwrap();

    let tmp_lock_oid = OpId::from_ulid(Ulid::from_parts(1_710_000_011_000, [0x71; 10]));
    let tmp_lock_kid = KeyId::from_ulid(Ulid::from_parts(1_710_000_011_001, [0x72; 10]));
    let tmp_bdek = [0x73u8; 32];
    let tmp_mnw1 = vault.wrap_bdek(tmp_lock_kid, bid, &tmp_bdek, [0x74; 24]).unwrap();
    let tmp_mnb1 = encrypt_mnb1(
        bid.as_bytes(),
        tmp_lock_oid,
        tmp_lock_kid,
        &tmp_bdek,
        "tmp-lock",
        [0x75; 24],
    )
    .unwrap();
    let tmp_lock = store
        .lock_block_tier2(
            &blk.block_id,
            Tier2OpInput {
                op_id: &tmp_lock_oid.to_string(),
                key_id: &tmp_lock_kid.to_string(),
                mnb1: &tmp_mnb1,
                mnw1: Some(&tmp_mnw1),
            },
            &blk.head_op_ids,
            None,
            None,
            T_GRACE_DEFAULT_MS,
            "human",
        )
        .unwrap();
    let anc_a = store
        .unlock_block_tier1(
            &blk.block_id,
            &tmp_lock.head_op_ids,
            "ancestor-a",
            None,
            true,
            "human",
        )
        .unwrap();
    let anc_a_oid = OpId::parse(&anc_a.head_op_ids[0]).unwrap();
    let k_a = store
        .export_engine_snapshot()
        .unwrap()
        .ops
        .get(&anc_a_oid)
        .unwrap()
        .key_id
        .unwrap();
    assert_ne!(k0, k_a);

    // Mark all initial ops ([buf_create, create_oid, tmp_lock_oid, anc_a_oid]) synced before PITR
    let epoch1 = JournalEpoch::from_random_bytes([0x44; 16]);
    let pre_pitr_snap = store.export_engine_snapshot().unwrap();
    let buf_create_oid = *pre_pitr_snap
        .ops
        .values()
        .find(|o| o.entity_type == EntityType::Buffer)
        .map(|o| &o.op_id)
        .unwrap();
    store
        .apply_store_mutations(&[
            StoreMutation::SetSyncMeta {
                bootstrap_completed: true,
                journal_epoch: Some(epoch1),
                last_seq: 4,
                reconciling_epoch: None,
                hlc: pre_pitr_snap.hlc,
            },
            StoreMutation::MarkOpsSynced {
                epoch: epoch1,
                acked: vec![
                    mynote_core::sync::AckedOp {
                        op_id: buf_create_oid,
                        seq: 1,
                    },
                    mynote_core::sync::AckedOp {
                        op_id: create_oid,
                        seq: 2,
                    },
                    mynote_core::sync::AckedOp {
                        op_id: tmp_lock_oid,
                        seq: 3,
                    },
                    mynote_core::sync::AckedOp {
                        op_id: anc_a_oid,
                        seq: 4,
                    },
                ],
            },
        ])
        .unwrap();

    // Create two sibling leaves off `anc_a`:
    // 1) `sib_l1`: Tier 1 concurrent edit on K_A
    let sib_l1 = store
        .update_block(&blk.block_id, "sibling-tier1", &anc_a.head_op_ids, false, "human")
        .unwrap();
    let sib_l1_oid = OpId::parse(&sib_l1.head_op_ids[0]).unwrap();

    // 2) `l2_oid`: concurrent Tier 2 lock edit on K_t2_old directly off `anc_a`, then retire K_t2_old -> NEEDS_VAULT_REKEY!
    let l2_oid = OpId::from_ulid(Ulid::from_parts(1_710_000_020_000, [0x81; 10]));
    let k_t2_old = KeyId::from_ulid(Ulid::from_parts(1_710_000_020_001, [0x82; 10]));
    let l2_bdek = [0x83u8; 32];
    let l2_mnw1 = vault.wrap_bdek(k_t2_old, bid, &l2_bdek, [0x84; 24]).unwrap();
    let l2_mnb1 = encrypt_mnb1(
        bid.as_bytes(),
        l2_oid,
        k_t2_old,
        &l2_bdek,
        "secret-l2",
        [0x85; 24],
    )
    .unwrap();
    let cur_smk_kid = store.current_smk_kid;
    let cur_smk = store.current_smk().unwrap().clone();
    let kgen = store.current_keyring().unwrap().keyring_gen;
    let l2_hlc = store.hlc_clock.tick(1_710_000_020_002);
    let l2_krec = KeyRecordV1 {
        v: 1,
        key_id: k_t2_old,
        block_id: bid.0,
        tier: 2,
        created_hlc: l2_hlc.canonical_string(),
        created_by: store.device_id.clone(),
        bdek: l2_mnw1,
    };
    let l2_mnr1 = encrypt_mnr1(cur_smk_kid, &cur_smk, kgen, &l2_krec, [0x86; 24]).unwrap();
    let l2_inner = InnerOpV1 {
        v: 1,
        entity_type: EntityType::Block,
        entity_id: blk.block_id.clone(),
        op_type: OpType::Lock,
        parent_op_ids: vec![anc_a_oid],
        hlc: l2_hlc.clone(),
        actor: "human".into(),
        body: OpBodyV1::BlockContent {
            buffer_id: None,
            position: None,
            lang: None,
            public_hint: Some(Some("vault-hint".into())),
            tier: 2,
            key_id: k_t2_old,
            mnb1: l2_mnb1,
        },
    };
    let l2_mns1 = encrypt_mns1(
        cur_smk_kid,
        &cur_smk,
        l2_oid,
        &store.device_id,
        &l2_inner,
        [0x87; 24],
    )
    .unwrap();
    store
        .apply_store_mutations(&[
            StoreMutation::UpsertBlockKey(KeyRecordRow {
                key_id: k_t2_old,
                wrap_gen: kgen,
                key_record: Some(l2_mnr1),
                created_at_ms: 1_710_000_020_002,
            }),
            StoreMutation::AppendOp(LocalOpRecord {
                op_id: l2_oid,
                server_seq: None,
                sync_blocked_reason: None,
                device_id: store.device_id.clone(),
                entity_type: EntityType::Block,
                entity_id: blk.block_id.clone(),
                parent_op_ids: vec![anc_a_oid],
                op_type: OpType::Lock,
                hlc: l2_hlc,
                actor: "human".into(),
                key_id: Some(k_t2_old),
                smk_kid: cur_smk_kid,
                envelope: l2_mns1,
                created_at_ms: 1_710_000_020_002,
            }),
        ])
        .unwrap();
    store.rematerialize_all().unwrap();
    let mark_t2 = store
        .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
            mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_025_000, [0xD5; 10])),
            key_id: k_t2_old,
            seen_seq: 3,
            requested_by: DeviceId::from_random_bytes([0xEE; 10]),
            requested_at_ms: 1_710_000_025_000,
            grace_ms: T_GRACE_DEFAULT_MS,
            not_before_ms: Some(1_710_000_025_000 + T_GRACE_DEFAULT_MS),
            state: ShredMarkState::Scheduled,
            confirmed_at_ms: None,
            cancelled_by: None,
            executed_at_ms: None,
        })])
        .unwrap();
    assert_eq!(mark_t2.needs_vault_rekey, vec![l2_oid.to_string()]);

    // Simulate DO PITR rollback to seq=3 (clearing `anc_a.server_seq = None`, keeping buf_create, create & tmp_lock synced)
    // followed by a scheduled shred mark on `k_a` so `anc_a` and `sib_l1` both enter `NeedsRekey`!
    let epoch2 = JournalEpoch::from_random_bytes([0x55; 16]);
    let hlc2 = store.export_engine_snapshot().unwrap().hlc;
    store
        .apply_store_mutations(&[
            StoreMutation::ClearServerSeqsForReconcile { new_epoch: epoch2 },
            StoreMutation::MarkOpsSynced {
                epoch: epoch2,
                acked: vec![
                    mynote_core::sync::AckedOp {
                        op_id: buf_create_oid,
                        seq: 1,
                    },
                    mynote_core::sync::AckedOp {
                        op_id: create_oid,
                        seq: 2,
                    },
                    mynote_core::sync::AckedOp {
                        op_id: tmp_lock_oid,
                        seq: 3,
                    },
                ],
            },
            StoreMutation::SetSyncMeta {
                bootstrap_completed: true,
                journal_epoch: Some(epoch2),
                last_seq: 3,
                reconciling_epoch: None,
                hlc: hlc2,
            },
            StoreMutation::UpsertShredMark(ShredMarkRow {
                mark_id: MarkId::from_ulid(Ulid::from_parts(1_710_000_080_000, [0xD6; 10])),
                key_id: k_a,
                seen_seq: 3,
                requested_by: DeviceId::from_random_bytes([0xEF; 10]),
                requested_at_ms: 1_710_000_080_000,
                grace_ms: T_GRACE_DEFAULT_MS,
                not_before_ms: Some(1_710_000_080_000 + T_GRACE_DEFAULT_MS),
                state: ShredMarkState::Scheduled,
                confirmed_at_ms: None,
                cancelled_by: None,
                executed_at_ms: None,
            }),
        ])
        .unwrap();

    let snap_after = store.export_engine_snapshot().unwrap();
    assert_eq!(
        snap_after
            .ops
            .get(&anc_a_oid)
            .unwrap()
            .sync_blocked_reason
            .as_deref(),
        Some("NEEDS_VAULT_REKEY_ANCESTOR"),
        "tainted ancestor of already-blocked NEEDS_VAULT_REKEY op must be marked NEEDS_VAULT_REKEY_ANCESTOR"
    );
    assert!(!snap_after.ops.contains_key(&sib_l1_oid));

    let push1 = snap_after
        .build_pending_push()
        .expect("rebased sibling new_L1 must push immediately past NEEDS_VAULT_REKEY_ANCESTOR");
    assert_eq!(push1.ops.len(), 1);
    let new_l1_oid = push1.ops[0].op_id;
    assert!(snap_after
        .ops
        .get(&new_l1_oid)
        .unwrap()
        .parent_op_ids
        .contains(&anc_a_oid));

    store
        .apply_store_mutations(&[StoreMutation::MarkOpsSynced {
            epoch: epoch2,
            acked: vec![mynote_core::sync::AckedOp {
                op_id: new_l1_oid,
                seq: 3,
            }],
        }])
        .unwrap();

    let new_l2_oid = OpId::from_ulid(Ulid::from_parts(1_710_000_090_000, [0x91; 10]));
    let new_l2_kid = KeyId::from_ulid(Ulid::from_parts(1_710_000_090_001, [0x92; 10]));
    let new_l2_bdek = [0x93u8; 32];
    let new_l2_mnw1 = vault
        .wrap_bdek(new_l2_kid, bid, &new_l2_bdek, [0x94; 24])
        .unwrap();
    let new_l2_mnb1 = encrypt_mnb1(
        bid.as_bytes(),
        new_l2_oid,
        new_l2_kid,
        &new_l2_bdek,
        "secret-l2",
        [0x95; 24],
    )
    .unwrap();
    store
        .rekey_blocked_tier2_op(
            &l2_oid.to_string(),
            Tier2OpInput {
                op_id: &new_l2_oid.to_string(),
                key_id: &new_l2_kid.to_string(),
                mnb1: &new_l2_mnb1,
                mnw1: Some(&new_l2_mnw1),
            },
            "human",
        )
        .unwrap();

    let snap_final = store.export_engine_snapshot().unwrap();
    assert!(!snap_final.ops.contains_key(&anc_a_oid));
    assert!(!snap_final.ops.contains_key(&l2_oid));
    let push2 = snap_final
        .build_pending_push()
        .expect("rekeyed Tier 2 op must push cleanly after ancestor cleanup");
    assert_eq!(push2.ops.len(), 1);
    assert_eq!(push2.ops[0].op_id, new_l2_oid);
    let new_l2_parents: BTreeSet<OpId> = snap_final
        .ops
        .get(&new_l2_oid)
        .unwrap()
        .parent_op_ids
        .iter()
        .copied()
        .collect();
    assert!(new_l2_parents.contains(&anc_a_oid));
    assert!(new_l2_parents.contains(&l2_oid));
    assert!(new_l2_parents.contains(&new_l1_oid));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn f_mt_02_space_owner_pk_persisted_on_create_and_backfilled_on_unlock_and_drill() {
    let dir = temp_dir("f_mt_02_owner_pk");
    let mut store = LocalStore::open(&dir).unwrap();
    let words = store.initial_recovery_words.clone().unwrap();
    let kp = RecoveryKeypair::from_mnemonic_words(&words).unwrap();

    assert_eq!(
        store.space_owner_pk_hex().as_deref(),
        Some(kp.owner_pk_hex().as_str()),
        "fresh DB must persist space_owner_pk matching 24-word recovery bundle"
    );
    // Ensure owner_sk / seed never hit local_meta.
    let sk_check = mynote_core::space::SpaceOwnerSigner::from_mnemonic_words(&words).unwrap();
    assert_eq!(sk_check.owner_pk_hex(), kp.owner_pk_hex());

    // Simulate legacy pre-M6 DB missing space_owner_pk -> recovery_drill backfills it.
    store
        .conn
        .execute("DELETE FROM local_meta WHERE key = 'space_owner_pk'", [])
        .unwrap();
    assert!(store.space_owner_pk_hex().is_none());
    store.recovery_drill(&words).unwrap();
    assert_eq!(
        store.space_owner_pk_hex().as_deref(),
        Some(kp.owner_pk_hex().as_str())
    );

    // Simulate missing space_owner_pk -> unlock_keyring_with_words backfills it.
    store
        .conn
        .execute("DELETE FROM local_meta WHERE key = 'space_owner_pk'", [])
        .unwrap();
    assert!(store.space_owner_pk_hex().is_none());
    store.unlock_keyring_with_words(&words).unwrap();
    assert_eq!(
        store.space_owner_pk_hex().as_deref(),
        Some(kp.owner_pk_hex().as_str())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn f_mt_01_unclaimed_fresh_backup_and_in_process_claim_refuses_dirty_store() {
    let dir_fresh = temp_dir("f_mt_01_fresh");
    let mut fresh_store = LocalStore::open(&dir_fresh).unwrap();
    assert!(fresh_store.is_unclaimed_fresh());

    let new_dev = DeviceId::from_random_bytes([0x44; 10]);
    let smk_kid = SmkKid::from_ulid(Ulid::from_parts(1_710_000_000_000, [0x55; 10]));
    let smks = vec![SmkGenerationBytes {
        smk_kid,
        key: [0x66; 32],
    }];
    let inv = mynote_core::space::InvitedSpaceId::parse("sp_0123456789abcdef-fedcba9876543210").unwrap();
    let token = mynote_core::space::format_device_token(
        &mynote_core::space::SpaceId::Invited(inv.clone()),
        &[0x77; 32],
    );
    let backup = fresh_store
        .replace_unclaimed_for_claim(
            1_760_000_000_123,
            new_dev.clone(),
            &smks,
            "https://sync.example.com",
            &token,
            "read-write",
        )
        .unwrap();
    assert!(backup.exists(), "VACUUM INTO pre-join backup must exist");
    assert!(backup
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("pre-join-1760000000123.db"));
    assert!(!fresh_store.is_unclaimed_fresh());
    assert_eq!(fresh_store.device_id(), &new_dev);
    assert_eq!(fresh_store.space_id(), inv.as_str());
    assert!(fresh_store
        .space_locator()
        .unwrap()
        .starts_with("mynote-space:v1:"));
    assert_eq!(fresh_store.list_buffers().unwrap().len(), 0);

    // Dirty store with a user block MUST refuse replace_unclaimed_for_claim!
    let dir_dirty = temp_dir("f_mt_01_dirty");
    let mut dirty_store = LocalStore::open(&dir_dirty).unwrap();
    dirty_store
        .add_block("scratch", "do not lose me", None, None, "human", None)
        .unwrap();
    assert!(!dirty_store.is_unclaimed_fresh());
    let err = dirty_store
        .replace_unclaimed_for_claim(
            1_760_000_000_999,
            new_dev,
            &smks,
            "https://sync.example.com",
            &token,
            "read-write",
        )
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(dirty_store.list_blocks(Some("scratch"), 20).unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir_fresh);
    let _ = std::fs::remove_dir_all(&dir_dirty);
}

#[test]
fn f_mt_05_restore_from_archive_supports_single_space_autodetect_and_explicit_space_id() {
    let src_dir = temp_dir("f_mt_05_src");
    let mut src = LocalStore::open(&src_dir).unwrap();
    let words = src.initial_recovery_words.clone().unwrap();
    let blk = src
        .add_block("scratch", "multi-tenant archive note", None, None, "human", None)
        .unwrap();

    let snap = src.export_engine_snapshot().unwrap();
    let kr = src.current_keyring().unwrap();
    let epoch = JournalEpoch::from_random_bytes([0x12; 16]);
    let mut archived_ops = Vec::new();
    for (i, op) in snap.ops.values().enumerate() {
        archived_ops.push(ArchivedOpRow {
            seq: (i + 1) as i64,
            op_id: op.op_id,
            key_id: op.key_id,
            device_id: op.device_id.clone(),
            created_at: op.created_at_ms,
            envelope: op.envelope.clone(),
        });
    }
    let mna1 = encode_mna1(
        &ArchiveOpsHeaderV1 {
            journal_epoch: epoch,
            from_seq: 1,
            to_seq: archived_ops.len() as i64,
            row_count: archived_ops.len() as u32,
            created_at_ms: 1_710_000_200_000,
        },
        &archived_ops,
    )
    .unwrap();
    let records_vec: Vec<_> = src.load_key_table().unwrap().records.values().cloned().collect();
    let mnks = encode_mnks(
        &KeySnapshotHeaderV1 {
            created_at_ms: 1_710_000_200_000,
            keyring_gen: kr.keyring_gen,
            record_count: records_vec.len() as u32,
        },
        &KeySnapshotBodyV1 {
            keyring: kr,
            vault_header: None,
            records: records_vec,
            marks: Vec::new(),
        },
    )
    .unwrap();

    let space_a = "sp_0123456789abcdef-0123456789abcdef";
    let space_b = "sp_fedcba9876543210-fedcba9876543210";
    let arch_dir = temp_dir("f_mt_05_arch");
    let keys_latest_dir = arch_dir.join("keys").join("latest");
    let ops_a_dir = arch_dir.join("ops").join(space_a).join(epoch.to_string());
    std::fs::create_dir_all(&keys_latest_dir).unwrap();
    std::fs::create_dir_all(&ops_a_dir).unwrap();
    std::fs::write(keys_latest_dir.join(format!("{space_a}.mnks")), &mnks).unwrap();
    std::fs::write(ops_a_dir.join("000000000001-000000000002.mna1"), &mna1).unwrap();

    // 1. Auto-detect single invited space when flat keys/latest.mnks is absent.
    let out_auto = temp_dir("f_mt_05_out_auto");
    let sum_auto = LocalStore::restore_from_archive_dir(&arch_dir, &words, &out_auto, false).unwrap();
    assert_eq!(sum_auto.space_id.as_deref(), Some(space_a));
    assert_eq!(sum_auto.restored_blocks, 1);
    let reopened = LocalStore::open(&out_auto).unwrap();
    assert_eq!(reopened.space_id(), space_a);
    assert!(reopened.space_owner_pk_hex().is_some());
    assert_eq!(
        reopened.get_block(&blk.block_id).unwrap().content.as_deref(),
        Some("multi-tenant archive note")
    );

    // 2. Multiple invited spaces without --space-id must fail with InvalidArgument, while explicit --space-id succeeds.
    std::fs::write(keys_latest_dir.join(format!("{space_b}.mnks")), &mnks).unwrap();
    let out_ambig = temp_dir("f_mt_05_out_ambig");
    let ambig_err = LocalStore::restore_from_archive_dir(&arch_dir, &words, &out_ambig, true).unwrap_err();
    assert_eq!(ambig_err.code(), ErrorCode::InvalidArgument);

    let out_explicit = temp_dir("f_mt_05_out_explicit");
    let sum_exp = LocalStore::restore_from_archive_dir_with_space(
        &arch_dir,
        &words,
        &out_explicit,
        false,
        Some(space_a),
        None,
    )
    .unwrap();
    assert_eq!(sum_exp.space_id.as_deref(), Some(space_a));
    assert_eq!(sum_exp.restored_blocks, 1);

    let _ = std::fs::remove_dir_all(&src_dir);
    let _ = std::fs::remove_dir_all(&arch_dir);
    let _ = std::fs::remove_dir_all(&out_auto);
    let _ = std::fs::remove_dir_all(&out_ambig);
    let _ = std::fs::remove_dir_all(&out_explicit);
}

#[test]
fn open_for_claim_swaps_unclaimed_fresh_store_with_pre_join_backup_including_clip_write() {
    let dir_rw = temp_dir("claim_unclaimed_rw");
    let fresh_rw = LocalStore::open(&dir_rw).unwrap();
    assert!(fresh_rw.initial_recovery_words.is_some());
    assert!(fresh_rw.is_unclaimed_fresh());
    let old_dev = fresh_rw.device_id().clone();
    drop(fresh_rw);

    let smk_in = SmkGenerationBytes {
        smk_kid: SmkKid::from_ulid(Ulid::from_parts(1_795_000_000_000, [0x11; 10])),
        key: [0x42; 32],
    };
    let claimed_dev = DeviceId::from_random_bytes([0x22; 10]);
    let sp_id = mynote_core::space::InvitedSpaceId::parse("sp_0123456789abcdef-fedcba9876543210").unwrap();
    let tok = mynote_core::space::format_device_token(
        &mynote_core::space::SpaceId::Invited(sp_id.clone()),
        &[0x33; 32],
    );

    let swapped = LocalStore::open_for_claim(
        &dir_rw,
        claimed_dev.clone(),
        std::slice::from_ref(&smk_in),
        "https://sync.mynote.test",
        &tok,
        "read-write",
    )
    .expect("open_for_claim must swap UnclaimedFresh daemon store");
    assert_ne!(swapped.device_id(), &old_dev);
    assert_eq!(swapped.device_id(), &claimed_dev);
    assert!(swapped.initial_recovery_words.is_none());
    assert_eq!(swapped.space_id(), sp_id.as_str());
    assert!(swapped.space_locator().is_some());
    let backups: Vec<_> = std::fs::read_dir(dir_rw.join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("pre-join-"))
        .collect();
    assert_eq!(backups.len(), 1, "expected pre-join-*.db backup");
    drop(swapped);

    // clip-write claim on an UnclaimedFresh store has 0 SMK generations and MUST also succeed with backup.
    let dir_cw = temp_dir("claim_unclaimed_cw");
    let fresh_cw = LocalStore::open(&dir_cw).unwrap();
    assert!(fresh_cw.is_unclaimed_fresh());
    drop(fresh_cw);

    let cw_dev = DeviceId::from_random_bytes([0x44; 10]);
    let cw_tok =
        mynote_core::space::format_device_token(&mynote_core::space::SpaceId::Invited(sp_id), &[0x55; 32]);
    let swapped_cw = LocalStore::open_for_claim(
        &dir_cw,
        cw_dev.clone(),
        &[],
        "https://sync.mynote.test",
        &cw_tok,
        "clip-write",
    )
    .expect("open_for_claim must permit empty smks_in when scope == clip-write");
    assert_eq!(swapped_cw.device_id(), &cw_dev);
    assert!(swapped_cw.current_smks_for_pairing().is_empty());
    assert!(swapped_cw.initial_recovery_words.is_none());
    let cw_backups: Vec<_> = std::fs::read_dir(dir_cw.join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("pre-join-"))
        .collect();
    assert_eq!(cw_backups.len(), 1);
    drop(swapped_cw);

    let _ = std::fs::remove_dir_all(&dir_rw);
    let _ = std::fs::remove_dir_all(&dir_cw);
}

#[test]
fn d13_upgrade_gate_preserves_device_token_self_heals_and_keeps_offline_sync_status_identical() {
    let uninit_dir = std::env::temp_dir().join(format!("mynote_d13_uninit_probe_{}", now_ms()));
    let _ = std::fs::remove_dir_all(&uninit_dir);
    let ro_uninit = LocalStore::read_version_hints_if_initialized(&uninit_dir, "0.6.0");
    assert!(!ro_uninit.db_exists);
    assert_eq!(ro_uninit.sync_state, "unconfigured");
    assert!(
        !uninit_dir.exists(),
        "read_version_hints_if_initialized must NEVER create data_dir or mynote.db"
    );

    let dir = temp_dir("d13_store_gate");
    let mut store = LocalStore::open(&dir).unwrap();

    // 1. Offline SyncStatusDto must omit all D13 optional fields so G07 stays byte-for-byte identical.
    let offline_json = serde_json::to_value(store.sync_status().unwrap()).unwrap();
    let obj = offline_json.as_object().unwrap();
    assert!(!obj.contains_key("latest_client_version"));
    assert!(!obj.contains_key("min_client_version"));
    assert!(!obj.contains_key("update_available"));
    assert!(!obj.contains_key("upgrade_required"));

    // 2. Install credentials & verify 426 gate NEVER erases device_token and outranks pending_offline.
    let creds = DeviceCredentials {
        sync_url: "https://sync.mynote.test".to_string(),
        device_token: "mnt_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
        scope: "read-write".to_string(),
    };
    store.save_credentials(&creds).unwrap();
    store
        .record_remote_version_hints_for(Some("0.1.0"), Some("v0.6.5"), "0.6.0")
        .unwrap();
    assert!(store.is_update_available_for("0.6.0"));
    assert!(store.is_upgrade_required_for("0.6.0").is_none());

    store.mark_upgrade_required_for(Some("v0.7.0"), "0.6.0").unwrap();
    store
        .record_remote_version_hints_for(None, Some("0.7.2"), "0.6.0")
        .unwrap();
    let _ = store
        .add_block(
            "scratch",
            "written while upgrade gated",
            Some("text"),
            None,
            "human",
            None,
        )
        .unwrap();

    assert_eq!(
        store.load_credentials().unwrap().unwrap().device_token,
        creds.device_token,
        "426 CLIENT_UPGRADE_REQUIRED must NEVER erase device_token"
    );
    assert_eq!(store.sync_state_label_for("0.6.0"), "upgrade_required");
    let st_gated = store.sync_status_for("0.6.0").unwrap();
    assert_eq!(st_gated.sync_state, "upgrade_required");
    assert!(st_gated.upgrade_required);
    assert!(st_gated.update_available);
    assert_eq!(st_gated.min_client_version.as_deref(), Some("0.7.0"));
    assert_eq!(st_gated.latest_client_version.as_deref(), Some("0.7.2"));

    // Read-only probe reflects upgrade_required for 0.6.0 and already cleared for 0.7.0 without writing.
    let ro_old = LocalStore::read_version_hints_if_initialized(&dir, "0.6.0");
    assert!(ro_old.db_exists);
    assert_eq!(ro_old.sync_state, "upgrade_required");
    assert_eq!(ro_old.upgrade_required_min_version.as_deref(), Some("0.7.0"));
    let ro_new = LocalStore::read_version_hints_if_initialized(&dir, "0.7.0");
    assert!(ro_new.upgrade_required_min_version.is_none());
    assert_eq!(ro_new.sync_state, "pending_offline");

    // 3. Pre-release 0.7.0-rc.1 does NOT satisfy 0.7.0, whereas 0.7.0 DOES self-heal!
    assert!(!store.clear_satisfied_upgrade_gate("0.7.0-rc.1").unwrap());
    assert_eq!(store.is_upgrade_required_for("0.6.0").as_deref(), Some("0.7.0"));
    assert!(store.clear_satisfied_upgrade_gate("0.7.0").unwrap());
    assert!(store.is_upgrade_required_for("0.6.0").is_none());
    assert_eq!(
        store.load_credentials().unwrap().unwrap().device_token,
        creds.device_token
    );

    // 4. Re-open automatic self-healing when upgrade_required_min_version <= CARGO_PKG_VERSION.
    store
        .set_local_meta("upgrade_required_min_version", env!("CARGO_PKG_VERSION"))
        .unwrap();
    drop(store);
    let reopened = LocalStore::open(&dir).unwrap();
    assert!(
        reopened.get_local_meta("upgrade_required_min_version").is_none(),
        "LocalStore::open must automatically self-heal satisfied upgrade_required_min_version"
    );

    // 5. device_revoked takes top priority over upgrade_required.
    reopened
        .mark_upgrade_required_for(Some("99.0.0"), "0.6.0")
        .unwrap();
    assert_eq!(reopened.sync_state_label_for("0.6.0"), "upgrade_required");
    reopened.mark_device_revoked(1_795_000_000_000).unwrap();
    assert_eq!(reopened.sync_state_label_for("0.6.0"), "device_revoked");
    drop(reopened);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn buffer_reorder_updates_order_and_block_count_and_validates_bounds() {
    let dir = temp_dir("buf_reorder_bounds");
    let mut store = LocalStore::open(&dir).unwrap();

    let alpha = store.create_buffer("alpha", None, "human").unwrap();
    let beta = store.create_buffer("beta", None, "human").unwrap();
    let gamma = store.create_buffer("gamma", None, "human").unwrap();
    assert_eq!(alpha.block_count, Some(0));
    assert_eq!(beta.block_count, Some(0));
    assert_eq!(gamma.block_count, Some(0));

    // Add blocks: 2 in alpha (then delete 1 -> 1 active), 3 in beta, 0 in scratch/gamma.
    let a1 = store
        .add_block(&alpha.id, "a1", Some("text"), None, "human", None)
        .unwrap();
    let _a2 = store
        .add_block(&alpha.id, "a2", Some("text"), None, "human", None)
        .unwrap();
    store
        .delete_block(&a1.block_id, Some(&a1.head_op_ids), "human")
        .unwrap();
    for i in 0..3 {
        store
            .add_block(&beta.id, &format!("b{i}"), Some("text"), None, "human", None)
            .unwrap();
    }

    let summary = |s: &LocalStore| -> Vec<(String, Option<usize>)> {
        s.list_buffers()
            .unwrap()
            .into_iter()
            .map(|b| (b.name, b.block_count))
            .collect()
    };
    assert_eq!(
        summary(&store),
        vec![
            ("scratch".into(), Some(0)),
            ("alpha".into(), Some(1)),
            ("beta".into(), Some(3)),
            ("gamma".into(), Some(0)),
        ]
    );

    // Move first to last (`--after`).
    let moved_last = store
        .move_buffer("scratch", Some(&gamma.id), None, "human")
        .unwrap();
    assert_eq!(moved_last.block_count, Some(0));
    assert_eq!(
        summary(&store),
        vec![
            ("alpha".into(), Some(1)),
            ("beta".into(), Some(3)),
            ("gamma".into(), Some(0)),
            ("scratch".into(), Some(0)),
        ]
    );

    // Move last back to first (`--before`).
    let moved_first = store
        .move_buffer("scratch", None, Some("alpha"), "human")
        .unwrap();
    assert_eq!(moved_first.block_count, Some(0));
    assert_eq!(
        summary(&store),
        vec![
            ("scratch".into(), Some(0)),
            ("alpha".into(), Some(1)),
            ("beta".into(), Some(3)),
            ("gamma".into(), Some(0)),
        ]
    );

    // Middle swap using BOTH `after_id` and `before_id`.
    let moved_mid = store
        .move_buffer(&gamma.id, Some("scratch"), Some("alpha"), "human")
        .unwrap();
    assert_eq!(moved_mid.block_count, Some(0));
    assert_eq!(
        summary(&store),
        vec![
            ("scratch".into(), Some(0)),
            ("gamma".into(), Some(0)),
            ("alpha".into(), Some(1)),
            ("beta".into(), Some(3)),
        ]
    );

    // Combined rename + move in one `update_buffer` call preserves accurate active block count.
    let renamed_moved = store
        .update_buffer(
            &beta.id,
            BufferPatch {
                name: Some("beta-renamed"),
                after_id: Some("scratch"),
                before_id: Some("gamma"),
            },
            "human",
        )
        .unwrap();
    assert_eq!(renamed_moved.name, "beta-renamed");
    assert_eq!(renamed_moved.block_count, Some(3));
    assert_eq!(
        summary(&store),
        vec![
            ("scratch".into(), Some(0)),
            ("beta-renamed".into(), Some(3)),
            ("gamma".into(), Some(0)),
            ("alpha".into(), Some(1)),
        ]
    );

    // Rename-only keeps position unchanged and populates block_count.
    let renamed_only = store.rename_buffer(&alpha.id, "alpha-v2", "human").unwrap();
    assert_eq!(renamed_only.name, "alpha-v2");
    assert_eq!(renamed_only.block_count, Some(1));
    assert_eq!(
        summary(&store),
        vec![
            ("scratch".into(), Some(0)),
            ("beta-renamed".into(), Some(3)),
            ("gamma".into(), Some(0)),
            ("alpha-v2".into(), Some(1)),
        ]
    );

    // Validation errors: empty patch, empty name/selector, self-positioning, reversed/equal bounds, unknown neighbor.
    assert_eq!(
        store
            .update_buffer(&beta.id, BufferPatch::default(), "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, None, None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .update_buffer(
                &beta.id,
                BufferPatch {
                    name: Some("   "),
                    after_id: None,
                    before_id: None,
                },
                "human",
            )
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, Some("   "), None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, None, Some(""), "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, Some(&beta.id), None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, None, Some("beta-renamed"), "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, Some("alpha-v2"), Some("gamma"), "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, Some("gamma"), Some("gamma"), "human")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .move_buffer(&beta.id, Some("does-not-exist"), None, "human")
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );

    // Tied-position safeguard: if two buffers ever share an identical position string, moving
    // another buffer between them scans forward for a strictly greater upper bound instead of failing.
    store
        .conn
        .execute(
            "UPDATE buffers SET position = 'V1111' WHERE id IN (?1, ?2)",
            params![&beta.id, &gamma.id],
        )
        .unwrap();
    let tied_move = store
        .move_buffer("scratch", Some(&beta.id), Some(&gamma.id), "human")
        .unwrap();
    assert!(tied_move.position.as_str() > "V1111");

    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn buffer_reorder_then_delete_and_multi_device_mobile_convergence() {
    use mynote_core::snapshot::{decode_mnp1, pack_state_snapshot, MobileReadState};
    use mynote_core::sync::RemoteEnvelopeRow;

    let dir_a = temp_dir("buf_sync_a");
    let dir_b = temp_dir("buf_sync_b");
    let mut store_a = LocalStore::open(&dir_a).unwrap();

    let alpha = store_a.create_buffer("alpha", None, "human").unwrap();
    let beta = store_a.create_buffer("beta", None, "human").unwrap();
    let gamma = store_a.create_buffer("gamma", None, "human").unwrap();
    let b_blk = store_a
        .add_block(&gamma.id, "inside gamma", Some("text"), None, "human", None)
        .unwrap();

    // Mark initial ops as synced at seq 1..=N so we can take an early MNP1 snapshot before reorder & delete.
    let epoch = JournalEpoch::from_random_bytes([0x5A; 16]);
    let snap_pre = store_a.export_engine_snapshot().unwrap();
    let mut initial_ops: Vec<_> = snap_pre.ops.values().cloned().collect();
    initial_ops.sort_by_key(|o| o.op_id);
    let acked_initial: Vec<mynote_core::sync::AckedOp> = initial_ops
        .iter()
        .enumerate()
        .map(|(i, o)| mynote_core::sync::AckedOp {
            op_id: o.op_id,
            seq: (i + 1) as i64,
        })
        .collect();
    let cut_seq = acked_initial.len() as i64;
    store_a
        .apply_store_mutations(&[
            StoreMutation::SetSyncMeta {
                bootstrap_completed: true,
                journal_epoch: Some(epoch),
                last_seq: cut_seq,
                reconciling_epoch: None,
                hlc: snap_pre.hlc.clone(),
            },
            StoreMutation::MarkOpsSynced {
                epoch,
                acked: acked_initial,
            },
        ])
        .unwrap();

    let snap_at_cut = store_a.export_engine_snapshot().unwrap();
    let early_snap_id =
        mynote_core::ids::SnapshotId::from_ulid(Ulid::from_parts(1_795_900_000_000, [0x71; 10]));
    let smk_kid = store_a.current_smk_kid;
    let smk = store_a.current_smk().unwrap().clone();
    let (_, mnp1_bytes) = pack_state_snapshot(
        &snap_at_cut,
        early_snap_id,
        cut_seq,
        smk_kid,
        &smk,
        1_795_900_000_000,
        [0x11; 24],
        [0x22; 24],
    )
    .unwrap();

    // Now reorder `gamma` before `alpha`, then delete `gamma`, then reorder `beta` before `scratch`.
    let moved_gamma = store_a
        .move_buffer(&gamma.id, None, Some(&alpha.id), "human")
        .unwrap();
    assert_eq!(moved_gamma.block_count, Some(1));

    // Verify the reorder op was emitted as DAG `UPDATE` (NEVER `SET_META`) with parent links.
    let (last_op_type, last_parents): (String, String) = store_a
        .conn
        .query_row(
            "SELECT op_type, parent_op_ids FROM sync_ops
                 WHERE entity_type = 'buffer' AND entity_id = ?1
                 ORDER BY hlc DESC, op_id DESC LIMIT 1",
            [&gamma.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(last_op_type, "UPDATE");
    let parsed_parents: Vec<String> = serde_json::from_str(&last_parents).unwrap();
    assert!(!parsed_parents.is_empty());

    // Delete `gamma` AFTER reordering it -> must cleanly transition to TRASHED!
    let del_gamma = store_a.delete_buffer(&gamma.id, "human").unwrap();
    assert_eq!(del_gamma.block_count, Some(0));
    let gamma_state: String = store_a
        .conn
        .query_row("SELECT state FROM buffers WHERE id = ?1", [&gamma.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(gamma_state, "TRASHED");
    assert!(store_a.list_buffers().unwrap().iter().all(|b| b.id != gamma.id));

    // Reorder `beta` to the very front.
    store_a
        .move_buffer(&beta.id, None, Some("scratch"), "human")
        .unwrap();
    let expected_order_names: Vec<String> = store_a
        .list_buffers()
        .unwrap()
        .into_iter()
        .map(|b| b.name)
        .collect();
    assert_eq!(expected_order_names, vec!["beta", "scratch", "alpha"]);

    // Replicate all ops + keys from store_a onto a second desktop LocalStore (`store_b`) sharing the same SMK!
    let snap_final_a = store_a.export_engine_snapshot().unwrap();
    let smk_json = std::fs::read(dir_a.join("smk_keyring.local.json")).unwrap();
    let mut store_b = LocalStore::open(&dir_b).unwrap();
    std::fs::write(dir_b.join("smk_keyring.local.json"), smk_json).unwrap();
    store_b.reload_smks_from_disk().unwrap();
    // Clear store_b's default local scratch buffer by applying into a fresh synced engine snapshot + LocalStore mutations.
    let mut b_muts: Vec<StoreMutation> = snap_final_a
        .keys
        .records
        .values()
        .cloned()
        .map(StoreMutation::UpsertBlockKey)
        .collect();
    let mut all_a_ops: Vec<_> = snap_final_a.ops.values().cloned().collect();
    all_a_ops.sort_by_key(|o| o.op_id);
    for op in &all_a_ops {
        b_muts.push(StoreMutation::AppendOp(op.clone()));
    }
    store_b.apply_store_mutations(&b_muts).unwrap();
    let a_ids: BTreeSet<String> = [alpha.id.clone(), beta.id.clone(), gamma.id.clone()]
        .into_iter()
        .chain(store_a.list_buffers().unwrap().into_iter().map(|b| b.id))
        .collect();
    let b_replicated_active: Vec<String> = store_b
        .list_buffers()
        .unwrap()
        .into_iter()
        .filter(|b| a_ids.contains(&b.id))
        .map(|b| b.name)
        .collect();
    assert_eq!(b_replicated_active, vec!["beta", "scratch", "alpha"]);
    let b_gamma_state: String = store_b
        .conn
        .query_row("SELECT state FROM buffers WHERE id = ?1", [&gamma.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(b_gamma_state, "TRASHED");

    // Now verify MobileReadState (`MNP1` early snapshot + tail ops after cut_seq) converges identically!
    let mut mobile = MobileReadState::new();
    let (hdr, body) = decode_mnp1(&store_a.smks, &mnp1_bytes).unwrap();
    assert!(mobile.install_snapshot(hdr, body));
    mobile.merge_key_table(&snap_final_a.keys, &store_a.smks);

    let mut tail_ops: Vec<_> = snap_final_a
        .ops
        .values()
        .filter(|o| o.server_seq.is_none())
        .cloned()
        .collect();
    tail_ops.sort_by_key(|o| o.op_id);
    for (idx, op) in tail_ops.iter().enumerate() {
        let row = RemoteEnvelopeRow {
            seq: cut_seq + (idx as i64) + 1,
            op_id: op.op_id,
            key_id: op.key_id,
            device_id: op.device_id.clone(),
            created_at: op.created_at_ms,
            envelope: op.envelope.clone(),
        };
        mobile.apply_tail_envelope(&row, &store_a.smks).unwrap();
    }

    let mut mobile_active: Vec<_> = mobile
        .buffers
        .keys()
        .filter_map(|id| mobile.materialize_buffer(*id, &store_a.smks))
        .filter(|m| m.state == BlockState::Active)
        .collect();
    mobile_active.sort_by(|a, b| (a.position.as_bytes(), a.id).cmp(&(b.position.as_bytes(), b.id)));
    let mobile_names: Vec<String> = mobile_active.into_iter().map(|m| m.name).collect();
    assert_eq!(mobile_names, vec!["beta", "scratch", "alpha"]);

    let mobile_gamma = mobile
        .materialize_buffer(BufferId::parse(&gamma.id).unwrap(), &store_a.smks)
        .unwrap();
    assert_eq!(mobile_gamma.state, BlockState::Trashed);

    // Revive gamma via `restore_trash` on `b_blk`, stream the resulting tail ops to `MobileReadState`,
    // and confirm mobile also sees `gamma` revive as ACTIVE with its original name & reordered position!
    store_a.restore_trash(&b_blk.block_id, "human").unwrap();
    let snap_revived = store_a.export_engine_snapshot().unwrap();
    let mut revive_ops: Vec<_> = snap_revived
        .ops
        .values()
        .filter(|o| !snap_final_a.ops.contains_key(&o.op_id))
        .cloned()
        .collect();
    revive_ops.sort_by_key(|o| o.op_id);
    let base_seq = mobile.last_seq;
    for (idx, op) in revive_ops.iter().enumerate() {
        let row = RemoteEnvelopeRow {
            seq: base_seq + (idx as i64) + 1,
            op_id: op.op_id,
            key_id: op.key_id,
            device_id: op.device_id.clone(),
            created_at: op.created_at_ms,
            envelope: op.envelope.clone(),
        };
        mobile.apply_tail_envelope(&row, &store_a.smks).unwrap();
    }
    let mobile_gamma_revived = mobile
        .materialize_buffer(BufferId::parse(&gamma.id).unwrap(), &store_a.smks)
        .unwrap();
    assert_eq!(mobile_gamma_revived.state, BlockState::Active);
    assert_eq!(mobile_gamma_revived.name, "gamma");
    assert_eq!(mobile_gamma_revived.position, moved_gamma.position);

    drop(store_a);
    drop(store_b);
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn delete_buffer_refuses_last_active_and_trash_restore_revives_parent_buffer_tier1_and_tier2() {
    use mynote_core::ids::VkekKid;
    use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};

    let dir = temp_dir("buf_safe_del_restore");
    let mut store = LocalStore::open(&dir).unwrap();

    // 1. Deleting the sole remaining active buffer ("scratch") is refused.
    let scratch = store.list_buffers().unwrap().into_iter().next().unwrap();
    let err = store.delete_buffer(&scratch.id, "human").unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(store.list_buffers().unwrap().len(), 1);

    // 2. Setup Vault header + create "notes" buffer containing 1 Tier 1 block and 1 Tier 2 locked block.
    let rpk = store.recovery_pk().unwrap();
    let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(1_795_910_000_000, [0x21; 10]));
    let hdr = create_vault_header(
        b"vault-pass-125",
        &rpk,
        vkek_kid,
        &[0x31; 32],
        [0x12; 16],
        [0x34; 24],
        [0x45; 32],
        [0x56; 24],
        1_795_910_000_000,
    )
    .unwrap();
    store
        .put_vault_header(1, &rmp_serde::to_vec_named(&hdr).unwrap())
        .unwrap();
    let unlocked = unlock_vault_with_passphrase(b"vault-pass-125", &hdr).unwrap();

    let notes = store.create_buffer("notes", None, "human").unwrap();
    let orig_notes_pos = notes.position.clone();
    let t1 = store
        .add_block(
            &notes.id,
            "plain note in notes",
            Some("text"),
            None,
            "human",
            None,
        )
        .unwrap();
    let t2_blk_id = BlockId::from_ulid(Ulid::from_parts(1_795_910_001_000, [0xA1; 10]));
    let t2_op1 = OpId::from_ulid(Ulid::from_parts(1_795_910_001_001, [0xA2; 10]));
    let t2_kid = KeyId::from_ulid(Ulid::from_parts(1_795_910_001_002, [0xA3; 10]));
    let t2_bdek = Zeroizing::new([0x7A; 32]);
    let t2_mnb1 = encrypt_mnb1(
        t2_blk_id.as_bytes(),
        t2_op1,
        t2_kid,
        &t2_bdek,
        "locked secret in notes",
        [0x8B; 24],
    )
    .unwrap();
    let t2_mnw1 = unlocked
        .wrap_bdek(t2_kid, t2_blk_id, &t2_bdek, [0x9C; 24])
        .unwrap();
    store
        .add_tier2_block(
            &t2_blk_id.to_string(),
            Tier2OpInput {
                op_id: &t2_op1.to_string(),
                key_id: &t2_kid.to_string(),
                mnb1: &t2_mnb1,
                mnw1: Some(&t2_mnw1),
            },
            &notes.id,
            "text",
            None,
            Some("secret hint"),
            "human",
        )
        .unwrap();

    let notes_before = store
        .list_buffers()
        .unwrap()
        .into_iter()
        .find(|b| b.id == notes.id)
        .unwrap();
    assert_eq!(notes_before.block_count, Some(2));

    // 3. Delete "notes" -> both blocks and buffer move to TRASHED, buffer key gets pending shred mark.
    let deleted = store.delete_buffer(&notes.id, "human").unwrap();
    assert_eq!(deleted.block_count, Some(0));
    let notes_key_id: String = store
        .conn
        .query_row("SELECT key_id FROM buffers WHERE id = ?1", [&notes.id], |r| {
            r.get(0)
        })
        .unwrap();
    let active_buf_marks_before: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM shred_marks WHERE key_id = ?1 AND state IN ('pending_confirm', 'scheduled')",
                [&notes_key_id],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(active_buf_marks_before, 1);

    // Now "scratch" is again the last active buffer -> deletion refused.
    assert_eq!(
        store.delete_buffer(&scratch.id, "human").unwrap_err().code(),
        ErrorCode::InvalidArgument
    );

    // 4. Restore Tier 1 block -> automatically revives "notes" with original name & position and cancels shred mark!
    let restored_t1 = store.restore_trash(&t1.block_id, "human").unwrap();
    assert_eq!(restored_t1.buffer_id, notes.id);
    let revived_notes = store
        .list_buffers()
        .unwrap()
        .into_iter()
        .find(|b| b.id == notes.id)
        .expect("notes buffer must be revived to ACTIVE");
    assert_eq!(revived_notes.name, "notes");
    assert_eq!(revived_notes.position, orig_notes_pos);
    assert_eq!(revived_notes.block_count, Some(1));
    let active_buf_marks_after: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM shred_marks WHERE key_id = ?1 AND state IN ('pending_confirm', 'scheduled')",
                [&notes_key_id],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(active_buf_marks_after, 0);

    // 5. Delete "notes" again, then restore Tier 2 locked block -> also revives "notes"!
    store.delete_buffer(&notes.id, "human").unwrap();
    assert!(store.list_buffers().unwrap().iter().all(|b| b.id != notes.id));
    let t2_op2 = OpId::from_ulid(Ulid::from_parts(1_795_910_002_000, [0xA4; 10]));
    let t2_mnb1_2 = encrypt_mnb1(
        t2_blk_id.as_bytes(),
        t2_op2,
        t2_kid,
        &t2_bdek,
        "locked secret in notes",
        [0x8D; 24],
    )
    .unwrap();
    let restored_t2 = store
        .restore_trash_tier2(
            &t2_blk_id.to_string(),
            Tier2OpInput {
                op_id: &t2_op2.to_string(),
                key_id: &t2_kid.to_string(),
                mnb1: &t2_mnb1_2,
                mnw1: None,
            },
            "human",
        )
        .unwrap();
    assert_eq!(restored_t2.buffer_id, notes.id);
    let revived_notes_2 = store
        .list_buffers()
        .unwrap()
        .into_iter()
        .find(|b| b.id == notes.id)
        .expect("notes buffer must be revived by restore_trash_tier2");
    assert_eq!(revived_notes_2.name, "notes");
    assert_eq!(revived_notes_2.position, orig_notes_pos);
    assert_eq!(revived_notes_2.block_count, Some(1));
    assert!(store.get_block(&t2_blk_id.to_string()).unwrap().is_locked);

    // 6. Shred ONLY "notes" buffer key (leaving t1 block trashed & unshredded) -> restoring t1 rehomes into "scratch"!
    store.delete_buffer(&notes.id, "human").unwrap();
    let notes_kid = KeyId::parse(&notes_key_id).unwrap();
    store
        .apply_store_mutations(&[StoreMutation::ExecuteShred { key_id: notes_kid }])
        .unwrap();
    let notes_shred_state: String = store
        .conn
        .query_row("SELECT state FROM buffers WHERE id = ?1", [&notes.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(notes_shred_state, "SHREDDED");

    let rehomed = store.restore_trash(&t1.block_id, "human").unwrap();
    assert_eq!(rehomed.buffer_id, scratch.id);
    let scratch_after = store
        .list_buffers()
        .unwrap()
        .into_iter()
        .find(|b| b.id == scratch.id)
        .unwrap();
    assert_eq!(scratch_after.block_count, Some(1));

    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn confirm_pending_collects_deleted_buffer_and_retired_active_block_keys() {
    use mynote_core::ids::MarkId;
    use mynote_core::model::ShredMarkRow;
    use mynote_core::sync::AckedOp;
    use mynote_core::vault::T_GRACE_DEFAULT_MS;

    let dir = temp_dir("confirm_pending_all_entities");
    let mut store = LocalStore::open(&dir).unwrap();

    let extra_buf = store.create_buffer("ephemeral-nb", None, "human").unwrap();
    let buf_key_str: String = store
        .conn
        .query_row("SELECT key_id FROM buffers WHERE id = ?1", [&extra_buf.id], |r| {
            r.get(0)
        })
        .unwrap();
    let buf_kid = KeyId::parse(&buf_key_str).unwrap();
    store.delete_buffer(&extra_buf.id, "human").unwrap();

    let trashed_blk = store
        .add_block("scratch", "deleted block", Some("text"), None, "human", None)
        .unwrap();
    let trashed_blk_kid = store
        .collect_entity_unshredded_key_ids(EntityType::Block, &trashed_blk.block_id)
        .unwrap()[0];
    let _ = store
        .delete_block(&trashed_blk.block_id, Some(&trashed_blk.head_op_ids), "human")
        .unwrap();

    let active_blk = store
        .add_block("scratch", "v1 plaintext", Some("text"), None, "human", None)
        .unwrap();
    let (purge_receipt, retired_keys) = store
        .purge_block_history(
            &active_blk.block_id,
            Some(&active_blk.head_op_ids),
            None,
            T_GRACE_DEFAULT_MS,
            "human",
        )
        .unwrap();
    assert_eq!(retired_keys.len(), 1);
    let retired_active_kid = retired_keys[0];
    let live_active_kid = store
        .collect_entity_unshredded_key_ids(EntityType::Block, &active_blk.block_id)
        .unwrap()
        .into_iter()
        .find(|k| *k != retired_active_kid)
        .expect("active block must have a live current key");
    store
        .apply_store_mutations(&[StoreMutation::MarkOpsSynced {
            epoch: JournalEpoch::from_random_bytes([0x55; 16]),
            acked: vec![AckedOp {
                op_id: OpId::parse(&purge_receipt.op_id).unwrap(),
                seq: 10,
            }],
        }])
        .unwrap();

    let now = 1_796_086_800_000_i64;
    for (idx, kid) in [buf_kid, trashed_blk_kid, retired_active_kid, live_active_kid]
        .into_iter()
        .enumerate()
    {
        store
            .apply_store_mutations(&[StoreMutation::UpsertShredMark(ShredMarkRow {
                mark_id: MarkId::from_ulid(Ulid::from_parts(
                    (now + idx as i64) as u64,
                    [0xC0 + idx as u8; 10],
                )),
                key_id: kid,
                seen_seq: 1,
                requested_by: store.device_id().clone(),
                requested_at_ms: now + idx as i64,
                grace_ms: T_GRACE_DEFAULT_MS,
                not_before_ms: None,
                state: ShredMarkState::PendingConfirm,
                confirmed_at_ms: None,
                cancelled_by: None,
                executed_at_ms: None,
            })])
            .unwrap();
    }

    let collected = store.collect_trash_action_keys("confirm_pending", None).unwrap();
    let expected_keys: std::collections::BTreeSet<KeyId> = [buf_kid, trashed_blk_kid, retired_active_kid]
        .into_iter()
        .collect();
    let actual_keys: std::collections::BTreeSet<KeyId> = collected.key_ids.into_iter().collect();
    assert_eq!(actual_keys, expected_keys);
    assert_eq!(collected.block_ids, vec![trashed_blk.block_id.clone()]);
    assert_eq!(collected.earliest_not_before_ms, None);

    let st = store.sync_status().unwrap();
    assert_eq!(st.trash.pending_confirm_count, 3);

    let exp = store.collect_trash_action_keys("expedite", None).unwrap();
    assert!(exp.key_ids.is_empty());

    let scoped = store
        .collect_trash_action_keys(
            "confirm_pending",
            Some(std::slice::from_ref(&trashed_blk.block_id)),
        )
        .unwrap();
    assert_eq!(scoped.key_ids, vec![trashed_blk_kid]);

    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}
