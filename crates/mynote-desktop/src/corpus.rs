use std::fmt;

/// Stable block identifier, matching my-note's block-keyed addressing contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u64);

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "blk-{:04}", self.0)
    }
}

/// Per-block rendering mode matching the desktop workbench contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockViewMode {
    Source,
    Preview,
    Split,
}

impl BlockViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "源码",
            Self::Preview => "预览",
            Self::Split => "分栏",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Source => Self::Split,
            Self::Split => Self::Preview,
            Self::Preview => Self::Source,
        }
    }
}

/// The four benchmark corpora for GPUI desktop evaluation (`.ael/system.k`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorpusKind {
    Empty,
    ThousandShort,
    OneMibLong,
    MixedWrap,
}

impl CorpusKind {
    pub const ALL: [Self; 4] = [
        Self::Empty,
        Self::ThousandShort,
        Self::OneMibLong,
        Self::MixedWrap,
    ];

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::ThousandShort => "1000",
            Self::OneMibLong => "1mib",
            Self::MixedWrap => "mixed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "空笔记",
            Self::ThousandShort => "1,000 短块",
            Self::OneMibLong => "1 MiB 长块",
            Self::MixedWrap => "混合折行 + Markdown/Mermaid",
        }
    }

    pub fn parse_cli(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "empty" => Some(Self::Empty),
            "1000" | "thousand" | "short" => Some(Self::ThousandShort),
            "1mib" | "long" => Some(Self::OneMibLong),
            "mixed" | "wrap" => Some(Self::MixedWrap),
            _ => None,
        }
    }
}

/// Lightweight document snapshot for a single block.
///
/// The workbench always keeps a full vector of `BlockRecord` in memory, while
/// heavy `Entity<EditorState>` instances are materialized lazily by `EditorPool`.
#[derive(Debug, Clone)]
pub struct BlockRecord {
    pub id: BlockId,
    pub language: &'static str,
    pub text: String,
    pub view_mode: BlockViewMode,
    pub dirty: bool,
    pub revision: u64,
    pub measured_height_px: Option<f32>,
}

impl BlockRecord {
    pub fn new(id: BlockId, language: &'static str, text: String, view_mode: BlockViewMode) -> Self {
        Self {
            id,
            language,
            text,
            view_mode,
            dirty: false,
            revision: 0,
            measured_height_px: None,
        }
    }

    /// Estimate block card height in pixels before measurement.
    ///
    /// Keeps virtual-list scrolling smooth across 1,000+ blocks without
    /// instantiating editors for off-screen blocks.
    pub fn estimated_height_px(&self, viewport_width_px: f32) -> f32 {
        if let Some(measured) = self.measured_height_px {
            return measured;
        }
        let usable_cols = ((viewport_width_px - 96.0).max(240.0) / 8.2).max(24.0);
        let mut visual_lines = 0usize;
        for line in self.text.split('\n') {
            let display_units: f32 = line
                .chars()
                .map(|c| if c.is_ascii() { 1.0 } else { 1.85 })
                .sum();
            let wrapped = (display_units / usable_cols).ceil().max(1.0) as usize;
            visual_lines += wrapped;
            if visual_lines >= 26 {
                break;
            }
        }
        let clamped_lines = visual_lines.clamp(2, 26) as f32;
        let line_height = 22.0;
        let chrome = 52.0;
        let base = chrome + clamped_lines * line_height;
        let has_mermaid = self.text.contains("```mermaid");
        match self.view_mode {
            BlockViewMode::Source => base.clamp(112.0, 560.0),
            BlockViewMode::Preview => {
                let extra = if has_mermaid { 220.0 } else { 32.0 };
                (base + extra).clamp(136.0, 720.0)
            }
            BlockViewMode::Split => {
                let extra = if has_mermaid { 240.0 } else { 40.0 };
                (base + extra).clamp(180.0, 720.0)
            }
        }
    }
}

