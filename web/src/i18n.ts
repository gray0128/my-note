export {
  CLIENT_VERSION,
  LINUX_UPGRADE_COMMAND,
  MACOS_UPGRADE_COMMAND,
  WINDOWS_UPGRADE_COMMAND,
  cmpSemver,
  getPlatformUpgradeCommand,
  isValidSemver,
  normalizeVersionLabel,
  parseSemver,
} from "./version";

export type Locale = "en" | "zh-CN";

export const LOCALE_STORAGE_KEY = "mynote.locale";
const LEGACY_LOCALE_STORAGE_KEY = "mynote-locale";

const EN_MESSAGES = {
  // App / Chrome
  "pwa.title": "my-note — Mobile Read-Only",
  "topbar.buffersNav": "Buffers",
  "topbar.close": "Close",
  "lang.label": "Language",

  // Theme Menu
  "theme.triggerLabel": "Theme",
  "theme.groupLabel": "Appearance",
  "theme.systemLight": "System (Light)",
  "theme.systemDark": "System (Dark)",
  "theme.light": "Light",
  "theme.dark": "Dark",
  "theme.paletteGroupLabel": "Color Tone",
  "theme.paletteWarm": "Editorial Warm",
  "theme.paletteQuartz": "Quartz Cool",

  // Sync Status
  "sync.syncing": "Syncing…",

  // Vault Status & Modals
  "vault.badgeLocked": "Vault",
  "vault.badgeUnlocked": "Vault · Open",
  "vault.unlockAction": "Unlock",
  "vault.passPlaceholder": "Vault passphrase",

  // Block Card & Editor
  "block.modeSource": "Source",
  "block.modePreview": "Preview",
  "block.copy": "Copy",
  "block.copyId": "ID",
  "block.copyIdTitle": "Copy block ID",
  "block.toastCopiedId": "Copied block ID: {id}",
  "block.copyRich": "Copy Rich",
  "block.lockedCard": "Vault locked · Unlock to view",
  "block.lockedConcurrentNote": "concurrent version waiting",
  "block.toastCopiedRich": "Copied rich HTML + plain text",

  // Buffer Modal
  "buffer.blockCountOne": "1 block",
  "buffer.blockCount": "{count} blocks",
  "buffer.totalCountOne": "1 notebook",
  "buffer.totalCount": "{count} notebooks",

  // Common
  "common.cancel": "Cancel",

  // Relative Timestamps
  "history.justNow": "Just now",
  "history.minsAgo": "{count}m ago",
  "history.hoursAgo": "{count}h ago",
  "history.daysAgo": "{count}d ago",

  // Alerts
  "alert.dismiss": "Dismiss",

  // Markdown & Diagram Controls
  "md.blockedExtImg": "External image blocked:",
  "md.blockedImg": "Image blocked:",
  "md.piclistTooLarge": "Image exceeds 20\u00A0MiB PicList upload limit.",
  "md.copyCode": "Copy",
  "md.copyTsv": "TSV",
  "md.copyMd": "MD",
  "md.copied": "Copied",
  "md.copiedTsv": "Copied TSV",
  "md.copiedMd": "Copied MD",
  "md.copyFailed": "Copy failed",
  "md.frontmatterTitle": "Metadata",
  "md.frontmatterFields": "{count} fields",
  "md.frontmatterToggle": "Expand or collapse metadata",
  "diagram.controlsAria": "Diagram controls",
  "diagram.zoomIn": "Zoom in",
  "diagram.zoomOut": "Zoom out",
  "diagram.reset": "Reset",
  "diagram.copyMenu": "Copy",
  "diagram.copyPng": "Copy PNG",
  "diagram.copySvg": "Copy SVG",
  "diagram.copySource": "Copy Source",
  "diagram.pngCopied": "PNG copied",
  "diagram.svgCopied": "SVG copied",
  "diagram.emptyPlaceholder": "Enter Mermaid syntax to preview (e.g. flowchart LR, sequenceDiagram)",
  "diagram.errNoDiagramType":
    "Diagram syntax error: unrecognized diagram header (start with flowchart TD, sequenceDiagram, stateDiagram-v2, classDiagram, erDiagram, gantt, mindmap, etc.)",
  "diagram.syntaxError": "Diagram syntax error: {msg}",
  "diagram.syntaxFallback": "Diagram syntax error: unable to render Mermaid diagram",

  // Mobile Read-Only PWA
  "pwa.readOnlyPill": "READ-ONLY",
  "pwa.lockBtn": "Lock",
  "pwa.vaultBtn": "Vault",
  "pwa.keysBtn": "Keys",
  "pwa.keysTitle": "Refresh device keys",
  "pwa.searchPlaceholder": "Filter blocks in memory…",
  "pwa.onboardTitle": "Pair Read-Only Mobile Device",
  "pwa.onboardBody":
    "Run this command on your desktop, then paste or scan the pairing code below.",
  "pwa.onboardPrivacy": "Keys stay encrypted locally; plaintext is never written to storage.",
  "pwa.pairSubmit": "Pair Device",
  "pwa.scanQr": "Scan QR",
  "pwa.scanQrPhoto": "Choose QR Photo",
  "pwa.stopCamera": "Stop Camera",
  "pwa.qrInsecureContext":
    "Live camera access requires HTTPS or localhost. Choose a QR photo below or paste the pairing code above.",
  "pwa.qrUnavailable":
    "Live camera scanning is unavailable in this browser. Choose a QR photo below or paste the pairing code above.",
  "pwa.qrDenied":
    "Camera permission denied. Choose a QR photo below or paste the pairing code above.",
  "pwa.qrNoCamera":
    "No camera device found. Choose a QR photo below or paste the pairing code above.",
  "pwa.qrPhotoInvalid":
    "No valid mynote-pair:v1: pairing QR code found in the selected image.",
  "pwa.emptyNoNotes": "No notes synced yet.",
  "pwa.emptyNoMatch": "No matching blocks in this buffer.",
  "pwa.unlockTitle": "Unlock Mobile Vault",
  "pwa.unlockNote":
    "Keys stay strictly in browser WASM memory (never written to storage) and auto-lock when you switch apps.",
  "pwa.unlockSubmit": "Unlock",
  "pwa.derivingKey": "Deriving key…",
  "pwa.noVaultConfigured": "No Vault configured yet — initialize Vault on desktop first",
  "pwa.toastVaultUnlocked": "Vault unlocked in memory (auto-locks on app switch)",
  "pwa.toastVaultLocked": "Vault locked — keys & plaintext wiped",
  "pwa.refreshKeysTitle": "Refresh Device Keys",
  "pwa.refreshKeysNote": "Run this command on your desktop and paste the refresh code:",
  "pwa.refreshKeysSubmit": "Refresh Keys",
  "pwa.unpair": "Unpair device",
  "pwa.toastUnpaired": "Unpaired and cleared local cache",
  "pwa.swUpdate": "New app version available.",
  "pwa.swReload": "Update & Reload",
  "pwa.revoked":
    "This device was removed from a desktop. Local encrypted cache has been cleared — scan or paste a fresh pairing code below to pair again.",
  "pwa.snatchWarning":
    "Pairing ticket missing, expired, or ALREADY CLAIMED! If you did not claim it, run 'mynote device ls' and 'mynote device revoke' on your desktop immediately.",
  "pwa.truncatedBanner":
    "Sync reached page limit with more updates on relay — tap Sync to continue.",
  "pwa.toastKeysRefreshed": "Keys refreshed — re-syncing…",
  "pwa.toastPairedSyncing": "Paired read-only device — syncing…",
  "pwa.toastSyncFailed": "Sync failed",
  "pwa.toastClipboardUnavailable": "Clipboard unavailable — tap & hold text to copy",
  "pwa.toastCopiedVault":
    "Copied Vault secret (Note: iOS/Universal Clipboard cannot be auto-cleared)",
  "pwa.toastCopiedRichVault":
    "Copied rich Vault secret (Note: iOS/Universal Clipboard cannot be auto-cleared)",
  "pwa.toastVaultSecretSuffix":
    "{msg} (Vault secret — iOS/Universal Clipboard cannot be auto-cleared)",
  "pwa.toastCopied": "Copied to clipboard",
  "pwa.statusIdle": "Sync",
  "pwa.statusSynced": "Synced",
  "pwa.statusPartial": "Partial #{seq}",
  "pwa.statusOffline": "Offline",
  "pwa.concurrentVersions": "{count} versions:",
  "pwa.versionDisplay": "Shown (#{num})",
  "pwa.versionOther": "#{num} · {dev}",
  "pwa.unreadable": "Content unavailable (missing key or awaiting key refresh).",
  "pwa.pickBufferTitle": "All notebooks",
  "pwa.pickBufferAria": "All notebooks ({count})",
  "pwa.pickBufferModalTitle": "Notebooks",
  "pwa.pickBufferPlaceholder": "Filter notebooks…",
  "pwa.pickBufferEmpty": "No matching notebooks.",

  // M4 Cross-Device Clipboard (Mobile PWA)
  "clip.title": "Clipboard",
  "clip.count": "{count}",
  "clip.empty": "No clipboard items yet. Send text or a bitmap image above.",
  "clip.send": "Send",
  "clip.sending": "Sending…",
  "clip.pickImage": "Image",
  "clip.pickImageTitle": "Send PNG, JPEG, WebP, or GIF image (≤ 10\u00A0MiB)",
  "clip.ephemeralShort": "Ephemeral",
  "clip.kindText": "Text",
  "clip.kindImage": "Image",
  "clip.preview": "Preview",
  "clip.delete": "Delete",
  "clip.previewModalTitle": "Clipboard Image Preview",
  "clip.loadingPreview": "Loading full image…",
  "clip.errSvgRejected":
    "SVG images (image/svg+xml) are blocked for XSS safety. Paste or send SVG source as plain text instead.",
  "clip.errUnsupportedMime":
    "Unsupported image format ({mime}). Only PNG, JPEG, WebP, and GIF bitmaps are allowed.",
  "clip.errTooLarge": "Clipboard item exceeds the 10\u00A0MiB size limit.",
  "clip.errEmpty": "Clipboard item is empty.",
  "clip.errEphemeralTooLarge": "Ephemeral text exceeds the 256\u00A0KiB limit.",
  "clip.errNoKey": "Clipboard encryption key (ClipKey) has not synced yet — tap Sync or push once from desktop.",
  "clip.errReadOnlyScope":
    "Paired with read-only scope. Re-pair with 'mynote device add --name iPhone --scope read+clip' to send or delete clips from mobile.",
  "clip.errIntegrity": "Clipboard blob integrity check (SHA-256) failed.",
  "clip.toastSent": "Sent to clipboard queue",
  "clip.toastSentEphemeral": "Sent ephemeral clip to {count} online desktop(s)",
  "clip.toastDeleted": "Deleted clipboard item",
  "clip.toastCleared": "Cleared clipboard history",
  "clip.toastImageCopied": "Copied PNG image to clipboard",
  "clip.toastShareSent": "Encrypted & sent shared item to clipboard",
  "clip.loadMore": "Load older items",
  "clip.storageCloud": "Cloud {used} / {limit} ({items}/{max})",
  "clip.quotaWarn": "Cloud clip storage exceeds 80% — prune old cloud images soon.",
  "clip.quotaFull":
    "Cloud clip storage reached the 5\u00A0GiB hard limit. Text clips still sync; prune cloud images to upload new images.",
  "clip.toastPruned": "Cleaned {count} clipboard item(s) ({bytes} freed)",
  "clip.clearCloud": "Clear Cloud",
  "clip.pruneCloudImages": "Prune Cloud Images",
  "clip.cloudClearNote": "Cloud cleanup only frees cloud quota; desktop local archive stays intact.",
  "pwa.tabNotes": "Notes",
  "pwa.tabClip": "Clipboard",
  "pwa.clipTextareaPlaceholder": "Tap & paste text here to send (zero iOS prompt)…",
  "pwa.clipCopyImage": "Copy PNG",
  "pwa.clipScopeReadClip": "READ + CLIP",
  "pwa.clipUnreadableItem": "Encrypted with rotated or unavailable ClipKey",

  // D13 Client Version Negotiation & Explicit Upgrade
  "pwa.upgradeRequired":
    "This app version is outdated for the cloud relay (requires >= v{min}). Local encrypted cache remains intact — reload to update.",
  "pwa.upgradeRequiredNoMin":
    "This app version is outdated for the cloud relay. Local encrypted cache remains intact — reload to update.",
  "pwa.upgradeReload": "Reload to Update App",
  "pwa.statusUpgradeRequired": "Update Required",
} as const;

