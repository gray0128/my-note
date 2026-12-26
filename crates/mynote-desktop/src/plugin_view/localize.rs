//! Host-side ZH/EN localization for plugin short names, declarative View titles,
//! Diff labels, Table column headers, PicList status tokens, and plugin tray UI copy.

use crate::prefs::Locale;

#[derive(Clone, Copy, Debug)]
pub(crate) struct PluginUiText {
    pub preview: &'static str,
    pub diff: &'static str,
    pub apply: &'static str,
    pub insert_below: &'static str,
    pub copy: &'static str,
    pub copy_md: &'static str,
    pub copy_csv: &'static str,
    pub copy_json: &'static str,
    pub copy_source: &'static str,
    pub copy_all: &'static str,
    pub click_to_copy: &'static str,
    pub expand: &'static str,
    pub collapse: &'static str,
    pub rerun: &'static str,
    pub cancel: &'static str,
    pub retry: &'static str,
    pub open_settings: &'static str,
    pub keep_lang: &'static str,
    pub no_differences: &'static str,
    pub empty_table: &'static str,
    pub empty_kv: &'static str,
    pub empty_gutter: &'static str,
    pub no_output_suffix: &'static str,
}

const UI_TEXT_ZH: PluginUiText = PluginUiText {
    preview: "预览",
    diff: "差异",
    apply: "应用替换",
    insert_below: "插入下方",
    copy: "复制",
    copy_md: "复制 Markdown",
    copy_csv: "复制 CSV",
    copy_json: "复制 JSON",
    copy_source: "复制源码",
    copy_all: "复制全部",
    click_to_copy: "点击复制",
    expand: "展开",
    collapse: "收起",
    rerun: "重新运行",
    cancel: "取消",
    retry: "重试",
    open_settings: "打开设置",
    keep_lang: "保持原语言",
    no_differences: "无差异",
    empty_table: "无匹配记录",
    empty_kv: "未检测到可解析项",
    empty_gutter: "未检测到可计算的表达式或标记",
    no_output_suffix: "无变更输出",
};

const UI_TEXT_EN: PluginUiText = PluginUiText {
    preview: "Preview",
    diff: "Diff",
    apply: "Apply",
    insert_below: "Insert",
    copy: "Copy",
    copy_md: "Copy MD",
    copy_csv: "Copy CSV",
    copy_json: "Copy JSON",
    copy_source: "Copy Source",
    copy_all: "Copy All",
    click_to_copy: "Click to copy",
    expand: "Expand",
    collapse: "Collapse",
    rerun: "Re-run",
    cancel: "Cancel",
    retry: "Retry",
    open_settings: "Open Settings",
    keep_lang: "Keep language",
    no_differences: "No differences",
    empty_table: "No rows",
    empty_kv: "No items found",
    empty_gutter: "No expressions or annotations found",
    no_output_suffix: "no output",
};

pub(crate) fn ui_text(locale: Locale) -> PluginUiText {
    if is_zh(locale) { UI_TEXT_ZH } else { UI_TEXT_EN }
}

#[inline]
pub(crate) fn is_zh(locale: Locale) -> bool {
    matches!(locale, Locale::ZhCn)
}

/// Resolve a plugin's localized human-readable short name instead of its raw slug.
pub fn localize_plugin_name(plugin_id: &str, locale: Locale) -> String {
    let trimmed = plugin_id.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    crate::plugin_catalog::localized_plugin_short_name(trimmed, trimmed, is_zh(locale))
}

