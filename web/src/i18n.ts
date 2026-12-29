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
  "app.title": "my-note",
  "pwa.title": "my-note — Mobile Read-Only",
  "topbar.buffers": "Buffers",
  "topbar.buffersNav": "Buffers",
  "topbar.scrollTabsLeft": "Scroll notebooks left",
  "topbar.scrollTabsRight": "Scroll notebooks right",
  "topbar.newBlock": "New Block",
  "topbar.newBlockTitle": "New block (Cmd/Ctrl+Enter)",
  "topbar.newBlockMenu": "Choose new block type",
  "topbar.newBlockMarkdown": "Markdown Note",
  "topbar.newBlockMarkdownDesc": "Offline preview & Pele diagrams",
  "topbar.newBlockCode": "Code Block",
  "topbar.newBlockCodeDesc": "Syntax highlighting & split view",
  "topbar.newBlockVault": "Vault Encrypted Block",
  "topbar.newBlockVaultDesc": "Client-side encryption & privacy veil",
  "topbar.find": "Find",
  "topbar.findTitle": "Find & replace across blocks (Cmd/Ctrl+F)",
  "topbar.vim": "Vim",
  "topbar.vimTitleOn": "Vim keybindings enabled — click to disable",
  "topbar.vimTitleOff": "Enable Vim keybindings",
  "topbar.trashCount": "Trash ({count})",
  "topbar.trashLabel": "Trash",
  "topbar.clipInbox": "Clipboard",
  "topbar.clipInboxTitle": "Cross-device Clipboard (100 items) ({shortcut})",
  "topbar.shortcuts": "Shortcuts",
  "topbar.shortcutsTitle": "Keyboard shortcuts ({shortcut})",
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
  "cmd.paletteWarm": "Color Tone: Editorial Warm",
  "cmd.paletteQuartz": "Color Tone: Quartz Cool",

  // Sync Status
  "sync.title": "Devices & Sync",
  "sync.synced": "Synced",
  "sync.syncedTitle": "Synced — open Devices & Sync",
  "sync.syncing": "Syncing…",
  "sync.offline": "Offline",
  "sync.offlinePending": "Offline ({count})",
  "sync.conflict": "Conflict",
  "sync.revoked": "Revoked",
  "sync.revokedTitle": "Device access revoked — local notes preserved; open Devices & Sync",
  "sync.localOnly": "Local",
  "sync.localOnlyTitle": "Local only — open Devices & Sync",
  "sync.sessionExpired": "Session Expired",
  "sync.daemonDisconnected": "Disconnected",
  "sync.toastStatus": "Sync: {state}",
  "sync.peekSeq": "Cursor #{seq}",
  "sync.peekPending": "{count} pending",
  "sync.peekOpenDevices": "Click for Devices & Sync",

  // Vault Status & Modals
  "vault.setup": "Setup Vault",
  "vault.setupTitle": "Initialize encrypted Vault passphrase",
  "vault.locked": "Vault",
  "vault.lockedTitle": "Vault locked — unlock or change password",
  "vault.unlocked": "Unlocked",
  "vault.unlockedTitle": "Vault unlocked in memory — click to lock or change password",
  "vault.badgeLocked": "Vault",
  "vault.badgeUnlocked": "Vault · Open",
  "vault.unlockAction": "Unlock",
  "vault.tabUnlock": "Unlock",
  "vault.tabChangePass": "Change Password",
  "vault.passLabel": "Vault password",
  "vault.currentPassLabel": "Current password",
  "vault.currentPassPlaceholder": "Enter current Vault password",
  "vault.newPassLabel": "New password",
  "vault.confirmPassLabel": "Confirm new password",
  "vault.showPass": "Show password",
  "vault.hidePass": "Hide password",
  "vault.changePassModalTitle": "Change Vault Password",
  "vault.changePassLockedNote":
    "Verify your current Vault password to set a new one. Keys are re-wrapped strictly in browser WASM memory; your 24-word recovery bundle stays unchanged.",
  "vault.updatingPass": "Updating password…",
  "vault.errCurrentRequired": "Enter your current Vault password",
  "vault.initTitle": "Initialize Vault",
  "vault.initNote":
    "Set a Vault passphrase. Your Vault key is wrapped by both Argon2id(passphrase) and your 24-word recovery public key, and stays strictly in browser WASM memory while unlocked.",
  "vault.newPassPlaceholder": "New Vault passphrase (min 8 chars)",
  "vault.confirmPassPlaceholder": "Confirm Vault passphrase",
  "vault.initSubmit": "Initialize & Unlock Vault",
  "vault.deriving": "Deriving Argon2id key…",
  "vault.unlockTitle": "Unlock Vault",
  "vault.unlockNote":
    "Keys stay strictly in browser WASM memory and auto-lock on tab switch or 5 min idle.",
  "vault.passPlaceholder": "Vault passphrase",
  "vault.unlockSubmit": "Unlock Vault",
  "vault.unlocking": "Unlocking…",
  "vault.forgotBtn": "Forgot? Use 24 Words",
  "vault.recoverTitle": "Recover Vault with 24-Word Bundle",
  "vault.recoverNote":
    "Enter your 24 recovery words to unseal the Vault locally and optionally set a new passphrase.",
  "vault.wordsPlaceholder": "24 BIP39 recovery words separated by spaces…",
  "vault.optionalNewPass": "Optional new Vault passphrase (min 8 chars)",
  "vault.back": "Back",
  "vault.recoverSubmit": "Recover & Unlock",
  "vault.unlockedModalTitle": "Vault Unlocked",
  "vault.unlockedModalNote":
    "Unlocked strictly in browser WASM memory. Local daemon never sees Vault keys or plaintext. Auto-locks on tab switch or 5 min idle.",
  "vault.lockNowBtn": "Lock Vault Now",
  "vault.changePassSubtitle": "Change Vault Passphrase",
  "vault.changeNewPassPlaceholder": "New passphrase (min 8 chars)",
  "vault.changeConfirmPlaceholder": "Confirm new passphrase",
  "vault.updatePassBtn": "Update Passphrase",
  "vault.toastLocked": "Vault locked — keys & plaintext cleared from memory",
  "vault.toastInitOk": "Vault initialized and unlocked",
  "vault.toastUnlocked": "Vault unlocked in browser memory",
  "vault.toastRecovered": "Vault recovered and unlocked",
  "vault.toastPassUpdated": "Vault passphrase updated",
  "vault.errMinLen": "Passphrase must be at least 8 characters",
  "vault.errNewMinLen": "New passphrase must be at least 8 characters",
  "vault.errMismatch": "Passphrases do not match",
  "vault.errNoRecoveryPk": "Recovery public key unavailable from local daemon",
  "vault.errLockedSave": "Vault is locked — unlock Vault to save changes",
  "vault.errMissingMnw1": "Missing key wrap material for Vault block",
  "vault.errUnlockToFormat": "Unlock Vault to format this block in browser WASM",
  "vault.errLocked": "Vault is locked",
  "vault.errUnlockToRekey": "Vault must be unlocked to rekey a locked block",
  "vault.toastRescuedAll": "Rescued {count} blocked Vault op(s) with fresh keys",
  "vault.toastRescuedPartial": "Rescued {rescued}/{total} blocked Vault op(s); {remaining} still pending",

  // Block Card & Editor
  "block.langAria": "Block language",
  "block.viewModeAria": "Block view mode",
  "block.modeSource": "Source",
  "block.modeSourceTitle": "Source view (Cmd/Ctrl+E)",
  "block.modePreview": "Preview",
  "block.modePreviewTitle": "Preview view (Cmd/Ctrl+E)",
  "block.modeSplit": "Split",
  "block.modeSplitTitle": "Split source & live preview",
  "block.format": "Format",
  "block.formatTitle": "Format block (Cmd/Ctrl+Shift+F)",
  "block.formatWasmTitle": "Format in browser WASM only (zero network)",
  "block.copy": "Copy",
  "block.copyTitle": "Copy entire block (Cmd/Ctrl+Shift+C)",
  "block.copyId": "ID",
  "block.copyIdTitle": "Copy block ID",
  "block.toastCopiedId": "Copied block ID: {id}",
  "block.copyRich": "Copy Rich",
  "block.copyRichTitle": "Copy clean semantic HTML + plain text",
  "block.more": "More actions",
  "block.lock": "Lock",
  "block.lockTitle": "Move block into encrypted Vault",
  "block.toTier1": "Remove Vault Lock",
  "block.toTier1Title": "Move block out of Vault back to standard notes",
  "block.purgeHist": "Purge Old History",
  "block.purgeHistTitle": "Schedule older historical keys for shred (24h min grace)",
  "block.history": "History",
  "block.historyTitle": "View version history & revert",
  "block.historyLockedTitle": "Unlock Vault to inspect history",
  "block.moveUp": "Move up",
  "block.moveUpTitle": "Move block up ({shortcut})",
  "block.moveDown": "Move down",
  "block.moveDownTitle": "Move block down ({shortcut})",
  "block.prevBlockTitle": "Previous block ({shortcut})",
  "block.nextBlockTitle": "Next block ({shortcut})",
  "block.newBelow": "New block below",
  "block.newBelowTitle": "New block below (Cmd/Ctrl+Enter)",
  "block.addBelowStream": "Add block",
  "block.trash": "Trash",
  "block.trashTitle": "Move block to Trash",
  "block.dirtyUnsaved": "Unsaved",
  "block.dirtyConflict": "Conflict (draft kept)",
  "block.dirtySaveFailed": "Save failed",
  "block.lockedCard": "Vault locked · Unlock to view",
  "block.lockedConcurrentNote": "concurrent version waiting",
  "block.unreadableCard":
    "Content unavailable (missing key or decryption failed) — read-only until keys sync.",
  "block.emptyStream":
    "This buffer has no blocks yet. Press Cmd/Ctrl+Enter to start writing.",
  "block.toastMerged": "Merged versions cleanly",
  "block.toastHeadMismatch":
    "Concurrent update detected — your draft is preserved; choose Save Over or Reload",
  "block.toastCannotFormatUnreadable": "Cannot format an unreadable block",
  "block.toastResolveBeforeFormat": "Resolve concurrent versions before formatting",
  "block.toastFormattedWasm": "Formatted ({lang}) in WASM",
  "block.toastFormatted": "Formatted ({lang})",
  "block.toastCopied": "Copied block to clipboard",
  "block.toastCopiedRich": "Copied rich HTML + plain text",
  "block.toastClipboardUnavailable": "Clipboard permission unavailable",
  "block.toastMovedToTrash": "Moved block to Trash",
  "block.toastCannotDecryptSelected": "Selected version cannot be decrypted",
  "block.toastConflictResolvedT2": "Vault conflict resolved",
  "block.toastConflictResolved": "Conflict resolved to selected version",
  "block.toastResolveBeforeTaskToggle": "Resolve concurrent conflict before toggling tasks",

  // Conflicts & Mismatch
  "conflict.badge": "Conflict · {count} versions",
  "conflict.title": "{count} conflicting versions — pick a version or edit above to merge",
  "conflict.commitMerged": "Commit Merged Text",
  "conflict.displayed": "Shown",
  "conflict.otherDevice": "Other device",
  "conflict.keepVersion": "Keep version",
  "conflict.keepShown": "Keep shown",
  "conflict.useVersion": "Use this",
  "conflict.cannotKeepTitle": "Cannot keep an unreadable or sealed version",
  "conflict.sealed": "Locked in Vault",
  "conflict.unavailable": "Unavailable (missing key or decrypt failed)",
  "mismatch.notice": "Concurrent edit detected — your unsaved draft is preserved.",
  "mismatch.saveOver": "Save My Draft Over Latest",
  "mismatch.discardReload": "Discard & Reload",

  // Find & Replace
  "find.placeholder": "Find in buffer…",
  "find.replacePlaceholder": "Replace with…",
  "find.matches": "{count} matches",
  "find.prev": "Prev",
  "find.next": "Next",
  "find.replaceAll": "Replace All",
  "find.toastReplaced": "Replaced {count} occurrence(s)",

  // Buffer Modal
  "buffer.modalTitle": "Buffers",
  "buffer.filterPlaceholder": "Filter or create buffer…",
  "buffer.emptyFilter": "No matching buffers.",
  "buffer.current": "Current",
  "buffer.newPlaceholder": "New buffer name…",
  "buffer.create": "Create",
  "buffer.createInline": 'Create "{name}"',
  "buffer.blockCountOne": "1 block",
  "buffer.blockCount": "{count} blocks",
  "buffer.rename": "Rename",
  "buffer.renamePrompt": "New buffer name:",
  "buffer.renameInputAria": "Rename notebook",
  "buffer.moveUp": "Move up",
  "buffer.moveDown": "Move down",
  "buffer.moveLeft": "Move left",
  "buffer.moveRight": "Move right",
  "buffer.delete": "Delete",
  "buffer.deleteLastDisabled": "Cannot delete the last notebook",
  "buffer.singleBufferDisabled": "Only one notebook",
  "buffer.cannotMoveLeft": "Already first notebook",
  "buffer.cannotMoveRight": "Already last notebook",
  "buffer.noActiveBuffer": "No active notebook",
  "buffer.contextMenuAria": "Notebook actions",
  "buffer.totalCountOne": "1 notebook",
  "buffer.totalCount": "{count} notebooks",
  "buffer.deleteDialogTitle": 'Move "{name}" to Trash?',
  "buffer.deleteDialogBodyWithBlocks":
    '"{name}" and its {count} block(s) will move to Trash. Blocks stay recoverable for 30 days before permanent shred.',
  "buffer.deleteDialogBodyEmpty": '"{name}" has no blocks and will be removed.',
  "buffer.deleteDialogConfirm": "Move to Trash",
  "buffer.toastDeleted": 'Moved "{name}" to Trash',
  "buffer.toastRenamed": 'Renamed notebook to "{name}"',
  "buffer.hintNavigate": "Navigate",
  "buffer.hintOpen": "Open",
  "buffer.hintReorder": "Reorder",
  "buffer.hintClose": "Close",

  // Lock / Downgrade Modals
  "lockModal.title": "Lock Block in Vault",
  "lockModal.note":
    "Content will be re-encrypted inside browser WASM with a new Vault key. The previous key will be scheduled for shred after a 24h grace period.",
  "lockModal.hintPlaceholder": 'Optional label (e.g. "Prod AWS root") — visible while locked',
  "lockModal.confirm": "Lock Block",
  "lockModal.toastLocked": "Block moved to Vault",
  "downgradeModal.title": "Remove Vault Lock",
  "downgradeModal.note":
    "Removing the Vault lock re-encrypts this block as a standard note accessible to CLI and local tools on this device.",
  "downgradeModal.shredOpt": "Also schedule previous Vault key for shred (24h min grace)",
  "downgradeModal.confirm": "Remove Lock",
  "downgradeModal.toastDowngraded": "Vault lock removed",
  "common.cancel": "Cancel",

  // History & Trash Drawers
  "history.title": "History",
  "history.titleWithBlock": "History · {lang}",
  "history.titleFallback": "History",
  "history.loading": "Loading history…",
  "history.apiUnavailable": "Block history API unavailable",
  "history.loadFailed": "Failed to load block history",
  "history.loadOpFailed": "Failed to load historical content",
  "history.missingTier2Blob": "Missing ciphertext or key wrap for historical Vault version",
  "history.missingTier2PredBlob": "Missing ciphertext or key wrap for predecessor version",
  "history.resolveBeforeRevert": "Resolve concurrent versions before reverting",
  "history.selectedUnavailable": "Selected version content is unavailable",
  "history.toastReverted": "Reverted block to selected version",
  "history.toastUndidActor": "Undid {actor} batch",
  "history.undoActor": "Undo {actor} batch",
  "history.noPredecessor": 'No earlier version outside "{actor}"',
  "history.predUnavailable": "Predecessor version is shredded or unavailable",
  "history.conflictHint": "Resolve concurrent versions before reverting.",
  "history.empty": "No history entries found.",
  "history.errorPrefix": "Error: {msg}",
  "history.vaultVersionTitle": "Vault version",
  "history.current": "Current",
  "history.shredded": "Shredded / Unavailable",
  "history.meta": "Metadata",
  "history.inspecting": "Inspecting",
  "history.diffInspect": "Diff & Inspect",
  "history.loadingOp": "Loading version content…",
  "history.diffTitle": "Selected version → Current",
  "history.revertBtn": "Revert to this version",
  "history.diffEmpty": "(empty)",
  "history.rawDetails": "Raw historical content",
  "history.opCreate": "Created",
  "history.opUpdate": "Edited",
  "history.opLock": "Locked",
  "history.opUnlock": "Unlocked",
  "history.opSetMeta": "Metadata",
  "history.opDelete": "Deleted",
  "history.opRestore": "Restored",
  "history.opResolve": "Merged",
  "history.actorHuman": "You",
  "history.justNow": "Just now",
  "history.minsAgo": "{count}m ago",
  "history.hoursAgo": "{count}h ago",
  "history.daysAgo": "{count}d ago",

  "trash.title": "Trash",
  "trash.empty": "Trash is empty.",
  "trash.confirmPending": "Confirm Pending ({count})",
  "trash.expediteAll": "Expedite All",
  "trash.expediteAllTitle": "Shorten all shred countdowns to 24h minimum grace",
  "trash.restore": "Restore",
  "trash.expedite": "Expedite",
  "trash.expediteTitle": "Shorten shred countdown to 24h minimum grace",
  "trash.lockedPreview": "Locked Vault block",
  "trash.stateScheduled": "Scheduled",
  "trash.stateExpedited": "Expedited",
  "trash.stateUnscheduled": "Recoverable",
  "trash.statePendingConfirm": "Needs confirmation",
  "trash.stateExecuted": "Shredded",
  "trash.shredEarliest": "Shred ≥ {time}",
  "trash.apiUnavailable": "Trash confirmation API unavailable",
  "trash.toastRestored": "Restored block from Trash",
  "trash.toastPurgeScheduled": "Current version rekeyed; old history keys scheduled for shred (≥24h)",
  "trash.toastActionConfirmed": "Confirmed shred schedule",

  "shred.titleExpedite": "Confirm Expedite Shred",
  "shred.titlePending": "Confirm Pending Batch Shred",
  "shred.titlePurge": "Confirm Purge Historical Versions",
  "shred.summaryAction": "Action: {action}",
  "shred.summaryBlocks": "Target blocks: {count}",
  "shred.summaryKeys": "Keys affected: {count}",
  "shred.summaryGrace": "Grace period: {hours}h (server enforces ≥ 24h minimum)",
  "shred.summaryEarliest": "Current earliest shred: {iso}",
  "shred.warn":
    "Once the server-enforced grace countdown expires, affected encryption keys are permanently erased and ciphertext becomes unreadable. You may still restore or cancel before execution.",
  "shred.confirmBtn": "Confirm Shred Schedule",

  // Alerts
  "alert.secretNudge":
    "Possible secret ({type}) pasted into a standard block — consider moving it into Vault.",
  "alert.lockBlock": "Lock Block",
  "alert.dismiss": "Dismiss",
  "alert.reviewTrash": "Review Trash",
  "alert.unlockRekey": "Unlock Vault to Rekey",
  "alert.keyMissing":
    "KEY_MISSING: Active block missing encryption key — run 'mynote sync pull' and do not delete data.",
  "alert.authRequired":
    "AUTH_REQUIRED: Local daemon session expired — run 'mynote open' to obtain a fresh login ticket.",
  "alert.deviceRevoked":
    "DEVICE_REVOKED: This desktop was removed from the relay. Local notes and clipboard archive remain intact; background cloud polling is paused until you re-pair.",
  "alert.clockSkew":
    "CLOCK_SKEW: Remote clock skew detected ({details}). All versions preserved safely.",
  "alert.recoveryDrillDue":
    "RECOVERY_DRILL_DUE: Keyring rotated — run 'mynote recovery drill' to verify your 24-word bundle.",
  "alert.shredPendingConfirm":
    "Pending shred confirmation ({count}): 24h safety limit reached — confirm to start the 7-day grace countdown.",
  "alert.needsVaultRekey":
    "NEEDS_VAULT_REKEY: Offline Vault edit(s) referenced a key pending shred — unlock Vault to re-encrypt under a fresh key automatically.",
  "alert.clipSecretBlocked":
    "CLIP_SECRET_BLOCKED: Auto-watch blocked a suspected secret ({details}) from uploading to clipboard history. Send manually with Ephemeral mode if needed.",

  // Markdown & Diagram Controls
  "md.blockedExtImg": "External image blocked:",
  "md.blockedImg": "Image blocked:",
  "md.piclistUploading": "Uploading image to PicList...",
  "md.piclistUploaded": "Image uploaded to PicList",
  "md.piclistSvgBlocked":
    "SEC-09: SVG images cannot be uploaded; convert to PNG/WebP or use a mermaid block.",
  "md.piclistTooLarge": "Image exceeds 20\u00A0MiB PicList upload limit.",
  "md.piclistUploadFailed": "PicList upload failed: {message}",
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
  "pwa.footerLabel": "",
  "pwa.unpair": "Unpair device",
  "pwa.toastUnpaired": "Unpaired and cleared local cache",
  "pwa.swUpdate": "New app version available.",
  "pwa.swReload": "Update & Reload",
  "pwa.revoked":
    "This device was removed from a desktop. Local encrypted cache has been cleared — scan or paste a fresh pairing code below to pair again.",
  "pwa.resetRepair": "Reset & Re-Pair",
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

  // M4 Cross-Device Clipboard (Desktop & Mobile PWA)
  "clip.title": "Clipboard",
  "clip.resizeHandle": "Resize clipboard panel",
  "clip.resizeHandleTitle": "Drag or press Left/Right arrow keys to resize clipboard width (double-click to reset)",
  "clip.count": "{count}",
  "clip.empty": "No clipboard items yet. Send text or a bitmap image above.",
  "clip.placeholder": "Type or paste text / bitmap image to send…",
  "clip.send": "Send",
  "clip.sending": "Sending…",
  "clip.pickImage": "Image",
  "clip.pickImageTitle": "Send PNG, JPEG, WebP, or GIF image (≤ 10\u00A0MiB)",
  "clip.ephemeral": "Ephemeral (online desktop only, zero DB/R2)",
  "clip.ephemeralShort": "Ephemeral",
  "clip.undo": "Undo Overwrite",
  "clip.undoTitle": "Restore previous desktop clipboard content",
  "clip.clearAll": "Clear All",
  "clip.watchOff": "Auto-Watch: Off",
  "clip.watchOn": "Auto-Watch: On",
  "clip.watchEnableTitle": "Enable automatic capture of system clipboard copies (text & bitmap images)",
  "clip.watchDisableTitle": "Disable automatic system clipboard capture",
  "clip.watchPause": "Pause Watch",
  "clip.watchResume": "Resume Watch",
  "clip.watchPauseShort": "Pause",
  "clip.watchResumeShort": "Paused · Resume",
  "clip.watchPaused": "Watch Paused",
  "clip.watchActive": "Watch Active",
  "clip.watchModeInbox": "Inbox only",
  "clip.watchModeAutoApply": "Auto-apply",
  "clip.watchModeInboxTitle": "Incoming desktop auto-copies stay in the inbox without overwriting this device's clipboard — click to switch to Auto-apply",
  "clip.watchModeAutoApplyTitle": "Incoming desktop auto-copies write straight to this device's clipboard — click to switch to Inbox only",
  "clip.toastWatchEnabled": "Clipboard auto-watch enabled",
  "clip.toastWatchDisabled": "Clipboard auto-watch disabled",
  "clip.toastWatchModeInbox": "Receive mode: Inbox only",
  "clip.toastWatchModeAutoApply": "Receive mode: Auto-apply to clipboard",
  "alert.daemonUpdated": "Local mynote daemon updated to v{version} — refresh to load the latest UI.",
  "alert.refreshPage": "Refresh",
  "shortcuts.modalTitle": "Keyboard Shortcuts",
  "shortcuts.more": "Shortcuts",
  "shortcuts.groupBlocks": "Blocks & Editing",
  "shortcuts.groupNavigation": "Navigation & Panels",
  "shortcuts.groupVault": "Vault",
  "shortcuts.hintSwitchBlock": "Switch block",
  "shortcuts.hintClipboard": "Clipboard",
  "shortcuts.hintBuffers": "Buffers",
  "shortcuts.hintFind": "Find",
  "shortcuts.itemNewBlock": "New block below",
  "shortcuts.itemSwitchBlock": "Switch to previous / next block",
  "shortcuts.itemEdgeArrows": "Cross block boundary at first / last line",
  "shortcuts.itemMoveBlock": "Move current block up / down",
  "shortcuts.itemFocusLang": "Change block language",
  "shortcuts.itemToggleMarkdown": "Toggle Markdown source / preview",
  "shortcuts.itemFormatBlock": "Format current block",
  "shortcuts.itemCopyBlock": "Copy current block",
  "shortcuts.itemSwitchBuffer": "Switch or create buffer",
  "shortcuts.itemFind": "Find & replace across blocks",
  "shortcuts.itemToggleClip": "Toggle Clipboard drawer",
  "shortcuts.itemShowShortcuts": "Open keyboard shortcuts",
  "shortcuts.itemClose": "Close drawer or dialog",
  "shortcuts.itemLockVault": "Lock current block or open Vault",
  "clip.filterAll": "All",
  "clip.filterText": "Text",
  "clip.filterImage": "Images",
  "clip.kindText": "Text",
  "clip.kindImage": "Image",
  "clip.sourceAuto": "Auto",
  "clip.apply": "Copy",
  "clip.applyTitle": "Apply to system clipboard",
  "clip.preview": "Preview",
  "clip.saveAs": "Save As",
  "clip.promote": "To Note",
  "clip.promoteTitle": "Promote text item into a note block",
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
  "clip.errApiUnavailable": "Clipboard API is unavailable on this daemon.",
  "clip.errNoKey": "Clipboard encryption key (ClipKey) has not synced yet — tap Sync or push once from desktop.",
  "clip.errReadOnlyScope":
    "Paired with read-only scope. Re-pair with 'mynote device add --name iPhone --scope read+clip' to send or delete clips from mobile.",
  "clip.errIntegrity": "Clipboard blob integrity check (SHA-256) failed.",
  "clip.toastSent": "Sent to clipboard queue",
  "clip.toastSentEphemeral": "Sent ephemeral clip to {count} online desktop(s)",
  "clip.toastApplied": "Applied to desktop clipboard",
  "clip.toastPromoted": "Promoted clip to note block",
  "clip.toastUndone": "Restored previous desktop clipboard",
  "clip.toastDeleted": "Deleted clipboard item",
  "clip.toastCleared": "Cleared clipboard history",
  "clip.toastWatchPaused": "Clipboard auto-watch paused",
  "clip.toastWatchResumed": "Clipboard auto-watch resumed",
  "clip.toastImageCopied": "Copied PNG image to clipboard",
  "clip.toastShareSent": "Encrypted & sent shared item to clipboard",
  "clip.searchPlaceholder": "Search clipboard…",
  "clip.loadMore": "Load older items",
  "clip.loadingMore": "Loading…",
  "clip.storageLocal": "Local {count} · {bytes}",
  "clip.storageCloud": "Cloud {used} / {limit} ({items}/{max})",
  "clip.quotaWarn": "Cloud clip storage exceeds 80% — prune old cloud images soon.",
  "clip.quotaFull":
    "Cloud clip storage reached the 5\u00A0GiB hard limit. Text clips still sync; prune cloud images to upload new images.",
  "clip.cleanup": "Cleanup",
  "clip.cleanupScopeLocal": "Local archive only",
  "clip.cleanupScopeCloud": "Cloud buffer only (keeps desktop archive)",
  "clip.cleanupScopeAll": "Local + Cloud",
  "clip.cleanupRule30d": "Older than 30 days",
  "clip.cleanupRule7d": "Older than 7 days",
  "clip.cleanupRuleKeep200": "Keep latest 200 items",
  "clip.cleanupRuleImages": "Images only",
  "clip.cleanupRuleAll": "Clear all in scope",
  "clip.cleanupPreview": "Preview",
  "clip.cleanupExecute": "Run Cleanup",
  "clip.cleanupPreviewResult": "Will remove {count} item(s) and free {bytes}",
  "clip.cleanupPreviewNone": "No items match this cleanup rule.",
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

  // M5 Command Palette & Plugins
  "topbar.commands": "Commands",
  "topbar.commandsTitle": "Command palette & plugins ({shortcut})",
  "topbar.plugins": "Plugins",
  "topbar.pluginsTitle": "Installed plugins, docs & options",
  "shortcuts.itemCommandPalette": "Command palette & plugins",
  "shortcuts.itemPlugins": "Manage plugins & developer guide",
  "cmd.modalTitle": "Command Palette",
  "cmd.filterPlaceholder": "Type a command or plugin action…",
  "cmd.emptyFilter": "No matching commands or plugins.",
  "cmd.groupPlugins": "Plugins",
  "cmd.groupBuiltIn": "Commands",
  "cmd.managePlugins": "Plugins ({count})",
  "cmd.requiresLang": "Requires {lang}",
  "cmd.badgeTier2": "Vault WASM",
  "cmd.badgeExec": "Exec",
  "cmd.badgeSlotTransform": "Transform",
  "cmd.badgeSlotCommand": "Command",
  "cmd.badgeSlotInspector": "Inspect",
  "cmd.hintRun": "Run",
  "cmd.prevBuffer": "Previous notebook",
  "cmd.nextBuffer": "Next notebook",
  "cmd.renameBuffer": "Rename current notebook",
  "cmd.moveBufferLeft": "Move current notebook left",
  "cmd.moveBufferRight": "Move current notebook right",
  "cmd.deleteBuffer": "Delete current notebook",
  "cmd.lockedUnsupported": "Unavailable on Vault blocks",
  "cmd.unlockVaultFirst": "Unlock Vault first",
  "plugin.menuSection": "Plugins",
  "plugin.submenu": "Plugins",
  "plugin.submenuTitle": "Plugin commands & settings",
  "plugin.manageMenu": "Manage Plugins…",
  "plugin.clearGutter": "Clear annotations",
  "plugin.gutterCopied": "Copied annotation result",
  "plugin.gutterCopyTitle": "Click to copy: {value}",
  "plugin.toastReplaced": "Applied {plugin}",
  "plugin.toastInserted": "Inserted block from {plugin}",
  "plugin.viewCopyJson": "Copy JSON",
  "plugin.viewCopiedJson": "Copied JSON",
  "plugin.viewEmptyTable": "Empty table",
  "plugin.viewEmptyKv": "No entries",
  "plugin.errResolveConflictFirst": "Resolve concurrent versions before running a mutating plugin",
  "plugin.errNoActiveBlock": "Select an editable block first",
  "plugin.errUnlockForPlugin": "Unlock the Vault to run WASM plugins on this block",
  "plugin.errNotTier2Capable": "Plugin '{plugin}' cannot access locked Vault blocks",

  // Plugins Manager & Developer Guide Modal
  "plugins.title": "Plugins",
  "plugins.countChip": "{count} installed",
  "plugins.tabInstalled": "Installed",
  "plugins.tabGuide": "Install & Develop",
  "plugins.refresh": "Refresh",
  "plugins.copyDir": "Copy Path",
  "plugins.copiedPath": "Copied plugins path",
  "plugins.copiedCmd": "Copied CLI command",
  "plugins.emptyTitle": "No plugins installed",
  "plugins.emptyBody": "Install official or custom plugins into your local plugins directory, or run 'mynote ext install <dir>'.",
  "plugins.diagHeading": "Manifest diagnostics ({count})",
  "plugins.diagUninstallBroken": "Remove broken folder",
  "plugins.runtimeWasmTier2": "WASM · Vault Safe",
  "plugins.runtimeWasmTier1": "WASM · Standard Blocks",
  "plugins.runtimeExec": "Subprocess · Standard Blocks",
  "plugins.tier2Note": "Zero-import WASM sandbox — runs in browser Web Worker on unlocked Vault blocks without exposing plaintext to the daemon.",
  "plugins.tier1Note": "Local host subprocess — refused on locked Vault blocks (423 BLOCK_LOCKED); secrets stay in OS credential store.",
  "plugins.metaVersion": "v{version}",
  "plugins.metaWasmSize": "WASM {size}",
  "plugins.metaScopes": "Scopes: {scopes}",
  "plugins.metaReactorStats": "Reactor: {runs} runs",
  "plugins.sectionStoryboard": "Interactive Workflow Preview",
  "plugins.animPlay": "Play workflow animation",
  "plugins.animPause": "Pause workflow animation",
  "plugins.sectionScenarios": "Typical Use Cases & Samples",
  "plugins.trySample": "Insert Sample",
  "plugins.tryAndRun": "Insert & Run",
  "plugins.toastSampleInserted": "Inserted '{title}' sample block",
  "plugins.sectionUsage": "Capabilities & How to Use",
  "plugins.howToHint": "Invoke via Cmd/Ctrl+K, the block ··· menu, or run directly below.",
  "plugins.slotTransform": "Transform (replaces block content)",
  "plugins.slotCommand": "Command (creates block, toast, or view)",
  "plugins.slotInspector": "Inspector (gutter pill or read-only view)",
  "plugins.slotReactor": "Background Reactor (auto-runs on events)",
  "plugins.anyLang": "Any language",
  "plugins.eventsLabel": "Events: {events}",
  "plugins.runNow": "Run",
  "plugins.copyCli": "CLI",
  "plugins.noDescription": "No description provided in plugin.toml.",
  "plugins.sectionOptions": "Options & Credentials",
  "plugins.optionsEmpty": "This plugin declares no configurable options.",
  "plugins.optionsLoading": "Loading options…",
  "plugins.secretConfigured": "Stored in OS credential store",
  "plugins.secretUnset": "Not set",
  "plugins.secretPlaceholderSet": "Enter new secret to replace stored value…",
  "plugins.secretPlaceholderUnset": "Enter secret (saved to OS credential store)…",
  "plugins.clearSecret": "Clear",
  "plugins.resetDefault": "Reset",
  "plugins.saveOptions": "Save Options",
  "plugins.savingOptions": "Saving…",
  "plugins.toastOptionsSaved": "Saved options for {name}",
  "plugins.toastSecretCleared": "Cleared secret '{key}'",
  "plugins.sectionDanger": "Uninstall",
  "plugins.uninstallHint": "Removes ~/.config/mynote/plugins/{id} from this machine (plugins are never synced across cloud).",
  "plugins.uninstallBtn": "Uninstall Plugin",
  "plugins.uninstallPurgeLabel": "Also delete saved options and OS credential store secrets",
  "plugins.uninstallConfirm": "Confirm Uninstall",
  "plugins.uninstallCancel": "Cancel",
  "plugins.toastUninstalled": "Uninstalled plugin '{id}'",
  "plugins.guideInstallTitle": "1. Install, Inspect & Remove Plugins",
  "plugins.guideInstallBody": "Plugins live strictly on each local desktop (never auto-distributed via cloud sync). Drop a plugin folder into the plugins directory or use the CLI:",
  "plugins.guideUseTitle": "2. Three Ways to Use Installed Plugins",
  "plugins.guideUseBody": "1) Press Cmd/Ctrl+K to search and run any plugin command, transform, or inspector.\n2) Open a block's ··· menu to run actions matching that block's language (e.g. json, sql, http, calc).\n3) Background reactors (such as clip-inbox or agent-board) trigger automatically on block.saved or clip.received events.",
  "plugins.guideExecTitle": "3. Develop a Cross-Platform Subprocess Plugin (Python / Node / Native)",
  "plugins.guideExecBody": "Create <plugins_dir>/<id>/plugin.toml + main.py (reads JSON request from stdin, writes one JSON PluginResult to stdout; standard library only):",
  "plugins.guideWasmTitle": "4. Develop a Vault-Capable Zero-Import WASM Plugin",
  "plugins.guideWasmBody": "Compile a #![no_std] cdylib to wasm32-unknown-unknown with zero host imports and 3 exports (memory, mynote_abi_version -> 1, mynote_alloc, mynote_invoke -> (ptr<<32)|len). Set tier2_capable = true in plugin.toml to run inside the isolated Vault Web Worker.",

  // M6 Devices & Sync Modal
  "devices.title": "Devices & Sync",
  "devices.cmdTitle": "Devices & Sync",
  "devices.openBtn": "Devices & Sync",
  "devices.syncNow": "Sync Now",
  "devices.syncing": "Syncing…",
  "devices.addBtn": "Add Device",
  "devices.loading": "Loading devices…",
  "devices.thisDevice": "This device",
  "devices.online": "Online",
  "devices.offline": "Offline",
  "devices.statusActive": "Active",
  "devices.statusPending": "Pending claim",
  "devices.statusRevoked": "Revoked",
  "devices.revokedSection": "Revoked devices ({count})",
  "devices.scopeReadWrite": "Desktop · Read & Write",
  "devices.scopeReadClip": "Mobile PWA · Read + Clipboard",
  "devices.scopeRead": "Mobile PWA · Read-Only",
  "devices.scopeClipWrite": "Shortcuts · Clipboard Push Only",
  "devices.quotaDevices": "Active devices",
  "devices.quotaOps": "Notes OpLog",
  "devices.quotaClip": "Cloud clipboard",
  "devices.unlimited": "Unlimited",
  "devices.rename": "Rename",
  "devices.save": "Save",
  "devices.refreshKeys": "Refresh Keys",
  "devices.cancelTicket": "Cancel Ticket",
  "devices.revoke": "Remove",
  "devices.addPanelTitle": "Pair New Device",
  "devices.refreshPanelTitle": "Refresh Device Keys",
  "devices.nameLabel": "Device name",
  "devices.namePlaceholder": "e.g. iPhone 16, Work MacBook, Omarchy",
  "devices.scopeLabel": "Permissions",
  "devices.generateQr": "Generate Pairing QR",
  "devices.generatingQr": "Generating…",
  "devices.qrInstruction": "Scan in Mobile PWA or run 'mynote device claim' on the target desktop within 10 minutes.",
  "devices.copyCode": "Copy Pairing Code",
  "devices.copiedCode": "Copied pairing code",
  "devices.done": "Done",
  "devices.expiresAt": "Expires {time}",
  "devices.revokeTitle": "Remove Device ({name})",
  "devices.revokeReasonLabel": "Why are you removing this device?",
  "devices.reasonRetire": "Retiring or re-pairing my own device",
  "devices.reasonRetireHint": "Revokes cloud token immediately without rotating space keys.",
  "devices.reasonLost": "Device lost, stolen, or untrusted",
  "devices.reasonLostHint": "Revokes cloud token and surfaces key rotation commands to seal future updates.",
  "devices.confirmSelfLabel": "I confirm removing this current desktop (another active read-write desktop exists)",
  "devices.reviewRevoke": "Continue",
  "devices.confirmRevoke": "Confirm Remove Device",
  "devices.confirmSummaryLabel": "Confirmation ready (60s single-use session token):",
  "devices.followupTitle": "Recommended Security Follow-up",
  "devices.followupKeyring": "Rotate note encryption key generation so the removed device cannot decrypt new edits:",
  "devices.followupClip": "Rotate clipboard key and clear cloud clipboard relay:",
  "devices.unconfiguredTitle": "Local-Only Mode",
  "devices.unconfiguredBody": "Notes are saved locally on this machine. Create a cloud space with an invite, join an existing space, or recover from your 24-word bundle:",
  "devices.spaceTabCreate": "Create Space with Invite",
  "devices.spaceTabClaim": "Join Existing Space",
  "devices.spaceTabRecover": "Recover Space",
  "devices.spaceInviteLabel": "Invite code",
  "devices.spaceInvitePlaceholder": "mynote-invite:v1:...",
  "devices.spaceCreateHint": "Binds this local vault (including any offline notes) using its persisted non-secret owner public key — no need to re-enter your 24 words.",
  "devices.spaceCreateSubmit": "Create Space & Sync",
  "devices.spaceCreating": "Creating space…",
  "devices.spaceClaimLabel": "Desktop pairing code",
  "devices.spaceClaimPlaceholder": "mynote-pair:v1:...",
  "devices.spaceClaimHint": "Generate a 'Desktop · Read & Write' pairing code on an active desktop. A pre-join safety backup is saved automatically before switching.",
  "devices.spaceClaimSubmit": "Join Space",
  "devices.spaceClaiming": "Joining space…",
  "devices.spaceLocatorLabel": "Space locator",
  "devices.spaceLocatorPlaceholder": "mynote-space:v1:...",
  "devices.spaceWordsLabel": "24-word recovery bundle",
  "devices.spaceWordsPlaceholder": "Enter 24 space-separated BIP-39 recovery words…",
  "devices.spaceRevokeExisting": "Revoke all previously registered devices in this space",
  "devices.spaceRecoverSubmit": "Recover Space",
  "devices.spaceRecovering": "Recovering space…",
  "devices.spaceDirtyWarning": "This local vault already contains notes. Joining or recovering another space is blocked so your local notes are never overwritten — use 'Create Space with Invite' to upload these notes, or start with a fresh --data-dir.",
  "devices.spaceLocatorCardTitle": "Save Your Space Locator",
  "devices.spaceLocatorCardBody": "Store this non-secret locator alongside your 24-word recovery bundle. Both are needed to recover your cloud space if all devices are lost:",
  "devices.spaceRecoveryCardTitle": "Save Your 24-Word Recovery Bundle & Space Locator",
  "devices.spaceRecoveryWordsNotice": "Shown once and never saved on disk. Write down all 24 words offline now; without them, cloud recovery is impossible if all devices are lost:",
  "devices.copyRecoveryWords": "Copy 24 Words",
  "devices.copiedRecoveryWords": "Copied 24-word recovery bundle",
  "devices.copyLocator": "Copy Locator",
  "devices.copiedLocator": "Copied space locator",
  "devices.cliToggle": "Terminal CLI commands",
  "devices.toastSpaceCreated": "Created and synced space {id}",
  "devices.toastSpaceJoined": "Joined space {id}",
  "devices.toastSpaceRecovered": "Recovered space {id}",
  "devices.revokedTitle": "Device Access Revoked",
  "devices.revokedBody": "This desktop's sync token was revoked on the relay. All local notes, Markdown mirrors, and cached clipboard files remain intact, and background cloud polling is paused.",
  "devices.revokedHint": "To reconnect this desktop, create a pairing ticket from an active desktop and run:",
  "devices.toastRenamed": "Renamed device to {name}",
  "devices.toastCancelledTicket": "Cancelled unclaimed pairing ticket",
  "devices.toastRevoked": "Removed device {id}",

  // D13 Client Version Negotiation & Explicit Upgrade
  "sync.upgradeRequired": "Upgrade Required",
  "sync.upgradeRequiredTitle":
    "Client upgrade required — local notes remain intact; open Devices & Sync",
  "sync.updateAvailableBadge": "Update v{latest}",
  "sync.peekUpdateAvailable": "v{latest} available",
  "sync.peekMinRequired": "Requires >= v{min}",
  "alert.clientUpgradeRequired":
    "CLIENT_UPGRADE_REQUIRED: Cloud sync is paused until mynote is upgraded to >= v{min}. Local notes and clipboard archive remain intact.",
  "alert.clientUpgradeRequiredNoMin":
    "CLIENT_UPGRADE_REQUIRED: Cloud sync is paused until mynote is upgraded to a supported version. Local notes and clipboard archive remain intact.",
  "upgrade.copyCmd": "Copy Upgrade Command",
  "upgrade.copiedCmd": "Copied upgrade command",
  "devices.upgradeRequiredTitle": "Client Upgrade Required",
  "devices.upgradeRequiredBody":
    "Cloud sync is paused until mynote is upgraded to >= v{min}. All local notes, Markdown mirrors, cached clipboard files, and device credentials remain intact — sync resumes automatically after upgrading.",
  "devices.upgradeRequiredBodyNoMin":
    "Cloud sync is paused until mynote is upgraded to a supported version. All local notes, Markdown mirrors, cached clipboard files, and device credentials remain intact — sync resumes automatically after upgrading.",
  "devices.updateAvailableTitle": "Update Available (v{latest})",
  "devices.updateAvailableBody":
    "A newer release (v{latest}) is available. Run the explicit upgrade command in your terminal when convenient:",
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
  "app.title": "my-note",
  "pwa.title": "my-note — 移动端只读",
  "topbar.buffers": "笔记本",
  "topbar.buffersNav": "笔记本列表",
  "topbar.scrollTabsLeft": "向左滚动笔记本标签",
  "topbar.scrollTabsRight": "向右滚动笔记本标签",
  "topbar.newBlock": "新建块",
  "topbar.newBlockTitle": "插入新块 (Cmd/Ctrl+Enter)",
  "topbar.newBlockMenu": "选择新建块类型",
  "topbar.newBlockMarkdown": "Markdown 图文块",
  "topbar.newBlockMarkdownDesc": "支持离线预览与图表排版",
  "topbar.newBlockCode": "代码块",
  "topbar.newBlockCodeDesc": "语法高亮与源码分栏",
  "topbar.newBlockVault": "保险库加密块",
  "topbar.newBlockVaultDesc": "客户端加密与隐私遮罩",
  "topbar.find": "查找",
  "topbar.findTitle": "跨块查找与替换 (Cmd/Ctrl+F)",
  "topbar.vim": "Vim",
  "topbar.vimTitleOn": "Vim 键位已开启 — 点击关闭",
  "topbar.vimTitleOff": "开启 Vim 键位",
  "topbar.trashCount": "回收站 ({count})",
  "topbar.trashLabel": "回收站",
  "topbar.clipInbox": "剪贴板",
  "topbar.clipInboxTitle": "跨端剪贴板（最近 100 条） ({shortcut})",
  "topbar.shortcuts": "快捷键",
  "topbar.shortcutsTitle": "快捷键一览 ({shortcut})",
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
  "cmd.paletteWarm": "色温风格：纸墨暖调",
  "cmd.paletteQuartz": "色温风格：石英冷调",

  // Sync Status
  "sync.title": "设备与同步",
  "sync.synced": "已同步",
  "sync.syncedTitle": "已同步 — 打开设备与同步",
  "sync.syncing": "同步中…",
  "sync.offline": "离线",
  "sync.offlinePending": "离线 ({count})",
  "sync.conflict": "冲突",
  "sync.revoked": "已移除",
  "sync.revokedTitle": "设备访问已吊销 — 本地笔记完整保留；点击查看设备与同步",
  "sync.localOnly": "本地",
  "sync.localOnlyTitle": "仅本地模式 — 打开设备与同步",
  "sync.sessionExpired": "会话已过期",
  "sync.daemonDisconnected": "已断开",
  "sync.toastStatus": "同步状态：{state}",
  "sync.peekSeq": "水位 #{seq}",
  "sync.peekPending": "{count} 条待同步",
  "sync.peekOpenDevices": "点击打开「设备与同步」",

  // Vault Status & Modals
  "vault.setup": "初始化保险库",
  "vault.setupTitle": "设置保险库口令",
  "vault.locked": "保险库",
  "vault.lockedTitle": "保险库已锁定 — 点击解锁或修改密码",
  "vault.unlocked": "已解锁",
  "vault.unlockedTitle": "保险库已在内存中解锁 — 点击锁定或修改密码",
  "vault.badgeLocked": "保险库",
  "vault.badgeUnlocked": "保险库 · 已解锁",
  "vault.unlockAction": "解锁",
  "vault.tabUnlock": "解锁",
  "vault.tabChangePass": "修改密码",
  "vault.passLabel": "保险库密码",
  "vault.currentPassLabel": "当前密码",
  "vault.currentPassPlaceholder": "输入当前保险库密码",
  "vault.newPassLabel": "新密码",
  "vault.confirmPassLabel": "确认新密码",
  "vault.showPass": "显示密码",
  "vault.hidePass": "隐藏密码",
  "vault.changePassModalTitle": "修改保险库密码",
  "vault.changePassLockedNote":
    "验证当前保险库密码后即可设置新密码。密钥仅在浏览器 WASM 内存中重新封装，24 词恢复包保持不变。",
  "vault.updatingPass": "正在更新密码…",
  "vault.errCurrentRequired": "请输入当前保险库密码",
  "vault.initTitle": "初始化保险库",
  "vault.initNote":
    "设置保险库口令。密钥同时由 Argon2id（口令）与 24 词恢复公钥封装，解锁期间仅驻留浏览器 WASM 内存。",
  "vault.newPassPlaceholder": "新保险库密码（至少 8 位）",
  "vault.confirmPassPlaceholder": "确认保险库密码",
  "vault.initSubmit": "初始化并解锁",
  "vault.deriving": "正在派生 Argon2id 密钥…",
  "vault.unlockTitle": "解锁保险库",
  "vault.unlockNote": "密钥仅在浏览器 WASM 内存中解密，切换标签页或空闲 5 分钟后自动清零。",
  "vault.passPlaceholder": "输入保险库密码",
  "vault.unlockSubmit": "解锁保险库",
  "vault.unlocking": "正在解锁…",
  "vault.forgotBtn": "忘记密码？用 24 词恢复",
  "vault.recoverTitle": "使用 24 词恢复包解封保险库",
  "vault.recoverNote": "输入 24 个恢复助记词在本地解封保险库，并可选择重置密码。",
  "vault.wordsPlaceholder": "输入以空格分隔的 24 个 BIP39 恢复词…",
  "vault.optionalNewPass": "可选：设置新保险库密码（至少 8 位）",
  "vault.back": "返回",
  "vault.recoverSubmit": "恢复并解锁",
  "vault.unlockedModalTitle": "保险库已解锁",
  "vault.unlockedModalNote":
    "仅在浏览器 WASM 内存中解锁，本地守护进程永不接触密钥或明文。切后台或空闲 5 分钟自动锁定。",
  "vault.lockNowBtn": "立即锁定并清零内存",
  "vault.changePassSubtitle": "修改保险库密码",
  "vault.changeNewPassPlaceholder": "新密码（至少 8 位）",
  "vault.changeConfirmPlaceholder": "确认新密码",
  "vault.updatePassBtn": "更新密码",
  "vault.toastLocked": "保险库已锁定 — 密钥与明文已从内存擦除",
  "vault.toastInitOk": "保险库已初始化并在内存中解锁",
  "vault.toastUnlocked": "保险库已在浏览器内存中解锁",
  "vault.toastRecovered": "保险库已恢复并解锁",
  "vault.toastPassUpdated": "保险库密码已更新",
  "vault.errMinLen": "口令长度至少为 8 个字符",
  "vault.errNewMinLen": "新口令长度至少为 8 个字符",
  "vault.errMismatch": "两次输入的口令不一致",
  "vault.errNoRecoveryPk": "无法从本地守护进程获取恢复公钥",
  "vault.errLockedSave": "保险库已锁定 — 请解锁后再保存修改",
  "vault.errMissingMnw1": "缺少保险库块的密钥封装材料",
  "vault.errUnlockToFormat": "请解锁保险库以在浏览器 WASM 中格式化此块",
  "vault.errLocked": "保险库已锁定",
  "vault.errUnlockToRekey": "必须先解锁保险库才能轮换加密块密钥",
  "vault.toastRescuedAll": "已用新密钥挽救 {count} 条阻塞的保险库操作",
  "vault.toastRescuedPartial": "已挽救 {rescued}/{total} 条阻塞的保险库操作，仍有 {remaining} 条待处理",

  // Block Card & Editor
  "block.langAria": "块语言",
  "block.viewModeAria": "块视图模式",
  "block.modeSource": "源码",
  "block.modeSourceTitle": "源码视图 (Cmd/Ctrl+E)",
  "block.modePreview": "预览",
  "block.modePreviewTitle": "预览视图 (Cmd/Ctrl+E)",
  "block.modeSplit": "分栏",
  "block.modeSplitTitle": "源码与实时预览分栏",
  "block.format": "格式化",
  "block.formatTitle": "格式化当前块 (Cmd/Ctrl+Shift+F)",
  "block.formatWasmTitle": "仅在浏览器 WASM 内存中格式化（零网络外发）",
  "block.copy": "复制",
  "block.copyTitle": "复制整块内容 (Cmd/Ctrl+Shift+C)",
  "block.copyId": "ID",
  "block.copyIdTitle": "复制块 ID",
  "block.toastCopiedId": "已复制块 ID：{id}",
  "block.copyRich": "复制富文本",
  "block.copyRichTitle": "复制纯净语义 HTML + 纯文本",
  "block.more": "更多操作",
  "block.lock": "移入保险库",
  "block.lockTitle": "将块加密移入保险库",
  "block.toTier1": "移出保险库",
  "block.toTier1Title": "解除保险库锁定并转回普通块",
  "block.purgeHist": "清理旧历史",
  "block.purgeHistTitle": "安排历史旧密钥进入加密碎纸宽限期（至少 24 小时）",
  "block.history": "版本历史",
  "block.historyTitle": "查看版本历史与回退",
  "block.historyLockedTitle": "解锁保险库后查看历史",
  "block.moveUp": "上移",
  "block.moveUpTitle": "上移当前块 ({shortcut})",
  "block.moveDown": "下移",
  "block.moveDownTitle": "下移当前块 ({shortcut})",
  "block.prevBlockTitle": "切换到上一个块 ({shortcut})",
  "block.nextBlockTitle": "切换到下一个块 ({shortcut})",
  "block.newBelow": "在下方新建块",
  "block.newBelowTitle": "在下方新建块 (Cmd/Ctrl+Enter)",
  "block.addBelowStream": "添加块",
  "block.trash": "移入回收站",
  "block.trashTitle": "移入回收站",
  "block.dirtyUnsaved": "未保存",
  "block.dirtyConflict": "冲突（草稿已保留）",
  "block.dirtySaveFailed": "保存失败",
  "block.lockedCard": "保险库已锁定 · 解锁后查看",
  "block.lockedConcurrentNote": "存在待合并并发版本",
  "block.unreadableCard": "内容暂不可读（缺少密钥或解密失败）— 在密钥同步前保持只读保护。",
  "block.emptyStream": "当前笔记本暂无内容块。按 Cmd/Ctrl+Enter 开始记录。",
  "block.toastMerged": "已合并并发版本",
  "block.toastHeadMismatch": "检测到远端并发修改 — 本地草稿已保留，请选择覆盖或重载",
  "block.toastCannotFormatUnreadable": "无法格式化不可读的内容块",
  "block.toastResolveBeforeFormat": "请先解决并发冲突后再格式化",
  "block.toastFormattedWasm": "已在 WASM 中格式化 ({lang})",
  "block.toastFormatted": "已格式化 ({lang})",
  "block.toastCopied": "已复制块内容到剪贴板",
  "block.toastCopiedRich": "已复制纯净 HTML 与纯文本",
  "block.toastClipboardUnavailable": "剪贴板权限不可用",
  "block.toastMovedToTrash": "已移入回收站",
  "block.toastCannotDecryptSelected": "无法解密所选版本",
  "block.toastConflictResolvedT2": "保险库并发冲突已解决",
  "block.toastConflictResolved": "已保留所选版本并解决冲突",
  "block.toastResolveBeforeTaskToggle": "请先解决并发冲突后再勾选任务",

  // Conflicts & Mismatch
  "conflict.badge": "冲突 · {count} 个版本",
  "conflict.title": "存在 {count} 个并发版本 — 选择保留版本或在上方编辑后合并",
  "conflict.commitMerged": "提交合并文本",
  "conflict.displayed": "当前显示",
  "conflict.otherDevice": "其他设备",
  "conflict.keepVersion": "保留此版本",
  "conflict.keepShown": "保留当前",
  "conflict.useVersion": "采用此版本",
  "conflict.cannotKeepTitle": "无法保留不可读或未解封版本",
  "conflict.sealed": "已在保险库中封存",
  "conflict.unavailable": "暂不可读（缺少密钥或解密失败）",
  "mismatch.notice": "检测到远端并发修改 — 本地草稿已完整保留。",
  "mismatch.saveOver": "用本地草稿覆盖最新",
  "mismatch.discardReload": "放弃草稿并重载",

  // Find & Replace
  "find.placeholder": "在当前笔记本中查找…",
  "find.replacePlaceholder": "替换为…",
  "find.matches": "{count} 处匹配",
  "find.prev": "上一个",
  "find.next": "下一个",
  "find.replaceAll": "全部替换",
  "find.toastReplaced": "已替换 {count} 处",

  // Buffer Modal
  "buffer.modalTitle": "笔记本",
  "buffer.filterPlaceholder": "筛选或新建笔记本…",
  "buffer.emptyFilter": "没有匹配的笔记本。",
  "buffer.current": "当前",
  "buffer.newPlaceholder": "新笔记本名称…",
  "buffer.create": "新建",
  "buffer.createInline": "新建「{name}」",
  "buffer.blockCountOne": "1 块",
  "buffer.blockCount": "{count} 块",
  "buffer.rename": "重命名",
  "buffer.renamePrompt": "输入新笔记本名称：",
  "buffer.renameInputAria": "重命名笔记本",
  "buffer.moveUp": "上移",
  "buffer.moveDown": "下移",
  "buffer.moveLeft": "左移",
  "buffer.moveRight": "右移",
  "buffer.delete": "删除",
  "buffer.deleteLastDisabled": "无法删除最后一个笔记本",
  "buffer.singleBufferDisabled": "当前仅有一个笔记本",
  "buffer.cannotMoveLeft": "已在最左侧",
  "buffer.cannotMoveRight": "已在最右侧",
  "buffer.noActiveBuffer": "暂无当前笔记本",
  "buffer.contextMenuAria": "笔记本操作",
  "buffer.totalCountOne": "1 个笔记本",
  "buffer.totalCount": "{count} 个笔记本",
  "buffer.deleteDialogTitle": "将「{name}」移入回收站？",
  "buffer.deleteDialogBodyWithBlocks":
    "「{name}」及其 {count} 个内容块将移入回收站。内容块在永久碎纸前可于 30 天宽限期内恢复。",
  "buffer.deleteDialogBodyEmpty": "「{name}」暂无内容块，确认后将被移除。",
  "buffer.deleteDialogConfirm": "移入回收站",
  "buffer.toastDeleted": "已将「{name}」移入回收站",
  "buffer.toastRenamed": "已将笔记本重命名为「{name}」",
  "buffer.hintNavigate": "选择",
  "buffer.hintOpen": "打开",
  "buffer.hintReorder": "排序",
  "buffer.hintClose": "关闭",

  // Lock / Downgrade Modals
  "lockModal.title": "移入保险库",
  "lockModal.note":
    "正文将在浏览器 WASM 中使用全新保险库密钥重加密，旧密钥将进入至少 24 小时加密碎纸宽限期。",
  "lockModal.hintPlaceholder": '可选公开备注（如 "生产 AWS 根密钥"）— 锁定态下可见',
  "lockModal.confirm": "确认加密锁定",
  "lockModal.toastLocked": "块已移入保险库",
  "downgradeModal.title": "移出保险库",
  "downgradeModal.note": "解除保险库锁定后，本机 CLI 与本地工具将可读取此块。",
  "downgradeModal.shredOpt": "同时安排旧保险库密钥进入加密碎纸宽限期（至少 24 小时）",
  "downgradeModal.confirm": "确认移出",
  "downgradeModal.toastDowngraded": "已移出保险库",
  "common.cancel": "取消",

  // History & Trash Drawers
  "history.title": "版本历史",
  "history.titleWithBlock": "历史 · {lang}",
  "history.titleFallback": "版本历史",
  "history.loading": "正在加载历史…",
  "history.apiUnavailable": "历史记录接口不可用",
  "history.loadFailed": "加载块历史失败",
  "history.loadOpFailed": "加载历史版本内容失败",
  "history.missingTier2Blob": "历史保险库版本缺少密文或密钥封装",
  "history.missingTier2PredBlob": "前置版本缺少密文或密钥封装",
  "history.resolveBeforeRevert": "请先解决并发版本后再回退",
  "history.selectedUnavailable": "所选版本内容不可用",
  "history.toastReverted": "已将块回退到所选版本",
  "history.toastUndidActor": "已撤销 {actor} 批次改动",
  "history.undoActor": "撤销 {actor} 批次改动",
  "history.noPredecessor": "找不到早于「{actor}」的历史版本",
  "history.predUnavailable": "前置历史版本已碎纸或不可用",
  "history.conflictHint": "请先解决并发版本后再回退。",
  "history.empty": "暂无历史记录。",
  "history.errorPrefix": "错误：{msg}",
  "history.vaultVersionTitle": "保险库版本",
  "history.current": "当前",
  "history.shredded": "已碎纸",
  "history.meta": "属性",
  "history.inspecting": "查看中",
  "history.diffInspect": "对比查看",
  "history.loadingOp": "正在加载版本内容…",
  "history.diffTitle": "选中版本 → 当前",
  "history.revertBtn": "回退到此版本",
  "history.diffEmpty": "（空）",
  "history.rawDetails": "查看原始历史正文",
  "history.opCreate": "创建",
  "history.opUpdate": "编辑",
  "history.opLock": "加密",
  "history.opUnlock": "解密",
  "history.opSetMeta": "属性",
  "history.opDelete": "删除",
  "history.opRestore": "恢复",
  "history.opResolve": "合并",
  "history.actorHuman": "手动",
  "history.justNow": "刚刚",
  "history.minsAgo": "{count} 分钟前",
  "history.hoursAgo": "{count} 小时前",
  "history.daysAgo": "{count} 天前",

  "trash.title": "回收站",
  "trash.empty": "回收站为空。",
  "trash.confirmPending": "确认待碎纸 ({count})",
  "trash.expediteAll": "全部加速",
  "trash.expediteAllTitle": "将全部碎纸倒计时缩短至 24 小时最短宽限期",
  "trash.restore": "恢复",
  "trash.expedite": "加速碎纸",
  "trash.expediteTitle": "将碎纸倒计时缩短至 24 小时最短宽限期",
  "trash.lockedPreview": "已锁定保险库块",
  "trash.stateScheduled": "已排期",
  "trash.stateExpedited": "已加速",
  "trash.stateUnscheduled": "可恢复",
  "trash.statePendingConfirm": "待确认",
  "trash.stateExecuted": "已碎纸",
  "trash.shredEarliest": "最早碎纸 ≥ {time}",
  "trash.apiUnavailable": "回收站确认接口不可用",
  "trash.toastRestored": "已从回收站恢复块",
  "trash.toastPurgeScheduled": "当前版本已轮换密钥，旧历史密钥已进入碎纸宽限期（≥24h）",
  "trash.toastActionConfirmed": "已确认碎纸计划",

  "shred.titleExpedite": "确认加速加密碎纸",
  "shred.titlePending": "确认待处理批量碎纸",
  "shred.titlePurge": "确认清理历史版本",
  "shred.summaryAction": "操作：{action}",
  "shred.summaryBlocks": "目标块数：{count}",
  "shred.summaryKeys": "影响密钥数：{count}",
  "shred.summaryGrace": "宽限期：{hours} 小时（服务端强制至少 24 小时）",
  "shred.summaryEarliest": "当前最早碎纸时间：{iso}",
  "shred.warn":
    "服务端强制宽限期到期后，受影响的加密密钥将被永久擦除，对应密文不可再解密。执行前仍可随时恢复或取消。",
  "shred.confirmBtn": "确认碎纸计划",

  // Alerts
  "alert.secretNudge": "检测到疑似敏感凭据（{type}）粘贴到普通块 — 建议移入保险库加密保护。",
  "alert.lockBlock": "移入保险库",
  "alert.dismiss": "忽略",
  "alert.reviewTrash": "查看回收站",
  "alert.unlockRekey": "解锁保险库以重加密",
  "alert.keyMissing": "KEY_MISSING：活跃块缺少加密密钥 — 请运行 'mynote sync pull'，切勿删除数据。",
  "alert.authRequired": "AUTH_REQUIRED：本地守护进程会话已过期 — 请运行 'mynote open' 重新登录。",
  "alert.deviceRevoked": "DEVICE_REVOKED：当前桌面已从云端中继移除。本地笔记与剪贴板归档均完整保留，后台云轮询已自动熔断暂停。",
  "alert.clockSkew": "CLOCK_SKEW：检测到远端时钟偏差（{details}），所有版本均已安全保留。",
  "alert.recoveryDrillDue": "RECOVERY_DRILL_DUE：密钥环已轮换 — 请运行 'mynote recovery drill' 演练 24 词恢复包。",
  "alert.shredPendingConfirm":
    "待确认碎纸（{count} 项）：24 小时内碎纸数已达保护阈值，确认后才会开始 7 天宽限期倒计时。",
  "alert.needsVaultRekey":
    "NEEDS_VAULT_REKEY：离线保险库修改引用了待碎纸密钥 — 请解锁保险库以自动换钥重加密。",
  "alert.clipSecretBlocked":
    "CLIP_SECRET_BLOCKED：剪贴板自动监听拦截了疑似敏感凭据（{details}），未自动上传；如需发送请手动勾选「瞬态直推」。",

  // Markdown & Diagram Controls
  "md.blockedExtImg": "已拦截外链图片：",
  "md.blockedImg": "已拦截图片：",
  "md.piclistUploading": "正在上传图片至 PicList…",
  "md.piclistUploaded": "图片已上传至 PicList 图床",
  "md.piclistSvgBlocked": "SEC-09：禁止直接上传 SVG 图片，请转为 PNG/WebP 或使用 mermaid 代码块。",
  "md.piclistTooLarge": "图片超过 20\u00A0MiB 上传上限。",
  "md.piclistUploadFailed": "PicList 图片上传失败：{message}",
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
  "pwa.footerLabel": "",
  "pwa.unpair": "取消配对",
  "pwa.toastUnpaired": "已取消配对并清空本地缓存",
  "pwa.swUpdate": "发现新版本。",
  "pwa.swReload": "更新并重载",
  "pwa.revoked": "此设备已从桌面端移除，本地加密缓存已自动清空。请在桌面端生成新配对码并在下方扫码或粘贴。",
  "pwa.resetRepair": "重置并重新配对",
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

  // M4 Cross-Device Clipboard (Desktop & Mobile PWA)
  "clip.title": "剪贴板",
  "clip.resizeHandle": "调节剪贴板面板宽度",
  "clip.resizeHandleTitle": "拖动或按左右方向键调节剪贴板宽度（双击恢复默认宽度）",
  "clip.count": "{count} 条",
  "clip.empty": "暂无剪贴板条目。在上方输入文本或选择位图图片发送。",
  "clip.placeholder": "输入或粘贴文本 / 位图图片以跨端发送…",
  "clip.send": "发送",
  "clip.sending": "发送中…",
  "clip.pickImage": "图片",
  "clip.pickImageTitle": "发送 PNG、JPEG、WebP 或 GIF 图片（≤ 10\u00A0MiB）",
  "clip.ephemeral": "瞬态直推（仅在线桌面，零写库零 R2）",
  "clip.ephemeralShort": "瞬态",
  "clip.undo": "撤销覆写",
  "clip.undoTitle": "恢复上次覆写前的桌面剪贴板内容",
  "clip.clearAll": "清空全部",
  "clip.watchOff": "自动监听：关",
  "clip.watchOn": "自动监听：开",
  "clip.watchEnableTitle": "开启后台自动捕获本机复制的文本与位图图片",
  "clip.watchDisableTitle": "关闭后台自动捕获系统剪贴板",
  "clip.watchPause": "暂停监听",
  "clip.watchResume": "恢复监听",
  "clip.watchPauseShort": "暂停",
  "clip.watchResumeShort": "已暂停 · 恢复",
  "clip.watchPaused": "监听已暂停",
  "clip.watchActive": "监听运行中",
  "clip.watchModeInbox": "仅清单",
  "clip.watchModeAutoApply": "自动写入",
  "clip.watchModeInboxTitle": "对端自动复制仅收入清单，不覆盖本机当前剪贴板 — 点击切换为自动写入",
  "clip.watchModeAutoApplyTitle": "对端自动复制直接写入本机系统剪贴板 — 点击切换为仅收入清单",
  "clip.toastWatchEnabled": "已开启剪贴板自动监听",
  "clip.toastWatchDisabled": "已关闭剪贴板自动监听",
  "clip.toastWatchModeInbox": "接收模式已切换为：仅收入清单",
  "clip.toastWatchModeAutoApply": "接收模式已切换为：自动写入剪贴板",
  "alert.daemonUpdated": "本地 mynote 服务已升级至 v{version} — 刷新页面以加载新版界面。",
  "alert.refreshPage": "刷新页面",
  "shortcuts.modalTitle": "快捷键一览",
  "shortcuts.more": "快捷键",
  "shortcuts.groupBlocks": "块与编辑",
  "shortcuts.groupNavigation": "导航与面板",
  "shortcuts.groupVault": "保险库",
  "shortcuts.hintSwitchBlock": "切换块",
  "shortcuts.hintClipboard": "剪贴板",
  "shortcuts.hintBuffers": "笔记本",
  "shortcuts.hintFind": "查找",
  "shortcuts.itemNewBlock": "在下方新建块",
  "shortcuts.itemSwitchBlock": "切换到上 / 下一个块",
  "shortcuts.itemEdgeArrows": "在首行 / 末行跨块移动光标",
  "shortcuts.itemMoveBlock": "上移 / 下移当前块",
  "shortcuts.itemFocusLang": "切换当前块语言",
  "shortcuts.itemToggleMarkdown": "切换 Markdown 源码 / 预览",
  "shortcuts.itemFormatBlock": "格式化当前块",
  "shortcuts.itemCopyBlock": "复制当前块",
  "shortcuts.itemSwitchBuffer": "切换或新建笔记本",
  "shortcuts.itemFind": "跨块查找与替换",
  "shortcuts.itemToggleClip": "打开 / 关闭剪贴板",
  "shortcuts.itemShowShortcuts": "打开快捷键一览",
  "shortcuts.itemClose": "关闭抽屉或弹窗",
  "shortcuts.itemLockVault": "锁定当前块或打开保险库",
  "clip.filterAll": "全部",
  "clip.filterText": "文本",
  "clip.filterImage": "图片",
  "clip.kindText": "文本",
  "clip.kindImage": "图片",
  "clip.sourceAuto": "自动",
  "clip.apply": "复制",
  "clip.applyTitle": "写入本机系统剪贴板",
  "clip.preview": "大图",
  "clip.saveAs": "另存为",
  "clip.promote": "转为笔记",
  "clip.promoteTitle": "将文本条目转存为正式笔记块",
  "clip.delete": "删除",
  "clip.previewModalTitle": "剪贴板原图预览",
  "clip.loadingPreview": "正在加载原图…",
  "clip.errSvgRejected": "出于防 XSS 安全要求，禁止将 SVG（image/svg+xml）作为图片发送；请以纯文本同步 SVG 源码。",
  "clip.errUnsupportedMime": "不支持的图片格式（{mime}），仅允许 PNG、JPEG、WebP、GIF 位图。",
  "clip.errTooLarge": "剪贴板条目超过 10\u00A0MiB 上限。",
  "clip.errEmpty": "剪贴板内容为空。",
  "clip.errEphemeralTooLarge": "瞬态直推文本超过 256\u00A0KiB 上限。",
  "clip.errApiUnavailable": "当前守护进程未提供剪贴板接口。",
  "clip.errNoKey": "尚未同步剪贴板密钥（ClipKey）— 请点击同步或在桌面发送一次剪贴板。",
  "clip.errReadOnlyScope":
    "当前为只读权限。如需从手机发送或删除剪贴板，请在桌面执行 'mynote device add --name iPhone --scope read+clip' 重新配对。",
  "clip.errIntegrity": "剪贴板大对象完整性校验（SHA-256）失败。",
  "clip.toastSent": "已发送到跨端剪贴板",
  "clip.toastSentEphemeral": "已瞬态直推至 {count} 台在线桌面",
  "clip.toastApplied": "已写入桌面系统剪贴板",
  "clip.toastPromoted": "已转存为笔记块",
  "clip.toastUndone": "已恢复上一条桌面剪贴板",
  "clip.toastDeleted": "已删除剪贴板条目",
  "clip.toastCleared": "已清空剪贴板历史",
  "clip.toastWatchPaused": "已暂停剪贴板自动监听",
  "clip.toastWatchResumed": "已恢复剪贴板自动监听",
  "clip.toastImageCopied": "已复制 PNG 图片到剪贴板",
  "clip.toastShareSent": "已加密并发送分享内容到剪贴板",
  "clip.searchPlaceholder": "搜索剪贴板…",
  "clip.loadMore": "加载更早条目",
  "clip.loadingMore": "加载中…",
  "clip.storageLocal": "本机 {count} 条 · {bytes}",
  "clip.storageCloud": "云端 {used} / {limit}（{items}/{max}）",
  "clip.quotaWarn": "云端剪贴板容量已超 80%，建议及时清理云端旧图。",
  "clip.quotaFull":
    "云端剪贴板已达 5\u00A0GiB 硬上限（文本仍可同步）；请先清理云端旧图再上传新图片。",
  "clip.cleanup": "清理",
  "clip.cleanupScopeLocal": "仅清理本机归档",
  "clip.cleanupScopeCloud": "仅清理云端缓冲（保留本机归档）",
  "clip.cleanupScopeAll": "本机与云端双端",
  "clip.cleanupRule30d": "30 天前",
  "clip.cleanupRule7d": "7 天前",
  "clip.cleanupRuleKeep200": "仅保留最新 200 条",
  "clip.cleanupRuleImages": "仅清理图片",
  "clip.cleanupRuleAll": "清空所选范围内全部",
  "clip.cleanupPreview": "预览",
  "clip.cleanupExecute": "确认清理",
  "clip.cleanupPreviewResult": "将删除 {count} 条，预计释放 {bytes}",
  "clip.cleanupPreviewNone": "没有符合条件的条目。",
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

  // M5 Command Palette & Plugins
  "topbar.commands": "命令",
  "topbar.commandsTitle": "命令面板与插件 ({shortcut})",
  "topbar.plugins": "插件",
  "topbar.pluginsTitle": "已安装插件、使用说明与配置",
  "shortcuts.itemCommandPalette": "打开命令面板与插件",
  "shortcuts.itemPlugins": "打开插件管理与开发指南",
  "cmd.modalTitle": "命令面板",
  "cmd.filterPlaceholder": "搜索命令或插件操作…",
  "cmd.emptyFilter": "没有匹配的命令或插件。",
  "cmd.groupPlugins": "插件",
  "cmd.groupBuiltIn": "内置命令",
  "cmd.managePlugins": "插件管理 ({count})",
  "cmd.requiresLang": "需 {lang} 块",
  "cmd.badgeTier2": "保险库安全",
  "cmd.badgeExec": "本机进程",
  "cmd.badgeSlotTransform": "转换",
  "cmd.badgeSlotCommand": "命令",
  "cmd.badgeSlotInspector": "检视",
  "cmd.hintRun": "执行",
  "cmd.prevBuffer": "切换到上一个笔记本",
  "cmd.nextBuffer": "切换到下一个笔记本",
  "cmd.renameBuffer": "重命名当前笔记本",
  "cmd.moveBufferLeft": "将当前笔记本左移",
  "cmd.moveBufferRight": "将当前笔记本右移",
  "cmd.deleteBuffer": "删除当前笔记本",
  "cmd.lockedUnsupported": "保险库块不可用",
  "cmd.unlockVaultFirst": "需先解锁保险库",
  "plugin.menuSection": "插件",
  "plugin.submenu": "插件",
  "plugin.submenuTitle": "插件命令与管理",
  "plugin.manageMenu": "管理插件…",
  "plugin.clearGutter": "清除行尾标注",
  "plugin.gutterCopied": "已复制行尾标注结果",
  "plugin.gutterCopyTitle": "点击复制：{value}",
  "plugin.toastReplaced": "已应用 {plugin}",
  "plugin.toastInserted": "已插入来自 {plugin} 的新块",
  "plugin.viewCopyJson": "复制 JSON",
  "plugin.viewCopiedJson": "已复制 JSON",
  "plugin.viewEmptyTable": "空表格",
  "plugin.viewEmptyKv": "无键值条目",
  "plugin.errResolveConflictFirst": "请先解决并发冲突后再运行修改类插件",
  "plugin.errNoActiveBlock": "请先选中可编辑的内容块",
  "plugin.errUnlockForPlugin": "请先解锁保险库再运行此块的 WASM 插件",
  "plugin.errNotTier2Capable": "插件「{plugin}」无权访问保险库加密块",

  // Plugins Manager & Developer Guide Modal
  "plugins.title": "插件",
  "plugins.countChip": "已安装 {count} 个",
  "plugins.tabInstalled": "已安装插件",
  "plugins.tabGuide": "安装与开发指南",
  "plugins.refresh": "刷新",
  "plugins.copyDir": "复制目录",
  "plugins.copiedPath": "已复制插件目录路径",
  "plugins.copiedCmd": "已复制 CLI 命令",
  "plugins.emptyTitle": "尚未安装任何插件",
  "plugins.emptyBody": "可将官方或自研插件放入本机插件目录，或执行 'mynote ext install <目录>' 安装。",
  "plugins.diagHeading": "清单加载异常（{count}）",
  "plugins.diagUninstallBroken": "移除异常目录",
  "plugins.runtimeWasmTier2": "WASM · 保险库可用",
  "plugins.runtimeWasmTier1": "WASM · 仅普通块",
  "plugins.runtimeExec": "本机进程 · 仅普通块",
  "plugins.tier2Note": "零导入 WASM 沙箱：解锁态保险库块在浏览器独立 Web Worker 内纯内存运行，守护进程永不接触明文。",
  "plugins.tier1Note": "本机子进程运行：对加密保险库块硬拒执行（423 BLOCK_LOCKED）；敏感凭据仅存于系统凭据库。",
  "plugins.metaVersion": "v{version}",
  "plugins.metaWasmSize": "体积 {size}",
  "plugins.metaScopes": "权限：{scopes}",
  "plugins.metaReactorStats": "后台触发：{runs} 次",
  "plugins.sectionStoryboard": "工作流动态演示",
  "plugins.animPlay": "播放流程动画",
  "plugins.animPause": "暂停流程动画",
  "plugins.sectionScenarios": "典型使用场景与一键体验",
  "plugins.trySample": "插入示例块",
  "plugins.tryAndRun": "插入并试跑",
  "plugins.toastSampleInserted": "已在当前笔记本插入「{title}」示例块",
  "plugins.sectionUsage": "使用方式与能力列表",
  "plugins.howToHint": "可通过 Cmd/Ctrl+K 命令面板、内容块右上角「···」菜单触发，或在下方直接点击运行。",
  "plugins.slotTransform": "转换（Transform · 原地替换块正文）",
  "plugins.slotCommand": "命令（Command · 新建块、通知或声明式视图）",
  "plugins.slotInspector": "检视（Inspector · 行尾计算标注或只读检视窗）",
  "plugins.slotReactor": "后台响应（Reactor · 监听事件自动运行）",
  "plugins.anyLang": "任意语言",
  "plugins.eventsLabel": "订阅事件：{events}",
  "plugins.runNow": "运行",
  "plugins.copyCli": "复制 CLI",
  "plugins.noDescription": "该插件未在 plugin.toml 中提供说明。",
  "plugins.sectionOptions": "参数配置与系统凭据",
  "plugins.optionsEmpty": "该插件无需额外配置参数，开箱即用。",
  "plugins.optionsLoading": "正在读取配置…",
  "plugins.secretConfigured": "已存入系统凭据库",
  "plugins.secretUnset": "未配置",
  "plugins.secretPlaceholderSet": "输入新密钥以覆盖已存凭据…",
  "plugins.secretPlaceholderUnset": "输入密钥（安全存入系统 Keychain / 凭据库，永不回显）…",
  "plugins.clearSecret": "清除",
  "plugins.resetDefault": "恢复默认",
  "plugins.saveOptions": "保存配置",
  "plugins.savingOptions": "保存中…",
  "plugins.toastOptionsSaved": "已保存「{name}」配置",
  "plugins.toastSecretCleared": "已从系统凭据库清除「{key}」",
  "plugins.sectionDanger": "卸载插件",
  "plugins.uninstallHint": "从本机移除 ~/.config/mynote/plugins/{id} 目录（插件仅本地安装，永不经云端同步分发）。",
  "plugins.uninstallBtn": "卸载此插件",
  "plugins.uninstallPurgeLabel": "同时清除已保存的配置项与系统凭据库密钥",
  "plugins.uninstallConfirm": "确认卸载",
  "plugins.uninstallCancel": "取消",
  "plugins.toastUninstalled": "已卸载插件「{id}」",
  "plugins.guideInstallTitle": "1. 安装、查看与卸载插件",
  "plugins.guideInstallBody": "出于端到端零信任边界，插件仅在本机目录加载，绝不经云端自动下发。将插件文件夹放入本机插件目录，或使用 CLI 管理：",
  "plugins.guideUseTitle": "2. 已安装插件的三种使用方式",
  "plugins.guideUseBody": "1）按 Cmd/Ctrl+K 打开命令面板，直接搜索并执行任意插件的转换、命令或检视动作。\n2）点击任意内容块右上角「···」菜单，直接调用匹配当前块语言（如 json、sql、http、calc）的插件动作。\n3）含 Reactor 槽位的插件（如 clip-inbox、agent-board）会在后台自动响应 block.saved 或 clip.received 事件。",
  "plugins.guideExecTitle": "3. 开发跨平台本机进程插件（Python / Node / 原生二进制）",
  "plugins.guideExecBody": "在 <plugins_dir>/<id>/ 下创建 plugin.toml 与脚本（从 stdin 读取单行 JSON 请求，向 stdout 输出单行 PluginResult JSON，零外部依赖）：",
  "plugins.guideWasmTitle": "4. 开发支持保险库块的零导入 WASM 插件",
  "plugins.guideWasmBody": "将 #![no_std] Rust 编译为 wasm32-unknown-unknown（0 宿主导入，仅导出 memory、mynote_abi_version -> 1、mynote_alloc、mynote_invoke -> (ptr<<32)|len），在 plugin.toml 中设置 tier2_capable = true 即可在浏览器隔离 Worker 中处理已解锁保险库块。",

  // M6 Devices & Sync Modal
  "devices.title": "设备与同步",
  "devices.cmdTitle": "设备与同步",
  "devices.openBtn": "设备与同步",
  "devices.syncNow": "立即同步",
  "devices.syncing": "同步中…",
  "devices.addBtn": "添加设备",
  "devices.loading": "正在加载设备列表…",
  "devices.thisDevice": "当前设备",
  "devices.online": "在线",
  "devices.offline": "离线",
  "devices.statusActive": "已激活",
  "devices.statusPending": "待认领",
  "devices.statusRevoked": "已吊销",
  "devices.revokedSection": "已移除设备（{count}）",
  "devices.scopeReadWrite": "桌面端 · 读写同步",
  "devices.scopeReadClip": "手机 PWA · 只读笔记 + 剪贴板",
  "devices.scopeRead": "手机 PWA · 仅只读笔记",
  "devices.scopeClipWrite": "快捷指令 · 仅发送剪贴板",
  "devices.quotaDevices": "活跃设备",
  "devices.quotaOps": "笔记日志",
  "devices.quotaClip": "云端剪贴板",
  "devices.unlimited": "不限",
  "devices.rename": "重命名",
  "devices.save": "保存",
  "devices.refreshKeys": "刷新密钥",
  "devices.cancelTicket": "取消票据",
  "devices.revoke": "移除",
  "devices.addPanelTitle": "配对新设备",
  "devices.refreshPanelTitle": "刷新设备密钥",
  "devices.nameLabel": "设备名称",
  "devices.namePlaceholder": "例如：iPhone 16、主力 MacBook、Omarchy",
  "devices.scopeLabel": "权限范围",
  "devices.generateQr": "生成配对二维码",
  "devices.generatingQr": "生成中…",
  "devices.qrInstruction": "请在 10 分钟内使用手机 PWA 扫码，或在目标桌面运行 'mynote device claim'。",
  "devices.copyCode": "复制配对码",
  "devices.copiedCode": "已复制配对码",
  "devices.done": "完成",
  "devices.expiresAt": "有效期至 {time}",
  "devices.revokeTitle": "移除设备（{name}）",
  "devices.revokeReasonLabel": "移除原因",
  "devices.reasonRetire": "正常退役或重新配对本人设备",
  "devices.reasonRetireHint": "立即吊销云端访问令牌，无需轮换空间密钥。",
  "devices.reasonLost": "设备遗失、被盗或不再受信任",
  "devices.reasonLostHint": "立即吊销令牌，并给出密钥轮换命令以阻断后续新内容解密。",
  "devices.confirmSelfLabel": "确认移除当前这台桌面设备（已存在另一台活跃读写桌面）",
  "devices.reviewRevoke": "继续确认",
  "devices.confirmRevoke": "确认移除设备",
  "devices.confirmSummaryLabel": "二次确认已就绪（60 秒单次会话令牌）：",
  "devices.followupTitle": "后续安全加固建议",
  "devices.followupKeyring": "轮换笔记同步主密钥代际，防止已移除设备解密后续新增内容：",
  "devices.followupClip": "轮换剪贴板密钥并清空云端剪贴板缓存：",
  "devices.unconfiguredTitle": "仅本地模式",
  "devices.unconfiguredBody": "当前笔记安全保存在本机。可通过邀请码创建独立云空间、输入配对码加入已有空间，或凭 24 词与空间定位符恢复：",
  "devices.spaceTabCreate": "邀请码创建空间",
  "devices.spaceTabClaim": "配对码加入空间",
  "devices.spaceTabRecover": "24 词恢复空间",
  "devices.spaceInviteLabel": "空间邀请码",
  "devices.spaceInvitePlaceholder": "mynote-invite:v1:...",
  "devices.spaceCreateHint": "使用建库时持久化的非机密空间所有者公钥绑定当前本地库（含已写离线笔记），无需重新输入 24 个助记词。",
  "devices.spaceCreateSubmit": "创建空间并开始同步",
  "devices.spaceCreating": "正在创建空间…",
  "devices.spaceClaimLabel": "桌面读写配对码",
  "devices.spaceClaimPlaceholder": "mynote-pair:v1:...",
  "devices.spaceClaimHint": "请在已激活桌面生成「桌面端 · 读写同步」配对码。切换前将自动生成 pre-join 本地备份。",
  "devices.spaceClaimSubmit": "加入空间",
  "devices.spaceClaiming": "正在加入空间…",
  "devices.spaceLocatorLabel": "空间定位符",
  "devices.spaceLocatorPlaceholder": "mynote-space:v1:...",
  "devices.spaceWordsLabel": "24 词恢复助记词",
  "devices.spaceWordsPlaceholder": "输入以空格分隔的 24 个 BIP-39 助记词…",
  "devices.spaceRevokeExisting": "同时吊销该空间内此前注册的全部旧设备",
  "devices.spaceRecoverSubmit": "恢复空间",
  "devices.spaceRecovering": "正在恢复空间…",
  "devices.spaceDirtyWarning": "本机已包含用户笔记，加入或恢复其他空间已被拦截以防覆盖本地笔记。若要上传当前笔记请切换到「邀请码创建空间」，或使用全新 --data-dir 启动。",
  "devices.spaceLocatorCardTitle": "请妥善备份空间定位符",
  "devices.spaceLocatorCardBody": "此定位符不含密钥，请与 24 词恢复助记词一并离线保存；全部设备遗失时需同时使用二者恢复云端空间：",
  "devices.spaceRecoveryCardTitle": "请立即离线抄录 24 词恢复包与空间定位符",
  "devices.spaceRecoveryWordsNotice": "这 24 个恢复助记词仅在本次新建库时显示一次，永不落盘。请立即离线抄录保存，全部设备遗失时必须凭此恢复：",
  "devices.copyRecoveryWords": "复制 24 词",
  "devices.copiedRecoveryWords": "已复制 24 词恢复助记词",
  "devices.copyLocator": "复制定位符",
  "devices.copiedLocator": "已复制空间定位符",
  "devices.cliToggle": "终端 CLI 命令参考",
  "devices.toastSpaceCreated": "已创建并同步空间 {id}",
  "devices.toastSpaceJoined": "已加入空间 {id}",
  "devices.toastSpaceRecovered": "已恢复空间 {id}",
  "devices.revokedTitle": "设备云端令牌已吊销",
  "devices.revokedBody": "当前桌面的同步令牌已在云端吊销。本机 SQLite 笔记、Markdown 镜像与剪贴板本地归档均完整保留，后台云轮询已自动熔断停止。",
  "devices.revokedHint": "如需恢复此桌面同步，请在另一台活跃桌面生成配对码后执行：",
  "devices.toastRenamed": "已重命名为 {name}",
  "devices.toastCancelledTicket": "已取消未认领配对票据",
  "devices.toastRevoked": "已移除设备 {id}",

  // D13 Client Version Negotiation & Explicit Upgrade
  "sync.upgradeRequired": "需升级客户端",
  "sync.upgradeRequiredTitle": "需升级客户端 — 本地笔记完整保留；点击查看设备与同步",
  "sync.updateAvailableBadge": "可更新 v{latest}",
  "sync.peekUpdateAvailable": "发现新版本 v{latest}",
  "sync.peekMinRequired": "需升级至 >= v{min}",
  "alert.clientUpgradeRequired":
    "CLIENT_UPGRADE_REQUIRED：云端同步已暂停，直至升级至 >= v{min}；本机笔记与剪贴板归档均完整保留。",
  "alert.clientUpgradeRequiredNoMin":
    "CLIENT_UPGRADE_REQUIRED：云端同步已暂停，请升级至受支持的客户端版本；本机笔记与剪贴板归档均完整保留。",
  "upgrade.copyCmd": "复制升级命令",
  "upgrade.copiedCmd": "已复制升级命令",
  "devices.upgradeRequiredTitle": "需升级客户端以恢复同步",
  "devices.upgradeRequiredBody":
    "云端同步已暂停，直至 mynote 升级至 >= v{min}。本机全部笔记、Markdown 镜像、剪贴板本地归档与设备凭据均完整保留，升级重启后自动恢复同步。",
  "devices.upgradeRequiredBodyNoMin":
    "云端同步已暂停，请将 mynote 升级至受支持的新版本。本机全部笔记、Markdown 镜像、剪贴板本地归档与设备凭据均完整保留，升级重启后自动恢复同步。",
  "devices.updateAvailableTitle": "发现新版本（v{latest}）",
  "devices.updateAvailableBody":
    "检测到可用新版本 v{latest}，可在终端显式执行以下命令校验升级：",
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

