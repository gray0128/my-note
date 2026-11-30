# iOS Shortcuts + Scriptable Setup (`my-note` M4a Clipboard)

Send text or compressed images from iOS Share Sheet, Action Button, Control Center, or Back Tap directly into your desktop `my-note` clipboard with end-to-end `MNC1` (`XChaCha20-Poly1305`) encryption and zero plaintext exposed to Cloudflare.

## Security Model

- Uses a **`clip-write`** one-way token: cannot read notes, keys, or clipboard history (`GET /v1/clip*` and all note endpoints return `403`).
- The pairing ticket for `clip-write` carries **only** `{ sync_url, device_id, device_token, clip_kid, clip_key }` — never `SMK` or `VKEK`.
- Credentials are stored strictly in Scriptable's native **iOS Keychain** (`mynote.clip.credentials.v1`), never hardcoded in shareable Shortcut files.
- Bitmap image MIME whitelist (`image/png`, `image/jpeg`, `image/webp`, `image/gif`): **`image/svg+xml` is strictly rejected** (share SVG source as plain text).
- Binary image uploads stream raw `MNC1` bytes via `PUT /v1/clip/blob` with zero Base64 body inflation.

> **Lossless Large Images (`> 1.5 MiB`, up to `10 MiB`)**: Use the installed Mobile PWA's **Clipboard** tab (`mynote-wasm` Rust WASM speed) to avoid iOS Shortcut extension Jetsam memory limits.

---

## Step 1: Issue a `clip-write` Pairing Code on Desktop

```bash
mynote device add --name iPhoneShortcuts --scope clip-write
```

Copy the printed `mynote-pair:v1:...` code (expires in 10 minutes, single-use).

## Step 2: Install Scriptable & Import Keychain Credentials

1. Install **Scriptable** from the iOS App Store.
2. Create a new script named `mynote-clip-push` and paste the full contents of [`mynote-clip-push.js`](./mynote-clip-push.js).
3. Run the script once inside Scriptable:
   - Paste the `mynote-pair:v1:...` pairing code (or raw credentials JSON).
   - Tap **Save to Keychain**. Scriptable claims the single-use ticket, decrypts `ClipKey`, and stores credentials in iOS Keychain.
4. Clear the pairing code from your iOS clipboard.

## Step 3: Install or Wire iOS Shortcuts

### One-Command Signed `.shortcut` Package Builder (macOS)

On macOS, run [`build-shortcuts.py`](./build-shortcuts.py) to compile and sign both `.shortcut` packages via Apple's `/usr/bin/shortcuts sign`:

```bash
python3 deploy/ios-shortcuts/build-shortcuts.py
```

This generates two signed files under `deploy/ios-shortcuts/dist/` (gitignored because signed bundles embed your Apple ID certificate chain):
- `发送到 MyNote.shortcut` (Share Sheet)
- `推送剪贴板到 MyNote.shortcut` (Action Button / Control Center / Back Tap)

AirDrop both `.shortcut` files to your iPhone (or double-click on Mac to sync via iCloud Shortcuts).

### Manual Setup Reference

> **Important**: Do **not** use **Get Images from Input** (`从输入获取图像`) or **Get Details of Images** to detect images. Apple's Content Graph converts plain text and rich text into a US Letter PDF page and renders it as a JPEG image, which makes an image check match every text input. Inspect the item's native type first with **Get Type** (`获取类型`) and **Match Text** (`匹配文本`).

#### A. Share Sheet (Text and Pre-Compressed Images, Zero "Allow Paste" Prompt)

1. Open Apple **Shortcuts**, create a new shortcut, and enable **Show in Share Sheet** for **Text**, **Rich Text**, **URLs**, **Images**, **Photo Media**, and **Files**.
2. Add **Get Type** (`获取类型`) on **Shortcut Input**.
3. Add **Match Text** (`匹配文本`) on **Type** with **Case Sensitive** disabled and pattern `^(?:Image|Photo Media|Photo|Photos App Media|图像|照片媒体|照片|照片App媒体|影像|相片媒體|相片|「相片」App媒體|照片媒體|照片App媒體|画像|写真メディア|写真|写真アプリメディア)(?:\r?\n(?:Image|Photo Media|Photo|Photos App Media|图像|照片媒体|照片|照片App媒体|影像|相片媒體|相片|「相片」App媒體|照片媒體|照片App媒體|画像|写真メディア|写真|写真アプリメディア))*$` (or generate the full 44-locale Shortcut via [`build-shortcuts.py`](./build-shortcuts.py)).
4. Add **If** **Matches** *has any value*:
   - **Resize Image** on **Shortcut Input**: Longest Edge `1920` px.
   - **Convert Image** on **Resized Image**: Format `JPEG`, Quality `80%`, disable **Preserve Metadata**.
   - **Run Script** (`Scriptable`, script `mynote-clip-push`) with **Parameter** set to **Converted Image** and **Show When Run** disabled.
5. In **Otherwise** (Text, Rich Text, or URL):
   - **Run Script** (`Scriptable`, script `mynote-clip-push`) with **Parameter** set to **Shortcut Input** as text (`WFTextTokenString`, so Rich Text and URLs pass as UTF-8 text instead of temporary `.rtf` files) and **Show When Run** disabled.
6. Optionally add **Show Notification** displaying **If Result**.

#### B. Action Button or Control Center (Send Current Clipboard)

1. Create a shortcut that starts with **Get Clipboard**.
2. Run **Get Type** (`获取类型`) on **Clipboard**, then **Match Text** (`匹配文本`) with the image type pattern above.
3. Add **If** **Matches** *has any value*: run **Resize Image** (`1920` px) on **Clipboard**, **Convert Image** (`JPEG`, `80%`, metadata off), and **Run Script** (`mynote-clip-push`, **Parameter** set to **Converted Image**).
4. In **Otherwise**: run **Run Script** (`mynote-clip-push`, **Parameter** set to **Clipboard** as text).
5. Bind the shortcut to **Action Button**, **Control Center**, or **Back Tap**.

## Revoking or Rotating Keys

If the iPhone is lost or compromised:

```bash
mynote device ls
mynote device revoke <device_id>
mynote clip rotate-key
```

`clip rotate-key` destroys the old `ClipKey` across all devices and clears the cloud clipboard queue.
