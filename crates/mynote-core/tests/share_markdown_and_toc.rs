use mynote_core::share::markdown_html::render_share_body;
use mynote_core::share::showcase::{
    build_inner_showcase_html, build_public_showcase_html, public_viewer_js, script_sha256_csp_hash,
    SHOWCASE_CSS,
};
use mynote_core::share::{ShareProtectionMode, ShareThemePreset};

#[test]
fn nested_lists_and_continuous_ordered_lists_render_hierarchically() {
    let md = "\
结合 AEL，审计这个仓库中所有面向智能体的文本和文档（AGENTS.md、CLAUDE.md、skills、cursor/编辑器规则、计划、markdown 文件和文档）。

1. 盘点并分类每个 markdown 文件/规则/skill，分成四组：
   - 已废弃的计划：删掉它们
   - 重复代码：删掉它们

2. 先落实执行，再精简：
   - 先发布新的 lint/AST 规则
   - 移除持续更新的计划文件

3. 对保留下来的指令进行盲法上下文消融实验：
   - 导出干净、不含历史记录的快照：
     - A：完整的现有指令/文档
     - B：精简后的指令/仅领域相关指令
     - C：仅保留最精简的根目录指令
   - 每个条件运行 3 次复现实验

4. 提交一份前后对比报告。
";
    let rendered = render_share_body(md, "markdown", false);
    // Must produce ONE ordered list containing all 4 numbered items, not 4 separate <ol> tags.
    assert_eq!(rendered.html.matches("<ol>").count(), 1, "html={}", rendered.html);
    assert_eq!(
        rendered.html.matches("</ol>").count(),
        1,
        "html={}",
        rendered.html
    );
    // Nested sub-bullets must sit inside parent <li> items (3 levels: ol > li > ul > li > ul).
    assert!(
        rendered.html.contains("<ul><li>A：完整的现有指令/文档</li><li>B：精简后的指令/仅领域相关指令</li><li>C：仅保留最精简的根目录指令</li></ul></li><li>每个条件运行 3 次复现实验</li></ul>"),
        "expected 3-level nested list, got html={}",
        rendered.html
    );
    // CJK word count must reflect characters + ASCII runs, not split_whitespace().
    assert!(
        rendered.word_count >= 150,
        "expected CJK-aware word count >= 150, got {}",
        rendered.word_count
    );
    // Fallback title > 60 chars truncates cleanly with ellipsis without cutting ASCII mid-word.
    assert!(
        rendered.title.ends_with('…'),
        "expected ellipsis title, got '{}'",
        rendered.title
    );
    assert!(
        !rendered.title.ends_with("curso…"),
        "expected clean ASCII word boundary, got '{}'",
        rendered.title
    );
}