/// Localize known plugin `PluginResult::View { title }` strings across ZH and EN locales.
pub fn localize_view_title(plugin_id: &str, raw_title: &str, locale: Locale) -> String {
    let trimmed = raw_title.trim();
    if trimmed.is_empty() {
        return localize_plugin_name(plugin_id, locale);
    }
    let zh = is_zh(locale);

    // Prefix-parameterized dictionary titles: "Dictionary · <term>" <-> "词典 · <term>"
    if let Some(term) = trimmed
        .strip_prefix("Dictionary · ")
        .or_else(|| trimmed.strip_prefix("Dictionary ·"))
        .or_else(|| trimmed.strip_prefix("词典 · "))
        .or_else(|| trimmed.strip_prefix("词典 ·"))
    {
        let term = term.trim();
        return if zh {
            format!("词典 · {term}")
        } else {
            format!("Dictionary · {term}")
        };
    }

    // Parameterized SQL query titles preserving optional truncation/row suffixes.
    if let Some(rest) = trimmed.strip_prefix("SQL Query Result") {
        if !zh {
            return format!("SQL Query Result{rest}");
        }
        let suffix = rest.trim();
        if let Some(n) = suffix
            .strip_prefix("(truncated at ")
            .and_then(|s| s.strip_suffix(" rows)"))
        {
            return format!("SQL 查询结果（仅展示前 {n} 行）");
        }
        return format!("SQL 查询结果{rest}");
    }

    let mapped = match trimmed {
        "Bilingual Translation Preview" | "双语翻译预览" => Some(if zh {
            "双语翻译预览"
        } else {
            "Bilingual Translation Preview"
        }),
        "语法与表达精讲" | "Grammar & Expression Guide" => Some(if zh {
            "语法与表达精讲"
        } else {
            "Grammar & Expression Guide"
        }),
        "Calculation Summary" | "计算汇总" => {
            Some(if zh { "计算汇总" } else { "Calculation Summary" })
        }
        "JSON Structure" | "JSON 结构" => Some(if zh { "JSON 结构" } else { "JSON Structure" }),
        "JSON Table" | "JSON 表格" => Some(if zh { "JSON 表格" } else { "JSON Table" }),
        "Semantic Diff" | "语义对比" => Some(if zh { "语义对比" } else { "Semantic Diff" }),
        "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)"
        | "Token & Time Inspector"
        | "开发令牌与时间解析" => Some(if zh {
            "开发令牌与时间解析"
        } else {
            "Token & Time Inspector"
        }),
        "Render Agent Board Mermaid Flow" | "Agent Board Flow" | "协同看板流程图" => Some(if zh {
            "协同看板流程图"
        } else {
            "Agent Board Flow"
        }),
        "Inspect Agent Board Summary" | "Agent Board Summary" | "协同看板摘要" => Some(if zh {
            "协同看板摘要"
        } else {
            "Agent Board Summary"
        }),
        "Dead-Drop Envelope" | "盲投递信封" => Some(if zh {
            "盲投递信封"
        } else {
            "Dead-Drop Envelope"
        }),
        "Standalone clip-write Dead-Drop Client" | "Standalone Dead-Drop Client" | "独立投递客户端脚本" => {
            Some(if zh {
                "独立投递客户端脚本"
            } else {
                "Standalone Dead-Drop Client"
            })
        }
        "Self-Contained Offline HTML" | "离线单文件 HTML" => Some(if zh {
            "离线单文件 HTML"
        } else {
            "Self-Contained Offline HTML"
        }),
        "Block Session Timeline" | "块操作时间线" => Some(if zh {
            "块操作时间线"
        } else {
            "Block Session Timeline"
        }),
        "OpLog Session Timeline" | "OpLog 操作时间线" => Some(if zh {
            "OpLog 操作时间线"
        } else {
            "OpLog Session Timeline"
        }),
        "Context Handoff Digest" | "跨端上下文交接摘要" => Some(if zh {
            "跨端上下文交接摘要"
        } else {
            "Context Handoff Digest"
        }),
        "Markdown Image Links Audit (PicList)" | "文章图片外链检查" => Some(if zh {
            "文章图片外链检查"
        } else {
            "Markdown Image Links Audit (PicList)"
        }),
        "PicList Server Status" | "PicList 服务状态" => Some(if zh {
            "PicList 服务状态"
        } else {
            "PicList Server Status"
        }),
        _ => None,
    };

    mapped
        .map(ToString::to_string)
        .unwrap_or_else(|| trimmed.to_string())
}

