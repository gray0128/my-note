//! Executable contract tests for `mynote-desktop`'s typography scale, Markdown heading
//! proximity ("内紧外松"), QuartzCool vs EditorialWarm Markdown styling, inline code pills,
//! tabular numeral tables, Focus Reader reading measure, and proximity-grouped panels.

use std::path::PathBuf;

use gpui_kit::{AbsoluteLength, Hsla, Rgba, px, rems};
use mynote_desktop::markdown::{
    markdown_text_view_style_for_palette, markdown_text_view_style_for_palette_with_body_px,
};
use mynote_desktop::prefs::ThemePalette;
use mynote_desktop::theme::EditorialPalette;
use mynote_desktop::typography::{
    COLLAPSIBLE_CHEVRON_BOX_PX, GAP_GROUP_PX, GAP_ITEM_PX, GAP_PAIR_PX, GAP_ROW_PX, LH_BODY, LH_CODE,
    LH_DISPLAY, LH_HEADING, LH_READER, LH_UI, MEASURE_READER_PROSE_PX, MEASURE_READER_WIDE_PX,
    PARAGRAPH_GAP_REMS, SIZE_BODY, SIZE_CAPTION, SIZE_DISPLAY, SIZE_MICRO, SIZE_READER, SIZE_UI,
    heading_metrics, inline_code_colors, markdown_heading_style, markdown_heading_style_for_body,
};

fn desktop_prod_src(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(rel);
    let src =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    src.find("\n#[cfg(test)]")
        .map_or(src.clone(), |idx| src[..idx].to_string())
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let rgba = Rgba::from(color);
    0.2126 * srgb_channel_to_linear(rgba.r)
        + 0.7152 * srgb_channel_to_linear(rgba.g)
        + 0.0722 * srgb_channel_to_linear(rgba.b)
}

fn composite_over(fg: Hsla, bg: Hsla) -> Hsla {
    let f = Rgba::from(fg);
    let b = Rgba::from(bg);
    let a = f.a.clamp(0.0, 1.0);
    Hsla::from(Rgba {
        r: f.r * a + b.r * (1.0 - a),
        g: f.g * a + b.g * (1.0 - a),
        b: f.b * a + b.b * (1.0 - a),
        a: 1.0,
    })
}

fn contrast_ratio(fg: Hsla, bg: Hsla) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn desktop_type_scale_line_heights_measures_and_proximity_gaps_are_monotonic() {
    let sizes = [
        SIZE_MICRO,
        SIZE_CAPTION,
        SIZE_UI,
        SIZE_BODY,
        SIZE_READER,
        SIZE_DISPLAY,
    ];
    assert_eq!(sizes, [11.0, 12.0, 13.0, 14.0, 15.0, 22.0]);
    for &sz in &sizes {
        assert_eq!(sz.fract(), 0.0, "type scale step {sz} must be integer-snapped px");
    }
    for pair in sizes.windows(2) {
        assert!(pair[0] < pair[1], "type scale must strictly ascend: {sizes:?}");
    }

    let line_heights = [LH_DISPLAY, LH_HEADING, LH_UI, LH_CODE, LH_BODY, LH_READER];
    for pair in line_heights.windows(2) {
        assert!(
            pair[0] < pair[1],
            "role line-heights must tighten for display/headings and loosen for prose: {line_heights:?}"
        );
    }

    const {
        assert!(MEASURE_READER_PROSE_PX < MEASURE_READER_WIDE_PX);
        assert!(MEASURE_READER_PROSE_PX >= 600.0 && MEASURE_READER_PROSE_PX <= 700.0);
    }

    let gaps = [GAP_PAIR_PX, GAP_ROW_PX, GAP_ITEM_PX, GAP_GROUP_PX];
    for pair in gaps.windows(2) {
        assert!(
            pair[0] < pair[1],
            "proximity gaps must strictly increase from pair to group: {gaps:?}"
        );
    }
}

