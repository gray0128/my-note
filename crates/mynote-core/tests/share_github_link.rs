use mynote_core::share::showcase::{
    build_encrypted_capsule_shell_html, build_inner_showcase_html, build_public_showcase_html,
    capsule_unlock_js, public_viewer_js, script_sha256_csp_hash, MYNOTE_GITHUB_URL, SHOWCASE_CSS,
};
use mynote_core::share::{ShareProtectionMode, ShareThemePreset};

#[test]
fn showcase_pages_include_accessible_github_link_without_breaking_csp_or_ux_rules() {
    let md = "# Shared Doc\n\nBody text for GitHub link contract verification.\n";

    let (public_html, _) =
        build_public_showcase_html(md, "markdown", ShareThemePreset::Auto, 1_760_000_000_000, None);
    assert_eq!(
        public_html
            .matches(&format!("href=\"{MYNOTE_GITHUB_URL}\""))
            .count(),
        2,
        "public showcase HTML should link to GitHub in both topbar and footer"
    );
    assert!(public_html.contains("target=\"_blank\" rel=\"noopener noreferrer\""));
    assert!(public_html.contains("aria-label=\"my-note on GitHub\""));
    assert!(public_html.contains("<svg aria-hidden=\"true\""));

    let pub_hash = script_sha256_csp_hash(public_viewer_js());
    assert!(public_html.contains(&format!("script-src 'sha256-{pub_hash}'")));
    let viewer_ts = include_str!("../../../cloud-share/src/viewer.ts");
    assert!(
        viewer_ts.contains(&pub_hash),
        "cloud-share/src/viewer.ts must stay synced with PUBLIC_VIEWER_JS SHA-256 hash"
    );

    let (inner_html, _) = build_inner_showcase_html(
        md,
        "markdown",
        ShareThemePreset::QuartzDark,
        ShareProtectionMode::SecretLink,
        1_760_000_000_000,
        None,
    );
    assert_eq!(
        inner_html
            .matches(&format!("href=\"{MYNOTE_GITHUB_URL}\""))
            .count(),
        1,
        "inner showcase HTML should link to GitHub in paper footer"
    );
    assert!(inner_html.contains("target=\"_blank\" rel=\"noopener noreferrer\""));
    assert!(inner_html.contains("<svg aria-hidden=\"true\""));
    assert!(!inner_html.contains("<script"));

    let shell_html = build_encrypted_capsule_shell_html("{\"v\":1}", true, ShareThemePreset::Auto);
    assert!(shell_html.contains("<html lang=\"en\""));
    assert!(!shell_html.contains("lang=\"zh-CN\""));
    assert_eq!(
        shell_html
            .matches(&format!("href=\"{MYNOTE_GITHUB_URL}\""))
            .count(),
        2,
        "encrypted capsule outer shell should link to GitHub in unlock card and viewer topbar"
    );
    assert!(shell_html.contains("target=\"_blank\" rel=\"noopener noreferrer\""));
    assert!(shell_html.contains("<svg aria-hidden=\"true\""));
    let cap_hash = script_sha256_csp_hash(capsule_unlock_js());
    assert!(shell_html.contains(&format!("script-src 'sha256-{cap_hash}'")));

    for forbidden in [
        "border-left",
        "border-inline-start",
        "fonts.googleapis.com",
        "fonts.gstatic.com",
        "cdn.jsdelivr.net",
        "unpkg.com",
    ] {
        assert!(!SHOWCASE_CSS.contains(forbidden));
        assert!(!public_html.contains(forbidden));
        assert!(!inner_html.contains(forbidden));
        assert!(!shell_html.contains(forbidden));
    }
}
