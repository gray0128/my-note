//! UX, layout, wrapping, diff-counting, palette-contrast, and localization tests
//! for `plugin_view` and palette-aware `markdown` rendering.

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Hsla, IntoElement, ParentElement, Render, Rgba, Styled, TestAppContext, Window, div, px, size,
};
use mynote_core::plugin::{DeclarativeView, GutterAnnotation, KvEntry, PluginResult, ToastLevel};
use mynote_desktop::markdown::{MarkdownSecurityAudit, markdown_text_view_style_for_palette};
use mynote_desktop::mermaid::MermaidTextureCache;
use mynote_desktop::plugin_view::{
    PluginActionCallbacks, PluginViewState, build_diff_lines, build_line_styled_text,
    effective_show_raw_diff, format_diff_stats_label, format_kv_as_json, format_table_as_csv,
    format_table_as_markdown, is_numeric_cell, is_prose_diff, localize_diff_label, localize_plugin_name,
    localize_table_cell, localize_table_header, localize_view_title,
    render_declarative_plugin_result_with_state, render_declarative_view, render_inline_word_diff_lines,
    render_plugin_error_strip, render_plugin_loading_strip,
};
use mynote_desktop::prefs::{Locale, ThemePalette, ThemePreference};
use mynote_desktop::theme::{EditorialPalette, apply_desktop_theme};
use mynote_desktop::word_diff::{DiffKind, compute_inline_word_diff};

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn contrast_ratio(fg: Hsla, bg: Hsla) -> f32 {
    let lum = |c: Hsla| {
        let r = Rgba::from(c);
        0.2126 * srgb_to_linear(r.r) + 0.7152 * srgb_to_linear(r.g) + 0.0722 * srgb_to_linear(r.b)
    };
    let l1 = lum(fg);
    let l2 = lum(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn screenshot_bilingual_diff_keeps_line_1_unchanged_and_counts_actual_lines() {
    let before = "test";
    let after = concat!(
        "test\n",
        "\n",
        "**test**\n",
        "`/test/`\n",
        "• **n.** 测试；试验；考验\n",
        "• **v.** 测试；检验；test the waters\n",
        "例句：Let's test the waters before launching."
    );
    let diff = compute_inline_word_diff(before, after);
    let (lines, stats) = build_diff_lines(&diff);

    assert_eq!(lines.len(), 7, "expected 7 logical lines");
    // Line 1 ("test") MUST stay completely unchanged — never falsely flagged `+`!
    assert!(!lines[0].has_add, "line 1 must not be marked added");
    assert!(!lines[0].has_del, "line 1 must not be marked removed");
    assert_eq!(lines[0].segments, vec![(DiffKind::Equal, "test".to_string())]);

    // Line 2 (added blank line) and lines 3..=7 (added bilingual dictionary lines) are added.
    assert!(lines[1].has_add && !lines[1].has_del);
    for (idx, line) in lines.iter().enumerate().skip(2) {
        assert!(line.has_add && !line.has_del, "line {} should be added", idx + 1);
    }

    // Accurate line stats: +6 lines (NOT +170 lexer tokens!).
    assert_eq!(stats.added_lines, 6);
    assert_eq!(stats.removed_lines, 0);
    assert_eq!(stats.modified_lines, 0);
    assert!(!stats.is_identical);
    assert_eq!(format_diff_stats_label(&stats, Locale::ZhCn), "+6 行");
    assert_eq!(format_diff_stats_label(&stats, Locale::En), "+6 lines");
}

#[test]
fn diff_line_splitting_handles_removals_inline_edits_identical_and_trailing_newlines() {
    // 1. Removing trailing line leaves line 1 unchanged.
    let diff_rm = compute_inline_word_diff("alpha\nbeta", "alpha");
    let (lines_rm, stats_rm) = build_diff_lines(&diff_rm);
    assert_eq!(lines_rm.len(), 2);
    assert!(!lines_rm[0].has_add && !lines_rm[0].has_del);
    assert!(!lines_rm[1].has_add && lines_rm[1].has_del);
    assert_eq!(stats_rm.removed_lines, 1);
    assert_eq!(format_diff_stats_label(&stats_rm, Locale::ZhCn), "-1 行");
    assert_eq!(format_diff_stats_label(&stats_rm, Locale::En), "-1 line");

    // 2. Single-line inline edit reports edit count cleanly.
    let diff_edit = compute_inline_word_diff("hello world", "hello rust");
    let (lines_edit, stats_edit) = build_diff_lines(&diff_edit);
    assert_eq!(lines_edit.len(), 1);
    assert!(lines_edit[0].has_add && lines_edit[0].has_del);
    assert_eq!(stats_edit.added_lines, 0);
    assert_eq!(stats_edit.removed_lines, 0);
    assert_eq!(stats_edit.modified_lines, 1);
    assert_eq!(format_diff_stats_label(&stats_edit, Locale::ZhCn), "1 处变更");
    assert_eq!(format_diff_stats_label(&stats_edit, Locale::En), "1 edit");

    // 3. Identical input reports no differences.
    let diff_same = compute_inline_word_diff("unchanged", "unchanged");
    let (_, stats_same) = build_diff_lines(&diff_same);
    assert!(stats_same.is_identical);
    assert_eq!(format_diff_stats_label(&stats_same, Locale::ZhCn), "无差异");
    assert_eq!(format_diff_stats_label(&stats_same, Locale::En), "No differences");

    // 4. Trailing newline does not emit a phantom trailing blank line.
    let diff_eol = compute_inline_word_diff("a\n", "a\nb\n");
    let (lines_eol, stats_eol) = build_diff_lines(&diff_eol);
    assert_eq!(lines_eol.len(), 2);
    assert!(!lines_eol[0].has_add && !lines_eol[0].has_del);
    assert!(lines_eol[1].has_add && !lines_eol[1].has_del);
    assert_eq!(stats_eol.added_lines, 1);
}

#[test]
fn styled_text_highlights_are_valid_utf8_and_use_palette_diff_tokens() {
    let diff = compute_inline_word_diff(
        "测试 old_token with long English phrase",
        "测试 new_token with long English phrase\n• **v.** 检验；test the waters without clipping",
    );
    let (lines, _) = build_diff_lines(&diff);
    assert_eq!(lines.len(), 2);

    for style in [ThemePalette::EditorialWarm, ThemePalette::QuartzCool] {
        for is_dark in [false, true] {
            let pal = EditorialPalette::for_style(style, is_dark);

            // Line 1 is an inline edit: highlights carry inline background + strikethrough on Removed.
            let (text0, hl0) = build_line_styled_text(&lines[0], &pal);
            assert!(!hl0.is_empty());
            let mut prev_end = 0usize;
            let mut saw_del_strike = false;
            let mut saw_add_bg = false;
            for (range, hs) in &hl0 {
                assert!(range.start >= prev_end, "highlights must not overlap");
                assert!(range.start < range.end, "highlights must be non-empty");
                assert!(range.end <= text0.len());
                assert!(text0.is_char_boundary(range.start));
                assert!(text0.is_char_boundary(range.end));
                prev_end = range.end;
                if hs.strikethrough.is_some() {
                    saw_del_strike = true;
                    assert_eq!(hs.color, Some(pal.diff_del_fg));
                    assert_eq!(hs.background_color, Some(pal.diff_del_bg));
                }
                if hs.color == Some(pal.diff_add_fg) {
                    saw_add_bg = hs.background_color == Some(pal.diff_add_bg);
                }
            }
            assert!(saw_del_strike, "removed span must carry strikethrough");
            assert!(saw_add_bg, "inline added span must carry pal.diff_add_bg");

            // Line 2 is pure Added: row carries pal.diff_add_bg, so highlight omits redundant pill bg.
            let (text1, hl1) = build_line_styled_text(&lines[1], &pal);
            assert_eq!(hl1.len(), 1);
            assert_eq!(hl1[0].0, 0..text1.len());
            assert_eq!(hl1[0].1.color, Some(pal.diff_add_fg));
            assert_eq!(hl1[0].1.background_color, None);
        }
    }
}

#[test]
fn prose_diff_defaults_to_preview_while_code_diff_defaults_to_raw() {
    let default_state = PluginViewState::default();

    // bi-translate defaults to rendered Markdown preview (`show_raw = false`).
    assert!(is_prose_diff(
        "bi-translate",
        Some("Original"),
        Some("Bilingual"),
        None
    ));
    assert!(!effective_show_raw_diff(
        "bi-translate",
        Some("Original"),
        Some("Bilingual"),
        &default_state
    ));

    // User override switches bi-translate to raw diff (`show_raw = true`).
    let force_raw = PluginViewState {
        show_raw_diff: Some(true),
        ..Default::default()
    };
    assert!(effective_show_raw_diff(
        "bi-translate",
        Some("Original"),
        Some("Bilingual"),
        &force_raw
    ));

    // dev-toolkit always defaults to raw diff (`show_raw = true`), even if block_lang is markdown.
    let md_state = PluginViewState {
        block_lang: Some("markdown".to_string()),
        ..Default::default()
    };
    assert!(!is_prose_diff(
        "dev-toolkit",
        Some("Left"),
        Some("Right"),
        Some("markdown")
    ));
    assert!(effective_show_raw_diff(
        "dev-toolkit",
        Some("Left"),
        Some("Right"),
        &md_state
    ));

    // Generic plugin on markdown block defaults to rendered preview.
    assert!(is_prose_diff("custom-llm", None, None, Some("markdown")));
    assert!(!effective_show_raw_diff("custom-llm", None, None, &md_state));
}

#[test]
fn markdown_view_style_preserves_wcag_aaa_contrast_across_all_four_palettes() {
    let warm_dark = EditorialPalette::for_style(ThemePalette::EditorialWarm, true);
    let cool_dark = EditorialPalette::for_style(ThemePalette::QuartzCool, true);
    let warm_style = markdown_text_view_style_for_palette(&warm_dark, false);
    let cool_style = markdown_text_view_style_for_palette(&cool_dark, false);
    assert_ne!(
        warm_style.code_background(),
        cool_style.code_background(),
        "QuartzCool must use its own palette tokens instead of EditorialWarm"
    );

    for style in [ThemePalette::EditorialWarm, ThemePalette::QuartzCool] {
        for is_dark in [false, true] {
            let pal = EditorialPalette::for_style(style, is_dark);
            for suppress in [false, true] {
                let tv = markdown_text_view_style_for_palette(&pal, suppress);
                assert_eq!(tv.is_dark(), is_dark);
                let cr_card = contrast_ratio(tv.foreground(), pal.bg_card);
                let cr_inset = contrast_ratio(tv.foreground(), pal.bg_inset);
                assert!(
                    cr_card >= 7.0,
                    "{style:?} dark={is_dark} suppress={suppress}: fg/bg_card contrast {cr_card:.2}:1 < 7.0:1"
                );
                assert!(
                    cr_inset >= 7.0,
                    "{style:?} dark={is_dark} suppress={suppress}: fg/bg_inset contrast {cr_inset:.2}:1 < 7.0:1"
                );
            }
        }
    }
}

#[test]
fn localization_covers_plugin_names_view_titles_diff_labels_table_headers_and_piclist_tokens() {
    // Plugin short names
    assert_eq!(localize_plugin_name("bi-translate", Locale::ZhCn), "双向翻译");
    assert_eq!(localize_plugin_name("bi-translate", Locale::En), "LLM Translate");
    assert_eq!(localize_plugin_name("calc", Locale::ZhCn), "活算纸");
    assert_eq!(localize_plugin_name("dev-toolkit", Locale::ZhCn), "研发工具箱");
    assert_eq!(localize_plugin_name("custom-x", Locale::ZhCn), "custom-x");

    // View titles (ZH & EN)
    let title_cases = [
        (
            "bi-translate",
            "Bilingual Translation Preview",
            "双语翻译预览",
            "Bilingual Translation Preview",
        ),
        (
            "bi-translate",
            "Dictionary · serendipity",
            "词典 · serendipity",
            "Dictionary · serendipity",
        ),
        (
            "bi-translate",
            "语法与表达精讲",
            "语法与表达精讲",
            "Grammar & Expression Guide",
        ),
        ("calc", "Calculation Summary", "计算汇总", "Calculation Summary"),
        ("json-inspect", "JSON Structure", "JSON 结构", "JSON Structure"),
        ("json-inspect", "JSON Table", "JSON 表格", "JSON Table"),
        ("dev-toolkit", "Semantic Diff", "语义对比", "Semantic Diff"),
        (
            "dev-toolkit",
            "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)",
            "开发令牌与时间解析",
            "Token & Time Inspector",
        ),
        (
            "agent-board",
            "Render Agent Board Mermaid Flow",
            "协同看板流程图",
            "Agent Board Flow",
        ),
        (
            "agent-board",
            "Inspect Agent Board Summary",
            "协同看板摘要",
            "Agent Board Summary",
        ),
        (
            "dead-drop",
            "Dead-Drop Envelope",
            "盲投递信封",
            "Dead-Drop Envelope",
        ),
        (
            "dead-drop",
            "Standalone clip-write Dead-Drop Client",
            "独立投递客户端脚本",
            "Standalone Dead-Drop Client",
        ),
        (
            "html-capsule",
            "Self-Contained Offline HTML",
            "离线单文件 HTML",
            "Self-Contained Offline HTML",
        ),
        (
            "oplog-timeline",
            "Block Session Timeline",
            "块操作时间线",
            "Block Session Timeline",
        ),
        (
            "oplog-timeline",
            "OpLog Session Timeline",
            "OpLog 操作时间线",
            "OpLog Session Timeline",
        ),
        (
            "oplog-timeline",
            "Context Handoff Digest",
            "跨端上下文交接摘要",
            "Context Handoff Digest",
        ),
        (
            "piclist",
            "Markdown Image Links Audit (PicList)",
            "文章图片外链检查",
            "Markdown Image Links Audit (PicList)",
        ),
        (
            "piclist",
            "PicList Server Status",
            "PicList 服务状态",
            "PicList Server Status",
        ),
        (
            "query-runner",
            "SQL Query Result",
            "SQL 查询结果",
            "SQL Query Result",
        ),
        (
            "query-runner",
            "SQL Query Result (truncated at 200 rows)",
            "SQL 查询结果（仅展示前 200 行）",
            "SQL Query Result (truncated at 200 rows)",
        ),
    ];
    for (pid, raw, zh, en) in title_cases {
        assert_eq!(
            localize_view_title(pid, raw, Locale::ZhCn),
            zh,
            "ZH title for {raw}"
        );
        assert_eq!(
            localize_view_title(pid, raw, Locale::En),
            en,
            "EN title for {raw}"
        );
    }

    // Diff labels
    assert_eq!(localize_diff_label(Some("Original"), false, Locale::ZhCn), "原文");
    assert_eq!(localize_diff_label(Some("Bilingual"), true, Locale::ZhCn), "双语");
    assert_eq!(localize_diff_label(Some("Left"), false, Locale::ZhCn), "左侧");
    assert_eq!(localize_diff_label(Some("Right"), true, Locale::ZhCn), "右侧");
    assert_eq!(localize_diff_label(None, false, Locale::ZhCn), "变更前");
    assert_eq!(localize_diff_label(None, true, Locale::ZhCn), "变更后");
    assert_eq!(localize_diff_label(None, false, Locale::En), "Before");
    assert_eq!(
        localize_diff_label(Some("历史版本"), false, Locale::ZhCn),
        "历史版本"
    );

    // Table headers (localized for built-in schemas, preserved for SQL query-runner)
    assert_eq!(localize_table_header("calc", "line", Locale::ZhCn), "行号");
    assert_eq!(localize_table_header("calc", "variable", Locale::ZhCn), "变量");
    assert_eq!(
        localize_table_header("calc", "expression", Locale::ZhCn),
        "表达式"
    );
    assert_eq!(localize_table_header("calc", "value", Locale::ZhCn), "结果");
    assert_eq!(
        localize_table_header("piclist", "Alt & URL", Locale::ZhCn),
        "描述与链接"
    );
    assert_eq!(
        localize_table_header("query-runner", "value", Locale::ZhCn),
        "value"
    );

    // PicList status/syntax tokens
    for (token, zh) in [
        ("external_pending", "待转存"),
        ("hosted_trusted", "已托管"),
        ("blocked_svg_or_scheme", "已拦截"),
        ("skipped_domain", "已跳过"),
        ("local_or_relative", "本地路径"),
        ("data_image", "内联图片"),
        ("html_img", "HTML 图片"),
        ("ref_def", "引用定义"),
        ("inline_md", "Markdown"),
    ] {
        assert_eq!(localize_table_cell("piclist", token, Locale::ZhCn), zh);
    }
}

#[test]
fn table_and_kv_exporters_handle_escaping_and_numeric_alignment() {
    let cols = vec!["col|1".to_string(), "val".to_string()];
    let rows = vec![
        vec!["a, \"b\"".to_string(), "1,234.50".to_string()],
        vec!["line1\nline2".to_string(), "-42".to_string()],
    ];

    let md = format_table_as_markdown(&cols, &rows);
    assert!(md.contains("| col\\|1 | val |"));
    assert!(md.contains("| line1 line2 | -42 |"));

    let csv = format_table_as_csv(&cols, &rows);
    assert_eq!(
        csv,
        "col|1,val\n\"a, \"\"b\"\"\",\"1,234.50\"\n\"line1\nline2\",-42"
    );

    let json = format_kv_as_json(&[
        KvEntry {
            key: "iss".into(),
            value: "mynote".into(),
        },
        KvEntry {
            key: "tag".into(),
            value: "a".into(),
        },
        KvEntry {
            key: "tag".into(),
            value: "b".into(),
        },
    ]);
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(parsed["iss"], "mynote");
    assert_eq!(parsed["tag"], serde_json::json!(["a", "b"]));

    for num in ["42", "-3.14", "+0.5", "1,234.50", "$99.95", "85%"] {
        assert!(is_numeric_cell(num), "{num} should be numeric");
    }
    for non_num in ["", "alice", "v1.2.3", "external_pending", "https://a.b/1"] {
        assert!(!is_numeric_cell(non_num), "{non_num} should not be numeric");
    }
}

struct FullPluginUxHarness {
    cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    locale: Locale,
    show_raw_diff: Option<bool>,
    expanded: bool,
}

impl Render for FullPluginUxHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let cb = PluginActionCallbacks::default()
            .with_apply_replace(|_, _, _, _| {})
            .with_insert_block(|_, _, _, _, _, _| {})
            .with_dismiss(|_, _| {})
            .with_copied(|_, _, _| {})
            .with_toggle_diff_mode(|_, _, _| {})
            .with_toggle_expand(|_, _, _| {})
            .with_rerun(|_, _| {})
            .with_open_settings(|_, _, _| {})
            .with_cancel(|_, _| {});

        let state = PluginViewState {
            show_raw_diff: self.show_raw_diff,
            expanded: self.expanded,
            block_lang: Some("markdown".to_string()),
        };

        let results: Vec<(&str, PluginResult)> = vec![
            ("bi-translate", PluginResult::Noop),
            (
                "bi-translate",
                PluginResult::Toast {
                    level: ToastLevel::Info,
                    message: "Done".into(),
                },
            ),
            (
                "bi-translate",
                PluginResult::Toast {
                    level: ToastLevel::Success,
                    message: "Uploaded".into(),
                },
            ),
            (
                "bi-translate",
                PluginResult::Toast {
                    level: ToastLevel::Error,
                    message: "Failed".into(),
                },
            ),
            ("calc", PluginResult::Gutter { annotations: vec![] }),
            (
                "calc",
                PluginResult::Gutter {
                    annotations: vec![GutterAnnotation {
                        line: 1,
                        text: "= 42".into(),
                        copy: Some("42".into()),
                    }],
                },
            ),
            (
                "calc",
                PluginResult::ReplaceContent {
                    content: "line1\nline2\nline3\nline4\nline5\nline6\nline7".into(),
                    lang: None,
                },
            ),
            (
                "quick-excerpt",
                PluginResult::InsertBlock {
                    buffer: Some("inbox".into()),
                    after_block_id: None,
                    lang: "markdown".into(),
                    content: "# Clip\nLine 2".into(),
                },
            ),
            (
                "bi-translate",
                PluginResult::View {
                    title: "Bilingual Translation Preview".into(),
                    view: DeclarativeView::Diff {
                        before: "test".into(),
                        after: "test\n\n**test**\n`/test/`\n• **v.** test the waters long wrapping text"
                            .into(),
                        before_label: Some("Original".into()),
                        after_label: Some("Bilingual".into()),
                    },
                },
            ),
            (
                "dev-toolkit",
                PluginResult::View {
                    title: "Semantic Diff".into(),
                    view: DeclarativeView::Diff {
                        before: "same".into(),
                        after: "same".into(),
                        before_label: Some("Left".into()),
                        after_label: Some("Right".into()),
                    },
                },
            ),
            (
                "bi-translate",
                PluginResult::View {
                    title: "Dictionary · serendipity".into(),
                    view: DeclarativeView::Markdown {
                        markdown: "## serendipity\n\nFinding valuable things not sought for.".into(),
                    },
                },
            ),
            (
                "piclist",
                PluginResult::View {
                    title: "Markdown Image Links Audit (PicList)".into(),
                    view: DeclarativeView::Table {
                        columns: vec![
                            "Line".into(),
                            "Syntax".into(),
                            "Status".into(),
                            "Host".into(),
                            "Alt & URL".into(),
                        ],
                        rows: vec![
                            vec![
                                "1".into(),
                                "inline_md".into(),
                                "external_pending".into(),
                                "example.com".into(),
                                "https://example.com/a.png".into(),
                            ],
                            vec![
                                "2".into(),
                                "html_img".into(),
                                "hosted_trusted".into(),
                                "cdn.ok".into(),
                                "https://cdn.ok/b.png".into(),
                            ],
                            vec![
                                "3".into(),
                                "ref_def".into(),
                                "blocked_svg_or_scheme".into(),
                                "bad.svg".into(),
                                "data:image/svg+xml".into(),
                            ],
                        ],
                    },
                },
            ),
            (
                "calc",
                PluginResult::View {
                    title: "Calculation Summary".into(),
                    view: DeclarativeView::Table {
                        columns: vec!["line".into()],
                        rows: vec![],
                    },
                },
            ),
            (
                "dev-toolkit",
                PluginResult::View {
                    title: "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)".into(),
                    view: DeclarativeView::Kv {
                        items: vec![KvEntry {
                            key: "jwt.sub".into(),
                            value: "user_with_a_very_long_unbroken_identifier_value_1234567890".into(),
                        }],
                    },
                },
            ),
            (
                "dev-toolkit",
                PluginResult::View {
                    title: "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)".into(),
                    view: DeclarativeView::Kv { items: vec![] },
                },
            ),
            (
                "html-capsule",
                PluginResult::View {
                    title: "Self-Contained Offline HTML".into(),
                    view: DeclarativeView::Code {
                        lang: "html".into(),
                        code: "<!doctype html>\n<html><body>ok</body></html>".into(),
                    },
                },
            ),
            (
                "agent-board",
                PluginResult::View {
                    title: "Render Agent Board Mermaid Flow".into(),
                    view: DeclarativeView::Mermaid {
                        source: "flowchart LR\nA[Todo] --> B[Done]".into(),
                    },
                },
            ),
        ];

        let history_diff = compute_inline_word_diff(
            "历史版本 old text",
            "当前版本 new text with very long wrapping sentence that must never clip in 420px drawer",
        );

        div()
            .size_full()
            .flex()
            .flex_col()
            .children(results.iter().enumerate().map(|(idx, (pid, res))| {
                render_declarative_plugin_result_with_state(
                    5000 + idx as u64,
                    pid,
                    res,
                    self.cache.clone(),
                    self.audit.clone(),
                    cb.clone(),
                    state.clone(),
                    self.locale,
                )
            }))
            .child(render_declarative_view(
                6001,
                &DeclarativeView::Code {
                    lang: "json".into(),
                    code: "{\"ok\": true}".into(),
                },
                self.cache.clone(),
                self.audit.clone(),
                self.locale,
            ))
            .child(render_inline_word_diff_lines(
                6002,
                &history_diff,
                Some("历史版本"),
                Some("当前版本"),
                cx,
            ))
            .child(render_plugin_loading_strip(
                6003,
                "bi-translate",
                "双语翻译预览",
                0,
                cb.on_cancel.clone(),
                self.locale,
                cx,
            ))
            .child(render_plugin_loading_strip(
                6004,
                "bi-translate",
                "双语翻译预览",
                7,
                cb.on_cancel.clone(),
                self.locale,
                cx,
            ))
            .child(render_plugin_error_strip(
                6005,
                "bi-translate",
                "API key missing\nSet api_key in plugin settings",
                true,
                cb.on_open_settings.clone(),
                cb.on_rerun.clone(),
                cb.on_dismiss.clone(),
                self.locale,
                cx,
            ))
            .child(render_plugin_error_strip(
                6006,
                "query-runner",
                "Connection timed out",
                false,
                None,
                cb.on_rerun.clone(),
                cb.on_dismiss.clone(),
                self.locale,
                cx,
            ))
    }
}

#[gpui_kit::test]
fn all_plugin_views_and_strips_render_across_four_palettes_locales_and_narrow_width(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for (width_px, show_raw_diff, expanded) in [
        (420.0, Some(true), false),
        (780.0, None, false),
        (780.0, Some(true), true),
    ] {
        let handle = cx.open_window(size(px(width_px), px(900.)), |window, cx| {
            let view = cx.new(|_| FullPluginUxHarness {
                cache: MermaidTextureCache::new(),
                audit: MarkdownSecurityAudit::new(),
                locale: Locale::ZhCn,
                show_raw_diff,
                expanded,
            });
            Root::new(view, window, cx)
        });

        cx.update_window(handle.into(), |_, window, cx| {
            for style in [ThemePalette::EditorialWarm, ThemePalette::QuartzCool] {
                for pref in [ThemePreference::Light, ThemePreference::Dark] {
                    apply_desktop_theme(pref, style, Some(window), cx);
                    window.render_frame(cx);
                }
            }
        })
        .unwrap();
    }
}
