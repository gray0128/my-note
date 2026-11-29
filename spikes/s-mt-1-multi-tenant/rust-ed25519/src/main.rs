use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use base64::Engine;
use bip39::{Language, Mnemonic};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroizing;

pub const RECOVERY_SALT: &[u8] = b"mynote-recovery-v1";
pub const RECOVERY_SEED_INFO: &[u8] = b"seed";
pub const X25519_RECOVERY_INFO: &[u8] = b"x25519-recovery";
pub const ED25519_SPACE_OWNER_INFO: &[u8] = b"ed25519-space-owner-v1";
pub const RECOVER_DOMAIN_PREFIX: &[u8] = b"mynote-space-recover-v1\0";

/// Ed25519 group order L = 2^252 + 27742317777372353535851937790883648493 (little-endian).
const ED25519_ORDER_L_LE: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecoverVector {
    pub id: String,
    pub valid: bool,
    pub tamper_kind: Option<String>,
    pub mnemonic_24_words: String,
    pub entropy_hex: String,
    pub root_seed_hex: String,
    pub x25519_recovery_pk_hex: String,
    pub owner_pk_hex: String,
    pub space_id: String,
    pub challenge_id: String,
    pub challenge_nonce_hex: String,
    pub device_id: String,
    pub token_sha256_hex: String,
    pub revoke_existing: bool,
    pub message_hex: String,
    pub signature_hex: String,
    pub signature_b64: String,
    pub signature_b64u: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VectorSuite {
    pub schema: String,
    pub hkdf_convention: String,
    pub domain_message_spec: String,
    pub positive_vectors: Vec<RecoverVector>,
    pub negative_vectors: Vec<RecoverVector>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebCryptoGeneratedVector {
    pub id: String,
    pub valid: bool,
    pub owner_pk_hex: String,
    pub space_id: String,
    pub challenge_id: String,
    pub challenge_nonce_hex: String,
    pub device_id: String,
    pub token_sha256_hex: String,
    pub revoke_existing: bool,
    pub signature_hex: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct BenchStats {
    pub operation: String,
    pub trials: usize,
    pub iterations_per_trial: usize,
    pub median_us_per_op: f64,
    pub min_us_per_op: f64,
    pub max_us_per_op: f64,
}

pub struct DerivedSpaceOwner {
    pub words: String,
    pub root_seed: Zeroizing<[u8; 32]>,
    pub x25519_recovery_pk: [u8; 32],
    pub owner_seed: Zeroizing<[u8; 32]>,
    pub owner_pk: [u8; 32],
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn hex_decode(hex: &str) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2) {
        return Err(format!("odd hex length {}", hex.len()));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|e| e.to_string()))
        .collect()
}

pub fn sha256_hex(input: &[u8]) -> String {
    let digest = Sha256::digest(input);
    hex_encode(&digest)
}

/// Exact HKDF chain matching `crates/mynote-core/src/crypto.rs` lines 478-501 and `docs/data-structures.md` §3.5:
/// 1. `root_seed = HKDF-SHA256(ikm = entropy, salt = Some("mynote-recovery-v1"), info = "seed", len = 32)`
/// 2. `recovery_sk = HKDF-SHA256(ikm = root_seed, salt = None, info = "x25519-recovery", len = 32)`
/// 3. `owner_seed = HKDF-SHA256(ikm = root_seed, salt = None, info = "ed25519-space-owner-v1", len = 32)`
pub fn derive_from_entropy(entropy: &[u8; 32]) -> DerivedSpaceOwner {
    let mnemonic = Mnemonic::from_entropy_in(Language::English, entropy).expect("valid 32B entropy");
    let words = mnemonic.to_string();

    // Round-trip verify 24 BIP-39 words -> identical entropy
    let parsed = Mnemonic::parse_in_normalized(Language::English, &words).expect("valid 24 words");
    assert_eq!(parsed.to_entropy().as_slice(), entropy);

    let hk1 = Hkdf::<Sha256>::new(Some(RECOVERY_SALT), entropy);
    let mut root_seed = Zeroizing::new([0u8; 32]);
    hk1.expand(RECOVERY_SEED_INFO, root_seed.as_mut())
        .expect("HKDF root_seed");

    let hk_x25519 = Hkdf::<Sha256>::new(None, root_seed.as_ref());
    let mut x25519_sk_bytes = Zeroizing::new([0u8; 32]);
    hk_x25519
        .expand(X25519_RECOVERY_INFO, x25519_sk_bytes.as_mut())
        .expect("HKDF x25519-recovery");
    let x25519_sk = X25519StaticSecret::from(*x25519_sk_bytes);
    let x25519_recovery_pk = X25519PublicKey::from(&x25519_sk).to_bytes();

    let hk_owner = Hkdf::<Sha256>::new(None, root_seed.as_ref());
    let mut owner_seed = Zeroizing::new([0u8; 32]);
    hk_owner
        .expand(ED25519_SPACE_OWNER_INFO, owner_seed.as_mut())
        .expect("HKDF ed25519-space-owner-v1");

    assert_ne!(
        x25519_sk_bytes.as_slice(),
        owner_seed.as_slice(),
        "domain separation between x25519-recovery and ed25519-space-owner-v1 must hold"
    );

    let signing_key = SigningKey::from_bytes(&owner_seed);
    let owner_pk = signing_key.verifying_key().to_bytes();
    assert_ne!(x25519_recovery_pk, owner_pk);

    DerivedSpaceOwner {
        words,
        root_seed,
        x25519_recovery_pk,
        owner_seed,
        owner_pk,
    }
}

/// Exact domain-separated challenge message (`docs/data-structures.md` §3.5):
/// `"mynote-space-recover-v1\0" || space_id || "\0" || challenge_id || "\0" || challenge_nonce_hex || "\0" || device_id || "\0" || token_sha256_hex || "\0" || (revoke_existing ? "1" : "0")`
pub fn build_recover_message(
    space_id: &str,
    challenge_id: &str,
    challenge_nonce_hex: &str,
    device_id: &str,
    token_sha256_hex: &str,
    revoke_existing: bool,
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(
        RECOVER_DOMAIN_PREFIX.len()
            + space_id.len()
            + challenge_id.len()
            + challenge_nonce_hex.len()
            + device_id.len()
            + token_sha256_hex.len()
            + 6,
    );
    msg.extend_from_slice(RECOVER_DOMAIN_PREFIX);
    msg.extend_from_slice(space_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(challenge_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(challenge_nonce_hex.as_bytes());
    msg.push(0);
    msg.extend_from_slice(device_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(token_sha256_hex.as_bytes());
    msg.push(0);
    msg.extend_from_slice(if revoke_existing { b"1" } else { b"0" });
    msg
}

pub fn sign_recover_message(owner_seed: &[u8; 32], msg: &[u8]) -> [u8; 64] {
    let signing_key = SigningKey::from_bytes(owner_seed);
    signing_key.sign(msg).to_bytes()
}

pub fn verify_recover_signature(owner_pk: &[u8; 32], msg: &[u8], sig_bytes: &[u8]) -> bool {
    let Ok(vk) = VerifyingKey::from_bytes(owner_pk) else {
        return false;
    };
    let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify_strict(msg, &sig).is_ok()
}

fn add_scalar_l_le(s: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut carry: u16 = 0;
    for i in 0..32 {
        let sum = (s[i] as u16) + (ED25519_ORDER_L_LE[i] as u16) + carry;
        out[i] = (sum & 0xff) as u8;
        carry = sum >> 8;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn make_positive_vector(
    id: &str,
    entropy: [u8; 32],
    space_id: &str,
    challenge_id: &str,
    challenge_nonce_hex: &str,
    device_id: &str,
    raw_token: &str,
    revoke_existing: bool,
) -> RecoverVector {
    let derived = derive_from_entropy(&entropy);
    let token_sha256_hex = sha256_hex(raw_token.as_bytes());
    let msg = build_recover_message(
        space_id,
        challenge_id,
        challenge_nonce_hex,
        device_id,
        &token_sha256_hex,
        revoke_existing,
    );
    let sig = sign_recover_message(&derived.owner_seed, &msg);
    assert!(
        verify_recover_signature(&derived.owner_pk, &msg, &sig),
        "positive vector {id} failed Rust self-verify"
    );
    RecoverVector {
        id: id.to_string(),
        valid: true,
        tamper_kind: None,
        mnemonic_24_words: derived.words,
        entropy_hex: hex_encode(&entropy),
        root_seed_hex: hex_encode(derived.root_seed.as_ref()),
        x25519_recovery_pk_hex: hex_encode(&derived.x25519_recovery_pk),
        owner_pk_hex: hex_encode(&derived.owner_pk),
        space_id: space_id.to_string(),
        challenge_id: challenge_id.to_string(),
        challenge_nonce_hex: challenge_nonce_hex.to_string(),
        device_id: device_id.to_string(),
        token_sha256_hex,
        revoke_existing,
        message_hex: hex_encode(&msg),
        signature_hex: hex_encode(&sig),
        signature_b64: B64_STD.encode(sig),
        signature_b64u: B64_URL.encode(sig),
    }
}

fn build_vector_suite() -> VectorSuite {
    let mut seq_entropy = [0u8; 32];
    for (i, b) in seq_entropy.iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(7).wrapping_add(3);
    }

    let positive_vectors = vec![
        make_positive_vector(
            "pos_01_revoke_true",
            [0x11; 32],
            "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
            "01JDF9CHALLENGE00000000001",
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
            "dev_01jdf8z9x4k7m2n5",
            "mnt_sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            true,
        ),
        make_positive_vector(
            "pos_02_revoke_false",
            seq_entropy,
            "sp_01jdf8z9x4k7m2n5-9f8e7d6c5b4a3210",
            "01JDF9CHALLENGE00000000002",
            "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
            "dev_omarchy_workstation_01",
            "mnt_sp_01jdf8z9x4k7m2n5-9f8e7d6c5b4a3210_abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
            false,
        ),
        make_positive_vector(
            "pos_03_same_owner_second_challenge",
            [0x11; 32],
            "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
            "01JDF9CHALLENGE00000000003",
            "a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5",
            "dev_win11_desktop_02",
            "mnt_sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718_fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
            true,
        ),
        make_positive_vector(
            "pos_04_zero_entropy_edge",
            [0x00; 32],
            "sp_zzzzzzzzzzzzzzzz-0000000000000000",
            "01JDF9CHALLENGE00000000004",
            "0000000000000000000000000000000000000000000000000000000000000001",
            "dev_min0",
            "mnt_sp_zzzzzzzzzzzzzzzz-0000000000000000_1111111111111111111111111111111111111111111111111111111111111111",
            false,
        ),
        make_positive_vector(
            "pos_05_ones_entropy_edge",
            [0xff; 32],
            "sp_9999999999999999-ffffffffffffffff",
            "01JDF9CHALLENGE00000000005",
            "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffe",
            "dev_macos_studio_max_identifier_len_44_chars_ok1",
            "mnt_sp_9999999999999999-ffffffffffffffff_9999999999999999999999999999999999999999999999999999999999999999",
            true,
        ),
    ];

    let base = &positive_vectors[0];
    let recompute_msg = |v: &RecoverVector| {
        hex_encode(&build_recover_message(
            &v.space_id,
            &v.challenge_id,
            &v.challenge_nonce_hex,
            &v.device_id,
            &v.token_sha256_hex,
            v.revoke_existing,
        ))
    };

    let mut negative_vectors = Vec::new();

    // 1. Wrong space_id (cross-space signature replay)
    let mut v1 = base.clone();
    v1.id = "neg_01_wrong_space_id".to_string();
    v1.valid = false;
    v1.tamper_kind = Some("wrong_space_id".to_string());
    v1.space_id = "sp_01jdf8z9x4k7m2n5-9f8e7d6c5b4a3210".to_string();
    v1.message_hex = recompute_msg(&v1);
    negative_vectors.push(v1);

    // 2. Wrong revoke_existing ("1" -> "0" flag tamper)
    let mut v2 = base.clone();
    v2.id = "neg_02_wrong_revoke_existing".to_string();
    v2.valid = false;
    v2.tamper_kind = Some("wrong_revoke_existing".to_string());
    v2.revoke_existing = !base.revoke_existing;
    v2.message_hex = recompute_msg(&v2);
    negative_vectors.push(v2);

    // 3. Bit-flipped signature in R (byte 0 ^= 0x01)
    let mut v3 = base.clone();
    v3.id = "neg_03_bitflip_sig_r_byte0".to_string();
    v3.valid = false;
    v3.tamper_kind = Some("bitflip_sig_r_byte0".to_string());
    let mut sig3 = hex_decode(&base.signature_hex).unwrap();
    sig3[0] ^= 0x01;
    v3.signature_hex = hex_encode(&sig3);
    v3.signature_b64 = B64_STD.encode(&sig3);
    v3.signature_b64u = B64_URL.encode(&sig3);
    negative_vectors.push(v3);

    // 4. Bit-flipped signature in S (byte 63 ^= 0x01)
    let mut v4 = base.clone();
    v4.id = "neg_04_bitflip_sig_s_byte63".to_string();
    v4.valid = false;
    v4.tamper_kind = Some("bitflip_sig_s_byte63".to_string());
    let mut sig4 = hex_decode(&base.signature_hex).unwrap();
    sig4[63] ^= 0x01;
    v4.signature_hex = hex_encode(&sig4);
    v4.signature_b64 = B64_STD.encode(&sig4);
    v4.signature_b64u = B64_URL.encode(&sig4);
    negative_vectors.push(v4);

    // 5. Wrong challenge_id
    let mut v5 = base.clone();
    v5.id = "neg_05_wrong_challenge_id".to_string();
    v5.valid = false;
    v5.tamper_kind = Some("wrong_challenge_id".to_string());
    v5.challenge_id = "01JDF9CHALLENGE99999999999".to_string();
    v5.message_hex = recompute_msg(&v5);
    negative_vectors.push(v5);

    // 6. Wrong challenge_nonce_hex
    let mut v6 = base.clone();
    v6.id = "neg_06_wrong_challenge_nonce".to_string();
    v6.valid = false;
    v6.tamper_kind = Some("wrong_challenge_nonce".to_string());
    v6.challenge_nonce_hex = "ff112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".to_string();
    v6.message_hex = recompute_msg(&v6);
    negative_vectors.push(v6);

    // 7. Wrong device_id
    let mut v7 = base.clone();
    v7.id = "neg_07_wrong_device_id".to_string();
    v7.valid = false;
    v7.tamper_kind = Some("wrong_device_id".to_string());
    v7.device_id = "dev_attacker_injected".to_string();
    v7.message_hex = recompute_msg(&v7);
    negative_vectors.push(v7);

    // 8. Wrong token_sha256_hex
    let mut v8 = base.clone();
    v8.id = "neg_08_wrong_token_sha256".to_string();
    v8.valid = false;
    v8.tamper_kind = Some("wrong_token_sha256".to_string());
    v8.token_sha256_hex = sha256_hex(b"attacker-bearer-token");
    v8.message_hex = recompute_msg(&v8);
    negative_vectors.push(v8);

    // 9. Wrong owner_pk (valid signature from another 24-word bundle)
    let mut v9 = base.clone();
    v9.id = "neg_09_wrong_owner_pk".to_string();
    v9.valid = false;
    v9.tamper_kind = Some("wrong_owner_pk".to_string());
    v9.owner_pk_hex = positive_vectors[1].owner_pk_hex.clone();
    negative_vectors.push(v9);

    // 10. Truncated 63-byte signature
    let mut v10 = base.clone();
    v10.id = "neg_10_truncated_sig_63b".to_string();
    v10.valid = false;
    v10.tamper_kind = Some("truncated_sig_63b".to_string());
    let sig10 = &hex_decode(&base.signature_hex).unwrap()[..63];
    v10.signature_hex = hex_encode(sig10);
    v10.signature_b64 = B64_STD.encode(sig10);
    v10.signature_b64u = B64_URL.encode(sig10);
    negative_vectors.push(v10);

    // 11. Non-canonical scalar S + L malleability attempt (RFC 8032 §5.1.7)
    let mut v11 = base.clone();
    v11.id = "neg_11_noncanonical_s_plus_l".to_string();
    v11.valid = false;
    v11.tamper_kind = Some("noncanonical_s_plus_l".to_string());
    let mut sig11 = hex_decode(&base.signature_hex).unwrap();
    let mut s_part = [0u8; 32];
    s_part.copy_from_slice(&sig11[32..64]);
    let malleable_s = add_scalar_l_le(&s_part);
    sig11[32..64].copy_from_slice(&malleable_s);
    v11.signature_hex = hex_encode(&sig11);
    v11.signature_b64 = B64_STD.encode(&sig11);
    v11.signature_b64u = B64_URL.encode(&sig11);
    negative_vectors.push(v11);

    for nv in &negative_vectors {
        let pk_vec = hex_decode(&nv.owner_pk_hex).unwrap();
        let pk: [u8; 32] = pk_vec.try_into().unwrap();
        let msg = hex_decode(&nv.message_hex).unwrap();
        let sig = hex_decode(&nv.signature_hex).unwrap();
        assert!(
            !verify_recover_signature(&pk, &msg, &sig),
            "negative vector {} unexpectedly passed Rust verify_strict!",
            nv.id
        );
    }

    VectorSuite {
        schema: "mynote-s-mt-1-ed25519-vectors-v1".to_string(),
        hkdf_convention: "root_seed = HKDF-SHA256(ikm=entropy, salt='mynote-recovery-v1', info='seed', len=32); owner_seed = HKDF-SHA256(ikm=root_seed, salt=None, info='ed25519-space-owner-v1', len=32)".to_string(),
        domain_message_spec: "\"mynote-space-recover-v1\\0\" || space_id || \"\\0\" || challenge_id || \"\\0\" || challenge_nonce_hex || \"\\0\" || device_id || \"\\0\" || token_sha256_hex || \"\\0\" || (revoke_existing ? \"1\" : \"0\")".to_string(),
        positive_vectors,
        negative_vectors,
    }
}

fn run_bench() -> Vec<BenchStats> {
    let trials = 7usize;
    let iters = 2_000usize;
    let entropy = [0x42u8; 32];
    let derived = derive_from_entropy(&entropy);
    let msg = build_recover_message(
        "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
        "01JDF9CHALLENGE00000000001",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        "dev_01jdf8z9x4k7m2n5",
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        true,
    );
    let sig = sign_recover_message(&derived.owner_seed, &msg);

    // Warmup
    for _ in 0..200 {
        let s = sign_recover_message(black_box(&derived.owner_seed), black_box(&msg));
        assert!(verify_recover_signature(
            black_box(&derived.owner_pk),
            black_box(&msg),
            black_box(&s)
        ));
    }

    let mut sign_samples = Vec::with_capacity(trials);
    let mut verify_samples = Vec::with_capacity(trials);

    // Interleaved A/B trials per benchmark-checklist
    for _ in 0..trials {
        let t0 = Instant::now();
        for _ in 0..iters {
            let hk = Hkdf::<Sha256>::new(None, black_box(derived.root_seed.as_ref()));
            let mut seed = Zeroizing::new([0u8; 32]);
            hk.expand(ED25519_SPACE_OWNER_INFO, seed.as_mut()).unwrap();
            let out = sign_recover_message(&seed, black_box(&msg));
            black_box(out);
        }
        sign_samples.push(t0.elapsed().as_secs_f64() * 1e6 / (iters as f64));

        let t1 = Instant::now();
        let mut ok_count = 0usize;
        for _ in 0..iters {
            if verify_recover_signature(black_box(&derived.owner_pk), black_box(&msg), black_box(&sig)) {
                ok_count += 1;
            }
        }
        assert_eq!(ok_count, iters);
        verify_samples.push(t1.elapsed().as_secs_f64() * 1e6 / (iters as f64));
    }

    sign_samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    verify_samples.sort_by(|a, b| a.partial_cmp(b).unwrap());

    vec![
        BenchStats {
            operation: "rust_hkdf_derive_and_ed25519_sign".to_string(),
            trials,
            iterations_per_trial: iters,
            median_us_per_op: sign_samples[trials / 2],
            min_us_per_op: sign_samples[0],
            max_us_per_op: sign_samples[trials - 1],
        },
        BenchStats {
            operation: "rust_ed25519_verify_strict".to_string(),
            trials,
            iterations_per_trial: iters,
            median_us_per_op: verify_samples[trials / 2],
            min_us_per_op: verify_samples[0],
            max_us_per_op: verify_samples[trials - 1],
        },
    ]
}

fn verify_webcrypto_file(path: &PathBuf) {
    let raw = fs::read_to_string(path).expect("read webcrypto vector file");
    let vectors: Vec<WebCryptoGeneratedVector> =
        serde_json::from_str(&raw).expect("parse webcrypto vector JSON");
    assert!(!vectors.is_empty(), "webcrypto vector list must not be empty");
    let mut pos_ok = 0usize;
    let mut neg_ok = 0usize;
    for v in &vectors {
        let pk_bytes = hex_decode(&v.owner_pk_hex).expect("owner_pk_hex");
        let pk: [u8; 32] = pk_bytes.try_into().expect("32B owner_pk");
        let msg = build_recover_message(
            &v.space_id,
            &v.challenge_id,
            &v.challenge_nonce_hex,
            &v.device_id,
            &v.token_sha256_hex,
            v.revoke_existing,
        );
        let sig = hex_decode(&v.signature_hex).expect("signature_hex");
        let actual = verify_recover_signature(&pk, &msg, &sig);
        assert_eq!(
            actual, v.valid,
            "WebCrypto -> Rust ed25519-dalek mismatch on vector {} (expected valid={}, got {})",
            v.id, v.valid, actual
        );
        if v.valid {
            pos_ok += 1;
        } else {
            neg_ok += 1;
        }
    }
    println!(
        "{}",
        serde_json::json!({
            "ok": true,
            "verified_total": vectors.len(),
            "positive_accepted": pos_ok,
            "negative_rejected": neg_ok,
        })
    );
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() >= 3 && args[1] == "--verify-webcrypto" {
        verify_webcrypto_file(&PathBuf::from(&args[2]));
        return;
    }
    if args.iter().any(|a| a == "--bench") {
        let stats = run_bench();
        println!("{}", serde_json::to_string_pretty(&stats).unwrap());
        return;
    }

    let out_path = if args.len() >= 3 && args[1] == "--out" {
        Some(PathBuf::from(&args[2]))
    } else {
        None
    };

    let suite = build_vector_suite();
    let json = serde_json::to_string_pretty(&suite).unwrap();
    if let Some(p) = out_path {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, format!("{json}\n")).unwrap();
        println!(
            "wrote {} positive + {} negative vectors to {}",
            suite.positive_vectors.len(),
            suite.negative_vectors.len(),
            p.display()
        );
    } else {
        println!("{json}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suite_positive_and_negative_self_check() {
        let suite = build_vector_suite();
        assert_eq!(suite.positive_vectors.len(), 5);
        assert_eq!(suite.negative_vectors.len(), 11);

        // Same 24-word mnemonic produces identical owner_pk across challenges
        assert_eq!(
            suite.positive_vectors[0].owner_pk_hex,
            suite.positive_vectors[2].owner_pk_hex
        );
        assert_ne!(
            suite.positive_vectors[0].signature_hex,
            suite.positive_vectors[2].signature_hex
        );

        for pv in &suite.positive_vectors {
            let pk: [u8; 32] = hex_decode(&pv.owner_pk_hex).unwrap().try_into().unwrap();
            let msg = hex_decode(&pv.message_hex).unwrap();
            let sig = hex_decode(&pv.signature_hex).unwrap();
            assert!(verify_recover_signature(&pk, &msg, &sig));
        }

        for nv in &suite.negative_vectors {
            let pk: [u8; 32] = hex_decode(&nv.owner_pk_hex).unwrap().try_into().unwrap();
            let msg = hex_decode(&nv.message_hex).unwrap();
            let sig = hex_decode(&nv.signature_hex).unwrap();
            assert!(!verify_recover_signature(&pk, &msg, &sig));
        }
    }
}
