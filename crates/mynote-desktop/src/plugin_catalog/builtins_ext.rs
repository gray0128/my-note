use super::*;

pub(super) fn builtin_plugin_metadata_ext(
    plugin_id: &str,
    is_zh: bool,
) -> (
    Vec<PluginActionSpec>,
    Vec<PluginScenarioStep>,
    Vec<PluginOptionSpec>,
) {
    match plugin_id {
        "bi-translate" => {
            let sample_md = if is_zh {
                "# 大模型双语交错示例\n\nZero-knowledge end-to-end encryption keeps sensitive notes unreadable on the relay server.\n\n```rust\nlet keep_intact = true;\n```"
            } else {
                "# Bilingual Interleave Sample\n\nZero-knowledge end-to-end encryption keeps sensitive notes unreadable on the relay server.\n\n```rust\nlet keep_intact = true;\n```"
            };
            let opt = |key: &str,
                       zh_label: &str,
                       en_label: &str,
                       zh_desc: &str,
                       en_desc: &str,
                       kind: PluginOptionKind,
                       default_value: Option<serde_json::Value>| PluginOptionSpec {
                key: key.to_string(),
                label: if is_zh { zh_label } else { en_label }.to_string(),
                description: Some(if is_zh { zh_desc } else { en_desc }.to_string()),
                kind,
                required: false,
                default_value,
            };
            (
                vec![
                    PluginActionSpec {
                        slot: PluginSlot::Transform,
                        action_id: "interleave-translate".to_string(),
                        title: if is_zh {
                            "按段双向交错翻译".to_string()
                        } else {
                            "Bidirectional Translate & Interleave".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "preview-bi-diff".to_string(),
                        title: if is_zh {
                            "预览双语交错翻译差异".to_string()
                        } else {
                            "Preview Bilingual Translation Diff".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "dict-lookup".to_string(),
                        title: if is_zh {
                            "词典查词（单词/短语）".to_string()
                        } else {
                            "Dictionary Lookup (Word / Phrase)".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "explain-english".to_string(),
                        title: if is_zh {
                            "六维语法与表达精讲".to_string()
                        } else {
                            "Explain Grammar & Expressions".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                ],
                vec![
                    PluginScenarioStep {
                        step_index: 0,
                        title: if is_zh {
                            "步骤 1：预览双语交错翻译差异".to_string()
                        } else {
                            "Step 1: Preview bilingual translation diff".to_string()
                        },
                        description: if is_zh {
                            "在不改动原文的情况下预览按段交错结果，代码块与表格自动原样保留。".to_string()
                        } else {
                            "Preview paragraph-interleaved output without mutating source text; code fences and tables stay untouched.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Inspector,
                        action_id: "preview-bi-diff".to_string(),
                    },
                    PluginScenarioStep {
                        step_index: 1,
                        title: if is_zh {
                            "步骤 2：原地写入双语交错译文".to_string()
                        } else {
                            "Step 2: Apply interleaved translation in place".to_string()
                        },
                        description: if is_zh {
                            "支持双向语种自动切换与重复执行幂等跳过，避免产生重复译文段落。".to_string()
                        } else {
                            "Supports bidirectional auto detection and idempotent re-runs to prevent duplicate translation paragraphs.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Transform,
                        action_id: "interleave-translate".to_string(),
                    },
                ],
                vec![
                    opt(
                        "api_key",
                        "API Key",
                        "API Key",
                        "公网 HTTPS 端点必填（仅加密保存于系统凭据库）；本机/局域网/Tailscale 免鉴权端点可留空。",
                        "Required for public HTTPS endpoints (stored in OS keyring); leave blank for unauthenticated local/LAN/Tailscale endpoints.",
                        PluginOptionKind::Secret,
                        None,
                    ),
                    opt(
                        "base_url",
                        "API 基础地址",
                        "API Base URL",
                        "任意 OpenAI 兼容 /chat/completions 基础地址（公网仅允许 HTTPS，本机/局域网/Tailscale 支持 HTTP）。",
                        "OpenAI-compatible /chat/completions base URL (HTTPS required on public hosts; HTTP allowed on loopback/LAN/Tailscale).",
                        PluginOptionKind::String,
                        Some(serde_json::json!("https://api.openai.com/v1")),
                    ),
                    opt(
                        "model",
                        "模型标识",
                        "Model",
                        "OpenAI 兼容模型名（如 gpt-4o-mini、deepseek-chat、qwen-plus、gemini-2.5-flash、qwen2.5:14b）。",
                        "OpenAI-compatible model identifier (e.g. gpt-4o-mini, deepseek-chat, qwen-plus, gemini-2.5-flash, qwen2.5:14b).",
                        PluginOptionKind::String,
                        Some(serde_json::json!("gpt-4o-mini")),
                    ),
                    opt(
                        "source_language",
                        "源语言",
                        "Source Language",
                        "Bob 标准语言代码或 'auto' 自动检测。",
                        "Bob language code (e.g. zh-Hans, zh-Hant, en, ja, ko) or 'auto'.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("auto")),
                    ),
                    opt(
                        "target_language",
                        "目标语言",
                        "Target Language",
                        "设为 'auto' 时在主语言与副语言间双向自动切换，也可指定固定语言代码。",
                        "Bob language code or 'auto' for bidirectional switching between first_language and second_language.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("auto")),
                    ),
                    opt(
                        "first_language",
                        "自动互译主语言",
                        "Primary Language (Auto)",
                        "目标语言为 auto 且原文非主语言时，默认翻译为此语言（默认 zh-Hans）。",
                        "Target language when target_language='auto' and source text is not already in first_language.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("zh-Hans")),
                    ),
                    opt(
                        "second_language",
                        "自动互译副语言",
                        "Secondary Language (Auto)",
                        "目标语言为 auto 且原文已为主语言时，自动切换为此语言（默认 en）。",
                        "Fallback target language when target_language='auto' and source text matches first_language.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("en")),
                    ),
                    opt(
                        "dictionary_mode",
                        "单词与短语词典模式",
                        "Word & Phrase Dictionary Mode",
                        "开启后，对单个单词或短语输出音标、词性释义、词形变化与双语例句。",
                        "When true, single words or short phrases output pronunciation, POS definitions, inflections, and bilingual examples.",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(true)),
                    ),
                    opt(
                        "stream",
                        "启用 SSE 流式请求",
                        "SSE Streaming Request",
                        "请求体附加 stream=true 并重组 SSE 分片（自动忽略 reasoning_content）。",
                        "Send stream=true over /chat/completions and reassemble SSE delta chunks (ignores reasoning_content).",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(false)),
                    ),
                    opt(
                        "insert_style",
                        "译文插排样式",
                        "Insert Style",
                        "译文交错插入方式：'paragraph'（独立段落）或 'blockquote'（引用块）。",
                        "How translations are interleaved: 'paragraph' or 'blockquote'.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("paragraph")),
                    ),
                    opt(
                        "context",
                        "背景上下文",
                        "Context",
                        "可选的背景说明，用于专业术语或语境消歧。",
                        "Optional background context for disambiguation.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "glossary",
                        "行内术语表",
                        "Inline Glossary",
                        "每行一条术语映射（支持 =>、->、→、= 或制表符，# 开头忽略）。",
                        "Optional glossary entries, one per line (supports =>, ->, →, =, or tab; # lines ignored).",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "style",
                        "翻译风格",
                        "Translation Style",
                        "可选翻译风格指令（例如：'书面语，简洁准确'）。",
                        "Optional translation style instruction.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "custom_prompt",
                        "自定义提示词模板",
                        "Custom Prompt Template",
                        "可选模板，支持 {target_lang}、{source_lang}、{source_text}、{context}、{glossary}、{style}。",
                        "Optional template supporting {target_lang}, {source_lang}, {source_text}, {context}, {glossary}, and {style}.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "temperature",
                        "采样温度",
                        "Temperature",
                        "可选采样温度（>= 0）；留空则不在请求体中发送。",
                        "Optional sampling temperature (>= 0). Leave empty to omit.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "top_p",
                        "核采样 Top-p",
                        "Top-p",
                        "可选核采样参数（0..=1）；留空则不在请求体中发送。",
                        "Optional nucleus sampling parameter (0..=1). Leave empty to omit.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "max_tokens",
                        "最大输出 Token 数",
                        "Max Tokens",
                        "可选最大输出 Token 数（整数 >= 1）；留空则不发送。",
                        "Optional maximum output tokens (integer >= 1). Leave empty to omit.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "extra_json",
                        "附加 JSON 请求体",
                        "Extra JSON Payload",
                        "可选 JSON 对象，在请求发送前合并到请求体末尾。",
                        "Optional JSON object merged last into the request body.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "http_timeout_sec",
                        "HTTP 请求超时（秒）",
                        "HTTP Timeout (sec)",
                        "单次 HTTP 请求超时秒数（1..=28，默认 25）。",
                        "Per-request HTTP timeout in seconds (1..=28, default 25).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(25)),
                    ),
                ],
            )
        }
        "clip-inbox" | "agent-board" | "dead-drop" | "dev-toolkit" | "html-capsule" | "micro-handoff"
        | "oplog-timeline" | "query-runner" | "ahub-routines" => {
            let opt = |key: &str,
                       zh_label: &str,
                       en_label: &str,
                       zh_desc: &str,
                       en_desc: &str,
                       kind: PluginOptionKind,
                       default_value: Option<serde_json::Value>| PluginOptionSpec {
                key: key.to_string(),
                label: if is_zh { zh_label } else { en_label }.to_string(),
                description: Some(if is_zh { zh_desc } else { en_desc }.to_string()),
                kind,
                required: false,
                default_value,
            };
            let opts = match plugin_id {
                "clip-inbox" => vec![
                    opt(
                        "auto_promote",
                        "自动分拣匹配的剪贴板条目",
                        "Auto-Promote Matching Clips",
                        "默认关闭（建议仅在一台常驻桌面开启）：自动将匹配的剪贴板文本归入目标收件箱。云端剪贴板保留期受限（主空间 30 天/1000 条，受邀空间 14 天/500 条）。",
                        "Default false (enable on one always-on desktop only). Automatically promotes matching clip.received text items into inbox_buffer (relay retention is bounded: 30d/1,000 items primary, 14d/500 items invited).",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(false)),
                    ),
                    opt(
                        "inbox_buffer",
                        "收件箱目标笔记本",
                        "Inbox Target Buffer",
                        "归档剪贴板条目的目标笔记本名称（首次写入时自动创建）。",
                        "Target note buffer name for promoted blocks (created automatically on first insert).",
                        PluginOptionKind::String,
                        Some(serde_json::json!("inbox")),
                    ),
                    opt(
                        "match_prefix",
                        "触发前缀",
                        "Trigger Prefix",
                        "不区分大小写，入库前自动剥离前缀与紧随空白；留空则匹配全部通过筛选的文本剪贴板。",
                        "Case-insensitive prefix stripped with following whitespace before block insertion; empty matches all filtered text clips.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("@inbox")),
                    ),
                    opt(
                        "source_device_filter",
                        "允许的来源设备 ID",
                        "Allowed Source Device IDs",
                        "逗号分隔的来源 device_id 白名单；留空表示接收全部设备。",
                        "Comma-separated allowlist of source device_id values; leave empty to accept all devices.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                ],
                "agent-board" => vec![
                    opt(
                        "target_buffer",
                        "协同看板专用笔记本",
                        "Target Handoff Buffer",
                        "Agent 任务看板所在的专用笔记本名称；后台保存监听会自动忽略其他笔记本。",
                        "Non-empty dedicated buffer name for the agent board; on-board-saved ignores all other buffers.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("handoff")),
                    ),
                    opt(
                        "default_owner",
                        "默认任务认领人",
                        "Default Task Owner",
                        "执行认领任务且未显式传入 owner 参数时使用的默认负责人标识。",
                        "Fallback owner identifier used by claim-task when owner arg is omitted.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                ],
                "dead-drop" => vec![
                    opt(
                        "target_buffer",
                        "盲投递归档笔记本",
                        "Target Buffer",
                        "接收并归档盲投递通知卡片的目标笔记本名称。",
                        "Destination buffer where received dead-drop alert cards are archived.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("drops")),
                    ),
                    opt(
                        "drop_prefix",
                        "明文投递识别前缀",
                        "Plaintext Drop Prefix",
                        "除标准 mynote-drop/v1 JSON 信封外额外识别的明文投递前缀。",
                        "Plaintext prefix recognized alongside standard mynote-drop/v1 JSON envelopes.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("@drop")),
                    ),
                    opt(
                        "max_drops_per_min",
                        "每分钟最大发送次数",
                        "Max Drops Per Minute",
                        "本机 60 秒滑动窗口内的盲投递发送速率上限（1..=60）。",
                        "Local 60-second sliding window send cap for send-drop (integer 1..=60).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(10)),
                    ),
                    opt(
                        "default_sender",
                        "默认发送方标识",
                        "Default Sender Label",
                        "外发 mynote-drop/v1 信封默认附带的发送方标签。",
                        "Default sender identifier stamped on outgoing mynote-drop/v1 envelopes.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                ],
                "dev-toolkit" => vec![
                    opt(
                        "indent",
                        "JSON 对比缩进空格数",
                        "JSON Diff Indent",
                        "语义对比规范化 JSON 时的缩进空格数（0..=8，0 为紧凑单行）。",
                        "JSON canonicalization indentation spaces in semantic-diff (0..=8, 0 for compact single-line).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(2)),
                    ),
                    opt(
                        "delimiter",
                        "双段对比分隔符",
                        "Diff Delimiter",
                        "未显式传入右侧文本时，用于切分上下两段待对比内容的单行分隔符。",
                        "Non-empty single-line delimiter splitting left and right sections when right arg is omitted.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("===")),
                    ),
                ],
                "html-capsule" => vec![
                    opt(
                        "output_dir",
                        "默认导出目录",
                        "Default Output Directory",
                        "可选的默认导出目录（须位于数据目录之外）；留空时默认返回 HTML 源码预览。",
                        "Optional default export directory outside data dir; empty returns HTML source preview unless out arg is given.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                    opt(
                        "theme",
                        "导出配色主题",
                        "Color Theme",
                        "内联样式主题：auto（跟随系统）、light（浅色）或 dark（深色）。",
                        "Inline CSS color theme: auto, light, or dark.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("auto")),
                    ),
                    opt(
                        "include_shred_banner",
                        "附带销毁边界提示横幅",
                        "Include Shred Boundary Banner",
                        "在导出页面顶部提示离线 HTML 文件脱离约 37 天密码学销毁边界。",
                        "Render notice that exported HTML files are outside the ~37-day cryptographic shred boundary.",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(true)),
                    ),
                    opt(
                        "passphrase",
                        "密囊加密口令",
                        "Capsule Passphrase",
                        "加密保存在系统凭据库中的默认导出密囊口令（不能为空）。",
                        "OS credential store passphrase for export-capsule (empty rejected).",
                        PluginOptionKind::Secret,
                        None,
                    ),
                    opt(
                        "pbkdf2_iterations",
                        "口令派生迭代次数",
                        "PBKDF2 Iterations",
                        "PBKDF2-HMAC-SHA256 密钥派生迭代次数（600000..=2000000）。",
                        "PBKDF2-HMAC-SHA256 iteration count (integer 600000..=2000000).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(600000)),
                    ),
                ],
                "micro-handoff" => vec![
                    opt(
                        "desktop_notify",
                        "接收端系统桌面通知",
                        "Passive OS Desktop Notification",
                        "收到跨桌面瞬时接力内容时弹出零命令插值的原生系统通知。",
                        "Emit a zero-shell-interpolation passive OS notification on receiving desktops when true.",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(true)),
                    ),
                    opt(
                        "sender_label",
                        "发送端设备显示名",
                        "Sender Label",
                        "外发瞬时接力消息时附带的可读来源设备标签。",
                        "Optional readable source device label attached to outgoing handoff envelopes.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("")),
                    ),
                ],
                "oplog-timeline" => vec![
                    opt(
                        "since_hours",
                        "默认回溯时长（小时）",
                        "Lookback Window (Hours)",
                        "时间线聚合默认向前回溯的小时数（0.1..=720）。",
                        "Default aggregation lookback window in hours (0.1..=720).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(24)),
                    ),
                    opt(
                        "other_device_only",
                        "仅汇总跨设备变更",
                        "Cross-Device Changes Only",
                        "开启后仅统计来源设备与本机不同的远端改动。",
                        "Summarize only changes where device_id differs from the local device_id.",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(false)),
                    ),
                    opt(
                        "target_buffer",
                        "复盘草稿目标笔记本",
                        "Postmortem Target Buffer",
                        "导出复盘草稿时写入的目标笔记本名称。",
                        "Target buffer name for export-postmortem drafts.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("postmortem")),
                    ),
                    opt(
                        "max_blocks",
                        "单次最大扫描块数",
                        "Max Scanned Blocks",
                        "单次运行最多扫描的近期活跃与回收站块数量（1..=200）。",
                        "Maximum number of recent active and trashed blocks scanned per run (1..=200).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(50)),
                    ),
                ],
                "query-runner" => vec![
                    opt(
                        "allow_private_network",
                        "允许访问本机与局域网地址",
                        "Allow Private Network",
                        "开启后放行 localhost、回环、局域网与 Tailscale 内网地址请求（默认关闭以防 SSRF）。",
                        "Disable SSRF blocking of localhost, loopback, RFC 1918 private networks, CGNAT/Tailscale, and link-local addresses.",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(false)),
                    ),
                    opt(
                        "http_timeout_sec",
                        "HTTP 请求超时（秒）",
                        "HTTP Timeout (Seconds)",
                        "单次 HTTP 连接与读取超时秒数（1..=25）。",
                        "Per-request HTTP connect and read timeout in seconds (1..=25).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(15)),
                    ),
                    opt(
                        "max_response_bytes",
                        "最大响应字节数",
                        "Max HTTP Response Bytes",
                        "HTTP 响应体截断前的最大读取字节数（1024..=1048576）。",
                        "Maximum HTTP response body bytes to read before truncation (1024..=1048576).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(131072)),
                    ),
                    opt(
                        "use_hurl_if_available",
                        "优先调用本机 hurl",
                        "Use Hurl If Available",
                        "通过相同的地址安全校验后，若 PATH 中存在 hurl 则调用其执行请求。",
                        "Invoke hurl from PATH when true after passing the same SSRF URL/IP validation.",
                        PluginOptionKind::Boolean,
                        Some(serde_json::json!(false)),
                    ),
                    opt(
                        "bearer_token",
                        "默认 Bearer 鉴权令牌",
                        "Default Bearer Token",
                        "存于系统凭据库的可选默认 Bearer 令牌（未手写 Authorization 头时自动注入并在输出中脱敏）。",
                        "Optional OS credential store Bearer token injected when no Authorization header is present and scrubbed from outputs.",
                        PluginOptionKind::Secret,
                        None,
                    ),
                    opt(
                        "sql_db_path",
                        "只读 SQLite 数据库路径",
                        "SQLite Database Path",
                        "默认每次使用独立 ':memory:' 内存库，或填写数据目录之外的外部只读文件路径。",
                        "Target SQLite path: ':memory:' per call by default, or an external read-only file outside data dir.",
                        PluginOptionKind::String,
                        Some(serde_json::json!(":memory:")),
                    ),
                    opt(
                        "max_sql_rows",
                        "SQL 最大返回行数",
                        "Max SQL Rows",
                        "单条 SQL 查询最多返回的结果行数（1..=1000）。",
                        "Maximum result rows returned per SQL query (1..=1000).",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(100)),
                    ),
                ],
                "ahub-routines" => vec![
                    opt(
                        "target_buffer",
                        "例程专用笔记本",
                        "Target Routines Buffer",
                        "存放 ahub-routine/v1 定时例程块的专用笔记本名称（默认 routines）。",
                        "Dedicated buffer name for ahub-routine/v1 blocks; on-routine-saved ignores all other buffers.",
                        PluginOptionKind::String,
                        Some(serde_json::json!("routines")),
                    ),
                    opt(
                        "default_timezone",
                        "默认时区（IANA）",
                        "Default IANA Timezone",
                        "例程块省略 timezone 字段时使用的默认时区（例如 Asia/Shanghai）。",
                        "Fallback IANA timezone when a routine block omits timezone (e.g. Asia/Shanghai).",
                        PluginOptionKind::String,
                        Some(serde_json::json!("Asia/Shanghai")),
                    ),
                    opt(
                        "max_routines",
                        "最大启用例程告警阈值",
                        "Max Enabled Routines",
                        "当启用态例程数超过该上限时在总览与后台检查中发出提醒。",
                        "Warn in overview/reactor when enabled routines exceed MAX_ROUTINES.",
                        PluginOptionKind::Number,
                        Some(serde_json::json!(20)),
                    ),
                ],
                _ => Vec::new(),
            };
            (Vec::new(), Vec::new(), opts)
        }
        _ => (Vec::new(), Vec::new(), Vec::new()),
    }
}
