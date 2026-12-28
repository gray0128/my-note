use mynote_core::crypto::encrypt_mnb1;
use mynote_core::error::ErrorCode;
use mynote_core::ids::{BlockId, KeyId, MonotonicUlidGen, OpId, Ulid, VkekKid};
use mynote_core::sync::StoreMutation;
use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};
use mynote_store::{LocalStore, Tier2OpInput};
use rusqlite::Connection;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_store_move_{tag}_{ts}"));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn ids_in(store: &LocalStore, buf: &str) -> Vec<String> {
    store
        .list_blocks(Some(buf), 100)
        .unwrap()
        .into_iter()
        .map(|b| b.id)
        .collect()
}

fn buf_count(store: &LocalStore, name: &str) -> usize {
    store
        .list_buffers()
        .unwrap()
        .into_iter()
        .find(|b| b.name == name)
        .and_then(|b| b.block_count)
        .expect("buffer block_count")
}

#[test]
fn same_buffer_reorder_covers_first_middle_last_and_rejects_invalid_anchors() {
    let dir = temp_dir("reorder");
    let mut store = LocalStore::open(&dir).unwrap();
    let a = store
        .add_block("scratch", "alpha", Some("markdown"), None, "human", None)
        .unwrap();
    let b = store
        .add_block("scratch", "beta", Some("markdown"), None, "human", None)
        .unwrap();
    let c = store
        .add_block("scratch", "gamma", Some("markdown"), None, "human", None)
        .unwrap();
    assert_eq!(
        ids_in(&store, "scratch"),
        vec![a.block_id.clone(), b.block_id.clone(), c.block_id.clone()]
    );

    // Move first -> middle (after b)
    store
        .move_block(&a.block_id, None, Some(&b.block_id), None, None, "human")
        .unwrap();
    assert_eq!(
        ids_in(&store, "scratch"),
        vec![b.block_id.clone(), a.block_id.clone(), c.block_id.clone()]
    );

    // Move last -> first (before b)
    store
        .move_block(&c.block_id, None, None, Some(&b.block_id), None, "human")
        .unwrap();
    assert_eq!(
        ids_in(&store, "scratch"),
        vec![c.block_id.clone(), b.block_id.clone(), a.block_id.clone()]
    );

    // Move middle (b) -> last (after a)
    store
        .move_block(&b.block_id, None, Some(&a.block_id), None, None, "human")
        .unwrap();
    assert_eq!(
        ids_in(&store, "scratch"),
        vec![c.block_id.clone(), a.block_id.clone(), b.block_id.clone()]
    );

    // Self-anchor rejected
    let err = store
        .move_block(&a.block_id, None, Some(&a.block_id), None, None, "human")
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    let err = store
        .move_block(&a.block_id, None, None, Some(&a.block_id), None, "human")
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);

    // Conflicting after_id + before_id rejected
    let err = store
        .move_block(
            &a.block_id,
            None,
            Some(&c.block_id),
            Some(&b.block_id),
            None,
            "human",
        )
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);

    // Idempotent no-op same-buffer move writes 0 new sync_ops
    let conn = Connection::open(dir.join("mynote.db")).unwrap();
    let ops_before: i64 = conn
        .query_row("SELECT COUNT(*) FROM sync_ops", [], |r| r.get(0))
        .unwrap();
    let noop = store
        .move_block(&a.block_id, Some("scratch"), None, None, None, "human")
        .unwrap();
    assert_eq!(noop.idempotent_replay, Some(true));
    let ops_after: i64 = conn
        .query_row("SELECT COUNT(*) FROM sync_ops", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ops_before, ops_after, "no-op move must not emit sync_ops");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cross_buffer_move_updates_counts_mirror_fts_and_preserves_tier2_isolation() {
    let dir = temp_dir("cross_buf");
    let mut store = LocalStore::open(&dir).unwrap();
    let target = store.create_buffer("projects", None, "human").unwrap();

    let t1 = store
        .add_block(
            "scratch",
            "UNIQUE_CROSS_BUF_TOKEN",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .unwrap();

    // Add a Tier 2 locked block in scratch
    let rpk = store.recovery_pk().unwrap();
    let vkid = VkekKid::from_ulid(Ulid::from_parts(1_720_000_000_000, [0x11; 10]));
    let vh = create_vault_header(
        b"move-vault-pass",
        &rpk,
        vkid,
        &[0x77; 32],
        [0x12; 16],
        [0x13; 24],
        [0x14; 32],
        [0x15; 24],
        1_720_000_000_000,
    )
    .unwrap();
    let unlocked = unlock_vault_with_passphrase(b"move-vault-pass", &vh).unwrap();
    store
        .put_vault_header(vh.updated_at_ms, &rmp_serde::to_vec_named(&vh).unwrap())
        .unwrap();

    let mut ugen = MonotonicUlidGen::new();
    let t2_blk = BlockId::from_ulid(ugen.next(1_795_600_100_000, [0x21; 10]));
    let t2_op = OpId::from_ulid(ugen.next(1_795_600_100_001, [0x22; 10]));
    let t2_kid = KeyId::from_ulid(ugen.next(1_795_600_100_002, [0x23; 10]));
    let t2_bdek = Zeroizing::new([0x88; 32]);
    let t2_mnb1 = encrypt_mnb1(
        t2_blk.as_bytes(),
        t2_op,
        t2_kid,
        &t2_bdek,
        "TOP_SECRET_TIER2_MOVE_PAYLOAD",
        [0x24; 24],
    )
    .unwrap();
    let t2_mnw1 = unlocked.wrap_bdek(t2_kid, t2_blk, &t2_bdek, [0x25; 24]).unwrap();
    let t2 = store
        .add_tier2_block(
            &t2_blk.to_string(),
            Tier2OpInput {
                op_id: &t2_op.to_string(),
                key_id: &t2_kid.to_string(),
                mnb1: &t2_mnb1,
                mnw1: Some(&t2_mnw1),
            },
            "scratch",
            "markdown",
            None,
            Some("Vault hint"),
            "human",
        )
        .unwrap();

    assert_eq!(buf_count(&store, "scratch"), 2);
    assert_eq!(buf_count(&store, "projects"), 0);

    // Move Tier 1 block to projects
    store
        .move_block(&t1.block_id, Some(&target.id), None, None, None, "human")
        .unwrap();
    assert_eq!(buf_count(&store, "scratch"), 1);
    assert_eq!(buf_count(&store, "projects"), 1);
    assert_eq!(ids_in(&store, "projects"), vec![t1.block_id.clone()]);
    assert_eq!(
        store
            .search_blocks("UNIQUE_CROSS_BUF_TOKEN", Some(&target.id), 10)
            .unwrap()
            .len(),
        1
    );
    let mirror_proj = std::fs::read_to_string(dir.join("mirror/projects.md")).unwrap();
    let mirror_scratch = std::fs::read_to_string(dir.join("mirror/scratch.md")).unwrap();
    assert!(mirror_proj.contains("UNIQUE_CROSS_BUF_TOKEN"));
    assert!(!mirror_scratch.contains("UNIQUE_CROSS_BUF_TOKEN"));

    // Move locked Tier 2 block to projects before t1 (zero plaintext in daemon/FTS/mirror)
    let moved_t2 = store
        .move_block(
            &t2.block_id,
            Some(&target.id),
            None,
            Some(&t1.block_id),
            None,
            "human",
        )
        .unwrap();
    assert_eq!(moved_t2.buffer_id, target.id);
    assert_eq!(buf_count(&store, "scratch"), 0);
    assert_eq!(buf_count(&store, "projects"), 2);
    assert_eq!(
        ids_in(&store, "projects"),
        vec![t2.block_id.clone(), t1.block_id.clone()]
    );
    let t2_detail = store.get_block(&t2.block_id).unwrap();
    assert!(t2_detail.is_locked);
    assert!(t2_detail.content.is_none());
    assert!(store
        .search_blocks("TOP_SECRET_TIER2_MOVE_PAYLOAD", None, 10)
        .unwrap()
        .is_empty());
    let mirror_proj = std::fs::read_to_string(dir.join("mirror/projects.md")).unwrap();
    assert!(mirror_proj.contains("LOCKED BLOCK"));
    assert!(!mirror_proj.contains("TOP_SECRET_TIER2_MOVE_PAYLOAD"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn equal_position_neighbors_still_accept_insertions_without_rebalancing() {
    let dir = temp_dir("equal_pos");
    let mut store = LocalStore::open(&dir).unwrap();
    let a = store
        .add_block("scratch", "a", Some("markdown"), None, "human", None)
        .unwrap();
    let b = store
        .add_block("scratch", "b", Some("markdown"), None, "human", None)
        .unwrap();
    let c = store
        .add_block("scratch", "c", Some("markdown"), None, "human", None)
        .unwrap();

    // Force a and b to share the exact same position string to simulate concurrent offline insertion.
    let conn = Connection::open(dir.join("mynote.db")).unwrap();
    conn.execute(
        "UPDATE blocks SET position = 'V1111' WHERE id IN (?1, ?2)",
        [&a.block_id, &b.block_id],
    )
    .unwrap();
    conn.execute(
        "UPDATE blocks SET position = 'Z9999' WHERE id = ?1",
        [&c.block_id],
    )
    .unwrap();
    drop(conn);

    // Inserting c after a (whose next row b shares position 'V1111') must scan forward past the tie.
    store
        .move_block(&c.block_id, None, Some(&a.block_id), None, None, "human")
        .unwrap();
    let list_after = store.list_blocks(Some("scratch"), 10).unwrap();
    assert_eq!(list_after.len(), 3);
    assert!(list_after[2].position.as_str() > "V1111");

    // Re-tie a and b, then move c before b (whose prev row a shares position 'V1111').
    let conn = Connection::open(dir.join("mynote.db")).unwrap();
    conn.execute(
        "UPDATE blocks SET position = 'Z9999' WHERE id = ?1",
        [&c.block_id],
    )
    .unwrap();
    drop(conn);
    store
        .move_block(&c.block_id, None, None, Some(&b.block_id), None, "human")
        .unwrap();
    let list_before = store.list_blocks(Some("scratch"), 10).unwrap();
    assert_eq!(list_before.len(), 3);
    assert_eq!(list_before[0].id, c.block_id);
    assert!(list_before[0].position.as_str() < "V1111");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_store_mutations_sets_buffer_counts_changed_only_on_membership_or_state_change() {
    let dir_a = temp_dir("apply_counts_a");
    let dir_b = temp_dir("apply_counts_b");
    let mut store_a = LocalStore::open(&dir_a).unwrap();
    let target = store_a.create_buffer("target", None, "human").unwrap();
    drop(store_a);

    // Clone A -> B so both share identical SMK, keys, and buffers ("scratch" + "target").
    let copy_dir = |src: &std::path::Path, dst: &std::path::Path| {
        std::fs::create_dir_all(dst).unwrap();
        for name in ["mynote.db", "smk_keyring.local.json", "keys"] {
            let s = src.join(name);
            let d = dst.join(name);
            if s.is_dir() {
                std::fs::create_dir_all(&d).unwrap();
                for ent in std::fs::read_dir(&s).unwrap().flatten() {
                    let _ = std::fs::copy(ent.path(), d.join(ent.file_name()));
                }
            } else if s.exists() {
                std::fs::copy(&s, &d).unwrap();
            }
        }
    };
    copy_dir(&dir_a, &dir_b);

    let mut store_a = LocalStore::open(&dir_a).unwrap();
    let mut store_b = LocalStore::open(&dir_b).unwrap();

    let delta_mutations = |src: &LocalStore, dst: &LocalStore| -> Vec<StoreMutation> {
        let snap_src = src.export_engine_snapshot().unwrap();
        let snap_dst = dst.export_engine_snapshot().unwrap();
        let mut muts = Vec::new();
        for (kid, rec) in snap_src.keys.records {
            if !snap_dst.keys.records.contains_key(&kid) {
                muts.push(StoreMutation::UpsertBlockKey(rec));
            }
        }
        for (oid, op) in snap_src.ops {
            if !snap_dst.ops.contains_key(&oid) {
                muts.push(StoreMutation::AppendOp(op));
            }
        }
        muts
    };

    // 1. Remote block CREATE -> true
    let b1 = store_a
        .add_block("scratch", "one", Some("markdown"), None, "human", None)
        .unwrap();
    let b2 = store_a
        .add_block("scratch", "two", Some("markdown"), None, "human", None)
        .unwrap();
    let s_create = store_b
        .apply_store_mutations(&delta_mutations(&store_a, &store_b))
        .unwrap();
    assert!(s_create.buffer_counts_changed);
    assert_eq!(buf_count(&store_b, "scratch"), 2);
    assert_eq!(buf_count(&store_b, "target"), 0);

    // 2. Remote text UPDATE -> false
    store_a
        .update_block(&b1.block_id, "one edited", &b1.head_op_ids, false, "human")
        .unwrap();
    let s_update = store_b
        .apply_store_mutations(&delta_mutations(&store_a, &store_b))
        .unwrap();
    assert!(!s_update.buffer_counts_changed);

    // 3. Remote same-buffer reorder SET_META -> false
    store_a
        .move_block(&b2.block_id, None, None, Some(&b1.block_id), None, "human")
        .unwrap();
    let s_reorder = store_b
        .apply_store_mutations(&delta_mutations(&store_a, &store_b))
        .unwrap();
    assert!(!s_reorder.buffer_counts_changed);
    assert_eq!(
        ids_in(&store_b, "scratch"),
        vec![b2.block_id.clone(), b1.block_id.clone()]
    );

    // 4. Remote cross-buffer move SET_META -> true
    store_a
        .move_block(&b1.block_id, Some(&target.id), None, None, None, "human")
        .unwrap();
    let s_move = store_b
        .apply_store_mutations(&delta_mutations(&store_a, &store_b))
        .unwrap();
    assert!(s_move.buffer_counts_changed);
    assert_eq!(buf_count(&store_b, "scratch"), 1);
    assert_eq!(buf_count(&store_b, "target"), 1);

    // 5. Remote DELETE (Active -> Trashed) -> true
    store_a.delete_block(&b2.block_id, None, "human").unwrap();
    let s_del = store_b
        .apply_store_mutations(&delta_mutations(&store_a, &store_b))
        .unwrap();
    assert!(s_del.buffer_counts_changed);
    assert_eq!(buf_count(&store_b, "scratch"), 0);
    assert_eq!(buf_count(&store_b, "target"), 1);

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
