use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mynote_core::share::crypto::{aes256_gcm_decrypt, derive_share_keys, DEFAULT_PBKDF2_ITERATIONS};
use mynote_core::share::showcase::{
    build_encrypted_capsule_shell_html, build_inner_showcase_html, build_public_showcase_html, SHOWCASE_CSS,
};
use mynote_core::share::{compile_share_bundle, CompileShareInput, ShareProtectionMode, ShareThemePreset};

#[test]
fn showcase_css_enforces_editorial_typography_and_cjk_polish() {
    let (html, _) = build_public_showcase_html(
        "# Heading\n\n## Section\n\nBody copy.\n",
        "markdown",
        ShareThemePreset::Auto,
        1_760_000_000_000,
        None,
    );

    for required in [
        "font-size: 16px; line-height: 1.7;",
        "-moz-osx-font-smoothing: grayscale;",
        "font-kerning: normal;",
        "line-break: strict;",
        "text-autospace: normal;",
        "text-autospace: no-autospace;",
        "max-width: min(100%, 40ic);",
        ".mn-article > :is(h1, h2, h3, h4, h5, h6) { max-width: min(100%, 40rem); }",
        "overflow-wrap: break-word;",
        "hanging-punctuation: first allow-end last;",
        ".mn-article > :first-child { margin-top: 0; }",
        "text-wrap: balance;",
        "text-wrap: pretty;",
        "font-size: 0.875em;",
        "tab-size: 2;",
        "line-height: 1.48; font-variant-numeric: tabular-nums;",
        ".mn-article ol { font-variant-numeric: tabular-nums; }",
        ".mn-meta-row > .mn-tnum, .mn-code-meta .mn-tnum { white-space: nowrap; }",
        ".mn-topbar .mn-badge { display: none; }",
        ".mn-fm-pills { display: none; }",
        "letter-spacing: 0.08em;",
        "@media (max-width: 640px) { .mn-input { font-size: 16px; } }",
    ] {
        assert!(
            html.contains(required),
            "built showcase HTML missing typography rule: {required}"
        );
    }

    for forbidden in [
        "text-rendering: optimizeLegibility",
        "border-left",
        "border-inline-start",
    ] {
        assert!(
            !SHOWCASE_CSS.contains(forbidden),
            "SHOWCASE_CSS must not contain: {forbidden}"
        );
        assert!(
            !html.contains(forbidden),
            "built showcase HTML must not contain: {forbidden}"
        );
    }

    let h2_rule = SHOWCASE_CSS
        .lines()
        .find(|line| line.trim_start().starts_with(".mn-article h2 "))
        .expect("missing .mn-article h2 rule");
    assert!(
        !h2_rule.contains("border-bottom"),
        ".mn-article h2 must not carry a bottom divider: {h2_rule}"
    );
    assert!(
        h2_rule.contains("margin: 1.85em 0 0.45em;"),
        ".mn-article h2 should use asymmetric proximity margin: {h2_rule}"
    );

    let h4_rule = SHOWCASE_CSS
        .lines()
        .find(|line| line.trim_start().starts_with(".mn-article h4,"))
        .expect("missing .mn-article h4..h6 rule");
    assert!(
        h4_rule.contains("font-size: 1rem;") && h4_rule.contains("line-height: 1.4;"),
        ".mn-article h4..h6 must stay >= 1rem with tight heading leading: {h4_rule}"
    );
}

#[test]
fn html_lang_adapts_for_public_and_inner_docs_but_never_leaks_on_encrypted_shell() {
    let zh_md =
        "# 中文排版规范\n\n这是一份包含中文与 ASCII 术语（如 WebCrypto）的共享文档，用于验证语言标记。\n";
    let en_md = "# Typography Contract\n\nThis English note mentions two stray glyphs 中文 inside prose.\n";

    let (zh_public, _) =
        build_public_showcase_html(zh_md, "markdown", ShareThemePreset::Auto, 1_760_000_000_000, None);
    assert!(zh_public.contains("<html lang=\"zh-CN\""));

    let (en_public, _) =
        build_public_showcase_html(en_md, "markdown", ShareThemePreset::Auto, 1_760_000_000_000, None);
    assert!(en_public.contains("<html lang=\"en\""));

    let (zh_inner, _) = build_inner_showcase_html(
        zh_md,
        "markdown",
        ShareThemePreset::Auto,
        ShareProtectionMode::SecretLink,
        1_760_000_000_000,
        None,
    );
    assert!(zh_inner.contains("<html lang=\"zh-CN\""));

    let (en_inner, _) = build_inner_showcase_html(
        en_md,
        "markdown",
        ShareThemePreset::Auto,
        ShareProtectionMode::SecretLink,
        1_760_000_000_000,
        None,
    );
    assert!(en_inner.contains("<html lang=\"en\""));

    let shell = build_encrypted_capsule_shell_html("{\"v\":1}", true, ShareThemePreset::Auto);
    assert!(shell.contains("<html lang=\"en\""));
    assert!(!shell.contains("lang=\"zh-CN\""));

    // End-to-end encrypted bundle: outer shell MUST remain lang="en" (zero metadata leak),
    // while decrypted inner_html gets lang="zh-CN".
    let master_key = [0x5Au8; 32];
    let kdf_salt = [0x19u8; 16];
    let iv = [0x2Au8; 12];
    let bundle = compile_share_bundle(&CompileShareInput {
        share_id: "01TESTLANGZH",
        content: zh_md,
        lang: "markdown",
        mode: ShareProtectionMode::SecretLink,
        password: None,
        theme: ShareThemePreset::Auto,
        revision: 1,
        created_at_ms: 1_760_000_000_000,
        expires_at_ms: None,
        max_views: None,
        master_key,
        kdf_salt,
        iv,
    })
    .unwrap();
    assert!(bundle.standalone_html.contains("<html lang=\"en\""));
    assert!(!bundle.standalone_html.contains("lang=\"zh-CN\""));

    let derived = derive_share_keys(&master_key, None, &kdf_salt, DEFAULT_PBKDF2_ITERATIONS).unwrap();
    let ct = B64
        .decode(bundle.gateway_bundle.ct_b64.as_deref().unwrap())
        .unwrap();
    let aad = bundle.gateway_bundle.aad_json.as_deref().unwrap();
    let plain = aes256_gcm_decrypt(&derived.dek, &iv, &ct, aad.as_bytes()).unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    let inner_html = payload["inner_html"].as_str().unwrap();
    assert!(inner_html.contains("<html lang=\"zh-CN\""));
}