#[test]
fn heading_inline_markdown_stripped_in_toc_and_inner_links_use_about_srcdoc() {
    let md = "\
# 顶层标题

## 抓取实现（由 wrapper 注入后交给 `ego-browser nodejs`）

跳转见 [已知取舍](#已知取舍-4) 或 [外部文档](https://example.com#frag)。

## 图片规范

## 已知取舍
";
    let rendered = render_share_body(md, "markdown", false);
    let toc_item = rendered
        .toc
        .iter()
        .find(|t| t.text.contains("抓取实现"))
        .expect("missing toc entry");
    assert!(
        !toc_item.text.contains('`'),
        "TOC text leaked backticks: {}",
        toc_item.text
    );
    assert!(
        rendered
            .html
            .contains("<code class=\"mn-ic\">ego-browser nodejs</code>"),
        "heading body should still render inline code"
    );
    assert!(
        rendered.html.contains("<a href=\"#已知取舍-4\">已知取舍</a>"),
        "in-article #anchor must not get target=_blank: {}",
        rendered.html
    );
    assert!(
        rendered.html.contains(
            "<a href=\"https://example.com#frag\" target=\"_blank\" rel=\"noopener noreferrer\">外部文档</a>"
        ),
        "external link must keep target=_blank rel=noopener noreferrer"
    );

    let (inner_html, _) = build_inner_showcase_html(
        md,
        "markdown",
        ShareThemePreset::Auto,
        ShareProtectionMode::SecretLink,
        1_760_000_000_000,
        None,
    );
    assert!(inner_html.contains("meta name=\"color-scheme\" content=\"light dark\""));
    assert!(inner_html.contains("href=\"about:srcdoc#已知取舍-4\""));
    assert!(!inner_html.contains("href=\"#"));
    assert!(!inner_html.contains("`ego-browser nodejs`"));

    let (public_html, _) =
        build_public_showcase_html(md, "markdown", ShareThemePreset::Auto, 1_760_000_000_000, None);
    assert!(public_html.contains("meta name=\"color-scheme\" content=\"light dark\""));
    assert!(public_html.contains("href=\"#已知取舍-4\""));
    assert!(!public_html.contains("about:srcdoc#"));
}

#[test]
fn plaintext_code_block_not_highlighted_and_singular_line_label() {
    let md = "\
```text
scripts/clip-import <url> [--topic \"[[主题]]\"]... [--status inbox]
```

```rust
let x = 42;
let y = 99;
```
";
    let rendered = render_share_body(md, "markdown", false);
    assert!(
        rendered.html.contains("<span class=\"mn-tnum\">1 line</span>"),
        "expected singular '1 line': {}",
        rendered.html
    );
    assert!(
        rendered.html.contains("<span class=\"mn-tnum\">2 lines</span>"),
        "expected plural '2 lines': {}",
        rendered.html
    );
    assert!(
        !rendered.html.contains("[[主题]]</span>"),
        "plaintext block must not highlight quotes as tok-str: {}",
        rendered.html
    );
    assert!(
        rendered.html.contains("<span class=\"tok-kw\">let</span>"),
        "rust code block should still be highlighted"
    );
}

#[test]
fn table_inline_code_pipe_and_escaped_pipe_stay_in_one_cell() {
    let md = "\
| Expr | Meaning |
| --- | --- |
| `a | b` | bitwise or |
| x \\| y | literal pipe |
";
    let rendered = render_share_body(md, "markdown", false);
    assert_eq!(rendered.html.matches("<tr>").count(), 3);
    assert_eq!(rendered.html.matches("<td>").count(), 4);
    assert!(rendered.html.contains("<code class=\"mn-ic\">a | b</code>"));
    assert!(rendered.html.contains("<td>x | y</td>"));
}

#[test]
fn public_raw_md_json_roundtrips_html_special_chars_and_csp_hash_matches_cloud_share() {
    let raw = "# Raw Test\n\n<url> & </script> \"quoted\"\n";
    let (public_html, _) = build_public_showcase_html(
        raw,
        "markdown",
        ShareThemePreset::WarmLight,
        1_760_000_000_000,
        None,
    );
    assert!(
        public_html.contains("<script id=\"mn-raw-md\" type=\"application/json\">"),
        "raw md must use application/json script block"
    );
    let json_text = public_html
        .split("<script id=\"mn-raw-md\" type=\"application/json\">")
        .nth(1)
        .unwrap()
        .split("</script>")
        .next()
        .unwrap();
    let decoded: String = serde_json::from_str(json_text).unwrap();
    assert_eq!(decoded, raw);

    // Ensure SHOWCASE_CSS stays compliant with zero border-left / CDN tokens.
    for forbidden in [
        "border-left",
        "border-inline-start",
        "fonts.googleapis.com",
        "cdn.jsdelivr.net",
        "unpkg.com",
    ] {
        assert!(
            !SHOWCASE_CSS.contains(forbidden),
            "forbidden CSS token: {forbidden}"
        );
    }

    // Verify cloud-share/src/viewer.ts trusts the exact SHA-256 hash of PUBLIC_VIEWER_JS.
    let hash = script_sha256_csp_hash(public_viewer_js());
    let viewer_ts = include_str!("../../../cloud-share/src/viewer.ts");
    assert!(
        viewer_ts.contains(&hash),
        "cloud-share/src/viewer.ts missing PUBLIC_VIEWER_JS hash '{hash}'"
    );
}
