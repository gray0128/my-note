# iOS Shortcuts and Scriptable setup

Push text or compressed bitmap images from iOS Share Sheet, Action Button, Control Center, or Back Tap via a one-way `clip-write` token in iOS Keychain (`mynote.clip.credentials.v1`).

> For lossless images above `1.5 MiB` (up to `10 MiB`), use the Mobile PWA **Clipboard** tab to avoid iOS Shortcut Jetsam limits. Share SVG as plain text (`image/svg+xml` is rejected).

## Step 1. Issue a `clip-write` pairing code (interactive TTY)

```bash
mynote device add --name iPhoneShortcuts --scope clip-write
```

Copy the single-use `mynote-pair:v1:...` code (expires in 10 minutes; `--json`/`--jsonl` are refused).

## Step 2. Save credentials in Scriptable Keychain

1. In **Scriptable**, create `mynote-clip-push` and paste [`mynote-clip-push.js`](./mynote-clip-push.js).
2. Run it with the pairing code on your clipboard and tap **从剪贴板读取并保存** (or paste into the input box and tap **使用输入框内容保存**). Saving `mynote-pair:v1:...` auto-clears the clipboard; manual raw JSON paste is not auto-cleared.

## Step 3. Build and install Shortcuts (macOS)

```bash
python3 deploy/ios-shortcuts/build-shortcuts.py
```

AirDrop `deploy/ios-shortcuts/dist/发送到 MyNote.shortcut` (Share Sheet) and `推送剪贴板到 MyNote.shortcut` (Action Button / Control Center) to your iPhone.

> **Manual Shortcut trap**: Never branch on **Get Images from Input** (`从输入获取图像`) or **Get Details of Images** (Content Graph renders plain text into PDF/JPEG). Branch on **Get Type** (`获取类型`) + **Match Text** via [`build-shortcuts.py`](./build-shortcuts.py), resize to `1920` px JPEG (`80%`, metadata off), and pass non-images as `WFTextTokenString` with **Show When Run** off.

## Lost device rotation (interactive TTY)

```bash
mynote device ls
mynote device revoke <device_id>
mynote clip rotate-key          # wipes cloud only; add --wipe-local for desktop archive
```
