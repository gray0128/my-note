import { getLocale, type Locale } from "../i18n";
import type { PluginOptionDef, PluginSlot, PluginSummaryDto } from "../types";

export interface LocalizedText {
  readonly "zh-CN": string;
  readonly en: string;
}

export interface PluginScenarioSpec {
  readonly title: LocalizedText;
  readonly summary: LocalizedText;
  readonly sampleLang: string;
  readonly sampleContent: string;
  readonly recommendedAction?: {
    readonly slot: PluginSlot;
    readonly actionId: string;
  };
}

export interface StoryboardFrameLine {
  readonly code: string;
  readonly badge?: string;
  readonly tone?: "normal" | "accent" | "emerald" | "amber" | "muted";
}

export interface StoryboardStageSpec {
  readonly label: LocalizedText;
  readonly caption: LocalizedText;
  readonly activeNode: 0 | 1 | 2;
  readonly frameHeader: string;
  readonly lines: readonly StoryboardFrameLine[];
}

export interface PluginStoryboardSpec {
  readonly nodes: readonly [LocalizedText, LocalizedText, LocalizedText];
  readonly stages: readonly [StoryboardStageSpec, StoryboardStageSpec, StoryboardStageSpec];
}

export interface OfficialPluginMeta {
  readonly id: string;
  readonly name: LocalizedText;
  readonly description: LocalizedText;
  readonly actions: Readonly<Record<string, LocalizedText>>;
  readonly options: Readonly<
    Record<
      string,
      {
        readonly label: LocalizedText;
        readonly description: LocalizedText;
      }
    >
  >;
  readonly scenarios: readonly PluginScenarioSpec[];
  readonly storyboard: PluginStoryboardSpec;
}

export function pickLocalized(text: LocalizedText, locale: Locale = getLocale()): string {
  return text[locale];
}

