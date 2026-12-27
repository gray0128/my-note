//! Cross-surface contract tests for Share local-timezone `<time>` markup,
//! WebCrypto capsule unlock shell timestamps, and byte-exact CSP SHA-256 parity
//! between `mynote-core` and `cloud-share`.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mynote_core::share::crypto::{aes256_gcm_decrypt, derive_share_keys, DEFAULT_PBKDF2_ITERATIONS};
use mynote_core::share::showcase::{
    build_inner_showcase_html, build_public_showcase_html, capsule_unlock_js, public_viewer_js,
    script_sha256_csp_hash,
};
use mynote_core::share::{compile_share_bundle, CompileShareInput, ShareProtectionMode, ShareThemePreset};

#[test]
fn public_and_encrypted_share_pages_emit_semantic_time_tags_and_sync_csp_hashes() {
    let created_ms = 1_798_366_620_000_i64; // 2026-12-27T10:17:00Z
    let expires_ms = 1_798_971_420_000_i64; // 2027-01-03T10:17:00Z
    let md = "# Timezone Showcase\n\nChecking local timezone hydration.";

    // 1. Direct public showcase HTML contains `<time>` attributes + fallback UTC + synced CSP hash.
    let (pub_html, _) = build_public_showcase_html(
        md,
        "markdown",
        ShareThemePreset::Auto,
        created_ms,
        Some(expires_ms),
    );
    assert!(
        pub_html.contains(&format!(
            "data-mn-ts=\"{created_ms}\" data-mn-ts-prefix=\"Shared\">Shared 2026-12-27 10:17 UTC</time>"
        )),
        "expected semantic Shared <time> tag with UTC fallback, got:\n{pub_html}"
    );
    assert!(
        pub_html.contains(&format!(
            "data-mn-ts=\"{expires_ms}\" data-mn-ts-prefix=\"Expires\">Expires 2027-01-03 10:17 UTC</time>"
        )),
        "expected semantic Expires <time> tag with UTC fallback"
    );
    assert!(pub_html.contains("datetime=\"2026-12-27T10:17:00Z\""));
    assert!(pub_html.contains("hydrateTimestamps();"));

    let pub_hash = script_sha256_csp_hash(public_viewer_js());
    assert!(pub_html.contains(&format!("script-src 'sha256-{pub_hash}'")));

    // `cloud-share/src/viewer.ts` MUST pin the exact SHA-256 hash of `PUBLIC_VIEWER_JS`,
    // mirror `CURRENT_PUBLIC_VIEWER_JS` verbatim, AND retain legacy hashes for already-published R2 shares.
    let viewer_ts = include_str!("../../../cloud-share/src/viewer.ts");
    assert!(
        viewer_ts.contains(&pub_hash),
        "cloud-share/src/viewer.ts must contain current PUBLIC_VIEWER_JS hash `{pub_hash}`"
    );
    for legacy_hash in [
        "73VekI8UBbZeQXsWgnXVVgmqEC//MEOPDF+e0hZPRLk=",
        "QeDGlSKXSLGqXRH9NDRiUOquW7WHoyHBCOiDFJT0xJ0=",
    ] {
        assert!(
            viewer_ts.contains(legacy_hash),
            "cloud-share/src/viewer.ts must retain legacy public script hash `{legacy_hash}` for backward compatibility"
        );
    }

    // 2. Inner showcase HTML (for encrypted & password shares) carries identical `<time data-mn-ts>` markers
    //    with zero inline scripts so sandboxed iframes stay script-free.
    let (inner_html, _) = build_inner_showcase_html(
        md,
        "markdown",
        ShareThemePreset::QuartzDark,
        ShareProtectionMode::Password,
        created_ms,
        Some(expires_ms),
    );
    assert!(inner_html.contains(&format!("data-mn-ts=\"{created_ms}\"")));
    assert!(inner_html.contains(&format!("data-mn-ts=\"{expires_ms}\"")));
    assert!(!inner_html.contains("<script"));

    // 3. Standalone encrypted/password capsule outer shell includes `#mn-unlock-times`, `#mn-viewer-time`,
    //    and `localizeHtmlTimestamps`, with exact CSP SHA-256 parity.
    let master_key = [0x5Au8; 32];
    let kdf_salt = [0x33u8; 16];
    let iv = [0x44u8; 12];
    for (mode, pwd) in [
        (ShareProtectionMode::SecretLink, None),
        (ShareProtectionMode::Password, Some("local-tz-passphrase")),
    ] {
        let bundle = compile_share_bundle(&CompileShareInput {
            share_id: "01TZCAPSULE00001",
            content: md,
            lang: "markdown",
            mode,
            password: pwd,
            theme: ShareThemePreset::WarmLight,
            revision: 1,
            created_at_ms: created_ms,
            expires_at_ms: Some(expires_ms),
            max_views: None,
            master_key,
            kdf_salt,
            iv,
        })
        .unwrap();

        let cap_hash = script_sha256_csp_hash(capsule_unlock_js());
        assert!(bundle
            .standalone_html
            .contains(&format!("script-src 'sha256-{cap_hash}'")));
        assert!(bundle.standalone_html.contains("id=\"mn-unlock-times\""));
        assert!(bundle.standalone_html.contains("id=\"mn-viewer-time\""));
        assert!(bundle.standalone_html.contains("localizeHtmlTimestamps"));

        let keys = derive_share_keys(&master_key, pwd, &kdf_salt, DEFAULT_PBKDF2_ITERATIONS).unwrap();
        let ct = B64
            .decode(bundle.gateway_bundle.ct_b64.as_deref().unwrap())
            .unwrap();
        let aad = bundle.gateway_bundle.aad_json.as_deref().unwrap();
        let pt = aes256_gcm_decrypt(&keys.dek, &iv, &ct, aad.as_bytes()).unwrap();
        let pt_json: serde_json::Value = serde_json::from_slice(&pt).unwrap();
        let dec_inner = pt_json["inner_html"].as_str().unwrap();
        assert!(dec_inner.contains(&format!("data-mn-ts=\"{created_ms}\"")));
        assert!(dec_inner.contains(&format!("data-mn-ts=\"{expires_ms}\"")));
    }
}