#[test]
fn heading_metrics_enforce_proximity_ratio_monotonic_scale_and_safe_gpui_refinement() {
    let h1 = heading_metrics(1);
    let h2 = heading_metrics(2);
    let h3 = heading_metrics(3);
    let h4 = heading_metrics(4);
    let h5 = heading_metrics(5);
    let h6 = heading_metrics(6);

    assert!(h1.font_scale > h2.font_scale);
    assert!(h2.font_scale > h3.font_scale);
    assert!(h3.font_scale > h4.font_scale);
    assert_eq!(h4.font_scale, 1.0);
    assert_eq!(h4, h5);
    assert_eq!(h5, h6);

    assert_eq!(COLLAPSIBLE_CHEVRON_BOX_PX, 20.0);
    assert_eq!(
        [
            h1.chevron_top_px,
            h2.chevron_top_px,
            h3.chevron_top_px,
            h4.chevron_top_px,
        ],
        [4.0, 2.0, 1.0, 0.0]
    );

    let body_expected_px = [22.0_f32, 18.0, 16.0, 14.0, 14.0, 14.0];
    let reader_expected_px = [24.0_f32, 20.0, 17.0, 15.0, 15.0, 15.0];

    for level in 1..=6u8 {
        let m = heading_metrics(level);
        assert!(
            m.margin_top_px >= 3.0 * m.margin_bottom_px,
            "H{level} violates asymmetric proximity: top={} < 3 * bottom={}",
            m.margin_top_px,
            m.margin_bottom_px
        );
        assert!(
            m.line_height <= 1.40,
            "H{level} line_height {} should stay tight (<= 1.40)",
            m.line_height
        );

        let style = markdown_heading_style(level);
        assert_eq!(
            style.text.font_size,
            Some(AbsoluteLength::Pixels(px(body_expected_px[(level - 1) as usize]))),
            "H{level} card style must resolve against SIZE_BODY={SIZE_BODY}"
        );
        assert!(
            style.text.line_height.is_some(),
            "H{level} style must specify line_height"
        );
        assert!(
            style.text.font_weight.is_some(),
            "H{level} style must specify font_weight"
        );
        assert!(
            style.margin.top.is_none()
                && style.margin.bottom.is_none()
                && style.padding.top.is_none()
                && style.padding.bottom.is_none(),
            "H{level} TextView heading refinement must leave margin/padding unset so gpui-base is_first/is_last collapsing stays intact"
        );

        let reader_style = markdown_heading_style_for_body(level, SIZE_READER);
        let expected_reader = reader_expected_px[(level - 1) as usize];
        assert_eq!(
            reader_style.text.font_size,
            Some(AbsoluteLength::Pixels(px(expected_reader))),
            "H{level} Focus Reader style must resolve against SIZE_READER={SIZE_READER}"
        );
        assert!(
            expected_reader >= SIZE_READER,
            "H{level} in Focus Reader must never shrink below body prose ({SIZE_READER}px)"
        );
        assert!(
            reader_style.margin.top.is_none()
                && reader_style.margin.bottom.is_none()
                && reader_style.padding.top.is_none()
                && reader_style.padding.bottom.is_none(),
            "H{level} Focus Reader heading refinement must leave margin/padding unset"
        );
    }

    assert!(reader_expected_px[0] > reader_expected_px[1]);
    assert!(reader_expected_px[1] > reader_expected_px[2]);
    assert!(reader_expected_px[2] > reader_expected_px[3]);
    assert_eq!(reader_expected_px[3], SIZE_READER);
}

#[test]
fn markdown_text_view_style_distinguishes_quartz_cool_and_populates_typography_hooks() {
    for is_dark in [false, true] {
        let warm = EditorialPalette::for_style(ThemePalette::EditorialWarm, is_dark);
        let quartz = EditorialPalette::for_style(ThemePalette::QuartzCool, is_dark);

        let warm_style = markdown_text_view_style_for_palette(&warm, false);
        let quartz_style = markdown_text_view_style_for_palette(&quartz, false);

        assert!(
            warm_style != quartz_style,
            "QuartzCool and EditorialWarm Markdown styles must differ (dark={is_dark})"
        );
        assert_ne!(warm_style.foreground(), quartz_style.foreground());
        assert_ne!(warm_style.link(), quartz_style.link());
        assert_ne!(warm_style.code_background(), quartz_style.code_background());
        assert_ne!(warm_style.border(), quartz_style.border());
        assert_ne!(
            warm_style.inline_code().color,
            quartz_style.inline_code().color,
            "QuartzCool inline code ink must differ from EditorialWarm (dark={is_dark})"
        );
        assert_ne!(
            warm_style.inline_code_style().text.color,
            quartz_style.inline_code_style().text.color
        );

        for (name, pal, style) in [
            ("EditorialWarm", warm, warm_style),
            ("QuartzCool", quartz, quartz_style),
        ] {
            assert_eq!(style.paragraph_gap(), rems(PARAGRAPH_GAP_REMS));
            let reader_tv = markdown_text_view_style_for_palette_with_body_px(&pal, false, SIZE_READER);
            for level in 1..=6u8 {
                assert_eq!(style.heading(level), markdown_heading_style(level));
                assert_eq!(
                    reader_tv.heading(level),
                    markdown_heading_style_for_body(level, SIZE_READER)
                );
            }

            let pill = style.inline_code_style();
            assert!(pill.background.is_some(), "{name} dark={is_dark} pill missing bg");
            assert!(
                pill.border_color.is_some(),
                "{name} dark={is_dark} pill missing border_color"
            );
            assert!(
                pill.border_widths.top.is_some() && pill.border_widths.left.is_some(),
                "{name} dark={is_dark} pill missing border widths"
            );
            assert!(
                pill.corner_radii.top_left.is_some(),
                "{name} dark={is_dark} pill missing corner radius"
            );
            assert!(
                pill.padding.left.is_some() && pill.padding.right.is_some(),
                "{name} dark={is_dark} pill missing horizontal padding"
            );
            assert!(
                pill.padding.top.is_none() && pill.padding.bottom.is_none(),
                "{name} dark={is_dark} pill should leave vertical padding unset for gpui-base cap-height centering"
            );

            let (fg, bg, _) = inline_code_colors(&pal);
            let effective_bg = composite_over(bg, pal.bg_card);
            let cr = contrast_ratio(fg, effective_bg);
            assert!(
                cr >= 4.5,
                "{name} dark={is_dark} inline code pill contrast {cr:.2}:1 fell below WCAG AA 4.5:1"
            );

            let quote = style.blockquote_style();
            assert_eq!(
                quote.border_widths.top,
                Some(gpui_kit::px(1.0).into()),
                "{name} dark={is_dark} blockquote must use equal-sided 1px top border"
            );
            assert_eq!(
                quote.border_widths.left, quote.border_widths.top,
                "{name} dark={is_dark} blockquote must not use a thick left stripe"
            );
            assert_eq!(quote.border_widths.right, quote.border_widths.top);
            assert_eq!(quote.border_widths.bottom, quote.border_widths.top);
            assert!(quote.background.is_some());
            assert!(quote.corner_radii.top_left.is_some());

            let cell_features = style
                .table_cell()
                .text
                .font_features
                .as_ref()
                .expect("table_cell must set tnum font_features");
            assert!(
                cell_features
                    .tag_value_list()
                    .iter()
                    .any(|(tag, val)| tag == "tnum" && *val == 1),
                "{name} dark={is_dark} table_cell must enable OpenType tnum"
            );
        }
    }
}