export type MessageKey = keyof typeof EN_MESSAGES;

const ZH_CN_MESSAGES: Record<MessageKey, string> = {
  // App / Chrome
  "pwa.title": "my-note — 移动端只读",
  "topbar.buffersNav": "笔记本列表",
  "topbar.close": "关闭",
  "lang.label": "语言",

  // Theme Menu
  "theme.triggerLabel": "外观主题",
  "theme.groupLabel": "外观",
  "theme.systemLight": "跟随系统（浅色）",
  "theme.systemDark": "跟随系统（深色）",
  "theme.light": "浅色",
  "theme.dark": "深色",
  "theme.paletteGroupLabel": "色温风格",
  "theme.paletteWarm": "纸墨暖调",
  "theme.paletteQuartz": "石英冷调",

  // Sync Status
  "sync.syncing": "同步中…",

  // Vault Status & Modals
  "vault.badgeLocked": "保险库",
  "vault.badgeUnlocked": "保险库 · 已解锁",
  "vault.unlockAction": "解锁",
  "vault.passPlaceholder": "输入保险库密码",

  // Block Card & Editor
  "block.modeSource": "源码",
  "block.modePreview": "预览",
  "block.copy": "复制",
  "block.copyId": "ID",
  "block.copyIdTitle": "复制块 ID",
  "block.toastCopiedId": "已复制块 ID：{id}",
  "block.copyRich": "复制富文本",
  "block.lockedCard": "保险库已锁定 · 解锁后查看",
  "block.lockedConcurrentNote": "存在待合并并发版本",
  "block.toastCopiedRich": "已复制纯净 HTML 与纯文本",

  // Buffer Modal
  "buffer.blockCountOne": "1 块",
  "buffer.blockCount": "{count} 块",
  "buffer.totalCountOne": "1 个笔记本",
  "buffer.totalCount": "{count} 个笔记本",

  // Common
  "common.cancel": "取消",

  // Relative Timestamps
  "history.justNow": "刚刚",
  "history.minsAgo": "{count} 分钟前",
  "history.hoursAgo": "{count} 小时前",
  "history.daysAgo": "{count} 天前",

  // Alerts
  "alert.dismiss": "忽略",

  // Markdown & Diagram Controls
  "md.blockedExtImg": "已拦截外链图片：",
  "md.blockedImg": "已拦截图片：",
  "md.piclistTooLarge": "图片超过 20\u00A0MiB 上传上限。",
  "md.copyCode": "复制",
  "md.copyTsv": "TSV",
  "md.copyMd": "MD",
  "md.copied": "已复制",
  "md.copiedTsv": "已复制 TSV",
  "md.copiedMd": "已复制 MD",
  "md.copyFailed": "复制失败",
  "md.frontmatterTitle": "元数据",
  "md.frontmatterFields": "{count} 项",
  "md.frontmatterToggle": "展开或收起元数据",
  "diagram.controlsAria": "图表控制栏",
  "diagram.zoomIn": "放大",
  "diagram.zoomOut": "缩小",
  "diagram.reset": "重置",
  "diagram.copyMenu": "复制",
  "diagram.copyPng": "复制 PNG",
  "diagram.copySvg": "复制 SVG",
  "diagram.copySource": "复制源码",
  "diagram.pngCopied": "PNG 已复制",
  "diagram.svgCopied": "SVG 已复制",
  "diagram.emptyPlaceholder": "输入 Mermaid 语法以预览图表（如 flowchart LR、sequenceDiagram）",
  "diagram.errNoDiagramType":
    "图表语法错误：未识别到图表类型声明（首行请使用 flowchart TD、sequenceDiagram、stateDiagram-v2、classDiagram、erDiagram、gantt、mindmap 等）",
  "diagram.syntaxError": "图表语法错误：{msg}",
  "diagram.syntaxFallback": "图表语法错误：无法渲染 Mermaid 图表",

  // Mobile Read-Only PWA
  "pwa.readOnlyPill": "只读",
  "pwa.lockBtn": "锁定",
  "pwa.vaultBtn": "保险库",
  "pwa.keysBtn": "密钥",
  "pwa.keysTitle": "刷新设备密钥",
  "pwa.searchPlaceholder": "在内存中筛选块…",
  "pwa.onboardTitle": "配对只读移动设备",
  "pwa.onboardBody": "在桌面端运行以下命令，然后将生成的配对码粘贴或扫码填入下方。",
  "pwa.onboardPrivacy": "密钥仅以密文保存在本地，正文永不落盘。",
  "pwa.pairSubmit": "配对设备",
  "pwa.scanQr": "扫码配对",
  "pwa.scanQrPhoto": "相册或拍照识别二维码",
  "pwa.stopCamera": "关闭相机",
  "pwa.qrInsecureContext": "实时调用相机需要 HTTPS 或 localhost 安全连接。请在下方选择二维码图片，或在上方直接粘贴配对码。",
  "pwa.qrUnavailable": "当前浏览器无法开启实时相机扫码。请在下方选择二维码图片，或在上方直接粘贴配对码。",
  "pwa.qrDenied": "相机权限被拒绝。请在下方选择二维码图片，或在上方直接粘贴配对码。",
  "pwa.qrNoCamera": "未检测到可用相机设备。请在下方选择二维码图片，或在上方直接粘贴配对码。",
  "pwa.qrPhotoInvalid": "所选图片中未识别到有效的 mynote-pair:v1: 配对二维码。",
  "pwa.emptyNoNotes": "尚未同步任何笔记。",
  "pwa.emptyNoMatch": "当前笔记本中没有匹配的块。",
  "pwa.unlockTitle": "解锁移动端保险库",
  "pwa.unlockNote": "密钥仅在浏览器 WASM 内存中解密（永不落盘），切换应用时立即自动锁定并清零。",
  "pwa.unlockSubmit": "解锁",
  "pwa.derivingKey": "正在派生密钥…",
  "pwa.noVaultConfigured": "尚未配置保险库 — 请先在桌面端初始化保险库",
  "pwa.toastVaultUnlocked": "保险库已在内存中解锁（切后台自动锁定）",
  "pwa.toastVaultLocked": "保险库已锁定 — 密钥与明文已擦除",
  "pwa.refreshKeysTitle": "刷新设备密钥",
  "pwa.refreshKeysNote": "在桌面端运行以下命令并粘贴生成的刷新码：",
  "pwa.refreshKeysSubmit": "刷新密钥",
  "pwa.unpair": "取消配对",
  "pwa.toastUnpaired": "已取消配对并清空本地缓存",
  "pwa.swUpdate": "发现新版本。",
  "pwa.swReload": "更新并重载",
  "pwa.revoked": "此设备已从桌面端移除，本地加密缓存已自动清空。请在桌面端生成新配对码并在下方扫码或粘贴。",
  "pwa.snatchWarning":
    "配对票据不存在、已过期或已被领取！如非本人操作，请立即在桌面端运行 'mynote device ls' 与 'mynote device revoke'。",
  "pwa.truncatedBanner": "同步已达分页上限，云端仍有更多更新 — 点击同步继续。",
  "pwa.toastKeysRefreshed": "密钥已刷新 — 正在重新同步…",
  "pwa.toastPairedSyncing": "已配对只读设备 — 正在同步…",
  "pwa.toastSyncFailed": "同步失败",
  "pwa.toastClipboardUnavailable": "剪贴板不可用 — 请长按正文手动复制",
  "pwa.toastCopiedVault": "已复制保险库正文（注：iOS / 通用剪贴板无法自动清除）",
  "pwa.toastCopiedRichVault": "已复制保险库富文本（注：iOS / 通用剪贴板无法自动清除）",
  "pwa.toastVaultSecretSuffix": "{msg}（保险库正文 — iOS / 通用剪贴板无法自动清除）",
  "pwa.toastCopied": "已复制到剪贴板",
  "pwa.statusIdle": "同步",
  "pwa.statusSynced": "已同步",
  "pwa.statusPartial": "部分同步 #{seq}",
  "pwa.statusOffline": "离线",
  "pwa.concurrentVersions": "{count} 个版本：",
  "pwa.versionDisplay": "当前 (#{num})",
  "pwa.versionOther": "#{num} · {dev}",
  "pwa.unreadable": "内容暂不可用（缺少密钥或等待密钥刷新）。",
  "pwa.pickBufferTitle": "全部笔记本",
  "pwa.pickBufferAria": "全部笔记本（{count}）",
  "pwa.pickBufferModalTitle": "笔记本",
  "pwa.pickBufferPlaceholder": "筛选笔记本…",
  "pwa.pickBufferEmpty": "没有匹配的笔记本。",

  // M4 Cross-Device Clipboard (Mobile PWA)
  "clip.title": "剪贴板",
  "clip.count": "{count} 条",
  "clip.empty": "暂无剪贴板条目。在上方输入文本或选择位图图片发送。",
  "clip.send": "发送",
  "clip.sending": "发送中…",
  "clip.pickImage": "图片",
  "clip.pickImageTitle": "发送 PNG、JPEG、WebP 或 GIF 图片（≤ 10\u00A0MiB）",
  "clip.ephemeralShort": "瞬态",
  "clip.kindText": "文本",
  "clip.kindImage": "图片",
  "clip.preview": "大图",
  "clip.delete": "删除",
  "clip.previewModalTitle": "剪贴板原图预览",
  "clip.loadingPreview": "正在加载原图…",
  "clip.errSvgRejected": "出于防 XSS 安全要求，禁止将 SVG（image/svg+xml）作为图片发送；请以纯文本同步 SVG 源码。",
  "clip.errUnsupportedMime": "不支持的图片格式（{mime}），仅允许 PNG、JPEG、WebP、GIF 位图。",
  "clip.errTooLarge": "剪贴板条目超过 10\u00A0MiB 上限。",
  "clip.errEmpty": "剪贴板内容为空。",
  "clip.errEphemeralTooLarge": "瞬态直推文本超过 256\u00A0KiB 上限。",
  "clip.errNoKey": "尚未同步剪贴板密钥（ClipKey）— 请点击同步或在桌面发送一次剪贴板。",
  "clip.errReadOnlyScope":
    "当前为只读权限。如需从手机发送或删除剪贴板，请在桌面执行 'mynote device add --name iPhone --scope read+clip' 重新配对。",
  "clip.errIntegrity": "剪贴板大对象完整性校验（SHA-256）失败。",
  "clip.toastSent": "已发送到跨端剪贴板",
  "clip.toastSentEphemeral": "已瞬态直推至 {count} 台在线桌面",
  "clip.toastDeleted": "已删除剪贴板条目",
  "clip.toastCleared": "已清空剪贴板历史",
  "clip.toastImageCopied": "已复制 PNG 图片到剪贴板",
  "clip.toastShareSent": "已加密并发送分享内容到剪贴板",
  "clip.loadMore": "加载更早条目",
  "clip.storageCloud": "云端 {used} / {limit}（{items}/{max}）",
  "clip.quotaWarn": "云端剪贴板容量已超 80%，建议及时清理云端旧图。",
  "clip.quotaFull":
    "云端剪贴板已达 5\u00A0GiB 硬上限（文本仍可同步）；请先清理云端旧图再上传新图片。",
  "clip.toastPruned": "已清理 {count} 条剪贴板（释放 {bytes}）",
  "clip.clearCloud": "清空云端",
  "clip.pruneCloudImages": "清理云端图片",
  "clip.cloudClearNote": "清理云端仅释放云端空间，桌面本地归档不受影响。",
  "pwa.tabNotes": "笔记",
  "pwa.tabClip": "剪贴板",
  "pwa.clipTextareaPlaceholder": "轻点并粘贴文本直接发送（免 iOS 粘贴弹窗）…",
  "pwa.clipCopyImage": "复制 PNG",
  "pwa.clipScopeReadClip": "只读笔记 + 剪贴板",
  "pwa.clipUnreadableItem": "密钥已轮换或暂不可解密",

  // D13 Client Version Negotiation & Explicit Upgrade
  "pwa.upgradeRequired":
    "当前应用版本低于云端最低要求（>= v{min}）。本地加密缓存完整保留，请刷新以更新应用。",
  "pwa.upgradeRequiredNoMin":
    "当前应用版本低于云端最低要求。本地加密缓存完整保留，请刷新以更新应用。",
  "pwa.upgradeReload": "刷新以更新应用",
  "pwa.statusUpgradeRequired": "需更新",
};

