//! Declarative UI metadata for built-in plugin option forms (Basic vs Advanced grouping,
//! semantic segmented/preset/multiline controls, units, and customized-value detection).
//! Keeps `mynote-core`'s frozen `PluginOptionKind` ABI untouched while enabling rich host UI.

use super::{PluginOptionKind, PluginOptionSpec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionTier {
    Basic,
    Advanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionEnumChoice {
    pub value: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
}

impl OptionEnumChoice {
    pub const fn new(value: &'static str, label_zh: &'static str, label_en: &'static str) -> Self {
        Self {
            value,
            label_zh,
            label_en,
        }
    }

    pub fn label(&self, is_zh: bool) -> &'static str {
        if is_zh { self.label_zh } else { self.label_en }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionControlKind {
    Default,
    /// Render as segmented control (`ui_segmented_track` / `ui_segmented_item`).
    Segmented(&'static [OptionEnumChoice]),
    /// Render quick preset chips above/below a text input (for language codes, etc.).
    Presets(&'static [OptionEnumChoice]),
    /// Render taller / multiline-friendly text input for glossary, prompts, JSON, context.
    Multiline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionUiMeta {
    pub tier: OptionTier,
    pub section_zh: Option<&'static str>,
    pub section_en: Option<&'static str>,
    pub control: OptionControlKind,
    pub unit_zh: Option<&'static str>,
    pub unit_en: Option<&'static str>,
}

impl OptionUiMeta {
    pub const fn basic_default() -> Self {
        Self {
            tier: OptionTier::Basic,
            section_zh: None,
            section_en: None,
            control: OptionControlKind::Default,
            unit_zh: None,
            unit_en: None,
        }
    }

    pub const fn with_section(mut self, zh: &'static str, en: &'static str) -> Self {
        self.section_zh = Some(zh);
        self.section_en = Some(en);
        self
    }

    pub const fn with_control(mut self, control: OptionControlKind) -> Self {
        self.control = control;
        self
    }

    pub const fn with_unit(mut self, zh: &'static str, en: &'static str) -> Self {
        self.unit_zh = Some(zh);
        self.unit_en = Some(en);
        self
    }

    pub const fn advanced() -> Self {
        Self {
            tier: OptionTier::Advanced,
            ..Self::basic_default()
        }
    }

    pub fn section(&self, is_zh: bool) -> Option<&'static str> {
        if is_zh { self.section_zh } else { self.section_en }
    }

    pub fn unit(&self, is_zh: bool) -> Option<&'static str> {
        if is_zh { self.unit_zh } else { self.unit_en }
    }
}

pub const BI_TRANSLATE_INSERT_STYLE_CHOICES: &[OptionEnumChoice] = &[
    OptionEnumChoice::new("paragraph", "段落交错", "Paragraph"),
    OptionEnumChoice::new("blockquote", "引用块", "Blockquote"),
];

pub const BI_TRANSLATE_LANG_AUTO_PRESETS: &[OptionEnumChoice] = &[
    OptionEnumChoice::new("auto", "自动", "Auto"),
    OptionEnumChoice::new("zh-Hans", "简体中文", "ZH-Hans"),
    OptionEnumChoice::new("en", "英语", "English"),
    OptionEnumChoice::new("ja", "日语", "Japanese"),
    OptionEnumChoice::new("ko", "韩语", "Korean"),
    OptionEnumChoice::new("zh-Hant", "繁体中文", "ZH-Hant"),
];

pub const BI_TRANSLATE_LANG_PAIR_PRESETS: &[OptionEnumChoice] = &[
    OptionEnumChoice::new("zh-Hans", "简体中文", "ZH-Hans"),
    OptionEnumChoice::new("en", "英语", "English"),
    OptionEnumChoice::new("ja", "日语", "Japanese"),
    OptionEnumChoice::new("ko", "韩语", "Korean"),
    OptionEnumChoice::new("zh-Hant", "繁体中文", "ZH-Hant"),
];

pub const HTML_CAPSULE_THEME_CHOICES: &[OptionEnumChoice] = &[
    OptionEnumChoice::new("auto", "跟随系统", "Auto"),
    OptionEnumChoice::new("light", "浅色", "Light"),
    OptionEnumChoice::new("dark", "深色", "Dark"),
];

/// Resolve declarative UI metadata (Basic/Advanced tier, section header, control type, unit suffix)
/// for a plugin option key.
pub fn option_ui_meta(plugin_id: &str, key: &str) -> OptionUiMeta {
    match (plugin_id, key) {
        // bi-translate: 6 Basic + 13 Advanced = 19 options
        ("bi-translate", "api_key" | "base_url" | "model") => {
            OptionUiMeta::basic_default().with_section("模型服务", "Model Endpoint")
        }
        ("bi-translate", "target_language") => OptionUiMeta::basic_default()
            .with_section("翻译行为", "Translation Behavior")
            .with_control(OptionControlKind::Presets(BI_TRANSLATE_LANG_AUTO_PRESETS)),
        ("bi-translate", "insert_style") => OptionUiMeta::basic_default()
            .with_section("翻译行为", "Translation Behavior")
            .with_control(OptionControlKind::Segmented(BI_TRANSLATE_INSERT_STYLE_CHOICES)),
        ("bi-translate", "dictionary_mode") => {
            OptionUiMeta::basic_default().with_section("翻译行为", "Translation Behavior")
        }
        ("bi-translate", "source_language") => OptionUiMeta::advanced()
            .with_section("语种对设置", "Language Pair")
            .with_control(OptionControlKind::Presets(BI_TRANSLATE_LANG_AUTO_PRESETS)),
        ("bi-translate", "first_language" | "second_language") => OptionUiMeta::advanced()
            .with_section("语种对设置", "Language Pair")
            .with_control(OptionControlKind::Presets(BI_TRANSLATE_LANG_PAIR_PRESETS)),
        ("bi-translate", "context" | "glossary" | "custom_prompt") => OptionUiMeta::advanced()
            .with_section("提示词与术语", "Prompting & Glossary")
            .with_control(OptionControlKind::Multiline),
        ("bi-translate", "style") => {
            OptionUiMeta::advanced().with_section("提示词与术语", "Prompting & Glossary")
        }
        ("bi-translate", "stream" | "temperature" | "top_p") => {
            OptionUiMeta::advanced().with_section("采样与传输", "Sampling & Transport")
        }
        ("bi-translate", "max_tokens") => OptionUiMeta::advanced()
            .with_section("采样与传输", "Sampling & Transport")
            .with_unit("Token", "tokens"),
        ("bi-translate", "extra_json") => OptionUiMeta::advanced()
            .with_section("采样与传输", "Sampling & Transport")
            .with_control(OptionControlKind::Multiline),
        ("bi-translate", "http_timeout_sec") => OptionUiMeta::advanced()
            .with_section("采样与传输", "Sampling & Transport")
            .with_unit("秒", "s"),

        // piclist: 3 Basic + 7 Advanced = 10 options
        ("piclist", "endpoint" | "server_key" | "auto_upload_paste") => {
            OptionUiMeta::basic_default().with_section("连接与上传", "Connection & Upload")
        }
        ("piclist", "picbed" | "config_name" | "trusted_image_hosts" | "skip_domains") => {
            OptionUiMeta::advanced().with_section("图床与白名单", "Uploader & Allowlist")
        }
        ("piclist", "download_timeout_sec") => OptionUiMeta::advanced()
            .with_section("批量转存限制", "Batch Limits")
            .with_unit("秒", "s"),
        ("piclist", "max_images_per_run") => OptionUiMeta::advanced()
            .with_section("批量转存限制", "Batch Limits")
            .with_unit("张", "imgs"),
        ("piclist", "allow_private_download") => {
            OptionUiMeta::advanced().with_section("批量转存限制", "Batch Limits")
        }

        // html-capsule: 3 Basic + 2 Advanced = 5 options
        ("html-capsule", "output_dir" | "passphrase") => OptionUiMeta::basic_default(),
        ("html-capsule", "theme") => OptionUiMeta::basic_default()
            .with_control(OptionControlKind::Segmented(HTML_CAPSULE_THEME_CHOICES)),
        ("html-capsule", "include_shred_banner") => OptionUiMeta::advanced(),
        ("html-capsule", "pbkdf2_iterations") => OptionUiMeta::advanced().with_unit("次", "iters"),

        // query-runner: 4 Basic (HTTP + SQLite sections) + 3 Advanced = 7 options
        ("query-runner", "bearer_token") => {
            OptionUiMeta::basic_default().with_section("HTTP 请求", "HTTP Request")
        }
        ("query-runner", "http_timeout_sec") => OptionUiMeta::basic_default()
            .with_section("HTTP 请求", "HTTP Request")
            .with_unit("秒", "s"),
        ("query-runner", "sql_db_path") => {
            OptionUiMeta::basic_default().with_section("SQLite 查询", "SQLite Query")
        }
        ("query-runner", "max_sql_rows") => OptionUiMeta::basic_default()
            .with_section("SQLite 查询", "SQLite Query")
            .with_unit("行", "rows"),
        ("query-runner", "allow_private_network" | "use_hurl_if_available") => {
            OptionUiMeta::advanced().with_section("HTTP 安全与高级", "HTTP Security & Advanced")
        }
        ("query-runner", "max_response_bytes") => OptionUiMeta::advanced()
            .with_section("HTTP 安全与高级", "HTTP Security & Advanced")
            .with_unit("字节", "B"),

        // Compact built-in plugins (all Basic, with semantic units where numeric)
        ("calc", "precision") => OptionUiMeta::basic_default().with_unit("位", "digits"),
        ("json-inspect", "indent") => OptionUiMeta::basic_default().with_unit("空格", "spaces"),
        ("dev-toolkit", "indent") => OptionUiMeta::basic_default().with_unit("空格", "spaces"),
        ("dead-drop", "max_drops_per_min") => OptionUiMeta::basic_default().with_unit("次/分", "/min"),
        ("oplog-timeline", "since_hours") => OptionUiMeta::basic_default().with_unit("小时", "h"),
        ("oplog-timeline", "max_blocks") => OptionUiMeta::basic_default().with_unit("块", "blocks"),
        ("ahub-routines", "max_routines") => OptionUiMeta::basic_default().with_unit("条", "items"),

        _ => OptionUiMeta::basic_default(),
    }
}

fn value_as_f64(val: &serde_json::Value) -> Option<f64> {
    match val {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<f64>().ok().filter(|n| n.is_finite())
            }
        }
        _ => None,
    }
}

fn value_as_bool(val: &serde_json::Value) -> Option<bool> {
    match val {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Returns true when an option's effective/draft value differs from its schema default,
/// used to display `"N 项已自定义"` / `"N customized"` badges on collapsed Advanced sections.
pub fn is_plugin_option_customized(opt: &PluginOptionSpec, val: Option<&serde_json::Value>) -> bool {
    let Some(val) = val else {
        return false;
    };
    if val.is_null() {
        return false;
    }

    match opt.kind {
        PluginOptionKind::Secret => val.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false),
        PluginOptionKind::Boolean => {
            let cur = value_as_bool(val);
            let def = opt
                .default_value
                .as_ref()
                .and_then(value_as_bool)
                .unwrap_or(false);
            cur.is_some_and(|b| b != def)
        }
        PluginOptionKind::Number => {
            if let Some(s) = val.as_str()
                && s.trim().is_empty()
            {
                return false;
            }
            match (
                value_as_f64(val),
                opt.default_value.as_ref().and_then(value_as_f64),
            ) {
                (Some(cur), Some(def)) => (cur - def).abs() > 1e-9,
                (Some(_), None) => true,
                (None, _) => true,
            }
        }
        PluginOptionKind::String => {
            if let Some(cur_s) = val.as_str() {
                let def_s = opt.default_value.as_ref().and_then(|d| d.as_str()).unwrap_or("");
                cur_s != def_s
            } else {
                opt.default_value.as_ref() != Some(val)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_catalog::builtin_plugin_metadata;

    #[test]
    fn option_ui_tiers_split_large_plugins_cleanly() {
        let count_tiers = |pid: &str| {
            let (_, opts) = builtin_plugin_metadata(pid, true);
            let basic = opts
                .iter()
                .filter(|o| option_ui_meta(pid, &o.key).tier == OptionTier::Basic)
                .count();
            let adv = opts
                .iter()
                .filter(|o| option_ui_meta(pid, &o.key).tier == OptionTier::Advanced)
                .count();
            (opts.len(), basic, adv)
        };

        assert_eq!(count_tiers("bi-translate"), (19, 6, 13));
        assert_eq!(count_tiers("piclist"), (10, 3, 7));
        assert_eq!(count_tiers("html-capsule"), (5, 3, 2));
        assert_eq!(count_tiers("query-runner"), (7, 4, 3));

        for small in [
            "calc",
            "json-inspect",
            "dev-toolkit",
            "agent-board",
            "clip-inbox",
            "dead-drop",
            "micro-handoff",
            "oplog-timeline",
            "quick-excerpt",
            "ahub-routines",
        ] {
            let (total, basic, adv) = count_tiers(small);
            assert!(total > 0, "{small} must define options");
            assert_eq!(basic, total, "{small} options should default to Basic tier");
            assert_eq!(adv, 0);
        }

        assert!(matches!(
            option_ui_meta("bi-translate", "insert_style").control,
            OptionControlKind::Segmented(choices) if choices.len() == 2
        ));
        assert!(matches!(
            option_ui_meta("bi-translate", "target_language").control,
            OptionControlKind::Presets(presets) if presets.len() >= 6
        ));
        assert_eq!(
            option_ui_meta("bi-translate", "glossary").control,
            OptionControlKind::Multiline
        );
        assert!(matches!(
            option_ui_meta("html-capsule", "theme").control,
            OptionControlKind::Segmented(choices) if choices.len() == 3
        ));
        assert_eq!(
            option_ui_meta("query-runner", "max_response_bytes").unit(true),
            Some("字节")
        );
        assert_eq!(
            option_ui_meta("query-runner", "max_response_bytes").unit(false),
            Some("B")
        );
    }

    #[test]
    fn is_plugin_option_customized_handles_all_kinds_and_draft_types() {
        let str_opt = PluginOptionSpec {
            key: "target_language".into(),
            label: "Target".into(),
            description: None,
            kind: PluginOptionKind::String,
            required: false,
            default_value: Some(serde_json::json!("auto")),
        };
        assert!(!is_plugin_option_customized(&str_opt, None));
        assert!(!is_plugin_option_customized(
            &str_opt,
            Some(&serde_json::json!("auto"))
        ));
        assert!(is_plugin_option_customized(
            &str_opt,
            Some(&serde_json::json!("ja"))
        ));

        let num_opt = PluginOptionSpec {
            key: "http_timeout_sec".into(),
            label: "Timeout".into(),
            description: None,
            kind: PluginOptionKind::Number,
            required: false,
            default_value: Some(serde_json::json!(10)),
        };
        assert!(!is_plugin_option_customized(
            &num_opt,
            Some(&serde_json::json!(10))
        ));
        assert!(!is_plugin_option_customized(
            &num_opt,
            Some(&serde_json::json!(10.0))
        ));
        assert!(!is_plugin_option_customized(
            &num_opt,
            Some(&serde_json::json!("10"))
        ));
        assert!(!is_plugin_option_customized(
            &num_opt,
            Some(&serde_json::json!(""))
        ));
        assert!(is_plugin_option_customized(
            &num_opt,
            Some(&serde_json::json!(20))
        ));
        assert!(is_plugin_option_customized(
            &num_opt,
            Some(&serde_json::json!("20"))
        ));

        let bool_opt = PluginOptionSpec {
            key: "stream".into(),
            label: "Stream".into(),
            description: None,
            kind: PluginOptionKind::Boolean,
            required: false,
            default_value: Some(serde_json::json!(false)),
        };
        assert!(!is_plugin_option_customized(
            &bool_opt,
            Some(&serde_json::json!(false))
        ));
        assert!(is_plugin_option_customized(
            &bool_opt,
            Some(&serde_json::json!(true))
        ));

        let secret_opt = PluginOptionSpec {
            key: "api_key".into(),
            label: "API Key".into(),
            description: None,
            kind: PluginOptionKind::Secret,
            required: false,
            default_value: None,
        };
        assert!(!is_plugin_option_customized(&secret_opt, None));
        assert!(!is_plugin_option_customized(
            &secret_opt,
            Some(&serde_json::json!("  "))
        ));
        assert!(is_plugin_option_customized(
            &secret_opt,
            Some(&serde_json::json!("sk-draft"))
        ));
    }
}