/// Generate deterministic synthetic blocks for each benchmark corpus.
pub fn generate_corpus(kind: CorpusKind) -> Vec<BlockRecord> {
    match kind {
        CorpusKind::Empty => vec![BlockRecord::new(
            BlockId(1),
            "markdown",
            String::new(),
            BlockViewMode::Source,
        )],
        CorpusKind::ThousandShort => (1..=1000u64)
            .map(|i| match i % 5 {
                0 => BlockRecord::new(
                    BlockId(i),
                    "rust",
                    format!(
                        "fn sync_block_{i}(heads: &[u64]) -> usize {{\n    // 短块 Rust 语法高亮与虚拟滚动探针\n    heads.iter().copied().sum::<u64>() as usize + {i}\n}}"
                    ),
                    BlockViewMode::Source,
                ),
                1 => BlockRecord::new(
                    BlockId(i),
                    "markdown",
                    format!(
                        "### 块 #{i} · 同步状态摘要\n\n- 记录块 ID `{}` 的局部选区与撤销栈\n- 支持中文 IME 输入法组合与跨块跳转",
                        BlockId(i)
                    ),
                    BlockViewMode::Source,
                ),
                2 => BlockRecord::new(
                    BlockId(i),
                    "typescript",
                    format!(
                        "export function mergeDelta_{i}(prev: string[], next: string[]): string[] {{\n  return [...new Set([...prev, ...next])];\n}}"
                    ),
                    BlockViewMode::Source,
                ),
                3 => BlockRecord::new(
                    BlockId(i),
                    "sql",
                    format!(
                        "SELECT block_id, head_op_ids FROM blocks WHERE note_id = 'n-{i}' ORDER BY rank LIMIT 50;"
                    ),
                    BlockViewMode::Source,
                ),
                _ => BlockRecord::new(
                    BlockId(i),
                    "markdown",
                    format!(
                        "普通笔记块 #{i}：验证两级 EditorState（LRU 池）在千块虚拟列表中不会全量实例化。"
                    ),
                    BlockViewMode::Source,
                ),
            })
            .collect(),
        CorpusKind::OneMibLong => {
            let line = "0123456789abcdef | my-note GPUI 1 MiB 长块输入延迟与滚动稳定性测试行 | sync_head_op_ids\n";
            let target_bytes = 1024 * 1024;
            let mut text = String::with_capacity(target_bytes + line.len());
            let mut idx = 0usize;
            while text.len() < target_bytes {
                text.push_str(&format!("[{:05}] ", idx));
                text.push_str(line);
                idx += 1;
            }
            vec![BlockRecord::new(
                BlockId(1),
                "markdown",
                text,
                BlockViewMode::Source,
            )]
        }
        CorpusKind::MixedWrap => vec![
            BlockRecord::new(
                BlockId(1),
                "markdown",
                concat!(
                    "# 混合折行、安全 Markdown 与离线 Mermaid 探针\n\n",
                    "本块用于验证中文与 ASCII 混排在自动折行（soft wrap）下的视觉稳定性、输入法候选框定位，以及 SEC-06 外链图片拦截策略。",
                    "当 Markdown 中包含外部图片引用时，渲染层必须拦截网络加载并输出占位提示：",
                    "![外部追踪像素](https://evil.example.invalid/pixel.png) ",
                    "以及 `http://` 协议外链 ![未加密图片](http://tracker.example.invalid/a.jpg) ",
                    "与危险 SVG 数据 URI ![矢量脚本](data:image/svg+xml,<svg/>)。\n\n",
                    "同时检查普通文本排版、**加粗**、*斜体*、`行内代码` 以及本地链接 [信任边界](docs/threat-model.md)。"
                )
                .to_string(),
                BlockViewMode::Split,
            ),
            BlockRecord::new(
                BlockId(2),
                "markdown",
                concat!(
                    "## 纯 Rust 离线 Mermaid 流程图\n\n",
                    "```mermaid\n",
                    "flowchart LR\n",
                    "    A[GPUI Workbench] -->|IPC OpenTicket| B[Local Daemon]\n",
                    "    B -->|HTTP 303 Cookie| C[SEC-05 Session]\n",
                    "    C -->|WS Delta| A\n",
                    "    A -->|Lock Vault| D[Zeroize + Drop Textures]\n",
                    "```\n"
                )
                .to_string(),
                BlockViewMode::Preview,
            ),
            BlockRecord::new(
                BlockId(3),
                "markdown",
                concat!(
                    "## 隐藏窗口四步同步原子序（时序图）\n\n",
                    "```mermaid\n",
                    "sequenceDiagram\n",
                    "    participant UI as GPUI UI Thread\n",
                    "    participant Vault as VaultSession\n",
                    "    participant Daemon as Local Daemon\n",
                    "    UI->>UI: 1. 收束未决 IME 组合\n",
                    "    UI->>Vault: 2. 同步封包 MNB1/MNW1 密文\n",
                    "    UI->>Vault: 3. Zeroize 密钥并卸载纹理\n",
                    "    UI-->>Daemon: 4. 后台异步提交已封密文\n",
                    "```\n"
                )
                .to_string(),
                BlockViewMode::Preview,
            ),
            BlockRecord::new(
                BlockId(4),
                "rust",
                concat!(
                    "/// 长折行与语法高亮验证块\n",
                    "pub fn materialize_preview_state(block_id: u64, heads: &[&str]) -> String {\n",
                    "    let joined = heads.join(\",\");\n",
                    "    format!(\"block={block_id} heads=[{joined}] — 在双进程隔离模型中，Daemon 永远不触碰 VKEK 或 Tier 2 明文\")\n",
                    "}\n"
                )
                .to_string(),
                BlockViewMode::Source,
            ),
            BlockRecord::new(
                BlockId(5),
                "markdown",
                concat!(
                    "## 超长中文折行段落测试\n\n",
                    "在全量迁移到 GPUI 原生桌面工作台的过程中，最需要被真实数据而非口头假设检验的能力包括：",
                    "千块笔记下虚拟列表与两级编辑状态池的内存占用控制、中文输入法组合态（IME preedit）与 Vim 模态快捷键之间的严格互斥、",
                    "块间上下键无缝切换时的光标与滚动锚点收敛、禁止外链资源自动加载的安全 Markdown 渲染，以及零浏览器依赖的纯 Rust 离线 Mermaid 管线。",
                    "这些能力在进入 Daemon 接线前必须全部通过自动化与真机探针验证。"
                )
                .to_string(),
                BlockViewMode::Source,
            ),
        ],
    }
}