/// Localize standard Diff side labels (`Original`/`Bilingual`, `Before`/`After`, `Left`/`Right`)
/// while preserving caller-supplied custom labels verbatim.
pub fn localize_diff_label(label: Option<&str>, is_after: bool, locale: Locale) -> String {
    let zh = is_zh(locale);
    let raw = label.map(str::trim).filter(|s| !s.is_empty());
    let Some(raw) = raw else {
        return match (is_after, zh) {
            (false, true) => "变更前".to_string(),
            (true, true) => "变更后".to_string(),
            (false, false) => "Before".to_string(),
            (true, false) => "After".to_string(),
        };
    };

    match raw {
        "Original" => if zh { "原文" } else { "Original" }.to_string(),
        "Bilingual" => if zh { "双语" } else { "Bilingual" }.to_string(),
        "Before" => if zh { "变更前" } else { "Before" }.to_string(),
        "After" => if zh { "变更后" } else { "After" }.to_string(),
        "Left" => if zh { "左侧" } else { "Left" }.to_string(),
        "Right" => if zh { "右侧" } else { "Right" }.to_string(),
        other => other.to_string(),
    }
}

/// Localize well-known plugin table column headers while keeping arbitrary SQL column names intact.
pub fn localize_table_header(plugin_id: &str, header: &str, locale: Locale) -> String {
    let trimmed = header.trim();
    if trimmed.is_empty() || plugin_id == "query-runner" {
        return trimmed.to_string();
    }
    let zh = is_zh(locale);
    let mapped = match trimmed {
        "line" | "Line" => Some(if zh { "行号" } else { "Line" }),
        "variable" => Some(if zh { "变量" } else { "Variable" }),
        "expression" => Some(if zh { "表达式" } else { "Expression" }),
        "value" => Some(if zh {
            if plugin_id == "calc" { "结果" } else { "值" }
        } else {
            "Value"
        }),
        "Syntax" => Some(if zh { "语法" } else { "Syntax" }),
        "Status" => Some(if zh { "状态" } else { "Status" }),
        "Host" => Some(if zh { "域名" } else { "Host" }),
        "Alt & URL" => Some(if zh { "描述与链接" } else { "Alt & URL" }),
        "key" => Some(if zh { "键" } else { "Key" }),
        "type" => Some(if zh { "类型" } else { "Type" }),
        "index" => Some(if zh { "序号" } else { "Index" }),
        _ => None,
    };
    mapped
        .map(ToString::to_string)
        .unwrap_or_else(|| trimmed.to_string())
}

/// Semantic tone classification for known machine-readable status tokens (e.g. `piclist`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellSemanticTone {
    Normal,
    Green,
    Amber,
    Red,
    Muted,
}

/// Localize known `piclist` snake_case status/syntax tokens for human-readable table display.
pub fn localize_table_cell(plugin_id: &str, cell: &str, locale: Locale) -> String {
    localize_table_cell_with_tone(plugin_id, cell, locale).0
}

pub(crate) fn localize_table_cell_with_tone(
    plugin_id: &str,
    cell: &str,
    locale: Locale,
) -> (String, CellSemanticTone) {
    let trimmed = cell.trim();
    if plugin_id == "query-runner" {
        return (cell.to_string(), CellSemanticTone::Normal);
    }
    let zh = is_zh(locale);
    match trimmed {
        "external_pending" => (
            if zh { "待转存" } else { "Pending" }.to_string(),
            CellSemanticTone::Amber,
        ),
        "hosted_trusted" => (
            if zh { "已托管" } else { "Hosted" }.to_string(),
            CellSemanticTone::Green,
        ),
        "blocked_svg_or_scheme" => (
            if zh { "已拦截" } else { "Blocked" }.to_string(),
            CellSemanticTone::Red,
        ),
        "skipped_domain" => (
            if zh { "已跳过" } else { "Skipped" }.to_string(),
            CellSemanticTone::Muted,
        ),
        "local_or_relative" => (
            if zh { "本地路径" } else { "Local" }.to_string(),
            CellSemanticTone::Muted,
        ),
        "data_image" => (
            if zh { "内联图片" } else { "Inline Image" }.to_string(),
            CellSemanticTone::Normal,
        ),
        "html_img" => (
            if zh { "HTML 图片" } else { "HTML Image" }.to_string(),
            CellSemanticTone::Normal,
        ),
        "ref_def" => (
            if zh { "引用定义" } else { "Ref Def" }.to_string(),
            CellSemanticTone::Normal,
        ),
        "inline_md" => ("Markdown".to_string(), CellSemanticTone::Normal),
        _ => (cell.to_string(), CellSemanticTone::Normal),
    }
}

