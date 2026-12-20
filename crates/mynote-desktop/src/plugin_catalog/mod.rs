//! Built-in plugin catalog metadata, localized action labels, option specs, and 3-step scenario scripts.
//! Extracted from `workbench_panels.rs` so UI panel rendering stays decoupled from static catalog data.

use std::collections::BTreeMap;

use mynote_core::plugin::PluginSlot;

use crate::i18n::t;
use crate::protocol::PluginSummaryDto;

mod action_meta;
mod builtins_core;
mod builtins_ext;

pub use action_meta::localized_plugin_action_meta;
pub(crate) use builtins_core::builtin_plugin_metadata;
// ---------- Plugin Manager State & 3-step Scenario 试玩 ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginOptionKind {
    String,
    Number,
    Boolean,
    Secret,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginOptionSpec {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub kind: PluginOptionKind,
    pub required: bool,
    pub default_value: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginActionSpec {
    pub slot: PluginSlot,
    pub action_id: String,
    pub title: String,
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginScenarioStep {
    pub step_index: usize,
    pub title: String,
    pub description: String,
    pub sample_lang: String,
    pub sample_content: String,
    pub slot: PluginSlot,
    pub action_id: String,
}

#[derive(Clone, Debug)]
pub struct PluginCatalogItem {
    pub summary: PluginSummaryDto,
    pub options: Vec<PluginOptionSpec>,
    pub option_values: BTreeMap<String, serde_json::Value>,
    pub effective_values: BTreeMap<String, serde_json::Value>,
    pub configured_secrets: Vec<String>,
    pub actions: Vec<PluginActionSpec>,
    pub scenarios: Vec<PluginScenarioStep>,
}

pub fn localized_plugin_title_and_desc(
    id: &str,
    fallback_name: &str,
    fallback_desc: Option<&str>,
    is_zh: bool,
) -> (String, Option<String>) {
    if !is_zh {
        return (fallback_name.to_string(), fallback_desc.map(ToString::to_string));
    }
    let mapped = match id {
        "agent-board" => Some((
            "跨端 Agent 协同看板",
            "基于端到端加密同步与乐观锁的多机 Agent 任务看板：支持一键初始化专属看板、防撞单认领与交棒、Mermaid 状态流转图检视及保存事件提醒。",
        )),
        "calc" => Some((
            "反应式活算纸",
            "离线精确小数与变量表达式求值：支持行内结果注解、结果表格与原位替换，兼容保险库加密块。",
        )),
        "clip-inbox" => Some((
            "剪贴板灵感分拣收件箱",
            "自动或手动将剪贴板内容按规则归类到指定笔记收件箱，并可配置来源设备与触发前缀。",
        )),
        "dead-drop" => Some((
            "端到端单向盲投递信箱",
            "零信任加密单向投递与离线载荷解封，适合跨设备/外部安全交接。",
        )),
        "dev-toolkit" => Some((
            "研发排版与编解码工作台",
            "零导入离线 JSON/YAML 对比、JWT 解码、Base64/URL 编解码与时间格式化，兼容保险库加密块。",
        )),
        "html-capsule" => Some((
            "离线单文件简报与加密密囊",
            "将笔记导出为零外部依赖的离线 HTML 简报或口令加密单文件密囊。",
        )),
        "json-inspect" => Some((
            "JSON 规范化与结构检视",
            "按键名排序规范化 JSON，提供扁平路径 KV 检视与表格视图，兼容保险库加密块。",
        )),
        "micro-handoff" => Some((
            "跨桌面瞬时微接力",
            "无落盘端到端加密跨桌面瞬时接力通道，支持桌面提醒与设备标签。",
        )),
        "oplog-timeline" => Some((
            "OpLog 变更时间线与换机审计",
            "可视化审阅本地与跨设备操作日志时间线及换机审计摘要。",
        )),
        "piclist" => Some((
            "PicList 图床自动上传与文章转存",
            "专为 Markdown 块打造的 PicList HTTP 图床插件：支持粘贴截图零本地备份直传 PicList、一键下载并转存文章外链与 HTML <img> 图片，并通过同源白名单代理安全内联展示（禁止 SVG 与保险库密文外发）。",
        )),
        "query-runner" => Some((
            "安全 HTTP 与只读 SQL 执行器",
            "内置防 SSRF 的受控 HTTP 请求与隔离只读 SQLite 查询执行器。",
        )),
        "bi-translate" => Some((
            "大模型双向交错翻译与词典",
            "面向普通 Markdown 与文本块的通用大模型双向翻译与词典插件：接入任意 OpenAI 兼容端点（云端 HTTPS 或本机/局域网/Tailscale），支持双向自动语种切换、单词/短语词典模式、SSE 流式重组与代码块无损保留。",
        )),
        "quick-excerpt" => Some((
            "选中内容一键摘录至默认笔记本",
            "在任意应用中选中片段后按下全局摘录热键，自动去缩进、识别语言并可选包裹引用格式，静默写入默认笔记本（如 inbox）。",
        )),
        "ahub-routines" => Some((
            "Agent Hub 定时例程管家",
            "在专属端到端加密笔记本中管理、校验与检视 ahub-assistant 声明式定时例程（ahub-routine/v1）。",
        )),
        _ => None,
    };
    if let Some((title, desc)) = mapped {
        (title.to_string(), Some(desc.to_string()))
    } else {
        (fallback_name.to_string(), fallback_desc.map(ToString::to_string))
    }
}

pub fn localized_plugin_short_name(id: &str, fallback_name: &str, is_zh: bool) -> String {
    if !is_zh {
        let short = match id {
            "agent-board" => Some("Agent Board"),
            "calc" => Some("Calculator"),
            "clip-inbox" => Some("Clip Inbox"),
            "dead-drop" => Some("Dead Drop"),
            "dev-toolkit" => Some("Dev Toolkit"),
            "html-capsule" => Some("HTML Capsule"),
            "json-inspect" => Some("JSON Inspect"),
            "micro-handoff" => Some("Micro Handoff"),
            "oplog-timeline" => Some("OpLog Timeline"),
            "piclist" => Some("PicList"),
            "query-runner" => Some("Query Runner"),
            "bi-translate" => Some("LLM Translate"),
            "quick-excerpt" => Some("Quick Excerpt"),
            "ahub-routines" => Some("Routines"),
            _ => None,
        };
        return short.unwrap_or(fallback_name).to_string();
    }
    let short = match id {
        "agent-board" => Some("协同看板"),
        "calc" => Some("活算纸"),
        "clip-inbox" => Some("灵感收件箱"),
        "dead-drop" => Some("盲投递信箱"),
        "dev-toolkit" => Some("研发工具箱"),
        "html-capsule" => Some("离线密囊"),
        "json-inspect" => Some("JSON 检视"),
        "micro-handoff" => Some("微接力"),
        "oplog-timeline" => Some("OpLog 时间线"),
        "piclist" => Some("PicList"),
        "query-runner" => Some("查询执行器"),
        "bi-translate" => Some("双向翻译"),
        "quick-excerpt" => Some("一键摘录"),
        "ahub-routines" => Some("定时例程"),
        _ => None,
    };
    short.unwrap_or(fallback_name).to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginActionDisplayMeta {
    pub title: String,
    pub description: String,
    pub slot_label: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPluginMenuAction {
    pub plugin_id: String,
    pub plugin_name: String,
    pub slot: PluginSlot,
    pub action_id: String,
    pub title: String,
    pub description: String,
    pub slot_label: &'static str,
    pub raw_title: String,
    pub languages: Vec<String>,
    pub is_tier2: bool,
    pub is_lang_specific: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPluginMenuGroup {
    pub plugin_id: String,
    pub plugin_name: String,
    pub is_tier2: bool,
    pub is_exec: bool,
    pub items: Vec<BlockPluginMenuAction>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockPluginMenuData {
    pub groups: Vec<BlockPluginMenuGroup>,
    pub total_actions: usize,
    pub hidden_tier1_count: usize,
}

pub(crate) fn slot_label_for(slot: PluginSlot, is_zh: bool) -> &'static str {
    match (slot, is_zh) {
        (PluginSlot::Transform, true) => "改写",
        (PluginSlot::Transform, false) => "Transform",
        (PluginSlot::Inspector, true) => "检视",
        (PluginSlot::Inspector, false) => "Inspect",
        (PluginSlot::Command, true) => "命令",
        (PluginSlot::Command, false) => "Command",
        (PluginSlot::Reactor, true) => "响应",
        (PluginSlot::Reactor, false) => "Reactor",
    }
}

pub fn format_required_languages_hint(languages: &[String], is_zh: bool) -> String {
    if languages.is_empty() {
        return if is_zh {
            "适用于所有块".to_string()
        } else {
            "Works on any block".to_string()
        };
    }
    let joined = languages.join("/");
    if is_zh {
        format!("仅支持 {joined} 块")
    } else {
        format!("Requires {joined} block")
    }
}

/// Deduplicate actions contributed to multiple slots with the same `(action_id, is_global)`
/// so Command Palette, Block Submenu, and Plugin Manager never show duplicate rows.
pub fn deduplicated_plugin_actions(actions: &[PluginActionSpec]) -> Vec<PluginActionSpec> {
    fn slot_rank(slot: PluginSlot) -> u8 {
        match slot {
            PluginSlot::Inspector => 3,
            PluginSlot::Command => 2,
            PluginSlot::Transform => 1,
            PluginSlot::Reactor => 0,
        }
    }

    let mut out: Vec<PluginActionSpec> = Vec::new();
    let mut keys: Vec<(String, bool)> = Vec::new();
    for act in actions {
        let key = (act.action_id.clone(), act.languages.is_empty());
        if let Some(pos) = keys.iter().position(|k| k == &key) {
            let existing = &mut out[pos];
            // Merge language filters (empty = universal)
            if existing.languages.is_empty() || act.languages.is_empty() {
                existing.languages.clear();
            } else {
                for lang in &act.languages {
                    if !existing.languages.iter().any(|l| l.eq_ignore_ascii_case(lang)) {
                        existing.languages.push(lang.clone());
                    }
                }
            }
            if slot_rank(act.slot) > slot_rank(existing.slot) {
                existing.slot = act.slot;
                existing.title = act.title.clone();
            }
        } else {
            keys.push(key);
            out.push(act.clone());
        }
    }
    out
}

pub fn build_block_plugin_menu_groups(
    locale: crate::prefs::Locale,
    block_lang: &str,
    block_locked: bool,
    vault_unlocked: bool,
    catalog: &[PluginCatalogItem],
) -> BlockPluginMenuData {
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let s = t(locale);
    let mut data = BlockPluginMenuData::default();
    let mut specific_groups: Vec<BlockPluginMenuGroup> = Vec::new();
    let mut universal_groups: Vec<BlockPluginMenuGroup> = Vec::new();

    for item in catalog {
        if item.summary.id == "quick-excerpt" {
            continue;
        }
        let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
        let is_tier2 = item.summary.tier2_capable && !is_exec;
        let short_name = localized_plugin_short_name(&item.summary.id, &item.summary.name, is_zh);
        let (_, loc_desc) = localized_plugin_title_and_desc(
            &item.summary.id,
            &item.summary.name,
            item.summary.description.as_deref(),
            is_zh,
        );

        let deduped = deduplicated_plugin_actions(&item.actions);
        let mut matched_actions: Vec<BlockPluginMenuAction> = Vec::new();
        for act in deduped {
            let is_lang_specific = !act.languages.is_empty();
            let lang_ok = !is_lang_specific
                || act
                    .languages
                    .iter()
                    .any(|cand| cand.eq_ignore_ascii_case(block_lang));
            if !lang_ok {
                continue;
            }
            if block_locked && !is_tier2 {
                data.hidden_tier1_count += 1;
                continue;
            }
            let disabled_reason = if block_locked && is_tier2 && !vault_unlocked {
                Some(s.vault_locked.to_string())
            } else {
                None
            };
            let meta = localized_plugin_action_meta(
                &item.summary.id,
                act.slot,
                &act.action_id,
                &act.title,
                &act.languages,
                loc_desc.as_deref(),
                is_zh,
            );
            matched_actions.push(BlockPluginMenuAction {
                plugin_id: item.summary.id.clone(),
                plugin_name: short_name.clone(),
                slot: act.slot,
                action_id: act.action_id,
                title: meta.title,
                description: meta.description,
                slot_label: meta.slot_label,
                raw_title: act.title,
                languages: act.languages,
                is_tier2,
                is_lang_specific,
                disabled_reason,
            });
        }

        if matched_actions.is_empty() {
            continue;
        }
        // Language-specific actions appear before universal actions within each plugin group.
        matched_actions.sort_by_key(|a| !a.is_lang_specific);
        let has_specific = matched_actions.iter().any(|a| a.is_lang_specific);
        data.total_actions += matched_actions.len();
        let group = BlockPluginMenuGroup {
            plugin_id: item.summary.id.clone(),
            plugin_name: short_name,
            is_tier2,
            is_exec,
            items: matched_actions,
        };
        if has_specific {
            specific_groups.push(group);
        } else {
            universal_groups.push(group);
        }
    }

    specific_groups.extend(universal_groups);
    data.groups = specific_groups;
    data
}

pub fn filter_block_plugin_menu_groups(data: &BlockPluginMenuData, query: &str) -> Vec<BlockPluginMenuGroup> {
    let q = query.trim();
    if q.is_empty() {
        return data.groups.clone();
    }
    let mut out = Vec::new();
    for group in &data.groups {
        let mut matched_items = Vec::new();
        for item in &group.items {
            let haystack = format!(
                "{} {} {} {} {} {} {}",
                item.title,
                item.description,
                item.plugin_name,
                item.plugin_id,
                item.raw_title,
                item.action_id,
                item.slot_label
            );
            if crate::buffer_match::match_buffer_name(&haystack, q).is_some() {
                matched_items.push(item.clone());
            }
        }
        if !matched_items.is_empty() {
            out.push(BlockPluginMenuGroup {
                plugin_id: group.plugin_id.clone(),
                plugin_name: group.plugin_name.clone(),
                is_tier2: group.is_tier2,
                is_exec: group.is_exec,
                items: matched_items,
            });
        }
    }
    out
}

impl From<PluginSummaryDto> for PluginCatalogItem {
    fn from(summary: PluginSummaryDto) -> Self {
        let (builtin_actions, scenarios, builtin_options) = builtin_plugin_metadata(&summary.id, false);
        let mut actions = Vec::new();
        for t in &summary.contributes.transforms {
            actions.push(PluginActionSpec {
                slot: PluginSlot::Transform,
                action_id: t.id.clone(),
                title: t.title.clone(),
                languages: t.languages.clone(),
            });
        }
        for c in &summary.contributes.commands {
            actions.push(PluginActionSpec {
                slot: PluginSlot::Command,
                action_id: c.id.clone(),
                title: c.title.clone(),
                languages: c.languages.clone(),
            });
        }
        for i in &summary.contributes.inspectors {
            actions.push(PluginActionSpec {
                slot: PluginSlot::Inspector,
                action_id: i.id.clone(),
                title: i.title.clone(),
                languages: i.languages.clone(),
            });
        }
        if actions.is_empty() {
            actions = builtin_actions;
        }
        let options = if !summary.options.is_empty() {
            summary
                .options
                .iter()
                .map(|o| PluginOptionSpec {
                    key: o.key.clone(),
                    label: o.label.clone().unwrap_or_else(|| o.key.clone()),
                    description: o.description.clone(),
                    kind: match o.kind {
                        mynote_core::plugin::PluginOptionKind::String => PluginOptionKind::String,
                        mynote_core::plugin::PluginOptionKind::Number => PluginOptionKind::Number,
                        mynote_core::plugin::PluginOptionKind::Boolean => PluginOptionKind::Boolean,
                        mynote_core::plugin::PluginOptionKind::Secret => PluginOptionKind::Secret,
                    },
                    required: o.required,
                    default_value: o.default.clone(),
                })
                .collect()
        } else {
            builtin_options
        };
        let configured_secrets = summary.configured_secrets.clone();
        Self {
            summary,
            options,
            option_values: BTreeMap::new(),
            effective_values: BTreeMap::new(),
            configured_secrets,
            actions,
            scenarios,
        }
    }
}

/// Resolve localized `(label, description, short_input_placeholder)` for any plugin option,
/// preferring built-in localized metadata when available so raw English manifest strings never
/// leak into Chinese UI or get clipped inside narrow single-line inputs.
pub fn localized_plugin_option_meta(
    plugin_id: &str,
    opt: &PluginOptionSpec,
    is_zh: bool,
) -> (String, Option<String>, String) {
    let (_, _, bi_options) = builtin_plugin_metadata(plugin_id, is_zh);
    let builtin = bi_options.into_iter().find(|b| b.key == opt.key);
    let label = builtin
        .as_ref()
        .map(|b| b.label.clone())
        .unwrap_or_else(|| opt.label.clone());
    let description = builtin
        .and_then(|b| b.description)
        .or_else(|| opt.description.clone());
    let placeholder = match (plugin_id, opt.key.as_str(), is_zh) {
        ("piclist", "endpoint", _) => "http://192.168.31.254:36677/upload".to_string(),
        ("piclist", "picbed", true) => "留空使用 PicList 默认图床".to_string(),
        ("piclist", "picbed", false) => "Blank = PicList default".to_string(),
        ("piclist", "config_name", true) => "留空使用默认配置方案".to_string(),
        ("piclist", "config_name", false) => "Blank = default profile".to_string(),
        ("piclist", "trusted_image_hosts", true) => "例如：img.example.com, *.cdn.com".to_string(),
        ("piclist", "trusted_image_hosts", false) => "e.g. img.example.com, *.cdn.com".to_string(),
        ("piclist", "skip_domains", true) => "例如：badges.example.com".to_string(),
        ("piclist", "skip_domains", false) => "e.g. badges.example.com".to_string(),
        ("piclist", "download_timeout_sec", _) => "15".to_string(),
        ("piclist", "max_images_per_run", _) => "20".to_string(),
        ("bi-translate", "base_url", _) => "https://api.openai.com/v1".to_string(),
        ("bi-translate", "model", _) => "gpt-4o-mini".to_string(),
        ("bi-translate", "source_language", _) => "auto".to_string(),
        ("bi-translate", "target_language", _) => "auto | zh-Hans | en | ja ...".to_string(),
        ("bi-translate", "first_language", _) => "zh-Hans".to_string(),
        ("bi-translate", "second_language", _) => "en".to_string(),
        ("bi-translate", "insert_style", _) => "paragraph | blockquote".to_string(),
        ("quick-excerpt", "default_buffer", _) => "inbox".to_string(),
        ("clip-inbox", "inbox_buffer", _) => "inbox".to_string(),
        ("clip-inbox", "match_prefix", _) => "@inbox".to_string(),
        ("agent-board", "target_buffer", _) => "handoff".to_string(),
        ("dead-drop", "target_buffer", _) => "drops".to_string(),
        ("dead-drop", "drop_prefix", _) => "@drop".to_string(),
        ("dev-toolkit", "delimiter", _) => "===".to_string(),
        ("html-capsule", "theme", _) => "auto | light | dark".to_string(),
        ("oplog-timeline", "target_buffer", _) => "postmortem".to_string(),
        ("query-runner", "sql_db_path", _) => ":memory:".to_string(),
        ("ahub-routines", "target_buffer", _) => "routines".to_string(),
        ("ahub-routines", "default_timezone", _) => "Asia/Shanghai".to_string(),
        _ => label.clone(),
    };
    (label, description, placeholder)
}

/// Concise structured usage notes displayed inside the Plugin Manager panel for built-in plugins.
pub fn builtin_plugin_guide(plugin_id: &str, is_zh: bool) -> Vec<(&'static str, &'static str)> {
    match (plugin_id, is_zh) {
        ("piclist", true) => vec![
            (
                "最小配置",
                "通常只需确认上传接口地址（其余均为选填）；picbed 与 configName 留空即使用 PicList 当前默认图床，修改后点击右下角「保存配置」。",
            ),
            (
                "粘贴 / 拖拽直传",
                "仅在未锁定的 Markdown（markdown / md）块生效：复制截图、网页图片或 PNG/JPEG/WebP/GIF 文件后按 Cmd/Ctrl+V，或直接拖入块卡片即可直传（本地零备份，禁止 SVG）。",
            ),
            (
                "预览与文章转存",
                "上传成功后会自动记住图床域名以支持内联预览；历史笔记外链可在白名单补充域名，或通过命令面板（Cmd/Ctrl+K）批量转存外链图片。",
            ),
        ],
        ("piclist", false) => vec![
            (
                "Minimal Setup",
                "Usually only Upload Endpoint is needed (all other fields are optional). Leave picbed and configName blank to use PicList's active default uploader, then click Save Options.",
            ),
            (
                "Paste & Drop Upload",
                "Works in unlocked Markdown (markdown / md) blocks: press Cmd/Ctrl+V with copied screenshots, images, or PNG/JPEG/WebP/GIF files, or drop them onto a card (zero local backups, SVG blocked).",
            ),
            (
                "Preview & Localization",
                "Uploaded CDN hosts are remembered automatically for inline preview. Add legacy CDN domains under Trusted Image Hosts or run article localization via Cmd/Ctrl+K.",
            ),
        ],
        ("bi-translate", true) => vec![
            (
                "通用 OpenAI 兼容端点",
                "支持任意云端 OpenAI 兼容 HTTPS 服务（如 OpenAI、DeepSeek、通义千问、Gemini、OpenRouter，需填 API Key）以及本机 Ollama/vLLM、局域网或 Tailscale 上的免鉴权 HTTP 服务。",
            ),
            (
                "Bob 双向语种对与无损交错",
                "目标语言设为 auto 时自动在 first_language 与 second_language 间逐段双向互译（默认 zh-Hans 与 en 互译），完整跳过 YAML 头、代码块、公式与表格并幂等跳过已插入译文。",
            ),
            (
                "单词词典模式与语法精讲",
                "开启 dictionary_mode 后，单个单词或短语自动输出音标、词性释义、词形变化与双语例句；也可单独运行「词典查词」或「六维语法与表达精讲」只读检视。",
            ),
        ],
        ("bi-translate", false) => vec![
            (
                "Universal OpenAI-Compatible Endpoints",
                "Connect to any cloud HTTPS OpenAI-compatible API (OpenAI, DeepSeek, Qwen, Gemini, OpenRouter; API Key required) or unauthenticated localhost/LAN/Tailscale HTTP servers such as Ollama or vLLM.",
            ),
            (
                "Bob-Style Bidirectional Language Pair",
                "With target_language='auto', each prose paragraph switches bidirectionally between first_language and second_language (default zh-Hans <-> en) while preserving front matter, code fences, math, and tables.",
            ),
            (
                "Dictionary Mode & Study Inspector",
                "With dictionary_mode enabled, single words and short phrases return phonetics, POS definitions, inflections, and bilingual examples. Run Dictionary Lookup or Grammar Breakdown for read-only views.",
            ),
        ],
        ("quick-excerpt", true) => vec![(
            "全局快捷键一键摘录",
            "在任意应用中选中文本后按全局摘录热键（默认 ⌃⌥D / Ctrl+Alt+D，可在右上角「偏好设置」中点击修改），无需唤起主窗口即可静默摘录到默认笔记本。macOS 首次跨应用划词需在「系统设置 - 辅助功能」中授权 MyNote；亦支持系统「服务 -> Send Selection to MyNote Default Buffer」。",
        )],
        ("quick-excerpt", false) => vec![(
            "One-Key Global Shortcut",
            "Select text in any app and press the global excerpt hotkey (default Ctrl/⌃+Alt/⌥+D, customizable in Preferences) to silently format and append it to your default notebook without raising the main window. Grant Accessibility access on first use on macOS, or use macOS Services.",
        )],
        _ => Vec::new(),
    }
}
