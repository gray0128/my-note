use mynote_core::error::ErrorCode;
use mynote_core::ids::{SmkKid, Ulid};
use mynote_core::share::{
    decode_share_config_material, decode_share_setup_code, encode_share_config_material,
    encode_share_setup_code, merge_share_config_plaintexts, seal_share_config_material,
    unseal_share_config_material, unseal_share_config_material_with_keyring, ShareConfigPlaintextV1,
    ShareDriverKind, ShareSetupCodeV1, ShareStorageBackend, SyncedShareTargetV1, SHARE_SETUP_CODE_PREFIX,
};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

fn sample_target(
    id: &str,
    endpoint: &str,
    token: Option<&str>,
    is_default: bool,
    ts: i64,
) -> SyncedShareTargetV1 {
    SyncedShareTargetV1 {
        profile_id: id.to_string(),
        driver_kind: ShareDriverKind::CloudflareShare,
        label: format!("Label {id}"),
        endpoint: endpoint.to_string(),
        storage_backend: ShareStorageBackend::CfR2,
        api_token: token.map(str::to_string),
        is_default,
        updated_at_ms: ts,
    }
}

#[test]
fn mnsc_seal_unseal_roundtrip_aad_tamper_and_smk_rotation() {
    let kid_v1 = SmkKid::from_ulid(Ulid::from_parts(1_700_000_000_000, [1u8; 10]));
    let kid_v2 = SmkKid::from_ulid(Ulid::from_parts(1_700_000_100_000, [2u8; 10]));
    let smk_v1 = [0x11u8; 32];
    let smk_v2 = [0x22u8; 32];

    let pt = ShareConfigPlaintextV1 {
        v: 1,
        targets: vec![sample_target(
            "cf-default",
            "https://share.example.com",
            Some("super-secret-publish-token-123456"),
            true,
            1_000,
        )],
        deleted: BTreeMap::new(),
    };

    let mat = seal_share_config_material(kid_v1, &smk_v1, 1, &pt, [0x42u8; 24]).unwrap();
    let encoded = encode_share_config_material(&mat).unwrap();
    assert!(
        !encoded
            .windows(b"share.example.com".len())
            .any(|w| w == b"share.example.com"),
        "MNSC blob must never leak plaintext endpoint"
    );
    assert!(
        !encoded
            .windows(b"super-secret".len())
            .any(|w| w == b"super-secret"),
        "MNSC blob must never leak plaintext publish token"
    );

    let decoded = decode_share_config_material(&encoded).unwrap();
    assert_eq!(unseal_share_config_material(&decoded, &smk_v1).unwrap(), pt);

    // Wrong SMK fails AEAD.
    assert_eq!(
        unseal_share_config_material(&decoded, &smk_v2)
            .unwrap_err()
            .code(),
        ErrorCode::IntegrityError
    );

    // Tampered generation breaks AAD.
    let mut bad_gen = decoded.clone();
    bad_gen.gen = 2;
    assert_eq!(
        unseal_share_config_material(&bad_gen, &smk_v1)
            .unwrap_err()
            .code(),
        ErrorCode::IntegrityError
    );

    // Tampered smk_kid fails header check.
    let mut bad_kid = decoded.clone();
    bad_kid.smk_kid = kid_v2;
    assert_eq!(
        unseal_share_config_material(&bad_kid, &smk_v1)
            .unwrap_err()
            .code(),
        ErrorCode::IntegrityError
    );

    // Keyring resolves historical SMK generation across rotation.
    let mut smks = BTreeMap::new();
    smks.insert(kid_v1, Zeroizing::new(smk_v1));
    smks.insert(kid_v2, Zeroizing::new(smk_v2));
    assert_eq!(
        unseal_share_config_material_with_keyring(&decoded, &smks).unwrap(),
        pt
    );

    let only_v2 = BTreeMap::from([(kid_v2, Zeroizing::new(smk_v2))]);
    assert_eq!(
        unseal_share_config_material_with_keyring(&decoded, &only_v2)
            .unwrap_err()
            .code(),
        ErrorCode::KeyMissing
    );
}

#[test]
fn merge_share_config_is_commutative_idempotent_and_respects_tombstones() {
    let a = ShareConfigPlaintextV1 {
        v: 1,
        targets: vec![
            sample_target("cf-default", "https://a.example.com", Some("tok-a"), true, 100),
            sample_target("cf-old", "https://old.example.com", Some("tok-old"), false, 50),
        ],
        deleted: BTreeMap::from([("cf-reborn".to_string(), 80)]),
    };
    let b = ShareConfigPlaintextV1 {
        v: 1,
        targets: vec![
            sample_target("cf-default", "https://b.example.com", Some("tok-b"), true, 200),
            sample_target(
                "cf-reborn",
                "https://reborn.example.com",
                Some("tok-r"),
                true,
                150,
            ),
        ],
        deleted: BTreeMap::from([("cf-old".to_string(), 60)]),
    };

    let ab = merge_share_config_plaintexts(&a, &b);
    let ba = merge_share_config_plaintexts(&b, &a);
    assert_eq!(ab, ba, "merge must be commutative");
    assert_eq!(
        merge_share_config_plaintexts(&ab, &ab),
        ab,
        "merge must be idempotent"
    );

    // cf-old deleted at 60 > 50 -> tombstone wins.
    assert!(!ab.targets.iter().any(|t| t.profile_id == "cf-old"));
    assert_eq!(ab.deleted.get("cf-old"), Some(&60));

    // cf-reborn recreated at 150 > 80 -> live target wins, stale tombstone dropped.
    assert!(ab.targets.iter().any(|t| t.profile_id == "cf-reborn"));
    assert!(!ab.deleted.contains_key("cf-reborn"));

    // cf-default winner is b (ts 200 > 100).
    let def = ab.targets.iter().find(|t| t.profile_id == "cf-default").unwrap();
    assert_eq!(def.endpoint, "https://b.example.com");
    assert_eq!(def.api_token.as_deref(), Some("tok-b"));

    // Exactly one default target remains.
    assert_eq!(ab.targets.iter().filter(|t| t.is_default).count(), 1);
}

#[test]
fn setup_code_roundtrip_and_validation() {
    let code = ShareSetupCodeV1 {
        v: 1,
        profile_id: "cf-default".to_string(),
        label: "个人分享".to_string(),
        endpoint: "https://share.example.com".to_string(),
        storage_backend: ShareStorageBackend::CfR2,
        api_token: "tok-xyz-123".to_string(),
    };
    let encoded = encode_share_setup_code(&code).unwrap();
    assert!(encoded.starts_with(SHARE_SETUP_CODE_PREFIX));
    assert_eq!(decode_share_setup_code(&format!("  {encoded}\n")).unwrap(), code);

    assert_eq!(
        decode_share_setup_code("not-a-code").unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
    let mut empty_tok = code.clone();
    empty_tok.api_token = "   ".to_string();
    assert_eq!(
        encode_share_setup_code(&empty_tok).unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
}
