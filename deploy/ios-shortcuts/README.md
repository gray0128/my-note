# iOS Shortcuts and Scriptable setup

Push text or compressed bitmap images from iOS Share Sheet, Action Button, Control Center, or Back Tap to your `my-note` clipboard using a one-way `clip-write` token stored in iOS Keychain (`mynote.clip.credentials.v1`).

> For lossless images above `1.5 MiB` (up to `10 MiB`), use the installed Mobile PWA **Clipboard** tab to avoid iOS Shortcut extension Jetsam memory limits. Share SVG files as plain text because `image/svg+xml` is rejected as an image format.

## Step 1. Issue a `clip-write` pairing code on desktop

```bash
mynote device add --name iPhoneShortcuts --scope clip-write
```

Copy the single-use `mynote-pair:v1:...` code (expires in 10 minutes).

## Step 2. Save credentials in Scriptable Keychain

1. Install **Scriptable** from the iOS App Store, create a script named `mynote-clip-push`, and paste [`mynote-clip-push.js`](./mynote-clip-push.js).
2. Run `mynote-clip-push` once inside Scriptable, paste the `mynote-pair:v1:...` code, tap **Save to Keychain**, and clear your iOS clipboard.

## Step 3. Build and install the Shortcuts

On macOS, build and sign both `.shortcut` bundles with [`build-shortcuts.py`](./build-shortcuts.py):

```bash
python3 deploy/ios-shortcuts/build-shortcuts.py
```

AirDrop `deploy/ios-shortcuts/dist/发送到 MyNote.shortcut` (Share Sheet) and `推送剪贴板到 MyNote.shortcut` (Action Button or Control Center) to your iPhone.

> **Manual Shortcut trap**: Never use **Get Images from Input** (`从输入获取图像`) or **Get Details of Images** to branch on image inputs. Apple's Content Graph renders plain text into a US Letter PDF/JPEG page, causing every text share to match as an image. Branch on **Get Type** (`获取类型`) + **Match Text** using the localized pattern in [`build-shortcuts.py`](./build-shortcuts.py), resize images to `1920` px JPEG (`80%`, metadata off), and pass non-images as text (`WFTextTokenString`) to Scriptable `mynote-clip-push` with **Show When Run** disabled.

## Lost device rotation

```bash
mynote device ls
mynote device revoke <device_id>
mynote clip rotate-key
```
