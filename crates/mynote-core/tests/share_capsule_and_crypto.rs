use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64U};
use base64::Engine;
use mynote_core::share::crypto::{
    aes256_gcm_decrypt, aes256_gcm_encrypt, derive_share_keys, hex_encode_lower, hmac_sha256,
    pbkdf2_hmac_sha256, DEFAULT_PBKDF2_ITERATIONS,
};
use mynote_core::share::showcase::{
    capsule_unlock_js, public_viewer_js, script_sha256_csp_hash, SHOWCASE_CSS,
};
use mynote_core::share::{
    compile_share_bundle, decode_fragment_key_b64u, format_share_url, strip_url_fragment, CompileShareInput,
    ShareEnvelopeV1, ShareProtectionMode, ShareStorageBackend, ShareThemePreset,
};

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn hmac_sha256_and_pbkdf2_match_rfc_vectors() {
    // RFC 4231 Test Case 2
    let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(
        hex_encode_lower(&mac),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );

    // RFC 7914 / standard PBKDF2-HMAC-SHA256 vector (c=1, dkLen=32)
    let mut out = [0u8; 32];
    pbkdf2_hmac_sha256(b"password", b"salt", 1, &mut out);
    assert_eq!(
        hex_encode_lower(&out),
        "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
    );

    pbkdf2_hmac_sha256(b"password", b"salt", 2, &mut out);
    assert_eq!(
        hex_encode_lower(&out),
        "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
    );
}

#[test]
fn aes256_gcm_matches_nist_sp800_38d_kat_and_rejects_tampering() {
    // NIST SP 800-38D Test Case 15 (AES-256-GCM, 96-bit IV, empty AAD)
    let key: [u8; 32] = hex_to_bytes("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308")
        .try_into()
        .unwrap();
    let iv: [u8; 12] = hex_to_bytes("cafebabefacedbaddecaf888").try_into().unwrap();
    let pt = hex_to_bytes(
        "d9313225f88406e5a55909c5aff5269a\
         86a7a9531534f7da2e4c303d8a318a72\
         1c3c0c95956809532fcf0e2449a6b525\
         b16aedf5aa0de657ba637b391aafd255",
    );
    let expected_ct = "522dc1f099567d07f47f37a32a84427d\
                       643a8cdcbfe5c0c97598a2bd2555d1aa\
                       8cb08e48590dbb3da7b08b1056828838\
                       c5f61e6393ba7a0abcc9f662898015ad";
    let expected_tag = "b094dac5d93471bdec1a502270e3cc6c";

    let sealed = aes256_gcm_encrypt(&key, &iv, &pt, b"");
    assert_eq!(hex_encode_lower(&sealed[..pt.len()]), expected_ct);
    assert_eq!(hex_encode_lower(&sealed[pt.len()..]), expected_tag);

    let opened = aes256_gcm_decrypt(&key, &iv, &sealed, b"").unwrap();
    assert_eq!(opened.as_slice(), pt.as_slice());

    // Tampered ciphertext byte must fail
    let mut bad_ct = sealed.clone();
    bad_ct[0] ^= 0x01;
    assert!(aes256_gcm_decrypt(&key, &iv, &bad_ct, b"").is_err());

    // Tampered AAD must fail
    assert!(aes256_gcm_decrypt(&key, &iv, &sealed, b"tampered").is_err());
}

