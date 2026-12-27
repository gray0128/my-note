use mynote_core::error::ErrorCode;
use mynote_core::ids::{SmkKid, Ulid};
use mynote_core::share::{
    decode_share_config_material, encode_share_config_material, merge_share_state_plaintexts,
    seal_share_config_material, seal_share_state_material, unseal_share_config_material,
    unseal_share_state_material, unseal_share_state_material_with_keyring, ShareConfigPlaintextV1,
    ShareDriverKind, ShareLifecycleStatus, ShareProtectionMode, ShareStatePlaintextV1, ShareStorageBackend,
    SyncedBlockShareV1, SyncedShareTargetV1,
};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

fn sample_target(id: &str, ts: i64) -> SyncedShareTargetV1 {
    SyncedShareTargetV1 {
        profile_id: id.to_string(),
        driver_kind: ShareDriverKind::CloudflareShare,
        label: "Personal Share".to_string(),
        endpoint: "https://share.example.com".to_string(),
        storage_backend: ShareStorageBackend::CfR2,
        api_token: Some("tok-publish-secret".to_string()),
        is_default: true,
        updated_at_ms: ts,
    }
}

fn sample_share(
    id: &str,
    status: ShareLifecycleStatus,
    revision: u32,
    updated_at_ms: i64,
    manage_token: Option<&str>,
    master_key: Option<&str>,
) -> SyncedBlockShareV1 {
    SyncedBlockShareV1 {
        share_id: id.to_string(),
        block_id: "01BLK1".to_string(),
        buffer_id: "01BUF1".to_string(),
        lang: "markdown".to_string(),
        title_preview: "Secret Share Title".to_string(),
        protection_mode: ShareProtectionMode::SecretLink,
        driver_kind: ShareDriverKind::CloudflareShare,
        profile_id: "cf-default".to_string(),
        public_url: format!("https://share.example.com/s/{id}"),
        storage_backend: "cf_r2".to_string(),
        object_key: format!("shares/blobs/{id}.bin"),
        revision,
        theme: "auto".to_string(),
        server_enforced_ttl: true,
        max_views: None,
        created_at_ms: 1_000,
        updated_at_ms,
        expires_at_ms: Some(9_000_000),
        revoked_at_ms: matches!(
            status,
            ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
        )
        .then_some(updated_at_ms),
        status,
        revocation_json: format!(r#"{{"share_id":"{id}","endpoint":"https://share.example.com"}}"#),
        content_sha256: "deadbeef".to_string(),
        manage_token: manage_token.map(str::to_string),
        master_key_b64u: master_key.map(str::to_string),
    }
}

#[test]
fn share_state_roundtrip_wire_compat_and_secret_scrubbing() {
    let kid_v1 = SmkKid::from_ulid(Ulid::from_parts(1_700_000_000_000, [1u8; 10]));
    let kid_v2 = SmkKid::from_ulid(Ulid::from_parts(1_700_000_100_000, [2u8; 10]));
    let smk_v1 = [0x11u8; 32];
    let smk_v2 = [0x22u8; 32];

    let state = ShareStatePlaintextV1 {
        v: 1,
        targets: vec![sample_target("cf-default", 1_000)],
        deleted: BTreeMap::new(),
        shares: vec![
            sample_share(
                "sh_live",
                ShareLifecycleStatus::Active,
                2,
                2_000,
                Some("mtok-secret-123"),
                Some("mkey-secret-456"),
            ),
            // Terminal status must have its secrets stripped even if caller passed them.
            sample_share(
                "sh_rev",
                ShareLifecycleStatus::Revoked,
                2,
                3_000,
                Some("should-be-stripped-tok"),
                Some("should-be-stripped-key"),
            ),
        ],
        deleted_shares: BTreeMap::from([("sh_gone".to_string(), 4_000)]),
    };

    let mat = seal_share_state_material(kid_v1, &smk_v1, 1, &state, [0x77u8; 24]).unwrap();
    let encoded = encode_share_config_material(&mat).unwrap();
    for secret in [
        b"share.example.com".as_slice(),
        b"Secret Share Title".as_slice(),
        b"mtok-secret-123".as_slice(),
        b"mkey-secret-456".as_slice(),
        b"should-be-stripped-tok".as_slice(),
    ] {
        assert!(
            !encoded.windows(secret.len()).any(|w| w == secret),
            "MNSC blob leaked plaintext {:?}",
            String::from_utf8_lossy(secret)
        );
    }

    let decoded = decode_share_config_material(&encoded).unwrap();
    let unsealed = unseal_share_state_material(&decoded, &smk_v1).unwrap();
    assert_eq!(unsealed.shares.len(), 2);
    let live = unsealed.shares.iter().find(|s| s.share_id == "sh_live").unwrap();
    assert_eq!(live.manage_token.as_deref(), Some("mtok-secret-123"));
    assert_eq!(live.master_key_b64u.as_deref(), Some("mkey-secret-456"));
    let rev = unsealed.shares.iter().find(|s| s.share_id == "sh_rev").unwrap();
    assert!(rev.manage_token.is_none());
    assert!(rev.master_key_b64u.is_none());

    // Backward compat: new ShareStatePlaintextV1 blob decodes cleanly as legacy target-only ShareConfigPlaintextV1.
    let legacy_view = unseal_share_config_material(&decoded, &smk_v1).unwrap();
    assert_eq!(legacy_view.targets.len(), 1);
    assert_eq!(legacy_view.targets[0].profile_id, "cf-default");

    // Forward compat: legacy target-only MNSC blob decodes cleanly as ShareStatePlaintextV1 with empty shares.
    let legacy_pt = ShareConfigPlaintextV1 {
        v: 1,
        targets: vec![sample_target("cf-default", 500)],
        deleted: BTreeMap::new(),
    };
    let legacy_mat = seal_share_config_material(kid_v1, &smk_v1, 2, &legacy_pt, [0x55u8; 24]).unwrap();
    let upgraded = unseal_share_state_material(&legacy_mat, &smk_v1).unwrap();
    assert_eq!(upgraded.targets.len(), 1);
    assert!(upgraded.shares.is_empty());
    assert!(upgraded.deleted_shares.is_empty());

    // Keyring lookup & tamper rejection.
    let smks = BTreeMap::from([(kid_v1, Zeroizing::new(smk_v1)), (kid_v2, Zeroizing::new(smk_v2))]);
    assert_eq!(
        unseal_share_state_material_with_keyring(&decoded, &smks).unwrap(),
        unsealed
    );
    let mut bad_gen = decoded.clone();
    bad_gen.gen = 99;
    assert_eq!(
        unseal_share_state_material(&bad_gen, &smk_v1).unwrap_err().code(),
        ErrorCode::IntegrityError
    );

    // Reject `#k=` fragment in public_url on seal.
    let mut bad_state = state.clone();
    bad_state.shares[0].public_url.push_str("#k=leaked");
    assert_eq!(
        seal_share_state_material(kid_v1, &smk_v1, 1, &bad_state, [0x12u8; 24])
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn merge_share_state_is_commutative_associative_idempotent_and_monotonic() {
    let s1_a = sample_share("sh1", ShareLifecycleStatus::Active, 1, 100, Some("mt1"), None);
    let s1_b = sample_share("sh1", ShareLifecycleStatus::Active, 1, 100, None, Some("mk1"));
    let s1_c = sample_share(
        "sh1",
        ShareLifecycleStatus::Active,
        2,
        200,
        Some("mt1"),
        Some("mk1"),
    );

    let s2_a = sample_share(
        "sh2",
        ShareLifecycleStatus::Active,
        1,
        100,
        Some("mt2"),
        Some("mk2"),
    );
    let s2_b = sample_share("sh2", ShareLifecycleStatus::Revoking, 1, 150, Some("mt2"), None);
    let s2_c = sample_share("sh2", ShareLifecycleStatus::Revoked, 1, 200, None, None);

    let s3_live = sample_share("sh3", ShareLifecycleStatus::Revoked, 1, 120, None, None);

    let a = ShareStatePlaintextV1 {
        v: 1,
        targets: vec![sample_target("cf-default", 100)],
        deleted: BTreeMap::new(),
        shares: vec![s1_a, s2_a, s3_live],
        deleted_shares: BTreeMap::new(),
    };
    let b = ShareStatePlaintextV1 {
        v: 1,
        targets: vec![sample_target("cf-default", 100)],
        deleted: BTreeMap::new(),
        shares: vec![s1_b, s2_b],
        deleted_shares: BTreeMap::from([("sh3".to_string(), 130)]),
    };
    let c = ShareStatePlaintextV1 {
        v: 1,
        targets: vec![sample_target("cf-default", 100)],
        deleted: BTreeMap::new(),
        shares: vec![s1_c, s2_c],
        deleted_shares: BTreeMap::new(),
    };

    // Commutativity.
    let ab = merge_share_state_plaintexts(&a, &b);
    let ba = merge_share_state_plaintexts(&b, &a);
    assert_eq!(ab, ba);
    // Secret fill-in on tie for active sh1.
    let ab_s1 = ab.shares.iter().find(|s| s.share_id == "sh1").unwrap();
    assert_eq!(ab_s1.manage_token.as_deref(), Some("mt1"));
    assert_eq!(ab_s1.master_key_b64u.as_deref(), Some("mk1"));
    // Revoking beats Active and preserves master_key_b64u.
    let ab_s2 = ab.shares.iter().find(|s| s.share_id == "sh2").unwrap();
    assert_eq!(ab_s2.status, ShareLifecycleStatus::Revoking);
    assert_eq!(ab_s2.master_key_b64u.as_deref(), Some("mk2"));
    // Tombstone deletes Revoked sh3.
    assert!(!ab.shares.iter().any(|s| s.share_id == "sh3"));
    assert_eq!(ab.deleted_shares.get("sh3"), Some(&130));

    // Associativity & idempotence.
    let ab_c = merge_share_state_plaintexts(&ab, &c);
    let a_bc = merge_share_state_plaintexts(&a, &merge_share_state_plaintexts(&b, &c));
    assert_eq!(ab_c, a_bc);
    assert_eq!(merge_share_state_plaintexts(&ab_c, &ab_c), ab_c);

    // Final sh1 is v2; final sh2 is Revoked with all secrets scrubbed.
    let final_s1 = ab_c.shares.iter().find(|s| s.share_id == "sh1").unwrap();
    assert_eq!(final_s1.revision, 2);
    let final_s2 = ab_c.shares.iter().find(|s| s.share_id == "sh2").unwrap();
    assert_eq!(final_s2.status, ShareLifecycleStatus::Revoked);
    assert!(final_s2.manage_token.is_none());
    assert!(final_s2.master_key_b64u.is_none());
}