function applyLocaleToDocument(locale: Locale, titleKey?: "app.title" | "pwa.title"): void {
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

export function syncDocumentLocale(titleKey?: "app.title" | "pwa.title"): Locale {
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

export function formatOpTypeLabel(opType: string): string {
  switch (opType.toUpperCase()) {
    case "CREATE":
      return t("history.opCreate");
    case "UPDATE":
      return t("history.opUpdate");
    case "LOCK":
      return t("history.opLock");
    case "UNLOCK":
      return t("history.opUnlock");
    case "SET_META":
      return t("history.opSetMeta");
    case "DELETE":
      return t("history.opDelete");
    case "RESTORE":
      return t("history.opRestore");
    case "RESOLVE":
      return t("history.opResolve");
    default:
      return opType;
  }
}

export function formatActorLabel(actor: string): string {
  if (!actor || actor === "human") {
    return t("history.actorHuman");
  }
  return actor;
}

export function formatShredStateLabel(state: string): string {
  switch (state) {
    case "scheduled":
      return t("trash.stateScheduled");
    case "expedited":
      return t("trash.stateExpedited");
    case "unscheduled":
      return t("trash.stateUnscheduled");
    case "pending_confirm":
      return t("trash.statePendingConfirm");
    case "executed":
      return t("trash.stateExecuted");
    default:
      return state;
  }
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