const CATALOG: Readonly<Record<Locale, Readonly<Record<MessageKey, string>>>> = {
  en: EN_MESSAGES,
  "zh-CN": ZH_CN_MESSAGES,
};

type LocaleListener = (locale: Locale) => void;

const listeners = new Set<LocaleListener>();
let memoryLocale: Locale | null = null;
let storageListenerBound = false;

function parseStoredLocale(raw: unknown): Locale | null {
  if (raw === "zh-CN" || raw === "en") return raw;
  return null;
}

function detectNavigatorLocale(): Locale {
  if (typeof navigator !== "undefined" && typeof navigator.language === "string") {
    if (navigator.language.toLowerCase().startsWith("zh")) {
      return "zh-CN";
    }
  }
  return "en";
}

function getSafeLocalStorage(): Storage | null {
  if (typeof window === "undefined") return null;
  try {
    const store = window.localStorage;
    if (
      store &&
      typeof store.getItem === "function" &&
      typeof store.setItem === "function" &&
      typeof store.removeItem === "function"
    ) {
      return store;
    }
  } catch {
    // Storage access blocked
  }
  return null;
}

function readLocale(): Locale {
  const store = getSafeLocalStorage();
  if (store) {
    try {
      const stored =
        parseStoredLocale(store.getItem(LOCALE_STORAGE_KEY)) ??
        parseStoredLocale(store.getItem(LEGACY_LOCALE_STORAGE_KEY));
      if (stored) return stored;
      return detectNavigatorLocale();
    } catch {
      // Fall back to in-memory preference
    }
  }
  return memoryLocale ?? detectNavigatorLocale();
}

