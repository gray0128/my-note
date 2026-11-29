# S-MT-1 Spike: `workerd` WebCrypto `Ed25519` <-> Rust `ed25519-dalek`, Lazy DO & `INV-MT-IDLE-ALARM`

Isolated M6 Phase 0 spike (`Issue #87`). Zero imports or edits in `crates/`, `cloud-cf/`, `web/`, or `evals/`.

## Layout

- `rust-ed25519/`: Standalone Rust vector generator, `verify_strict` checker, and release benchmark (`ed25519-dalek = { version = "3.0.0", default-features = false }`, `hkdf`, `sha2`, `bip39`, `x25519-dalek`, `zeroize`).
- `vectors/ed25519_recover_vectors.json`: Deterministic 5 positive + 11 tampered negative vectors for `ed25519-space-owner-v1` and `mynote-space-recover-v1\0...`.
- `src/index.ts` & `test/s-mt-1.test.ts`: Zero-runtime-dependency `workerd` (`@cloudflare/vitest-pool-workers`) prototype and test suite verifying WebCrypto `Ed25519`, edge `SPACE_MASTER_SECRET` HMAC guard, uninitialized DO `0` write / `0` Alarm behavior, bounded in-memory challenge `Map` (`<= 3`, 5m TTL), and `INV-MT-IDLE-ALARM` (`F-MT-06`).
- `verify-interop.mjs`: End-to-end runner executing Rust -> `workerd` and `workerd` -> Rust verification plus benchmarks.

## Reproduce

```bash
pnpm --dir spikes/s-mt-1-multi-tenant install
pnpm --dir spikes/s-mt-1-multi-tenant verify:all
```

Report: [`docs/spikes/s-mt-1-multi-tenant.md`](../../docs/spikes/s-mt-1-multi-tenant.md).
