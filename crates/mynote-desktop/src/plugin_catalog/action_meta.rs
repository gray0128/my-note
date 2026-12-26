use super::*;

pub fn localized_plugin_action_meta(
    plugin_id: &str,
    slot: PluginSlot,
    action_id: &str,
    fallback_title: &str,
    languages: &[String],
    plugin_desc: Option<&str>,
    is_zh: bool,
) -> PluginActionDisplayMeta {
    let custom: Option<(&'static str, &'static str, Option<&'static str>)> = match (
        plugin_id, slot, action_id, is_zh,
    ) {
        // PicList
        ("piclist", PluginSlot::Inspector, "inspect-images", true) => Some((
            "盘点文章图片外链与转存状态",
            "只读扫描 Markdown 图片与 <img> 标签（跳过代码块），列出待转存或已托管状态。",
            Some("检视"),
        )),
        ("piclist", PluginSlot::Inspector, "inspect-images", false) => Some((
            "Inspect Markdown Image Links",
            "Read-only audit of Markdown & <img> links (skips code fences) showing hosted vs pending status.",
            Some("Inspect"),
        )),
        ("piclist", _, "check-health", true) => Some((
            "检测 PicList 服务心跳与图床配置",
            "探测 PicList /heartbeat 连通性，并查看当前激活图床、白名单域名与跳过域名。",
            Some("命令"),
        )),
        ("piclist", _, "check-health", false) => Some((
            "Check PicList Heartbeat & Config",
            "Probe PicList /heartbeat connectivity and view active picbed, allowlisted hosts, and skip domains.",
            Some("Command"),
        )),
        ("piclist", _, "localize-images", true) => Some((
            "下载并转存文章外链图片至 PicList",
            "下载外链位图（禁 SVG）并上传至 PicList，原地将链接和 <img> 替换为图床永久地址。",
            Some("改写"),
        )),
        ("piclist", _, "localize-images", false) => Some((
            "Localize External Images to PicList",
            "Download external raster images (no SVG), upload to PicList, and rewrite links & <img> in place.",
            Some("Transform"),
        )),

        // Calc
        ("calc", PluginSlot::Inspector, "eval-gutter", true) => Some((
            "行内实时计算胶囊注解",
            "只读在每行末尾显示公式求值胶囊，点击结果即可复制，不改动正文内容。",
            Some("检视"),
        )),
        ("calc", PluginSlot::Inspector, "eval-gutter", false) => Some((
            "Inline Formula Gutter",
            "Show read-only calculated result pills beside each expression line with click-to-copy.",
            Some("Inspect"),
        )),
        ("calc", _, "eval-table", true) => Some((
            "将变量与算式汇总为结果表",
            "只读弹窗汇总当前块内所有变量赋值与表达式求值结果表格。",
            Some("命令"),
        )),
        ("calc", _, "eval-table", false) => Some((
            "Evaluate Expressions as Table",
            "Summarize all variable assignments and expression results into a read-only table view.",
            Some("Command"),
        )),
        ("calc", _, "eval-replace", true) => Some((
            "求值并写回表达式结果",
            "计算当前块中的变量与表达式，并在行尾写回/更新求值结果。",
            Some("改写"),
        )),
        ("calc", _, "eval-replace", false) => Some((
            "Evaluate & Write Back Results",
            "Evaluate variables and math expressions and write inline results back into the block.",
            Some("Transform"),
        )),

        // JSON Inspect
        ("json-inspect", _, "canonical-json", true) => Some((
            "规范化缩进并按字典序重排键名",
            "递归按字典序排列 JSON 键名并格式化缩进（支持 JSON/JSONL 原地替换）。",
            Some("改写"),
        )),
        ("json-inspect", _, "canonical-json", false) => Some((
            "Canonicalize & Sort JSON Keys",
            "Recursively sort JSON keys alphabetically and format indentation in place (JSON/JSONL).",
            Some("Transform"),
        )),
        ("json-inspect", _, "inspect-kv", true) => Some((
            "展开扁平化键值路径视图",
            "只读将嵌套 JSON 展开为 dot-path 键值对列表，便于快速查找与复制字段。",
            Some("检视"),
        )),
        ("json-inspect", _, "inspect-kv", false) => Some((
            "Inspect Flattened JSON Paths",
            "Flatten nested JSON into a read-only key/value path view for quick lookup and copying.",
            Some("Inspect"),
        )),
        ("json-inspect", _, "inspect-table", true) => Some((
            "以二维表格检视 JSON 记录",
            "只读将 JSON 数组或 JSONL 多行记录解析为可浏览的列对齐表格。",
            Some("检视"),
        )),
        ("json-inspect", _, "inspect-table", false) => Some((
            "Inspect JSON Records as Table",
            "Render a JSON array or JSONL lines into a read-only column-aligned table.",
            Some("Inspect"),
        )),

        // Dev Toolkit
        ("dev-toolkit", _, "base64-encode", true) => Some((
            "Base64 编码（原地替换）",
            "将当前块文本编码为 Base64 字符串并原地写回。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "base64-encode", false) => Some((
            "Base64 Encode",
            "Encode block text as Base64 and replace the block content in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "base64-decode", true) => Some((
            "Base64 解码（兼容 URL-Safe）",
            "将标准或 URL-Safe Base64 内容解码为 UTF-8 文本并原地写回。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "base64-decode", false) => Some((
            "Base64 Decode",
            "Decode standard or URL-safe Base64 back to UTF-8 text in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "url-encode", true) => Some((
            "URL 百分号编码",
            "对当前文本执行 RFC 3986 百分号编码并原地写回。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "url-encode", false) => Some((
            "URL Percent-Encode",
            "Percent-encode block text and replace the block content in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "url-decode", true) => Some((
            "URL 百分号解码",
            "解码 URL 百分号转义字符并原地写回原文。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "url-decode", false) => Some((
            "URL Percent-Decode",
            "Decode URL percent-escapes back to plain text in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "semantic-diff", true) => Some((
            "双段文本 / JSON 语义对比",
            "只读按分隔线（===）或键规范化对比两段文本/JSON 差异。",
            Some("检视"),
        )),
        ("dev-toolkit", _, "semantic-diff", false) => Some((
            "Semantic Diff",
            "Read-only canonical JSON/text diff across two sections split by delimiter (===).",
            Some("Inspect"),
        )),
        ("dev-toolkit", _, "inspect-tokens", true) => Some((
            "解析 JWT / 时间戳 / URL / CIDR / Cron",
            "只读离线提取并解码块内的 JWT 载荷、Unix 时间戳、URL 参数、CIDR 网段与 Cron。",
            Some("检视"),
        )),
        ("dev-toolkit", _, "inspect-tokens", false) => Some((
            "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)",
            "Read-only offline decoder for JWT payloads, timestamps, URLs, CIDRs, and Cron expressions.",
            Some("Inspect"),
        )),
        ("dev-toolkit", _, "inline-hints", true) => Some((
            "行内标注时间戳、CIDR 与 JWT",
            "只读在每行末尾以行内胶囊显示人类可读时间、网段范围与 JWT 到期状态。",
            Some("检视"),
        )),
        ("dev-toolkit", _, "inline-hints", false) => Some((
            "Inline Token & Timestamp Gutter",
            "Show read-only inline pills for timestamps, CIDR ranges, and JWT claims beside each line.",
            Some("Inspect"),
        )),

        // Agent Board
        ("agent-board", _, "init-board", true) => Some((
            "初始化 Agent 任务交接看板",
            "在专用 handoff 笔记本创建标准任务看板 JSON 结构，用于多机协同。",
            Some("命令"),
        )),
        ("agent-board", _, "init-board", false) => Some((
            "Initialize Agent Handoff Board",
            "Create a canonical task board JSON block in the dedicated handoff notebook.",
            Some("Command"),
        )),
        ("agent-board", _, "claim-task", true) => Some((
            "乐观锁认领看板任务",
            "使用 expected_heads 原子认领当前看板中的首个待办任务并更新负责人。",
            Some("命令"),
        )),
        ("agent-board", _, "claim-task", false) => Some((
            "Claim Task on Agent Board",
            "Atomically claim the next open task using expected_heads optimistic locking.",
            Some("Command"),
        )),
        ("agent-board", _, "handoff-task", true) => Some((
            "提交进度并交棒给对端设备",
            "更新任务状态与交接备注并通过端到端同步交付给下一台设备。",
            Some("命令"),
        )),
        ("agent-board", _, "handoff-task", false) => Some((
            "Handoff Task to Peer Agent",
            "Record progress notes and hand off the active task to a peer agent.",
            Some("Command"),
        )),
        ("agent-board", _, "inspect-board", true) => Some((
            "渲染任务看板 Mermaid 流转图",
            "只读生成当前任务看板的状态流转 Mermaid 拓扑图。",
            Some("检视"),
        )),
        ("agent-board", _, "inspect-board", false) => Some((
            "Render Agent Board Mermaid Flow",
            "Render a read-only Mermaid state diagram of tasks on the board.",
            Some("Inspect"),
        )),
        ("agent-board", _, "inspect-board-kv", true) => Some((
            "检视任务责任人与进度摘要",
            "只读统计看板各状态任务数量、当前负责人与交接状态。",
            Some("检视"),
        )),
        ("agent-board", _, "inspect-board-kv", false) => Some((
            "Inspect Agent Board Summary",
            "Show a read-only key/value summary of task counts, owners, and handoff state.",
            Some("Inspect"),
        )),

        // Clip Inbox
        ("clip-inbox", _, "triage-latest", true) => Some((
            "立即分拣匹配剪贴板至收件箱",
            "扫描最近云端/本地文本剪贴板，将匹配前缀的条目去重归档至收件箱笔记本。",
            Some("命令"),
        )),
        ("clip-inbox", _, "triage-latest", false) => Some((
            "Triage Matching Clips into Inbox",
            "Scan recent clipboard items and promote prefix-matching text into the inbox notebook.",
            Some("Command"),
        )),

        // Dead Drop
        ("dead-drop", _, "send-drop", true) => Some((
            "封装并发送加密盲投递信封",
            "将当前块内容封装为 mynote-drop/v1 密文信封并推入受限剪贴板投递通道。",
            Some("命令"),
        )),
        ("dead-drop", _, "send-drop", false) => Some((
            "Send E2EE Dead-Drop Envelope",
            "Seal block content into a mynote-drop/v1 encrypted envelope and push to the relay.",
            Some("Command"),
        )),
        ("dead-drop", _, "render-drop-client", true) => Some((
            "生成外部机器单向投递命令模板",
            "生成零依赖的独立投递脚本片段，供无 SMK 的外部机器单向盲投递。",
            Some("命令"),
        )),
        ("dead-drop", _, "render-drop-client", false) => Some((
            "Render Standalone Drop Client Snippet",
            "Generate a standalone clip-write snippet for blind drops from untrusted machines.",
            Some("Command"),
        )),
        ("dead-drop", _, "inspect-drop", true) => Some((
            "解析检视盲投递信封元数据",
            "只读检查当前 JSON/文本中的盲投递信封版本、载荷摘要与合法性。",
            Some("检视"),
        )),
        ("dead-drop", _, "inspect-drop", false) => Some((
            "Inspect Dead-Drop Envelope",
            "Read-only check of dead-drop envelope metadata, version, and payload structure.",
            Some("Inspect"),
        )),

        // HTML Capsule
        ("html-capsule", _, "export-html", true) => Some((
            "导出零外链离线单文件 HTML",
            "将当前块渲染为不依赖任何外部 CDN 的自包含离线 HTML 简报。",
            Some("命令"),
        )),
        ("html-capsule", _, "export-html", false) => Some((
            "Export Self-Contained Offline HTML",
            "Export the block as a zero-dependency standalone HTML brief.",
            Some("Command"),
        )),
        ("html-capsule", _, "export-capsule", true) => Some((
            "导出 WebCrypto 口令自解密密囊",
            "使用 WebCrypto AES-GCM 口令加密当前块并生成可在浏览器离线自解密的 HTML。",
            Some("命令"),
        )),
        ("html-capsule", _, "export-capsule", false) => Some((
            "Export Encrypted WebCrypto HTML Capsule",
            "Encrypt the block with a passphrase into an offline self-decrypting HTML capsule.",
            Some("Command"),
        )),
        ("html-capsule", _, "preview-html", true) => Some((
            "预览离线 HTML 源码结构",
            "只读预览生成的零外链 HTML 源码与内联样式结构，不写磁盘。",
            Some("检视"),
        )),
        ("html-capsule", _, "preview-html", false) => Some((
            "Preview Self-Contained HTML Source",
            "Read-only preview of the generated standalone HTML source without writing files.",
            Some("Inspect"),
        )),

        // Micro Handoff
        ("micro-handoff", _, "send-handoff", true) => Some((
            "向在线桌面瞬态直推当前块",
            "通过加密瞬态剪贴板通道将当前块内容即时推送到其他在线桌面（不长期留存）。",
            Some("命令"),
        )),
        ("micro-handoff", _, "send-handoff", false) => Some((
            "Send Ephemeral Handoff to Desktops",
            "Push block content over the ephemeral encrypted channel to online peer desktops.",
            Some("Command"),
        )),

        // OpLog Timeline
        ("oplog-timeline", _, "context-handoff", true) => Some((
            "生成近期跨端改动交接摘要",
            "汇总最近跨设备编辑 OpLog 与活动摘要，便于切换设备或交接 Agent 时快速对齐。",
            Some("命令"),
        )),
        ("oplog-timeline", _, "context-handoff", false) => Some((
            "Context Handoff Digest",
            "Summarize recent cross-device OpLog edits for quick device or agent context handoff.",
            Some("Command"),
        )),
        ("oplog-timeline", PluginSlot::Command, "preview-timeline", true) => Some((
            "预览全局 OpLog 编辑会话时间线",
            "只读查看整个笔记库按时间聚合的跨设备操作会话流。",
            Some("命令"),
        )),
        ("oplog-timeline", PluginSlot::Command, "preview-timeline", false) => Some((
            "Preview Global OpLog Timeline",
            "Read-only timeline of cross-device editing sessions across the vault.",
            Some("Command"),
        )),
        ("oplog-timeline", PluginSlot::Inspector, "preview-timeline", true) => Some((
            "检视当前块编辑会话时间线",
            "只读追踪当前块的历史操作设备来源与时间线分布。",
            Some("检视"),
        )),
        ("oplog-timeline", PluginSlot::Inspector, "preview-timeline", false) => Some((
            "Inspect Block Session Timeline",
            "Read-only OpLog session timeline scoped to the current block.",
            Some("Inspect"),
        )),
        ("oplog-timeline", _, "export-postmortem", true) => Some((
            "导出时间线复盘草稿至 postmortem",
            "将近期 OpLog 变更序列整理为结构化 Markdown 复盘草稿并写入 postmortem 笔记本。",
            Some("命令"),
        )),
        ("oplog-timeline", _, "export-postmortem", false) => Some((
            "Export OpLog Postmortem Draft",
            "Compile recent OpLog history into a Markdown postmortem block in the postmortem notebook.",
            Some("Command"),
        )),

        // Query Runner
        ("query-runner", _, "run-http", true) => Some((
            "发送 HTTP 请求并在下方插入响应",
            "执行块内 HTTP 请求（默认防 SSRF 拦截内网）并在当前块下方插入响应结果块。",
            Some("命令"),
        )),
        ("query-runner", _, "run-http", false) => Some((
            "Run HTTP Request & Insert Response",
            "Execute the HTTP request block (with SSRF guard) and insert the response block below.",
            Some("Command"),
        )),
        ("query-runner", _, "run-sql", true) => Some((
            "执行只读 SQL 并插入 Markdown 表格",
            "在隔离或只读 SQLite 上执行查询，并将 Markdown 结果表插在当前块下方。",
            Some("命令"),
        )),
        ("query-runner", _, "run-sql", false) => Some((
            "Run SQL & Insert Markdown Table",
            "Execute read-only SQLite query and insert a Markdown table block below.",
            Some("Command"),
        )),
        ("query-runner", _, "inspect-sql", true) => Some((
            "预览 SQL 查询结果表格",
            "只读运行当前 SQL 查询并在内联面板中预览结果表，不插入新块。",
            Some("检视"),
        )),
        ("query-runner", _, "inspect-sql", false) => Some((
            "Preview SQL Result Table",
            "Run read-only SQL query and preview the table inline without inserting a new block.",
            Some("Inspect"),
        )),

        // Universal LLM Bidirectional Translator & Dictionary
        ("bi-translate", _, "interleave-translate", true) => Some((
            "按段自动双向交错翻译",
            "逐段自动识别语种方向并调用 OpenAI 兼容大模型交错插入译文（单词或短语可按词典模式输出），完整保留代码块、公式与 YAML 头。",
            Some("改写"),
        )),
        ("bi-translate", _, "interleave-translate", false) => Some((
            "Bidirectional Translate & Interleave",
            "Bidirectionally translate prose paragraphs via any OpenAI-compatible LLM (with optional word/phrase dictionary mode) while preserving code and math fences.",
            Some("Transform"),
        )),
        ("bi-translate", _, "preview-bi-diff", true) => Some((
            "只读预览双语交错对照差异",
            "不改动当前笔记块，在检视面板中对比原文与大模型双语交错译文。",
            Some("检视"),
        )),
        ("bi-translate", _, "preview-bi-diff", false) => Some((
            "Preview Bilingual Translation Diff",
            "Preview original vs. bilingual interleaved output without modifying the block.",
            Some("Inspect"),
        )),
        ("bi-translate", _, "dict-lookup", true) => Some((
            "词典查词（单词/短语）",
            "参照 Bob 词典卡片结构输出音标、词性释义、词形变化与双语例句（优先使用选区文本）。",
            Some("检视"),
        )),
        ("bi-translate", _, "dict-lookup", false) => Some((
            "Dictionary Lookup (Word / Phrase)",
            "Output a Bob-style dictionary card with phonetics, POS meanings, inflections, and bilingual examples (prioritizes selection).",
            Some("Inspect"),
        )),
        ("bi-translate", _, "explain-english", true) => Some((
            "六维语法与表达精讲",
            "按句式、语法、固定结构、核心词汇、典故与其他表达方式六个维度生成中文精讲。",
            Some("检视"),
        )),
        ("bi-translate", _, "explain-english", false) => Some((
            "Explain Grammar & Expressions",
            "Generate a 6-part Chinese study breakdown (sentence structure, grammar, idioms, vocabulary, allusions, alternatives).",
            Some("Inspect"),
        )),

        // Quick Excerpt
        ("quick-excerpt", _, "add-to-default-buffer", true) => Some((
            "摘录选中内容或片段至默认笔记本",
            "由跨应用全局摘录热键或命令面板触发，自动去除公共缩进、识别语言并可选包裹引用块后追加至默认笔记本。",
            Some("命令"),
        )),
        ("quick-excerpt", _, "add-to-default-buffer", false) => Some((
            "Excerpt Selection or Snippet to Default Notebook",
            "Triggered by the global excerpt hotkey or the Command Palette to dedent code, infer language, optionally wrap prose as a quote, and append to your default notebook.",
            Some("Command"),
        )),

        // Agent Hub Routines Manager
        ("ahub-routines", _, "new-routine", true) => Some((
            "新建 Agent 定时例程块",
            "在专属例程笔记本中插入一条标准 ahub-routine/v1 定时任务模板。",
            Some("命令"),
        )),
        ("ahub-routines", _, "new-routine", false) => Some((
            "New Agent Routine Block",
            "Insert a standard ahub-routine/v1 schedule template into the dedicated routines notebook.",
            Some("Command"),
        )),
        ("ahub-routines", _, "toggle-routine", true) => Some((
            "切换例程启用 / 暂停状态",
            "快速切换当前例程块的 enabled 状态并写回变更。",
            Some("命令"),
        )),
        ("ahub-routines", _, "toggle-routine", false) => Some((
            "Toggle Routine Enabled/Paused",
            "Flip the enabled state of the active routine block and save it back.",
            Some("Command"),
        )),
        ("ahub-routines", _, "inspect-routines-table", true) => Some((
            "总览全部定时例程状态表",
            "只读扫描例程笔记本中的所有定时任务，汇总表达式、时区与启用状态。",
            Some("检视"),
        )),
        ("ahub-routines", _, "inspect-routines-table", false) => Some((
            "Inspect All Routines Overview",
            "Read-only overview table of all routines, cron schedules, timezones, and states.",
            Some("Inspect"),
        )),
        ("ahub-routines", _, "inspect-routine-kv", true) => Some((
            "校验并检视当前例程字段",
            "只读校验当前 ahub-routine/v1 例程块字段完整性并展开结构化键值视图。",
            Some("检视"),
        )),
        ("ahub-routines", _, "inspect-routine-kv", false) => Some((
            "Validate & Inspect Routine",
            "Read-only schema validation and key/value breakdown of the active routine block.",
            Some("Inspect"),
        )),

        _ => None,
    };

    if let Some((title, desc, custom_slot)) = custom {
        return PluginActionDisplayMeta {
            title: title.to_string(),
            description: desc.to_string(),
            slot_label: custom_slot.unwrap_or_else(|| slot_label_for(slot, is_zh)),
        };
    }

    let slot_label = slot_label_for(slot, is_zh);
    let lang_hint = format_required_languages_hint(languages, is_zh);
    let slot_effect = match (slot, is_zh) {
        (PluginSlot::Transform, true) => "原地改写块内容",
        (PluginSlot::Transform, false) => "Transforms block content in place",
        (PluginSlot::Inspector, true) => "只读检视结果（不修改原文）",
        (PluginSlot::Inspector, false) => "Read-only inspection view",
        (PluginSlot::Command, true) => "执行插件命令",
        (PluginSlot::Command, false) => "Executes plugin command",
        (PluginSlot::Reactor, true) => "后台事件响应",
        (PluginSlot::Reactor, false) => "Background event reactor",
    };
    let desc = match plugin_desc.map(str::trim).filter(|s| !s.is_empty()) {
        Some(d) => format!("{slot_effect} · {lang_hint} — {d}"),
        None => format!("{slot_effect} · {lang_hint}"),
    };
    PluginActionDisplayMeta {
        title: fallback_title.to_string(),
        description: desc,
        slot_label,
    }
}