function applyLocaleToDocument(locale: Locale, titleKey?: "pwa.title"): void {
  if (typeof document === "undefined") return;
  document.documentElement.lang = locale;
  if (titleKey) {
    document.title = CATALOG[locale][titleKey];
  }
}

const onWindowStorage = (ev: StorageEvent): void => {
  if (ev.key !== null && ev.key !== LOCALE_STORAGE_KEY && ev.key !== LEGACY_LOCALE_STORAGE_KEY) {
    return;
  }
  const next = readLocale();
  memoryLocale = next;
  applyLocaleToDocument(next);
  for (const fn of [...listeners]) {
    fn(next);
  }
};

function ensureStorageListener(): void {
  if (typeof window === "undefined" || storageListenerBound) return;
  window.addEventListener("storage", onWindowStorage);
  storageListenerBound = true;
}

export function getLocale(): Locale {
  ensureStorageListener();
  return readLocale();
}

export function syncDocumentLocale(titleKey?: "pwa.title"): Locale {
  const current = getLocale();
  applyLocaleToDocument(current, titleKey);
  return current;
}

export function setLocale(next: Locale): Locale {
  ensureStorageListener();
  memoryLocale = next;
  const store = getSafeLocalStorage();
  if (store) {
    try {
      store.setItem(LOCALE_STORAGE_KEY, next);
    } catch {
      // Storage blocked: keep in-memory locale
    }
  }
  applyLocaleToDocument(next);
  for (const fn of [...listeners]) {
    fn(next);
  }
  return next;
}