#[test]
fn secret_link_and_password_capsules_roundtrip_and_enforce_aad_and_csp() {
    let md = "\
---
title: Architecture Review
status: ready
published: true
tags: [crypto, share, rust]
---

# Overview

Check [docs](https://example.com) and `inline code`.

> Equal-border recessed callout without left stripe.

- [x] Double-key derivation
- [ ] Remote revocation drill

| Layer | Role |
| --- | --- |
| Core | Sans-I/O crypto |

## Rust Example

```rust
pub fn answer() -> u32 {
    // constant
    42
}
```

## Security Notes

![pixel](https://tracker.invalid/1x1.png)

## Summary

Done.
";

    let master_key = [0x42u8; 32];
    let kdf_salt = [0x11u8; 16];
    let iv = [0x22u8; 12];

    // 1. Public mode showcase checks
    let pub_bundle = compile_share_bundle(&CompileShareInput {
        share_id: "01TESTPUBLIC",
        content: md,
        lang: "markdown",
        mode: ShareProtectionMode::Public,
        password: None,
        theme: ShareThemePreset::Auto,
        revision: 1,
        created_at_ms: 1_760_000_000_000,
        expires_at_ms: Some(1_760_086_400_000),
        max_views: None,
        master_key,
        kdf_salt,
        iv,
    })
    .unwrap();
    assert!(pub_bundle.url_fragment_key_b64u.is_none());
    assert!(pub_bundle.standalone_html.contains("mn-fm-card"));
    assert!(pub_bundle.standalone_html.contains("mn-toc-rail"));
    assert!(pub_bundle.standalone_html.contains("tok-kw"));
    assert!(pub_bundle
        .standalone_html
        .contains("noindex, nofollow, noarchive, nosnippet"));
    // External tracking image must NOT emit <img src=...>
    assert!(!pub_bundle.standalone_html.contains("<img "));
    // CSP SHA-256 hash matches emitted script verbatim
    let pub_hash = script_sha256_csp_hash(public_viewer_js());
    assert!(pub_bundle
        .standalone_html
        .contains(&format!("script-src 'sha256-{pub_hash}'")));

    // Zero border-left / border-inline-start bars, zero external font CDNs, zero emojis
    for forbidden in [
        "border-left",
        "border-inline-start",
        "fonts.googleapis.com",
        "fonts.gstatic.com",
        "cdn.jsdelivr.net",
        "unpkg.com",
        "🔒",
        "🔓",
        "⚡",
        "⚠",
        "🖼",
    ] {
        assert!(
            !SHOWCASE_CSS.contains(forbidden),
            "forbidden token in CSS: {forbidden}"
        );
        assert!(
            !pub_bundle.standalone_html.contains(forbidden),
            "forbidden token in HTML: {forbidden}"
        );
    }

    // 2. SecretLink mode roundtrip + zero title/content leak in outer shell
    let secret_bundle = compile_share_bundle(&CompileShareInput {
        share_id: "01TESTSECRET",
        content: md,
        lang: "markdown",
        mode: ShareProtectionMode::SecretLink,
        password: None,
        theme: ShareThemePreset::QuartzDark,
        revision: 1,
        created_at_ms: 1_760_000_000_000,
        expires_at_ms: Some(1_760_086_400_000),
        max_views: Some(3),
        master_key,
        kdf_salt,
        iv,
    })
    .unwrap();
    assert!(!secret_bundle.standalone_html.contains("Architecture Review"));
    assert!(!secret_bundle.standalone_html.contains("pub fn answer"));
    let cap_hash = script_sha256_csp_hash(capsule_unlock_js());
    assert!(secret_bundle
        .standalone_html
        .contains(&format!("script-src 'sha256-{cap_hash}'")));
    assert!(secret_bundle
        .standalone_html
        .contains("sandbox=\"allow-popups allow-popups-to-escape-sandbox\""));

    let frag = secret_bundle.url_fragment_key_b64u.as_ref().unwrap();
    assert_eq!(B64U.decode(frag.as_bytes()).unwrap(), master_key);
    let full = format_share_url("https://share.example/s/01TESTSECRET", Some(frag));
    assert!(full.ends_with(&format!("#k={}", frag.as_str())));
    assert_eq!(strip_url_fragment(&full), "https://share.example/s/01TESTSECRET");

    let env: ShareEnvelopeV1 = serde_json::from_str(
        &secret_bundle
            .standalone_html
            .split("<script id=\"mn-payload\" type=\"application/json\">")
            .nth(1)
            .unwrap()
            .split("</script>")
            .next()
            .unwrap()
            .replace("\\u003c", "<"),
    )
    .unwrap();
    let derived = derive_share_keys(&master_key, None, &kdf_salt, DEFAULT_PBKDF2_ITERATIONS).unwrap();
    let ct = B64.decode(&env.ct_b64).unwrap();
    let pt = aes256_gcm_decrypt(&derived.dek, &iv, &ct, env.aad_json.as_bytes()).unwrap();
    let pt_str = std::str::from_utf8(&pt).unwrap();
    assert!(pt_str.contains("Architecture Review"));
    assert!(pt_str.contains("pub fn answer"));

    // Tampered expires_at_ms in AAD must reject decryption
    let tampered_aad = env.aad_json.replace("1760086400000", "9999999999999");
    assert!(aes256_gcm_decrypt(&derived.dek, &iv, &ct, tampered_aad.as_bytes()).is_err());

    // 3. PasswordProtected mode roundtrip + wrong password rejection
    let pwd_bundle = compile_share_bundle(&CompileShareInput {
        share_id: "01TESTPWD",
        content: "# Secret\n\nConfidential payload.",
        lang: "markdown",
        mode: ShareProtectionMode::Password,
        password: Some("correct horse battery staple"),
        theme: ShareThemePreset::WarmLight,
        revision: 1,
        created_at_ms: 1_760_000_000_000,
        expires_at_ms: None,
        max_views: None,
        master_key,
        kdf_salt,
        iv,
    })
    .unwrap();
    assert!(!pwd_bundle.standalone_html.contains("Confidential payload"));
    assert_eq!(
        pwd_bundle.gateway_bundle.kdf_iterations,
        DEFAULT_PBKDF2_ITERATIONS
    );

    let ok_keys = derive_share_keys(
        &master_key,
        Some("correct horse battery staple"),
        &kdf_salt,
        DEFAULT_PBKDF2_ITERATIONS,
    )
    .unwrap();
    let wrong_keys = derive_share_keys(
        &master_key,
        Some("wrong password"),
        &kdf_salt,
        DEFAULT_PBKDF2_ITERATIONS,
    )
    .unwrap();
    assert_ne!(ok_keys.fetch_auth_sha256_hex, wrong_keys.fetch_auth_sha256_hex);

    let pwd_ct = B64
        .decode(pwd_bundle.gateway_bundle.ct_b64.as_deref().unwrap())
        .unwrap();
    let pwd_aad = pwd_bundle.gateway_bundle.aad_json.as_deref().unwrap();
    let opened_pwd = aes256_gcm_decrypt(&ok_keys.dek, &iv, &pwd_ct, pwd_aad.as_bytes()).unwrap();
    assert!(std::str::from_utf8(&opened_pwd)
        .unwrap()
        .contains("Confidential payload"));
    assert!(aes256_gcm_decrypt(&wrong_keys.dek, &iv, &pwd_ct, pwd_aad.as_bytes()).is_err());

    // 4. Same-URL re-sync with original `#k=` master_key, fresh IV & revision=2
    let decoded_mk = decode_fragment_key_b64u(frag).unwrap();
    assert_eq!(*decoded_mk, master_key);
    let iv_v2 = [0x33u8; 12];
    let salt_v2 = [0x44u8; 16];
    let resync_bundle = compile_share_bundle(&CompileShareInput {
        share_id: "01TESTSECRET",
        content: "# Updated v2\n\nNew synced content.",
        lang: "markdown",
        mode: ShareProtectionMode::SecretLink,
        password: None,
        theme: ShareThemePreset::QuartzDark,
        revision: 2,
        created_at_ms: 1_760_000_000_000,
        expires_at_ms: Some(1_760_086_400_000),
        max_views: Some(3),
        master_key: *decoded_mk,
        kdf_salt: salt_v2,
        iv: iv_v2,
    })
    .unwrap();
    assert_eq!(resync_bundle.gateway_bundle.revision, 2);
    assert_ne!(
        resync_bundle.gateway_bundle.iv_b64,
        secret_bundle.gateway_bundle.iv_b64
    );
    assert_ne!(
        resync_bundle.gateway_bundle.aad_json,
        secret_bundle.gateway_bundle.aad_json
    );
    assert_eq!(
        resync_bundle.url_fragment_key_b64u.as_deref(),
        secret_bundle.url_fragment_key_b64u.as_deref()
    );
    let derived_v2 = derive_share_keys(&decoded_mk, None, &salt_v2, DEFAULT_PBKDF2_ITERATIONS).unwrap();
    let ct_v2 = B64
        .decode(resync_bundle.gateway_bundle.ct_b64.as_deref().unwrap())
        .unwrap();
    let aad_v2 = resync_bundle.gateway_bundle.aad_json.as_deref().unwrap();
    assert!(aad_v2.contains("\"revision\":2"));
    let opened_v2 = aes256_gcm_decrypt(&derived_v2.dek, &iv_v2, &ct_v2, aad_v2.as_bytes()).unwrap();
    assert!(std::str::from_utf8(&opened_v2)
        .unwrap()
        .contains("New synced content."));

    // Storage backend parsing sanity
    assert_eq!(
        ShareStorageBackend::parse("cf_r2").unwrap().api_value(),
        Some("cf_r2")
    );
    assert_eq!(ShareStorageBackend::parse("s3").unwrap().api_value(), Some("s3"));
    assert_eq!(ShareStorageBackend::parse("auto").unwrap().api_value(), None);
}