pub(crate) fn format_table_badge(rows: usize, cols: usize, locale: Locale) -> String {
    if is_zh(locale) {
        format!("{rows} 行 · {cols} 列")
    } else {
        let r_unit = if rows == 1 { "row" } else { "rows" };
        let c_unit = if cols == 1 { "col" } else { "cols" };
        format!("{rows} {r_unit} · {cols} {c_unit}")
    }
}

pub(crate) fn format_kv_badge(count: usize, locale: Locale) -> String {
    if is_zh(locale) {
        format!("{count} 项")
    } else if count == 1 {
        "1 item".to_string()
    } else {
        format!("{count} items")
    }
}

pub(crate) fn format_code_badge(lang: &str, lines: usize, locale: Locale) -> String {
    if is_zh(locale) {
        format!("{lang} · {lines} 行")
    } else if lines == 1 {
        format!("{lang} · 1 line")
    } else {
        format!("{lang} · {lines} lines")
    }
}

pub(crate) fn format_gutter_header(plugin_name: &str, count: usize, locale: Locale) -> String {
    if is_zh(locale) {
        format!("{plugin_name} · {count} 条注解")
    } else if count == 1 {
        format!("{plugin_name} · 1 annotation")
    } else {
        format!("{plugin_name} · {count} annotations")
    }
}

pub(crate) fn format_replace_summary(
    plugin_name: &str,
    byte_len: usize,
    lang: Option<&str>,
    locale: Locale,
) -> String {
    let ui = ui_text(locale);
    let lang_label = lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(ui.keep_lang);
    if is_zh(locale) {
        format!("{plugin_name} · 替换就绪（{byte_len} B · {lang_label}）")
    } else {
        format!("{plugin_name} · Replacement ready ({byte_len} B · {lang_label})")
    }
}

pub(crate) fn format_insert_summary(
    plugin_name: &str,
    lang: &str,
    buffer: Option<&str>,
    byte_len: usize,
    locale: Locale,
) -> String {
    let target_note = buffer
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|b| format!(" → {b}"))
        .unwrap_or_default();
    if is_zh(locale) {
        format!("{plugin_name} · 建议插入 {lang} 块{target_note}（{byte_len} B）")
    } else {
        format!("{plugin_name} · Suggested {lang} block{target_note} ({byte_len} B)")
    }
}

pub(crate) fn format_loading_message(plugin_id: &str, action_title: &str, locale: Locale) -> String {
    let plugin = localize_plugin_name(plugin_id, locale);
    let action = action_title.trim();
    if is_zh(locale) {
        if action.is_empty() {
            format!("正在执行「{plugin}」…")
        } else {
            format!("正在执行「{plugin} · {action}」…")
        }
    } else if action.is_empty() {
        format!("Running {plugin}…")
    } else {
        format!("Running {plugin} · {action}…")
    }
}

pub(crate) fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF
        )
    })
}

pub(crate) fn preview_excerpt(text: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out = String::new();
    for (lines, line) in text.split('\n').enumerate() {
        if lines >= max_lines || out.chars().count() >= max_chars {
            out.push_str("\n...");
            break;
        }
        if lines > 0 {
            out.push('\n');
        }
        for ch in line.chars() {
            if out.chars().count() >= max_chars {
                out.push_str("...");
                return out;
            }
            out.push(ch);
        }
    }
    out
}

pub(crate) fn normalize_single_line(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_none() || max_chars <= 1 {
        prefix
    } else {
        format!("{prefix}…")
    }
}