export function toggleLocale(): Locale {
  const next: Locale = getLocale() === "zh-CN" ? "en" : "zh-CN";
  return setLocale(next);
}

export function subscribeLocale(fn: LocaleListener): () => void {
  ensureStorageListener();
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function t(key: MessageKey, params?: Readonly<Record<string, string | number>>): string {
  const locale = getLocale();
  const template = CATALOG[locale][key];
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name: string) => {
    if (Object.prototype.hasOwnProperty.call(params, name)) {
      return String(params[name]);
    }
    return match;
  });
}

/** Human-readable device label from internal IDs like `dev_macmini0001` or `dev_omarchy0001`. */
export function formatDeviceName(deviceId: string): string {
  const raw = deviceId.trim();
  if (!raw) return "";
  const stripped = raw.replace(/^dev_/i, "");
  const withoutPad = stripped.replace(/(?:0+[0-9a-f]{1,4}|[0-9]{4,})$/i, "");
  const clean = (withoutPad.length >= 2 ? withoutPad : stripped).replace(/[_-]+$/, "");
  return clean || raw.slice(0, 12);
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

/** Compact local timestamp (`YYYY-MM-DD HH:mm`) with zero raw UTC `Z` noise. */
export function formatLocalDateTime(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "";
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

/** Readable relative time for recent history (< 7 days), otherwise concise local date/time. */
export function formatHistoryTimestamp(ms: number, nowMs = Date.now()): string {
  if (!Number.isFinite(ms) || ms <= 0) return "";
  const diffMs = nowMs - ms;
  if (diffMs >= 0 && diffMs < 60_000) {
    return t("history.justNow");
  }
  if (diffMs >= 60_000 && diffMs < 3_600_000) {
    return t("history.minsAgo", { count: Math.floor(diffMs / 60_000) });
  }
  if (diffMs >= 3_600_000 && diffMs < 86_400_000) {
    return t("history.hoursAgo", { count: Math.floor(diffMs / 3_600_000) });
  }
  if (diffMs >= 86_400_000 && diffMs < 7 * 86_400_000) {
    return t("history.daysAgo", { count: Math.floor(diffMs / 86_400_000) });
  }
  const d = new Date(ms);
  const locale = getLocale();
  try {
    return new Intl.DateTimeFormat(locale, {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    }).format(d);
  } catch {
    return formatLocalDateTime(ms);
  }
}