const OFFICIAL_CATALOG: Readonly<Record<string, OfficialPluginMeta>> = {
  calc: {
    id: "calc",
    name: {
      "zh-CN": "反应式活算纸",
      en: "Scratchpad Calculator",
    },
    description: {
      "zh-CN":
        "零导入 WASM 数学求值器，支持变量赋值、括号优先级与科学计数法，可将结果渲染为行尾胶囊、Markdown 汇总表或原地追加等号结果；支持在已解锁保险库块内纯内存运行。",
      en: "Zero-import reactive math evaluator for inline gutter annotations, variable tables, and expression formatting.",
    },
    actions: {
      "transform:eval-replace": {
        "zh-CN": "求值并写回表达式结果",
        en: "Evaluate Math Expressions",
      },
      "command:eval-replace": {
        "zh-CN": "在每行末尾追加计算结果",
        en: "Append Inline Math Results",
      },
      "command:eval-table": {
        "zh-CN": "将变量与算式汇总为表格",
        en: "Evaluate Expressions as Table",
      },
      "inspector:eval-gutter": {
        "zh-CN": "在行尾显示实时计算胶囊",
        en: "Inline Math Gutter",
      },
    },
    options: {
      precision: {
        label: { "zh-CN": "小数保留位数", en: "Decimal Precision" },
        description: {
          "zh-CN": "计算结果最多保留的小数位数（0..=8，尾随零自动精简）。",
          en: "Maximum fractional digits (0..=8)",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "云资源月度成本与汇率速算",
          en: "Cloud Cost & FX Scratchpad",
        },
        summary: {
          "zh-CN":
            "在笔记中按变量逐行写明单价、用量与汇率，运行「在行尾显示实时计算胶囊」即可不改原文预览每行结果，点击胶囊一键复制数值。",
          en: "Define variables across lines and display non-destructive inline gutter results you can click to copy.",
        },
        sampleLang: "calc",
        sampleContent: [
          "workers_base = 5",
          "r2_gb = 48 * 0.015",
          "fx_cny = 7.24",
          "monthly_usd = workers_base + r2_gb",
          "monthly_cny = monthly_usd * fx_cny",
        ].join("\n"),
        recommendedAction: { slot: "inspector", actionId: "eval-gutter" },
      },
      {
        title: {
          "zh-CN": "容量规划与 QPS 峰值估算表",
          en: "Capacity & Peak QPS Table",
        },
        summary: {
          "zh-CN":
            "估算日活、读写比与峰值倍率时，运行「将变量与算式汇总为表格」一键弹出结构化键值明细，便于直接复制进技术方案。",
          en: "Turn multi-line capacity formulas into a clean tabular breakdown.",
        },
        sampleLang: "calc",
        sampleContent: [
          "dau = 120000",
          "ops_per_user = 18",
          "avg_qps = (dau * ops_per_user) / 86400",
          "peak_qps = avg_qps * 6",
        ].join("\n"),
        recommendedAction: { slot: "command", actionId: "eval-table" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "算式草稿块", en: "Formula Block" },
        { "zh-CN": "零导入 WASM", en: "Zero-Import WASM" },
        { "zh-CN": "行尾结果胶囊", en: "Gutter Pills" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 编写变量算式", en: "1 Write Formulas" },
          caption: {
            "zh-CN": "在 calc / text / markdown 块中自由书写带变量名的多行算式。",
            en: "Write multi-line expressions with named variables in a block.",
          },
          activeNode: 0,
          frameHeader: "calc · source",
          lines: [
            { code: "workers_base = 5" },
            { code: "r2_gb = 48 * 0.015" },
            { code: "monthly_usd = workers_base + r2_gb" },
          ],
        },
        {
          label: { "zh-CN": "2 沙箱纯内存求值", en: "2 Sandbox Eval" },
          caption: {
            "zh-CN": "通过 Cmd/Ctrl+K 执行 eval-gutter；保险库块在独立 Web Worker 内零外发求值。",
            en: "Invoke eval-gutter; unlocked Vault blocks run strictly inside the isolated Worker.",
          },
          activeNode: 1,
          frameHeader: "calc.wasm · 0 imports · precision=8",
          lines: [
            { code: "env.workers_base <- 5", tone: "muted" },
            { code: "env.r2_gb        <- 0.72", tone: "muted" },
            { code: "eval(monthly_usd) -> 5.72", tone: "accent" },
          ],
        },
        {
          label: { "zh-CN": "3 行尾胶囊一键复制", en: "3 Click-to-Copy Pills" },
          caption: {
            "zh-CN": "不污染原文，在编辑器行尾生成可点击复制的计算结果胶囊。",
            en: "Renders non-intrusive click-to-copy result pills at the end of each line.",
          },
          activeNode: 2,
          frameHeader: "calc · gutter annotations",
          lines: [
            { code: "workers_base = 5", badge: "= 5", tone: "emerald" },
            { code: "r2_gb = 48 * 0.015", badge: "= 0.72", tone: "emerald" },
            { code: "monthly_usd = workers_base + r2_gb", badge: "= 5.72", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "json-inspect": {
    id: "json-inspect",
    name: {
      "zh-CN": "JSON 规范化与结构检视",
      en: "JSON Canonicalizer & Inspector",
    },
    description: {
      "zh-CN":
        "零导入 RFC 8259 JSON 工具，支持递归字典序排键、JSONL 逐行格式化、嵌套路径扁平化展开（a.b[0].c）与对象数组转表格；支持解锁态保险库块。",
      en: "Zero-import RFC 8259 JSON key canonicalizer, JSONL formatter, flattened KV path inspector, and table viewer.",
    },
    actions: {
      "transform:canonical-json": {
        "zh-CN": "规范化缩进并按字典序排列键名",
        en: "Canonicalize & Sort JSON Keys",
      },
      "command:canonical-json": {
        "zh-CN": "规范化缩进并按字典序排列键名",
        en: "Canonicalize & Sort JSON Keys",
      },
      "command:inspect-table": {
        "zh-CN": "将 JSON 数组或 JSONL 渲染为表格",
        en: "Render JSON Records as Table",
      },
      "inspector:inspect-kv": {
        "zh-CN": "展开扁平化键值路径视图",
        en: "Inspect Flattened JSON Paths",
      },
      "inspector:inspect-table": {
        "zh-CN": "检视 JSON 记录二维表格",
        en: "Inspect JSON Records Table",
      },
    },
    options: {
      indent: {
        label: { "zh-CN": "缩进空格数", en: "Indent Spaces" },
        description: {
          "zh-CN": "格式化输出缩进宽度（0 表示单行紧凑输出，默认 2）。",
          en: "Pretty-print indentation width (0 for compact, default 2)",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "接口抓包深层字段路径定位",
          en: "Deep API Payload Path Lookup",
        },
        summary: {
          "zh-CN":
            "粘贴多层嵌套的 Webhook 或 API 响应后执行「展开扁平化键值路径视图」，一眼看清每个叶子节点的点分路径与值。",
          en: "Flatten nested API responses into dot-indexed paths for quick inspection and copying.",
        },
        sampleLang: "json",
        sampleContent: JSON.stringify(
          {
            meta: { region: "ap-northeast-1", retry: 0 },
            nodes: [
              { id: "macmini", online: true, seq: 180 },
              { id: "omarchy", online: true, seq: 180 },
            ],
          },
          null,
          2,
        ),
        recommendedAction: { slot: "inspector", actionId: "inspect-kv" },
      },
      {
        title: {
          "zh-CN": "JSONL 日志流转二维表格审阅",
          en: "JSONL Log Records to Table",
        },
        summary: {
          "zh-CN":
            "将多行 JSONL 审计日志或查询导出放入块内，运行「检视 JSON 记录二维表格」，直接按列对齐浏览并导出 TSV / Markdown。",
          en: "Render multi-line JSONL logs or object arrays as an aligned read-only table.",
        },
        sampleLang: "json",
        sampleContent: [
          '{"service":"sync-do","status":200,"latency_ms":11}',
          '{"service":"clip-r2","status":201,"latency_ms":38}',
          '{"service":"pair-claim","status":401,"latency_ms":3}',
        ].join("\n"),
        recommendedAction: { slot: "inspector", actionId: "inspect-table" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "嵌套 JSON / JSONL", en: "Raw JSON / JSONL" },
        { "zh-CN": "RFC 8259 解析核", en: "RFC 8259 Parser" },
        { "zh-CN": "路径表 / 二维表", en: "KV Path / Table" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 粘贴原始载荷", en: "1 Paste Payload" },
          caption: {
            "zh-CN": "粘贴乱序 JSON 对象或多行 JSONL 日志记录。",
            en: "Paste unordered JSON payloads or multi-line JSONL records.",
          },
          activeNode: 0,
          frameHeader: "json · raw payload",
          lines: [
            { code: '{"z":9,"user":{"roles":["admin"],"id":42}}' },
          ],
        },
        {
          label: { "zh-CN": "2 递归排键与展平", en: "2 Sort & Flatten" },
          caption: {
            "zh-CN": "按 UTF-8 字节序递归排键，或提取全部叶子节点的路径索引。",
            en: "Recursively sorts object keys or extracts leaf paths in WASM memory.",
          },
          activeNode: 1,
          frameHeader: "json_inspect.wasm · inspect-kv",
          lines: [
            { code: "walk($.user.id)       -> 42", tone: "accent" },
            { code: "walk($.user.roles[0]) -> \"admin\"", tone: "accent" },
            { code: "walk($.z)             -> 9", tone: "muted" },
          ],
        },
        {
          label: { "zh-CN": "3 声明式视图检视", en: "3 Declarative View" },
          caption: {
            "zh-CN": "弹出只读键值表或二维记录表，支持一键复制完整 JSON。",
            en: "Opens a clean KV or table modal without mutating the source block.",
          },
          activeNode: 2,
          frameHeader: "DeclarativeView · kv",
          lines: [
            { code: "user.id", badge: "42", tone: "emerald" },
            { code: "user.roles[0]", badge: "admin", tone: "emerald" },
            { code: "z", badge: "9", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "dev-toolkit": {
    id: "dev-toolkit",
    name: {
      "zh-CN": "研发排障与编解码工作台",
      en: "Developer Diagnostics & Codec Toolkit",
    },
    description: {
      "zh-CN":
        "零导入研发排障百宝箱：支持忽略字段乱序的 JSON 语义 Diff、自动识别解析 JWT / Unix 时间戳 / URL 参数 / IPv4 CIDR 子网 / 5 段式 Cron，以及 Base64 与 URL 编解码；支持已解锁保险库块。",
      en: "Zero-import semantic JSON/text diff, JWT/Epoch/URL/CIDR/Cron token inspector, inline gutter hints, and Base64/URL codecs.",
    },
    actions: {
      "transform:base64-encode": { "zh-CN": "Base64 编码（原地替换）", en: "Base64 Encode" },
      "transform:base64-decode": { "zh-CN": "Base64 解码（兼容 URL-Safe）", en: "Base64 Decode" },
      "transform:url-encode": { "zh-CN": "URL 百分号编码", en: "URL Percent-Encode" },
      "transform:url-decode": { "zh-CN": "URL 百分号解码", en: "URL Percent-Decode" },
      "command:semantic-diff": { "zh-CN": "双段文本 / JSON 语义对比", en: "Semantic Diff" },
      "command:inspect-tokens": {
        "zh-CN": "解析凭证与运维参数（JWT / 时间戳 / URL / CIDR / Cron）",
        en: "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)",
      },
      "command:base64-encode": { "zh-CN": "Base64 编码", en: "Base64 Encode" },
      "command:base64-decode": { "zh-CN": "Base64 解码", en: "Base64 Decode" },
      "command:url-encode": { "zh-CN": "URL 百分号编码", en: "URL Percent-Encode" },
      "command:url-decode": { "zh-CN": "URL 百分号解码", en: "URL Percent-Decode" },
      "inspector:semantic-diff": { "zh-CN": "检视双段语义差异", en: "Semantic Diff" },
      "inspector:inspect-tokens": {
        "zh-CN": "检视 JWT / 时间戳 / URL / CIDR / Cron 详情",
        en: "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)",
      },
      "inspector:inline-hints": {
        "zh-CN": "在行尾标注时间戳、CIDR 与 JWT 摘要",
        en: "Inline Token & Timestamp Gutter",
      },
    },
    options: {
      indent: {
        label: { "zh-CN": "语义 Diff 缩进空格", en: "JSON Diff Indent" },
        description: {
          "zh-CN": "语义对比前规范化 JSON 的缩进空格数（0..=8）。",
          en: "JSON canonicalization indentation spaces in semantic-diff (0..=8)",
        },
      },
      delimiter: {
        label: { "zh-CN": "单块左右对比分隔行", en: "Diff Delimiter" },
        description: {
          "zh-CN": "在同一块内上下粘贴两段配置时的分隔标记行（默认 ===）。",
          en: "Single-line delimiter splitting left and right sections (default ===)",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "线上日志一键透视时间戳、子网与定时任务",
          en: "Decode Logs, Epochs, CIDRs & Cron in One Pass",
        },
        summary: {
          "zh-CN":
            "把包含 10/13 位时间戳、CIDR 网段、回调 URL 或 Cron 表达式的排障记录粘入块内，运行「检视详情」或「行尾标注」立即换算为可读 UTC 时间与可用主机范围。",
          en: "Paste mixed ops notes to decode UTC timestamps, CIDR host ranges, URL query params, and Cron schedules.",
        },
        sampleLang: "text",
        sampleContent: [
          "deploy_at: 1796006400",
          "vpc_subnet: 10.23.240.0/24",
          "backup_cron: 0 3 * * 1-5",
          "callback: https://example.com/hook?env=prod&trace_id=req%2F99",
        ].join("\n"),
        recommendedAction: { slot: "inspector", actionId: "inspect-tokens" },
      },
      {
        title: {
          "zh-CN": "两份乱序 JSON 配置去噪语义比对",
          en: "Noise-Free Semantic JSON Diff",
        },
        summary: {
          "zh-CN":
            "用一行 === 分隔线上与本地两份键顺序不同的 JSON 配置，执行「双段文本 / JSON 语义对比」自动先排键再高亮真正变更的字段。",
          en: "Split two differently-ordered JSON configs with === to diff only real value changes.",
        },
        sampleLang: "text",
        sampleContent: [
          '{"timeout": 30, "region": "hk", "retry": 2}',
          "===",
          '{"retry": 5, "timeout": 30, "region": "sg"}',
        ].join("\n"),
        recommendedAction: { slot: "command", actionId: "semantic-diff" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "排障混合文本", en: "Ops Snippet" },
        { "zh-CN": "多格式纯函数解码", en: "Deterministic Codec" },
        { "zh-CN": "行尾提示 / Diff", en: "Gutter / Diff View" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 粘贴排障现场", en: "1 Paste Snippet" },
          caption: {
            "zh-CN": "支持混合包含 JWT、Unix 时间戳、CIDR 网段、Cron 或双段 === 配置。",
            en: "Supports mixed JWTs, Unix epochs, IPv4 CIDRs, Cron, or === diff pairs.",
          },
          activeNode: 0,
          frameHeader: "text · incident notes",
          lines: [
            { code: "token_exp = 1796006400" },
            { code: "allow_cidr = 10.23.240.0/24" },
            { code: "schedule = 0 3 * * 1-5" },
          ],
        },
        {
          label: { "zh-CN": "2 零网络本地识别", en: "2 Offline Parse" },
          caption: {
            "zh-CN": "47 KiB 零导入 WASM 纯内存解析五类排障对象，敏感 Token 零出网。",
            en: "47 KiB zero-import WASM decodes tokens strictly in local memory.",
          },
          activeNode: 1,
          frameHeader: "dev_toolkit.wasm · inline-hints",
          lines: [
            { code: "epoch(1796006400) -> UTC ISO-8601", tone: "accent" },
            { code: "cidr(10.23.240.0/24) -> 254 hosts", tone: "accent" },
            { code: "cron(0 3 * * 1-5) -> min=0 hour=3 dow=1-5", tone: "muted" },
          ],
        },
        {
          label: { "zh-CN": "3 即时可读标注", en: "3 Decoded Hints" },
          caption: {
            "zh-CN": "行尾直接浮现标准 UTC 时间与网段范围，或打开红绿语义对比视图。",
            en: "Surfaces UTC timestamps and host ranges inline or in a clean diff modal.",
          },
          activeNode: 2,
          frameHeader: "text · inline gutter",
          lines: [
            { code: "token_exp = 1796006400", badge: "2026-11-30T02:40:00Z", tone: "emerald" },
            { code: "allow_cidr = 10.23.240.0/24", badge: ".1 - .254 (254)", tone: "emerald" },
            { code: "schedule = 0 3 * * 1-5", badge: "03:00 Mon-Fri", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "agent-board": {
    id: "agent-board",
    name: {
      "zh-CN": "跨端 Agent 协同看板",
      en: "Cross-Device Agent Handoff Board",
    },
    description: {
      "zh-CN":
        "基于端到端加密同步与 expected_heads 乐观锁的多机 Agent 任务看板：支持一键初始化 handoff 专属看板、防撞单认领与交棒、Mermaid 状态流转图检视及保存事件提醒（仅普通块）。",
      en: "Cross-device E2EE agent shared task board with optimistic-lock handoffs, Mermaid flow inspection, and target_buffer-isolated reactor alerts.",
    },
    actions: {
      "command:init-board": {
        "zh-CN": "初始化 Agent 任务交接看板",
        en: "Initialize Agent Handoff Board",
      },
      "command:claim-task": {
        "zh-CN": "乐观锁认领看板任务",
        en: "Claim Task on Agent Board",
      },
      "command:handoff-task": {
        "zh-CN": "提交进度并交棒给下一台设备",
        en: "Handoff Task to Peer Agent",
      },
      "inspector:inspect-board": {
        "zh-CN": "渲染任务看板 Mermaid 流转图",
        en: "Render Agent Board Mermaid Flow",
      },
      "inspector:inspect-board-kv": {
        "zh-CN": "检视任务责任人与进度摘要",
        en: "Inspect Agent Board Summary",
      },
    },
    options: {
      target_buffer: {
        label: { "zh-CN": "看板专属笔记本名", en: "Target Handoff Buffer" },
        description: {
          "zh-CN": "默认 handoff；后台监听仅响应该笔记本内的保存事件，防止日常草稿误触发。",
          en: "Dedicated buffer name; reactor ignores all other buffers",
        },
      },
      default_owner: {
        label: { "zh-CN": "默认认领标识", en: "Default Task Owner" },
        description: {
          "zh-CN": "执行 claim-task 未显式传 owner 时的本机默认名称（如 macmini-claude）。",
          en: "Fallback owner identifier used by claim-task",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "MacMini 与 MBP 跨机接力开发任务",
          en: "Multi-Machine Agent Task Relay",
        },
        summary: {
          "zh-CN":
            "在 MacMini 初始化或编辑 mynote-agent-board/v1 状态卡，随时用「渲染任务看板 Mermaid 流转图」可视化各任务归属与当前步骤。",
          en: "Track multi-machine agent ownership and render live Mermaid task flowcharts.",
        },
        sampleLang: "json",
        sampleContent: JSON.stringify(
          {
            schema: "mynote-agent-board/v1",
            board_title: "v0.6 Release Verification",
            tasks: [
              {
                id: "t-wasm",
                title: "Verify zero-import WASM bounds",
                owner: "macmini",
                status: "done",
                step: "passed m5_p2 suite",
                artifact_commit: "a1b2c3d",
              },
              {
                id: "t-linux",
                title: "Smoke test systemd daemon on Omarchy",
                owner: "omarchy",
                status: "in_progress",
                step: "checking clip watch",
                artifact_commit: "",
              },
            ],
          },
          null,
          2,
        ),
        recommendedAction: { slot: "inspector", actionId: "inspect-board" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "handoff 状态卡", en: "handoff JSON Card" },
        { "zh-CN": "乐观锁 E2EE 同步", en: "Optimistic-Lock Sync" },
        { "zh-CN": "Mermaid 流转图", en: "Mermaid Flow View" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 建立任务看板", en: "1 Init Board" },
          caption: {
            "zh-CN": "在专属 handoff 笔记本创建结构化任务 JSON 状态卡。",
            en: "Creates a structured mynote-agent-board/v1 JSON state card in handoff.",
          },
          activeNode: 0,
          frameHeader: "handoff · json",
          lines: [
            { code: '"schema": "mynote-agent-board/v1",' },
            { code: '"id": "task-1", "status": "pending"' },
          ],
        },
        {
          label: { "zh-CN": "2 防撞单认领交棒", en: "2 Claim & Handoff" },
          caption: {
            "zh-CN": "携带 expected_heads 原子更新 owner 与 step，双机同时抢单自动返 409 保护。",
            en: "Updates owner and step with expected_heads CAS protection.",
          },
          activeNode: 1,
          frameHeader: "claim-task · actor=plugin:agent-board",
          lines: [
            { code: '"owner": "macmini-agent"', tone: "accent" },
            { code: '"status": "handoff_ready"', tone: "emerald" },
            { code: "on-board-saved -> toast alert on peer", tone: "muted" },
          ],
        },
        {
          label: { "zh-CN": "3 一键渲染流转图", en: "3 Flow Inspection" },
          caption: {
            "zh-CN": "执行 inspect-board 自动生成 Mermaid 状态图，直观查看全局卡点。",
            en: "Renders a clean Pele Mermaid flowchart of all tasks and owners.",
          },
          activeNode: 2,
          frameHeader: "DeclarativeView · mermaid",
          lines: [
            { code: "Board ──▶ task-1", badge: "handoff_ready", tone: "emerald" },
            { code: "task-1 ──▶ owner", badge: "macmini-agent", tone: "accent" },
          ],
        },
      ],
    },
  },

  "clip-inbox": {
    id: "clip-inbox",
    name: {
      "zh-CN": "剪贴板灵感分拣收件箱",
      en: "Clip-to-Inbox Auto & Manual Triage",
    },
    description: {
      "zh-CN":
        "在不授予手机笔记写权限的前提下，将带指定前缀（默认 @inbox）的跨端剪贴板文本自动或手动去重归档为 inbox 笔记本正式块，并自动识别代码/Markdown 语言。",
      en: "Triage matching text clipboard items into an inbox note buffer while keeping mobile tokens read+clip or clip-write.",
    },
    actions: {
      "command:triage-latest": {
        "zh-CN": "立即分拣匹配剪贴板至收件箱",
        en: "Triage Matching Clips into Inbox Buffer",
      },
    },
    options: {
      auto_promote: {
        label: { "zh-CN": "后台自动归档匹配条目", en: "Auto-Promote Matching Clips" },
        description: {
          "zh-CN": "默认关闭；建议仅在一台常驻在线桌面（如 MacMini）开启，避免多机重复转存。",
          en: "Default false; enable on a single always-on desktop only",
        },
      },
      inbox_buffer: {
        label: { "zh-CN": "收件箱目标笔记本", en: "Inbox Target Buffer" },
        description: {
          "zh-CN": "转存笔记块写入的目标笔记本名称（首次落块时自动创建，默认 inbox）。",
          en: "Target note buffer name for promoted blocks (default inbox)",
        },
      },
      match_prefix: {
        label: { "zh-CN": "触发前缀过滤", en: "Trigger Prefix" },
        description: {
          "zh-CN": "仅分拣以此标记开头的文本（忽略大小写并在落块前自动剥离，默认 @inbox；设空串匹配全部文本）。",
          en: "Case-insensitive prefix stripped before insertion (default @inbox)",
        },
      },
      source_device_filter: {
        label: { "zh-CN": "来源设备 ID 白名单", en: "Allowed Source Device IDs" },
        description: {
          "zh-CN": "逗号分隔的允许来源 device_id 列表；留空接受当前空间内全部已配对设备。",
          en: "Comma-separated allowlist of source device_id values",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "iPhone 快捷指令随手记沉淀为正式笔记",
          en: "Mobile Quick Capture to Permanent Note",
        },
        summary: {
          "zh-CN":
            "手机端发送以「@inbox 」开头的剪贴板文本；在 MacMini 开启 auto_promote 或随时点「立即分拣」，条目即剥离前缀并按 clip_id 幂等去重落入 inbox 笔记本。",
          en: "Send '@inbox ...' from iPhone PWA or Shortcuts; your desktop promotes it into the inbox buffer with clip_id deduplication.",
        },
        sampleLang: "markdown",
        sampleContent: "@inbox 复盘 Cloudflare R2 生命周期规则：clip/blobs/ 维持 31 天孤儿兜底清理",
        recommendedAction: { slot: "command", actionId: "triage-latest" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "手机 @inbox 剪贴", en: "Mobile @inbox Clip" },
        { "zh-CN": "MNC1 独立通道", en: "MNC1 Clip Relay" },
        { "zh-CN": "inbox 永久笔记块", en: "inbox Note Block" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 手机端最小权限发送", en: "1 Mobile Capture" },
          caption: {
            "zh-CN": "手机保持只读笔记权限（read+clip / clip-write），发送带 @inbox 前缀文本。",
            en: "Mobile sends '@inbox ...' over clip-write or read+clip without note write access.",
          },
          activeNode: 0,
          frameHeader: "iPhone · clip push",
          lines: [
            { code: "@inbox 核查周四发布窗口与回滚预案" },
          ],
        },
        {
          label: { "zh-CN": "2 常驻桌面监听去重", en: "2 Reactor Dedup" },
          caption: {
            "zh-CN": "常驻桌面收到 clip.received 事件，校验前缀与已处理 clip_id 集合。",
            en: "Always-on desktop receives clip.received, strips @inbox, and checks clip_id dedup.",
          },
          activeNode: 1,
          frameHeader: "clip-inbox · on-clip-received",
          lines: [
            { code: "match_prefix('@inbox') -> matched", tone: "accent" },
            { code: "dedup(clip_id) -> fresh item", tone: "emerald" },
          ],
        },
        {
          label: { "zh-CN": "3 自动落入收件箱", en: "3 Promoted to inbox" },
          caption: {
            "zh-CN": "自动创建或写入 inbox 笔记本，脱离剪贴板 30 天滚动窗口永久保存。",
            en: "Saved as a permanent encrypted note block in the inbox buffer.",
          },
          activeNode: 2,
          frameHeader: "buffer: inbox · actor=plugin:clip-inbox",
          lines: [
            { code: "核查周四发布窗口与回滚预案", badge: "saved", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "dead-drop": {
    id: "dead-drop",
    name: {
      "zh-CN": "端到端单向盲投递信箱",
      en: "E2EE Dead-Drop Inbox",
    },
    description: {
      "zh-CN":
        "利用不含笔记主密钥（无 SMK）的 clip-write 单向令牌构建个人加密投递箱：支持生成零密钥客户端投递脚本模板、60 秒滑动窗口限流发送与桌面自动去重归档至 drops 笔记本。",
      en: "Personal E2EE blind dead-drop inbox over clip-write tokens (mynote-drop/v1) with 60s sliding send rate limiting and deduplicated promotion to drops.",
    },
    actions: {
      "command:send-drop": {
        "zh-CN": "封装并发送加密盲投递信封",
        en: "Send E2EE Dead-Drop Envelope",
      },
      "command:render-drop-client": {
        "zh-CN": "生成外部机器单向投递命令模板",
        en: "Render Standalone clip-write Client Snippet",
      },
      "inspector:inspect-drop": {
        "zh-CN": "解析检视盲投递信封元数据",
        en: "Inspect Dead-Drop Envelope",
      },
    },
    options: {
      target_buffer: {
        label: { "zh-CN": "归档目标笔记本", en: "Target Buffer" },
        description: {
          "zh-CN": "接收到的投递告警卡片自动归档的笔记本名称（默认 drops）。",
          en: "Destination buffer where received dead-drop cards are archived",
        },
      },
      drop_prefix: {
        label: { "zh-CN": "纯文本识别前缀", en: "Plaintext Drop Prefix" },
        description: {
          "zh-CN": "除标准 mynote-drop/v1 JSON 外，同时识别的纯文本投递前缀（默认 [drop]）。",
          en: "Plaintext prefix recognized alongside mynote-drop/v1 JSON",
        },
      },
      max_drops_per_min: {
        label: { "zh-CN": "每分钟发送上限", en: "Max Drops Per Minute" },
        description: {
          "zh-CN": "本地 send-drop 60 秒滑动窗口最高发送条数（1..=60，默认 10）。",
          en: "Local 60-second sliding window send cap (1..=60)",
        },
      },
      default_sender: {
        label: { "zh-CN": "默认发送方标签", en: "Default Sender Label" },
        description: {
          "zh-CN": "本机发出 mynote-drop/v1 信封时附带的来源名称（如 cron-backup）。",
          en: "Default sender identifier stamped on outgoing envelopes",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "半可信云服务器备份完成单向回传",
          en: "Zero-Read Server Backup Alert Drop",
        },
        summary: {
          "zh-CN":
            "给远端定时任务配发仅含 clip-write 权限的设备令牌（即使服务器失陷也无法读取任何笔记或历史剪贴板），投递 mynote-drop/v1 告警自动汇总到桌面 drops 笔记本。",
          en: "Issue a write-only clip-write token to a remote server so cron alerts land safely in drops without exposing your notes.",
        },
        sampleLang: "json",
        sampleContent: JSON.stringify(
          {
            schema: "mynote-drop/v1",
            sender: "tokyo-backup-cron",
            severity: "info",
            title: "Nightly R2 snapshot verified",
            body: "24 archives verified, 0 integrity errors.",
          },
          null,
          2,
        ),
        recommendedAction: { slot: "inspector", actionId: "inspect-drop" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "远端 clip-write", en: "Remote clip-write" },
        { "zh-CN": "零读权限盲中继", en: "Write-Only Relay" },
        { "zh-CN": "桌面 drops 归档", en: "Desktop drops" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 生成无密钥模板", en: "1 Render Template" },
          caption: {
            "zh-CN": "运行 render-drop-client 获取外部机器单向投递调用模板（零明文密钥泄露）。",
            en: "Generate a zero-secret client snippet for a clip-write machine.",
          },
          activeNode: 0,
          frameHeader: "remote-cron · scope=clip-write (no SMK)",
          lines: [
            { code: 'mynote clip push --text \'{"schema":"mynote-drop/v1",...}\'' },
          ],
        },
        {
          label: { "zh-CN": "2 限流加密盲投递", en: "2 Blind Relay" },
          caption: {
            "zh-CN": "远端对一切 GET 接口均返 403，仅能单向推入加密信封。",
            en: "Token gets 403 on all GET routes; can only push encrypted MNC1 envelopes.",
          },
          activeNode: 1,
          frameHeader: "MNC1 encrypted · 60s rate guard",
          lines: [
            { code: "GET /v1/sync/* -> 403 TOKEN_SCOPE_FORBIDDEN", tone: "amber" },
            { code: "POST /v1/clip  -> 200 OK (MNC1 ciphertext)", tone: "accent" },
          ],
        },
        {
          label: { "zh-CN": "3 桌面去重落盘", en: "3 Archive to drops" },
          caption: {
            "zh-CN": "桌面端解密校验结构后，自动按 clip_id 去重归档至 drops 笔记本。",
            en: "Desktop decrypts, validates, deduplicates, and archives into drops.",
          },
          activeNode: 2,
          frameHeader: "buffer: drops · markdown alert card",
          lines: [
            { code: "[info] Nightly R2 snapshot verified", badge: "tokyo-cron", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "html-capsule": {
    id: "html-capsule",
    name: {
      "zh-CN": "离线单文件简报与加密密囊",
      en: "Offline HTML Brief & Encrypted Capsule",
    },
    description: {
      "zh-CN":
        "将当前笔记块导出为零外链、零 CDN 依赖的自包含 HTML 简报，或用 PBKDF2-HMAC-SHA256（600,000 次迭代）+ AES-256-GCM 封装为浏览器本地自解密的单文件加密密囊。",
      en: "Export zero-CDN self-contained offline HTML briefs and password-encrypted WebCrypto single-file HTML capsules.",
    },
    actions: {
      "command:export-html": {
        "zh-CN": "导出零外链离线单文件 HTML",
        en: "Export Self-Contained Offline HTML",
      },
      "command:export-capsule": {
        "zh-CN": "导出 WebCrypto 口令自解密密囊",
        en: "Export Encrypted WebCrypto HTML Capsule",
      },
      "inspector:preview-html": {
        "zh-CN": "预览离线 HTML 源码结构",
        en: "Preview Self-Contained HTML Source",
      },
    },
    options: {
      output_dir: {
        label: { "zh-CN": "默认导出目录", en: "Default Output Directory" },
        description: {
          "zh-CN": "可选的本地导出目录（必须位于数据目录之外）；留空时直接在视图弹窗中返回生成的 HTML 源码供复制。",
          en: "Optional export directory outside MYNOTE_DATA_DIR; empty returns HTML view",
        },
      },
      theme: {
        label: { "zh-CN": "内联配色主题", en: "Color Theme" },
        description: {
          "zh-CN": "导出页面内置样式主题：auto（跟随系统）、light 或 dark。",
          en: "Inline CSS color theme: auto, light, or dark",
        },
      },
      include_shred_banner: {
        label: { "zh-CN": "附带外部副本边界提示", en: "Include Shred Boundary Banner" },
        description: {
          "zh-CN": "在导出页顶部提示该离线文件已脱离 my-note 约 37 天加密碎纸受控边界。",
          en: "Remind readers that exported files sit outside the ~37d shred boundary",
        },
      },
      passphrase: {
        label: { "zh-CN": "密囊加密口令", en: "Capsule Passphrase" },
        description: {
          "zh-CN": "存入系统凭据库的默认密囊口令（执行 export-capsule 必填，永不回显）。",
          en: "OS credential store passphrase for export-capsule",
        },
      },
      pbkdf2_iterations: {
        label: { "zh-CN": "PBKDF2 迭代次数", en: "PBKDF2 Iterations" },
        description: {
          "zh-CN": "密钥派生强度（600000..=2000000，默认 600,000 次）。",
          en: "PBKDF2-HMAC-SHA256 iteration count (600000..=2000000)",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "向无账号外部协作者安全发送敏感交接单",
          en: "Share Password-Sealed Briefs Offline",
        },
        summary: {
          "zh-CN":
            "先在下方面板设置「密囊加密口令」，再对 Markdown 块运行「导出 WebCrypto 口令自解密密囊」；对方双击 HTML 输入口令即可在本地沙箱 <iframe sandbox=\"\"> 中离线阅读，无需任何服务端。",
          en: "Set a capsule passphrase and export a single .html file recipients can unlock offline in any modern browser.",
        },
        sampleLang: "markdown",
        sampleContent: [
          "# 维护窗口交接简报",
          "",
          "- 窗口时间：2026-12-01 02:00 UTC+8",
          "- 变更范围：仅滚动升级边缘无状态路由节点",
          "- 回滚判据：5xx 比例连续 3 分钟超过 0.5%",
        ].join("\n"),
        recommendedAction: { slot: "inspector", actionId: "preview-html" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "Markdown 笔记块", en: "Markdown Block" },
        { "zh-CN": "PBKDF2 + AES-GCM", en: "PBKDF2 + AES-GCM" },
        { "zh-CN": "离线自解密 .html", en: "Self-Decrypt .html" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 编写交接文档", en: "1 Draft Brief" },
          caption: {
            "zh-CN": "在普通块中编写要外发的排障复盘或临时交接说明。",
            en: "Write a Markdown brief or runbook to share externally.",
          },
          activeNode: 0,
          frameHeader: "markdown · brief",
          lines: [
            { code: "# 维护窗口交接简报" },
            { code: "- 回滚判据：5xx > 0.5% 持续 3 分钟" },
          ],
        },
        {
          label: { "zh-CN": "2 本地高强度封装", en: "2 Seal Capsule" },
          caption: {
            "zh-CN": "读取系统凭据库口令，经 60 万次 PBKDF2 与 AES-256-GCM 加密正文。",
            en: "Encrypts with 600,000-iteration PBKDF2-SHA256 + AES-256-GCM.",
          },
          activeNode: 1,
          frameHeader: "html-capsule · zero external URLs",
          lines: [
            { code: "kdf: PBKDF2-HMAC-SHA256 (600,000 iter)", tone: "accent" },
            { code: "aead: AES-256-GCM + sandboxed iframe", tone: "emerald" },
          ],
        },
        {
          label: { "zh-CN": "3 任意浏览器离线解封", en: "3 Offline Unlock" },
          caption: {
            "zh-CN": "收件人断网双击单文件 HTML，输入口令经原生 WebCrypto 解密阅读。",
            en: "Recipient opens the standalone HTML offline and unlocks via WebCrypto.",
          },
          activeNode: 2,
          frameHeader: "capsule.html · offline WebCrypto",
          lines: [
            { code: "<!DOCTYPE html> <!-- 0 CDN requests -->", badge: "sealed", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "micro-handoff": {
    id: "micro-handoff",
    name: {
      "zh-CN": "跨桌面瞬态微接力",
      en: "Cross-Platform Ephemeral Micro-Handoff",
    },
    description: {
      "zh-CN":
        "复用 --ephemeral 零写库、零 R2 落盘内存直推通道，在当前在线桌面之间瞬时投递链接或短消息；严格限制 http(s):// 协议、剥离控制字符，且永不自动打开浏览器或执行命令。",
      en: "Zero-database E2EE ephemeral micro-handoff over in-memory WebSocket relay with passive http(s):// notifications and zero auto-open or shell execution.",
    },
    actions: {
      "command:send-handoff": {
        "zh-CN": "向当前在线桌面瞬态直推内容",
        en: "Send Ephemeral Handoff to Online Desktops",
      },
    },
    options: {
      desktop_notify: {
        label: { "zh-CN": "接收端弹出系统通知", en: "Passive OS Desktop Notification" },
        description: {
          "zh-CN": "开启后在接收桌面上弹出零 Shell 拼接的被动系统通知（默认关闭）。",
          en: "Emit a passive OS notification on receiving desktops when true",
        },
      },
      sender_label: {
        label: { "zh-CN": "发送端设备备注", en: "Sender Label" },
        description: {
          "zh-CN": "附带在接力信封上的可读来源名称（如 MBP-书房）。",
          en: "Readable source label attached to outgoing handoff envelopes",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "把正在看的 PR 链接无痕抛给另一台在线桌面",
          en: "Zero-Trace URL Handoff Between Online Desktops",
        },
        summary: {
          "zh-CN":
            "不想让临时链接写入永久笔记日志或云端剪贴板历史时，对块执行「向当前在线桌面瞬态直推内容」；若无其他桌面在线则直接返回 409 NO_ONLINE_DESKTOP 拒绝落盘。",
          en: "Beam a temporary link to online desktops strictly in RAM without writing to SQLite or R2.",
        },
        sampleLang: "text",
        sampleContent: "https://github.com/org/repo/pull/128 — 请在 Linux 真机核对 Wayland 剪贴板焦点行为",
        recommendedAction: { slot: "command", actionId: "send-handoff" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "桌面 A 当前块", en: "Desktop A Block" },
        { "zh-CN": "纯内存 WS 直推", en: "RAM-Only WS" },
        { "zh-CN": "桌面 B 被动提醒", en: "Desktop B Toast" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 发起瞬态接力", en: "1 Send Handoff" },
          caption: {
            "zh-CN": "封装 mynote-handoff/v1 并校验 URL 仅允许 http:// 或 https://。",
            en: "Validates http(s):// URLs and strips control/bidi characters.",
          },
          activeNode: 0,
          frameHeader: "MBP · send-handoff",
          lines: [
            { code: "https://github.com/org/repo/pull/128" },
          ],
        },
        {
          label: { "zh-CN": "2 零写库零 R2 转发", en: "2 Zero-DB Relay" },
          caption: {
            "zh-CN": "云端仅经活跃 WebSocket 内存转发，SQLite 与 R2 写入字节数均为 0。",
            en: "Relayed strictly over live WebSockets with 0 SQLite and 0 R2 writes.",
          },
          activeNode: 1,
          frameHeader: "--ephemeral · 0 DB writes · 0 PITR",
          lines: [
            { code: "DO SQLite writes: 0 | R2 blobs: 0", tone: "emerald" },
          ],
        },
        {
          label: { "zh-CN": "3 在线桌面即时接收", en: "3 Passive Receive" },
          caption: {
            "zh-CN": "对端桌面收到通知摘要，绝不自动拉起外部程序。",
            en: "Peer desktop displays a passive notice without auto-opening URLs.",
          },
          activeNode: 2,
          frameHeader: "Omarchy · on-ephemeral-handoff",
          lines: [
            { code: "Handoff from MBP: .../pull/128", badge: "delivered", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "oplog-timeline": {
    id: "oplog-timeline",
    name: {
      "zh-CN": "OpLog 变更时间线与换机交接",
      en: "OpLog Timeline & Context Handoff",
    },
    description: {
      "zh-CN":
        "纯只读分析本地 OpLog 版本历史：按 5 分钟编辑窗口折叠连续保存，一键生成跨设备近期改动摘要、单块会话时间线预览或复盘草稿（自动脱敏加锁块与已碎纸历史）。",
      en: "Read-only OpLog black-box session timeline, cross-device context handoff digest, and postmortem draft exporter.",
    },
    actions: {
      "command:context-handoff": {
        "zh-CN": "生成近期跨端改动交接摘要",
        en: "Context Handoff Digest (Recent Cross-Device Activity)",
      },
      "command:preview-timeline": {
        "zh-CN": "预览全局 OpLog 编辑会话时间线",
        en: "Preview OpLog Session Timeline",
      },
      "command:export-postmortem": {
        "zh-CN": "导出时间线复盘草稿至 postmortem",
        en: "Export OpLog Postmortem Draft",
      },
      "inspector:preview-timeline": {
        "zh-CN": "检视当前块编辑会话时间线",
        en: "Inspect Block Session Timeline",
      },
    },
    options: {
      since_hours: {
        label: { "zh-CN": "回溯时间窗口（小时）", en: "Lookback Window (Hours)" },
        description: {
          "zh-CN": "默认聚合最近多少小时内的变更记录（0.1..=720，默认 2 小时）。",
          en: "Default aggregation lookback window in hours (0.1..=720)",
        },
      },
      other_device_only: {
        label: { "zh-CN": "仅看其他设备的修改", en: "Cross-Device Changes Only" },
        description: {
          "zh-CN": "开启后自动过滤本机 device_id 产生的操作，专注换机接续。",
          en: "Summarize only changes from other devices",
        },
      },
      target_buffer: {
        label: { "zh-CN": "复盘草稿目标笔记本", en: "Postmortem Target Buffer" },
        description: {
          "zh-CN": "执行 export-postmortem 时写入的目标笔记本名（默认 postmortem）。",
          en: "Target buffer name for export-postmortem drafts",
        },
      },
      max_blocks: {
        label: { "zh-CN": "单次扫描最大块数", en: "Max Scanned Blocks" },
        description: {
          "zh-CN": "每次最多扫描的活跃与回收站块数量（1..=200，默认 30）。",
          en: "Maximum recent active and trashed blocks scanned per run",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "从公司回到家里电脑 3 秒找回工作现场",
          en: "Instant Cross-Machine Context Catch-Up",
        },
        summary: {
          "zh-CN":
            "无需先选中特定块，直接按 Cmd/Ctrl+K 运行「生成近期跨端改动交接摘要」，立即汇总过去 2 小时内哪些笔记本、哪些块被哪台设备或哪个插件更新过。",
          en: "Run Context Handoff Digest from Cmd/Ctrl+K to see a folded summary of recent edits across devices.",
        },
        sampleLang: "markdown",
        sampleContent: "# 排障记录\n\n在此块上也可运行「检视当前块编辑会话时间线」查看按 5 分钟窗口聚合的历次修订。",
        recommendedAction: { slot: "command", actionId: "context-handoff" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "多端离散 OpLog", en: "Raw OpLog Ops" },
        { "zh-CN": "5 分钟窗口折叠", en: "5-Min Session Fold" },
        { "zh-CN": "交接摘要 / 复盘稿", en: "Handoff Digest" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 只读扫描历史", en: "1 Scan History" },
          caption: {
            "zh-CN": "通过 MYNOTE_BIN 只读拉取最近活跃块与回收站块的版本链。",
            en: "Reads recent block history via MYNOTE_BIN with zero direct DB locks.",
          },
          activeNode: 0,
          frameHeader: "oplog · raw operations",
          lines: [
            { code: "10:12 UPDATE dev_mbp (human)" },
            { code: "10:14 UPDATE dev_mbp (human)" },
            { code: "10:40 CREATE dev_macmini (plugin:clip-inbox)" },
          ],
        },
        {
          label: { "zh-CN": "2 会话聚合与脱敏", en: "2 Fold & Redact" },
          caption: {
            "zh-CN": "合并连续高频保存，自动对加锁保险库块与已碎纸节点做脱敏标记。",
            en: "Folds 5-minute bursts and redacts locked or shredded revisions.",
          },
          activeNode: 1,
          frameHeader: "oplog-timeline · since_hours=2",
          lines: [
            { code: "session #1: mbp · 10:12–10:14 (2 ops)", tone: "accent" },
            { code: "session #2: macmini · plugin:clip-inbox", tone: "emerald" },
          ],
        },
        {
          label: { "zh-CN": "3 输出清晰时间线", en: "3 Session Digest" },
          caption: {
            "zh-CN": "生成可扫读 Markdown 摘要弹窗，或一键落入 postmortem 笔记本。",
            en: "Displays a clean Markdown timeline or saves a postmortem draft.",
          },
          activeNode: 2,
          frameHeader: "DeclarativeView · markdown",
          lines: [
            { code: "• scratch · mbp (2 edits)", badge: "10:14", tone: "emerald" },
            { code: "• inbox · clip-inbox (1 new)", badge: "10:40", tone: "emerald" },
          ],
        },
      ],
    },
  },

  "query-runner": {
    id: "query-runner",
    name: {
      "zh-CN": "安全 HTTP 与只读 SQL 执行器",
      en: "HTTP & Read-Only SQL Query Runner",
    },
    description: {
      "zh-CN":
        "在普通块内直接调试外部 HTTP 接口或验证 SQL 语句：默认开启私网/回环 SSRF 拦截与 3xx 重定向阻断、自动脱敏 Bearer 凭据；SQL 默认在全新 :memory: 内存库执行并硬拒访问 mynote.db。",
      en: "Local Tier 1 HTTP block runner with SSRF/redirect defense and isolated in-memory or strictly read-only SQLite runner.",
    },
    actions: {
      "command:run-http": {
        "zh-CN": "发送 HTTP 请求并在下方插入响应块",
        en: "Run HTTP Block & Insert Response Below",
      },
      "command:run-sql": {
        "zh-CN": "执行 SQL 并在下方插入 Markdown 结果表",
        en: "Run SQL Block & Insert Markdown Table Below",
      },
      "inspector:inspect-sql": {
        "zh-CN": "在弹窗中预览 SQL 查询结果表",
        en: "Preview SQL Result Table",
      },
    },
    options: {
      allow_private_network: {
        label: { "zh-CN": "允许请求本地与内网地址", en: "Allow Private Network" },
        description: {
          "zh-CN": "默认关闭（拦截 localhost、127.0.0.1、RFC 1918 内网及 Tailscale 地址以防 SSRF）；仅在联调本机服务时按需开启。",
          en: "Disable SSRF blocking of localhost, private networks, and Tailscale",
        },
      },
      http_timeout_sec: {
        label: { "zh-CN": "HTTP 超时秒数", en: "HTTP Timeout (Seconds)" },
        description: {
          "zh-CN": "单次请求连接与读取总超时上限（1..=25 秒，默认 10 秒）。",
          en: "Per-request HTTP timeout in seconds (1..=25)",
        },
      },
      max_response_bytes: {
        label: { "zh-CN": "响应体最大读取字节", en: "Max HTTP Response Bytes" },
        description: {
          "zh-CN": "超出此大小自动截断保护（1024..=1048576，默认 256 KiB）。",
          en: "Maximum HTTP response body bytes before truncation",
        },
      },
      use_hurl_if_available: {
        label: { "zh-CN": "优先调用本机 hurl", en: "Use Hurl If Available" },
        description: {
          "zh-CN": "通过同样的 SSRF 校验后，若 PATH 中存在 hurl 则使用 hurl 执行。",
          en: "Invoke hurl from PATH after passing SSRF validation",
        },
      },
      bearer_token: {
        label: { "zh-CN": "默认 Bearer 鉴权令牌", en: "Default Bearer Token" },
        description: {
          "zh-CN": "保存在系统凭据库；请求未手写 Authorization 头时自动注入，并在落盘响应块中自动脱敏。",
          en: "Stored in OS credential store; auto-injected and scrubbed from outputs",
        },
      },
      sql_db_path: {
        label: { "zh-CN": "SQLite 数据库路径", en: "SQLite Database Path" },
        description: {
          "zh-CN": "默认 :memory:（每次独立内存库，支持建表灌测试数据后 SELECT）；也可填外部只读 .db 路径（严禁指向 MYNOTE_DATA_DIR）。",
          en: "':memory:' by default, or an external read-only SQLite file",
        },
      },
      max_sql_rows: {
        label: { "zh-CN": "SQL 最大返回行数", en: "Max SQL Rows" },
        description: {
          "zh-CN": "单次查询最多展示的结果行数（1..=1000，默认 200）。",
          en: "Maximum result rows returned per query (1..=1000)",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "零建库即时验证复杂 SQL 窗口函数与聚合逻辑",
          en: "Instant In-Memory SQL Sandbox",
        },
        summary: {
          "zh-CN":
            "在 sql 块中直接编写临时建表、示例数据与 SELECT 语句，点击「在弹窗中预览 SQL 查询结果表」即可在隔离 :memory: 库中立即验证输出。",
          en: "Seed sample rows and test window functions in a fresh ':memory:' SQLite sandbox.",
        },
        sampleLang: "sql",
        sampleContent: [
          "CREATE TABLE latency (region TEXT, ms INTEGER);",
          "INSERT INTO latency VALUES ('tokyo', 18), ('tokyo', 24), ('frankfurt', 142);",
          "SELECT region, COUNT(*) AS samples, ROUND(AVG(ms), 1) AS avg_ms",
          "FROM latency GROUP BY region ORDER BY avg_ms ASC;",
        ].join("\n"),
        recommendedAction: { slot: "inspector", actionId: "inspect-sql" },
      },
      {
        title: {
          "zh-CN": "笔记本内记录并复现公网 API 请求",
          en: "Reproducible HTTP Request Block",
        },
        summary: {
          "zh-CN":
            "在 http 块首行写「GET https://...」与请求头，运行「发送 HTTP 请求并在下方插入响应块」，状态码、耗时与格式化响应体会自动生成在正下方。",
          en: "Write standard HTTP request lines and insert the formatted response block right below.",
        },
        sampleLang: "http",
        sampleContent: [
          "GET https://httpbin.org/get?source=mynote",
          "Accept: application/json",
        ].join("\n"),
        recommendedAction: { slot: "command", actionId: "run-http" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "SQL / HTTP 块", en: "SQL / HTTP Block" },
        { "zh-CN": "SSRF 护栏 · 内存库", en: "SSRF & :memory: Guard" },
        { "zh-CN": "结果表 / 响应块", en: "Result Table / Block" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 编写查询或请求", en: "1 Write Query" },
          caption: {
            "zh-CN": "在 sql 或 http 块中书写查询语句或标准 HTTP 请求报文。",
            en: "Write SQL statements or HTTP request headers in a block.",
          },
          activeNode: 0,
          frameHeader: "sql · scratchpad",
          lines: [
            { code: "SELECT region, ROUND(AVG(ms), 1) AS avg_ms" },
            { code: "FROM latency GROUP BY region;" },
          ],
        },
        {
          label: { "zh-CN": "2 隔离沙箱安全执行", en: "2 Guarded Run" },
          caption: {
            "zh-CN": "HTTP 拦截内网地址与重定向并脱敏凭据；SQL 隔离 mynote.db 与 ATTACH。",
            en: "Blocks private SSRF/redirects and isolates MYNOTE_DATA_DIR & ATTACH.",
          },
          activeNode: 1,
          frameHeader: "query-runner · sqlite :memory:",
          lines: [
            { code: "authorizer: ATTACH/PRAGMA blocked", tone: "emerald" },
            { code: "exec(:memory:) -> 2 rows in 1.2 ms", tone: "accent" },
          ],
        },
        {
          label: { "zh-CN": "3 渲染对齐结果表", en: "3 Result Table" },
          caption: {
            "zh-CN": "弹窗预览对齐表格，或将 Markdown 结果块直接插在原块下方。",
            en: "Previews the result table or inserts a Markdown block right below.",
          },
          activeNode: 2,
          frameHeader: "DeclarativeView · table",
          lines: [
            { code: "tokyo     | samples: 2", badge: "21.0 ms", tone: "emerald" },
            { code: "frankfurt | samples: 1", badge: "142.0 ms", tone: "emerald" },
          ],
        },
      ],
    },
  },

  piclist: {
    id: "piclist",
    name: {
      "zh-CN": "PicList 图床自动上传与文章转存",
      en: "PicList Image Auto-Uploader",
    },
    description: {
      "zh-CN":
        "专为 Markdown 块打造的 PicList HTTP 图床插件：支持粘贴/拖拽截图零本地备份直传 PicList、一键下载并转存文章外链图片与 HTML <img> 标签，并通过同源白名单代理在预览中安全内联展示图片（严格禁止 SVG 与 Tier 2 保险库块外发）。",
      en: "Markdown-only PicList HTTP image auto-uploader, external article image localizer, and allowlisted inline image previewer with zero local image backups.",
    },
    actions: {
      "transform:localize-images": {
        "zh-CN": "下载并上传文章外链图片至 PicList",
        en: "Download & Upload External Article Images to PicList",
      },
      "command:localize-images": {
        "zh-CN": "下载并上传文章外链图片至 PicList",
        en: "Download & Upload External Article Images to PicList",
      },
      "command:check-health": {
        "zh-CN": "检测 PicList 服务心跳与图床配置",
        en: "Check PicList Server Heartbeat & Configuration",
      },
      "inspector:inspect-images": {
        "zh-CN": "盘点文章图片外链与转存状态",
        en: "Inspect Markdown Article Image Links",
      },
    },
    options: {
      endpoint: {
        label: { "zh-CN": "PicList 上传接口地址", en: "PicList Upload Endpoint" },
        description: {
          "zh-CN": "PicList HTTP Server 上传地址（默认 http://192.168.31.254:36677/upload）。",
          en: "PicList HTTP Server upload URL (default: http://192.168.31.254:36677/upload).",
        },
      },
      server_key: {
        label: { "zh-CN": "PicList 鉴权密钥", en: "PicList Server Key" },
        description: {
          "zh-CN": "选填；仅在 PicList 开启 Server Key 鉴权时填写（?key=...），仅加密存于系统凭据保险库。",
          en: "Optional; only needed if your PicList server enables Server Key auth (?key=...), stored exclusively in the OS credential vault.",
        },
      },
      picbed: {
        label: { "zh-CN": "指定图床类型（picbed）", en: "Target PicBed Type (picbed)" },
        description: {
          "zh-CN": "选填；留空即使用 PicList 当前默认图床。仅在需临时覆盖图床类型时填写（如 s3、alist、github、smms、qiniu、webdav）。",
          en: "Optional; leave blank to use PicList's active default uploader. Set only to override ?picbed=.",
        },
      },
      config_name: {
        label: { "zh-CN": "图床配置方案名（configName）", en: "PicBed Config Profile (configName)" },
        description: {
          "zh-CN": "选填；留空即使用默认配置方案。仅在 PicList 为同一图床配置了多个方案名时填写（?configName=...）。",
          en: "Optional; leave blank for the default profile. Set only when targeting a named PicList profile (?configName=...).",
        },
      },
      auto_upload_paste: {
        label: { "zh-CN": "粘贴与拖拽图片自动上传", en: "Auto-Upload Pasted & Dropped Images" },
        description: {
          "zh-CN": "仅在未锁定的 Markdown（markdown/md）块生效：支持 Cmd/Ctrl+V 粘贴截图/复制的图片/图片文件，或拖入 PNG/JPEG/WebP/GIF 直传 PicList（本地零备份，禁 SVG）。",
          en: "Works in unlocked Markdown (markdown/md) blocks: press Cmd/Ctrl+V with copied images or image files, or drop PNG/JPEG/WebP/GIF to upload directly with zero local backups (SVG blocked).",
        },
      },
      trusted_image_hosts: {
        label: { "zh-CN": "可信图片内联展示域名白名单", en: "Trusted Image Hosts" },
        description: {
          "zh-CN": "选填；通过本插件上传成功后会自动记录图床域名。仅需为历史笔记中已有的外链图床手动补充（逗号分隔，支持 *.example.com）。",
          en: "Optional; uploaded CDN hosts are auto-recorded. Add legacy CDN domains or host:port entries (comma-separated, supports *.example.com) for inline preview.",
        },
      },
      skip_domains: {
        label: { "zh-CN": "转存跳过域名列表", en: "Skip Domains During Localization" },
        description: {
          "zh-CN": "选填；执行文章外链图片转存时跳过的外部域名（逗号分隔）。",
          en: "Optional; comma-separated external domains skipped when localizing article images.",
        },
      },
      download_timeout_sec: {
        label: { "zh-CN": "单图下载/上传超时（秒）", en: "HTTP Timeout (Seconds)" },
        description: {
          "zh-CN": "选填（默认 15）；单张外链图片下载及 PicList 上传的超时秒数（2..=25）。",
          en: "Optional (default 15); per-image download and PicList upload timeout in seconds (2..=25).",
        },
      },
      max_images_per_run: {
        label: { "zh-CN": "单次批量转存上限", en: "Max Images Per Localization Run" },
        description: {
          "zh-CN": "选填（默认 20）；单次执行文章转存最多处理的去重外链图片数（1..=50）。",
          en: "Optional (default 20); maximum unique external images localized in one invocation (1..=50).",
        },
      },
      allow_private_download: {
        label: { "zh-CN": "允许从内网地址下载文章原图", en: "Allow Private Network Image Downloads" },
        description: {
          "zh-CN": "允许在文章图片转存时抓取局域网/环回地址原图（默认关闭以防御 SSRF）。",
          en: "Allow downloading article images from private LAN/loopback addresses during localize-images (disabled by default for SSRF protection).",
        },
      },
    },
    scenarios: [
      {
        title: {
          "zh-CN": "剪藏技术文章外链与 HTML 图片盘点及一键转存",
          en: "Clipped Article Image Audit & PicList Localization",
        },
        summary: {
          "zh-CN":
            "先用「盘点文章图片外链与转存状态」核查剪藏文章中的第三方外链、HTML <img> 与代码块示例（代码块自动忽略），再执行「下载并上传文章外链图片至 PicList」一键完成防盗链下载、SHA-256 去重上传与内联预览。",
          en: "Audit external Markdown/HTML images while skipping fenced code blocks, then localize them to PicList in one click.",
        },
        sampleLang: "markdown",
        sampleContent: [
          "# WebGPU 渲染管线剪藏笔记",
          "",
          "剪藏自技术博客的架构示意图（待转存至 PicList 图床）：",
          "",
          '![帧图架构示意](https://images.unsplash.com/photo-1518770660439-4636190af475?auto=format&fit=crop&w=900&q=80 "FrameGraph")',
          "",
          "富文本网页复制进来的原生 HTML 标签也会自动转为标准 Markdown 图片语法：",
          "",
          '<img src="https://images.unsplash.com/photo-1558494949-ef010cbdcc31?auto=format&fit=crop&w=900&q=80" alt="机房拓扑快照" width="640" />',
          "",
          "```markdown",
          "![代码块中的示例链接绝不会被误改](https://example.com/do-not-touch.png)",
          "```",
        ].join("\n"),
        recommendedAction: { slot: "inspector", actionId: "inspect-images" },
      },
      {
        title: {
          "zh-CN": "PicList 局域网服务心跳自检与截图直传工作台",
          en: "PicList Heartbeat Check & Screenshot Paste Scratchpad",
        },
        summary: {
          "zh-CN":
            "在此 Markdown 块中可直接 Cmd/Ctrl+V 粘贴系统截图或拖入 PNG/JPG/WebP/GIF 图片直传 http://192.168.31.254:36677/upload（本地零备份），或运行「检测 PicList 服务心跳与图床配置」确认连接状态。",
          en: "Paste screenshots or drag PNG/JPEG/WebP/GIF files directly into this Markdown block, or check PicList server heartbeat.",
        },
        sampleLang: "markdown",
        sampleContent: [
          "# PicList 截图直传试玩区",
          "",
          "1. 可先在命令面板（Cmd/Ctrl+K）运行 **检测 PicList 服务心跳与图床配置** 验证 `http://192.168.31.254:36677/heartbeat` 连通性。",
          "2. 将任意截图复制到剪贴板，聚焦下方空白处按 `Cmd/Ctrl+V`（或直接拖入图片文件）：",
          "   - 编辑器会立即插入 `![Uploading piclist-...]` 占位符；",
          "   - 上传成功后自动替换为图床永久链接，并在分栏/预览模式内联展示（本地不留任何图片备份）。",
          "",
        ].join("\n"),
        recommendedAction: { slot: "command", actionId: "check-health" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "粘贴截图 / 剪藏文章", en: "Paste / Clipped MD" },
        { "zh-CN": "PicList 直传与去重", en: "PicList HTTP Upload" },
        { "zh-CN": "白名单安全内联展示", en: "Allowlisted Preview" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 仅限 Markdown 触发", en: "1 Markdown-Only Guard" },
          caption: {
            "zh-CN": "在未锁定的 markdown/md 块粘贴截图或剪藏外链文章；非 Markdown 块与 Tier 2 保险库块严禁外发。",
            en: "Paste bitmaps or clipped external images in unlocked markdown/md blocks; non-MD and Vault blocks stay isolated.",
          },
          activeNode: 0,
          frameHeader: "markdown · tier-1 unlocked",
          lines: [
            { code: "![Uploading piclist-m9x1...]()" },
            { code: '<img src="https://blog.example/arch.png" alt="架构图">' },
          ],
        },
        {
          label: { "zh-CN": "2 零本地备份直传图床", en: "2 Zero-Backup Upload" },
          caption: {
            "zh-CN": "校验 PNG/JPEG/WebP/GIF 魔数（拒绝 SVG），支持防盗链重试与 SHA-256 去重，直传 192.168.31.254:36677。",
            en: "Verifies raster magic bytes (banning SVG), deduplicates by SHA-256, and uploads directly to PicList.",
          },
          activeNode: 1,
          frameHeader: "POST 192.168.31.254:36677/upload · 0 disk backup",
          lines: [
            { code: "sniff: image/png (magic ok, svg banned)", tone: "muted" },
            { code: "dedup: sha256 match -> 1 upload", tone: "accent" },
            { code: "host -> plugin_state/piclist.json (0600)", tone: "emerald" },
          ],
        },
        {
          label: { "zh-CN": "3 同源代理安全内联预览", en: "3 Proxied Inline Display" },
          caption: {
            "zh-CN": "已托管图床域名通过本地守护进程同源代理与 32 MiB 纯内存缓存内联展示，陌生追踪像素继续拦截。",
            en: "Allowlisted PicList hosts render inline via the local RAM-cached proxy while arbitrary tracking pixels stay blocked.",
          },
          activeNode: 2,
          frameHeader: "md-preview · SEC-06 CSP intact",
          lines: [
            { code: "![架构图](https://img.example.com/2026/arch.png)", badge: "INLINE", tone: "emerald" },
            { code: "![tracker](https://ad.evil.example/1x1.gif)", badge: "BLOCKED", tone: "amber" },
          ],
        },
      ],
    },
  },

  "quick-excerpt": {
    id: "quick-excerpt",
    name: {
      "zh-CN": "选中内容一键加入默认笔记本",
      en: "Quick Excerpt to Default Buffer",
    },
    description: {
      "zh-CN":
        "仅限 Tier-1 普通笔记：将选中文本或当前块自动剥离公共缩进、推断代码语言，并一键追加到默认笔记本（default_buffer，默认 inbox）。",
      en: "Tier-1-only one-step excerpt formatter and inserter into the configured default note buffer.",
    },
    actions: {
      "command:add-to-default-buffer": {
        "zh-CN": "将选区或当前块加入默认笔记本",
        en: "Add Selection or Block to Default Buffer",
      },
    },
    options: {
      default_buffer: {
        label: { "zh-CN": "默认目标笔记本", en: "Default Buffer" },
        description: {
          "zh-CN": "目标笔记本名称（1..=64 个可打印字符，禁止控制字符且不得以 '-' 开头）。",
          en: "Target note buffer name (1..=64 printable characters, no control characters, must not start with '-').",
        },
      },
      dedent_code: {
        label: { "zh-CN": "自动去除公共前导缩进", en: "Dedent Code" },
        description: {
          "zh-CN": "剥离提取代码片段或统一缩进摘录中的公共前导空白。",
          en: "Strip common leading indentation from extracted code snippets or uniformly indented excerpts.",
        },
      },
      detect_lang: {
        label: { "zh-CN": "自动识别语言标签", en: "Detect Language" },
        description: {
          "zh-CN": "当源语言为通用文本时，自动根据围栏标记或代码特征推断语言。",
          en: "Infer language from fenced blocks or code heuristics when source language is generic.",
        },
      },
      wrap_as_quote: {
        label: { "zh-CN": "正文包装为引用块", en: "Wrap Prose as Quote" },
        description: {
          "zh-CN": "将 Markdown 或纯文本摘录格式化为引用块，并附带来源笔记本页脚。",
          en: "Format markdown or plain-text excerpts as Markdown blockquotes with an optional source buffer footer.",
        },
      },
    },
    scenarios: [
      {
        title: { "zh-CN": "一键摘录代码片段至 inbox", en: "Excerpt Code Snippet to inbox" },
        summary: {
          "zh-CN": "自动去掉公共缩进并推断为 python 语言块。",
          en: "Automatically dedents indentation and infers python language.",
        },
        sampleLang: "text",
        sampleContent: '    def greet(name: str) -> str:\n        return f"hello {name}"\n',
        recommendedAction: { slot: "command", actionId: "add-to-default-buffer" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "选中文本 / 当前块", en: "Selection / Block" },
        { "zh-CN": "语言推断与去缩进", en: "Detect & Dedent" },
        { "zh-CN": "追加至默认笔记本", en: "Insert to Default" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 仅限 Tier-1 普通内容", en: "1 Tier-1 Only Guard" },
          caption: {
            "zh-CN": "仅处理普通块或跨应用选中文本，保险库加密块绝不触发。",
            en: "Accepts only unlocked Tier-1 notes or system service selections.",
          },
          activeNode: 0,
          frameHeader: "tier-1 · add-to-default-buffer",
          lines: [{ code: '    def greet(name): return name' }],
        },
        {
          label: { "zh-CN": "2 自动格式化", en: "2 Auto Format" },
          caption: {
            "zh-CN": "剥离公共缩进、展开单围栏代码块并推断语言标签。",
            en: "Strips common indentation, unwraps single fences, and detects language.",
          },
          activeNode: 1,
          frameHeader: "lang=python · dedent=true",
          lines: [{ code: "def greet(name): return name", tone: "emerald" }],
        },
        {
          label: { "zh-CN": "3 声明式插入", en: "3 Declarative Insert" },
          caption: {
            "zh-CN": "通过 insert_block 协议追加至 default_buffer（默认 inbox）。",
            en: "Appends via declarative insert_block into default_buffer.",
          },
          activeNode: 2,
          frameHeader: "buffer=inbox",
          lines: [{ code: '{"kind":"insert_block","buffer":"inbox"}', badge: "OK", tone: "accent" }],
        },
      ],
    },
  },

  "bi-translate": {
    id: "bi-translate",
    name: {
      "zh-CN": "大模型双向翻译与词典",
      en: "LLM Bidirectional Translator & Dictionary",
    },
    description: {
      "zh-CN":
        "仅限 Tier-1 普通笔记：接入任意 OpenAI 兼容端点（云端 HTTPS 或本机/局域网/Tailscale），支持参考 Bob 的双向自动语种切换、按段交错插译、单词/短语词典模式、SSE 流式与语法精讲。",
      en: "Tier-1-only OpenAI-compatible LLM bidirectional paragraph-interleaved Markdown translator and Bob-style word/phrase dictionary.",
    },
    actions: {
      "transform:interleave-translate": {
        "zh-CN": "按段双向交错翻译",
        en: "Bidirectional Translate & Interleave",
      },
      "inspector:preview-bi-diff": {
        "zh-CN": "预览双语交错翻译差异",
        en: "Preview Bilingual Translation Diff",
      },
      "inspector:dict-lookup": {
        "zh-CN": "词典查词（单词/短语）",
        en: "Dictionary Lookup (Word / Phrase)",
      },
      "inspector:explain-english": {
        "zh-CN": "六维语法与表达精讲",
        en: "Explain Grammar & Expressions",
      },
    },
    options: {
      api_key: {
        label: { "zh-CN": "API Key", en: "API Key" },
        description: {
          "zh-CN": "公网 HTTPS 端点必填（加密保存于系统凭据库）；本机/局域网/Tailscale 免鉴权端点可留空。",
          en: "Required for public HTTPS endpoints (stored in OS keyring); leave blank for unauthenticated local/LAN/Tailscale endpoints.",
        },
      },
      base_url: {
        label: { "zh-CN": "API 基础地址", en: "API Base URL" },
        description: {
          "zh-CN": "任意 OpenAI 兼容 /chat/completions 基础地址；公网仅允许 HTTPS，本机/局域网/Tailscale 支持 HTTP。",
          en: "OpenAI-compatible /chat/completions base URL; HTTPS required on public hosts, HTTP allowed on loopback/LAN/Tailscale.",
        },
      },
      model: {
        label: { "zh-CN": "模型标识", en: "Model" },
        description: {
          "zh-CN": "如 gpt-4o-mini、deepseek-chat、qwen-plus、gemini-2.5-flash 或本地模型 qwen2.5:14b。",
          en: "Model identifier (e.g. gpt-4o-mini, deepseek-chat, qwen-plus, gemini-2.5-flash, qwen2.5:14b).",
        },
      },
      source_language: {
        label: { "zh-CN": "源语言", en: "Source Language" },
        description: {
          "zh-CN": "Bob 标准语言代码（如 zh-Hans、zh-Hant、en、ja、ko），默认 auto 自动检测。",
          en: "Bob language code (e.g. zh-Hans, zh-Hant, en, ja, ko) or 'auto'.",
        },
      },
      target_language: {
        label: { "zh-CN": "目标语言", en: "Target Language" },
        description: {
          "zh-CN": "设为 auto 时在主语言与副语言之间双向自动切换，也可指定固定语言代码。",
          en: "Bob language code or 'auto' for bidirectional switching between primary and secondary languages.",
        },
      },
      first_language: {
        label: { "zh-CN": "自动互译主语言", en: "Primary Language (Auto)" },
        description: {
          "zh-CN": "目标语言为 auto 且原文非主语言时，默认翻译为此语言（默认 zh-Hans）。",
          en: "Target language when target_language='auto' and input is not in first_language.",
        },
      },
      second_language: {
        label: { "zh-CN": "自动互译副语言", en: "Secondary Language (Auto)" },
        description: {
          "zh-CN": "目标语言为 auto 且原文已为主语言时，自动切换为此语言（默认 en）。",
          en: "Fallback target language when target_language='auto' and input matches first_language.",
        },
      },
      dictionary_mode: {
        label: { "zh-CN": "单词与短语词典模式", en: "Word & Phrase Dictionary Mode" },
        description: {
          "zh-CN": "开启后，对单个单词或短语输出音标、词性释义、词形变化与双语例句。",
          en: "When true, single words or short phrases output pronunciation, POS definitions, inflections, and bilingual examples.",
        },
      },
      stream: {
        label: { "zh-CN": "启用 SSE 流式请求", en: "SSE Streaming Request" },
        description: {
          "zh-CN": "请求体附加 stream=true 并自动重组 SSE 分片（自动忽略 reasoning_content）。",
          en: "Send stream=true and reassemble SSE delta chunks (ignores reasoning_content).",
        },
      },
      insert_style: {
        label: { "zh-CN": "译文插排样式", en: "Insert Style" },
        description: {
          "zh-CN": "paragraph（独立段落）或 blockquote（引用块）。",
          en: "Insert translations as 'paragraph' or 'blockquote'.",
        },
      },
      context: {
        label: { "zh-CN": "背景上下文", en: "Context" },
        description: {
          "zh-CN": "可选的背景说明，用于专业术语或语境消歧。",
          en: "Optional background context for disambiguation.",
        },
      },
      glossary: {
        label: { "zh-CN": "行内术语表", en: "Inline Glossary" },
        description: {
          "zh-CN": "每行一条术语映射（支持 =>、->、→、= 或制表符，# 开头忽略）。",
          en: "Optional glossary entries, one per line (supports =>, ->, →, =, or tab; # lines ignored).",
        },
      },
      style: {
        label: { "zh-CN": "翻译风格", en: "Translation Style" },
        description: {
          "zh-CN": "可选翻译风格指令（例如：'书面语，简洁准确'）。",
          en: "Optional translation style instruction.",
        },
      },
      custom_prompt: {
        label: { "zh-CN": "自定义提示词模板", en: "Custom Prompt Template" },
        description: {
          "zh-CN": "支持 {target_lang}、{source_lang}、{source_text}、{context}、{glossary}、{style}。",
          en: "Optional prompt template supporting {target_lang}, {source_lang}, {source_text}, {context}, {glossary}, and {style}.",
        },
      },
      temperature: {
        label: { "zh-CN": "采样温度", en: "Temperature" },
        description: {
          "zh-CN": "可选采样温度（>= 0）；留空则不在请求体中发送。",
          en: "Optional sampling temperature (>= 0). Leave empty to omit.",
        },
      },
      top_p: {
        label: { "zh-CN": "核采样 Top-p", en: "Top-p" },
        description: {
          "zh-CN": "可选核采样参数（0..=1）；留空则不在请求体中发送。",
          en: "Optional nucleus sampling parameter (0..=1). Leave empty to omit.",
        },
      },
      max_tokens: {
        label: { "zh-CN": "最大输出 Token 数", en: "Max Tokens" },
        description: {
          "zh-CN": "可选最大输出 Token 数（整数 >= 1）；留空则不发送。",
          en: "Optional maximum output tokens (integer >= 1). Leave empty to omit.",
        },
      },
      extra_json: {
        label: { "zh-CN": "附加 JSON 请求体", en: "Extra JSON Payload" },
        description: {
          "zh-CN": "可选 JSON 对象，在请求发送前合并到请求体末尾。",
          en: "Optional JSON object merged last into the request body.",
        },
      },
      http_timeout_sec: {
        label: { "zh-CN": "HTTP 请求超时（秒）", en: "HTTP Timeout (sec)" },
        description: {
          "zh-CN": "单次 HTTP 请求超时秒数（1..=28，默认 25）。",
          en: "Per-request HTTP timeout in seconds (1..=28, default 25).",
        },
      },
    },
    scenarios: [
      {
        title: { "zh-CN": "预览双语交错翻译差异", en: "Preview Bilingual Interleave Diff" },
        summary: {
          "zh-CN": "跳过代码块与表格，先以 Diff 方式核对译文再决定是否写回。",
          en: "Preserves code fences and tables while previewing interleaved output as a diff.",
        },
        sampleLang: "markdown",
        sampleContent:
          "# Bilingual Translation Sample\n\nZero-knowledge end-to-end encryption keeps sensitive notes unreadable on the relay server.\n\n```rust\nlet keep_intact = true;\n```\n",
        recommendedAction: { slot: "inspector", actionId: "preview-bi-diff" },
      },
    ],
    storyboard: {
      nodes: [
        { "zh-CN": "语种与形态判定", en: "Detect Script & Kind" },
        { "zh-CN": "通用 LLM 请求", en: "OpenAI-Compat LLM" },
        { "zh-CN": "幂等交错与词典", en: "Idempotent Interleave" },
      ],
      stages: [
        {
          label: { "zh-CN": "1 保留代码与表格", en: "1 Preserve Structure" },
          caption: {
            "zh-CN": "围栏代码、数学公式、YAML 前置信息与 GFM 表格自动原样透传；单词或短语可进入词典模式。",
            en: "Code fences, math blocks, front matter, and GFM tables pass through untouched; words/phrases enter dictionary mode.",
          },
          activeNode: 0,
          frameHeader: "markdown · tier-1 unlocked",
          lines: [{ code: "```rust  (passthrough)", tone: "muted" }],
        },
        {
          label: { "zh-CN": "2 兼容端点与 SSE 流式", en: "2 Compatible Endpoint & SSE" },
          caption: {
            "zh-CN": "统一走 /chat/completions（支持 SSE 重组与 <think> 清洗），禁止 3xx 重定向与元地址并脱敏 api_key。",
            en: "Calls /chat/completions with optional SSE reassembly, blocks redirects/metadata IPs, and scrubs api_key.",
          },
          activeNode: 1,
          frameHeader: "POST cloud https / localhost / tailscale",
          lines: [{ code: "gpt-4o-mini · max_batch=12", tone: "accent" }],
        },
        {
          label: { "zh-CN": "3 重复执行幂等跳过", en: "3 Idempotent Re-run" },
          caption: {
            "zh-CN": "识别已存在的双语对照段落与词典释义块，重复运行零重复请求。",
            en: "Skips already-interleaved translation pairs and dictionary cards on repeated runs.",
          },
          activeNode: 2,
          frameHeader: "insert_style=paragraph|blockquote",
          lines: [{ code: "re-run: 0 duplicate paragraphs", badge: "IDEMPOTENT", tone: "emerald" }],
        },
      ],
    },
  },
};

export function getOfficialPluginMeta(pluginId: string): OfficialPluginMeta | null {
  return Object.prototype.hasOwnProperty.call(OFFICIAL_CATALOG, pluginId)
    ? OFFICIAL_CATALOG[pluginId]!
    : null;
}

export function resolvePluginDisplayName(plugin: PluginSummaryDto, locale: Locale = getLocale()): string {
  if (locale === "zh-CN") {
    const meta = getOfficialPluginMeta(plugin.id);
    if (meta) return meta.name["zh-CN"];
  }
  return plugin.name;
}

export function resolvePluginDescription(
  plugin: PluginSummaryDto,
  fallbackEmpty: string,
  locale: Locale = getLocale(),
): string {
  if (locale === "zh-CN") {
    const meta = getOfficialPluginMeta(plugin.id);
    if (meta) return meta.description["zh-CN"];
  }
  return plugin.description?.trim() || fallbackEmpty;
}

export function resolvePluginActionTitle(
  pluginId: string,
  slot: PluginSlot,
  actionId: string,
  fallbackTitle: string,
  locale: Locale = getLocale(),
): string {
  if (locale === "zh-CN") {
    const meta = getOfficialPluginMeta(pluginId);
    const localized = meta?.actions[`${slot}:${actionId}`];
    if (localized) return localized["zh-CN"];
  }
  return fallbackTitle;
}

export function resolvePluginOptionCopy(
  pluginId: string,
  opt: PluginOptionDef,
  locale: Locale = getLocale(),
): { label: string; description: string | undefined } {
  if (locale === "zh-CN") {
    const meta = getOfficialPluginMeta(pluginId);
    const entry = meta?.options[opt.key];
    if (entry) {
      return {
        label: entry.label["zh-CN"],
        description: entry.description["zh-CN"],
      };
    }
  }
  return {
    label: opt.label?.trim() || opt.key,
    description: opt.description,
  };
}
