# `MyNote.app` — Native GPUI macOS Application Bundle

## Build, Verify & Install

```bash
# Build apps/macos/build/MyNote.app bundling GPUI mynote-desktop (or pass --bin <path>)
./apps/macos/build.sh

# Run isolated automated verification against a temporary MYNOTE_DATA_DIR
./apps/macos/verify.sh

# Install locally
cp -R apps/macos/build/MyNote.app /Applications/
```

When downloading `MyNote-aarch64-apple-darwin.zip` from GitHub Releases (ad-hoc signed with `dev.mynote.desktop`), clear the macOS quarantine attribute once before opening:

```bash
xattr -dr com.apple.quarantine /Applications/MyNote.app
open /Applications/MyNote.app
```