#[test]
fn source_contracts_enforce_proximity_grouping_and_palette_aware_markdown_callers() {
    let popover = desktop_prod_src("workbench_overlays/popover.rs");
    assert!(popover.contains("GAP_GROUP_PX"));
    assert!(popover.contains("GAP_ROW_PX"));
    assert!(popover.contains("SIZE_UI"));
    assert!(
        !popover.contains("h(px(1.0)).bg(pal.border_subtle)"),
        "popover.rs must replace artificial 1px section dividers with proximity spacing"
    );

    let detail_form = desktop_prod_src("workbench_panels/plugins/detail_form.rs");
    assert!(detail_form.contains("GAP_PAIR_PX"));
    assert!(detail_form.contains("GAP_ITEM_PX"));
    assert!(detail_form.contains("GAP_GROUP_PX"));
    assert!(detail_form.contains("SIZE_CAPTION"));
    assert!(
        !detail_form.contains(".border_t_1()"),
        "detail_form.rs must replace artificial section border_t_1 dividers with proximity spacing"
    );

    let card_views = desktop_prod_src("daemon_workbench/render_card_views.rs");
    let cards = desktop_prod_src("daemon_workbench/render_cards.rs");
    let reader = desktop_prod_src("daemon_workbench/render_reader.rs");
    let reader_chrome = desktop_prod_src("daemon_workbench/render_reader_chrome.rs");

    for (name, src) in [
        ("render_card_views.rs", card_views.as_str()),
        ("render_cards.rs", cards.as_str()),
        ("render_reader.rs", reader.as_str()),
    ] {
        assert!(
            !src.contains("build_safe_markdown_view_themed_localized"),
            "{name} must use palette-aware Markdown builders instead of build_safe_markdown_view_themed_localized"
        );
    }

    assert!(card_views.contains("heading_metrics("));
    assert!(card_views.contains("hm.margin_top_px"));
    assert!(card_views.contains("hm.margin_bottom_px"));
    assert!(card_views.contains("hm.chevron_top_px"));

    for token in [
        "MEASURE_READER_PROSE_PX",
        "MEASURE_READER_WIDE_PX",
        "SIZE_READER",
        "LH_READER",
        "build_safe_markdown_view_with_piclist_and_body_px",
        "reader_has_article_header",
        "reader_segment_child_offset",
    ] {
        assert!(
            reader.contains(token),
            "render_reader.rs must reference typography token `{token}`"
        );
    }

    for token in [
        "MEASURE_READER_PROSE_PX",
        "SIZE_DISPLAY",
        "LH_DISPLAY",
        "SIZE_CAPTION",
        "LH_UI",
        "reader_has_article_header",
    ] {
        assert!(
            reader_chrome.contains(token),
            "render_reader_chrome.rs must reference typography token `{token}`"
        );
    }
}
