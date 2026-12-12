[package]
name = "my_note"
edition = "v0.13.3"
version = "0.1.0"

[dependencies]
ael = { path = ".gen/ael" }
packs = { path = ".gen/packs" }

[ael]
ignore = [
    "spikes/**",
    "evals/**",
    "scripts/**",
    "tests/**",
    "crates/mynote-cli/build.rs",
    "deploy/ios-shortcuts/build-shortcuts.py",
    "cloud-cf/vitest.config.ts",
    "web/vite.config.ts",
    "web/vite.pwa.config.ts",
    "web/dist/**",
    "web/dist-pwa/**",
    "web/src/wasm/pkg-*/**",
]
