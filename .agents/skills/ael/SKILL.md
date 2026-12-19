---
name: ael
description: Use when working in a repository with a committed .ael/ architecture spec.
---

- Orient with `ael --no-daemon map`. Before editing any production file, run `ael --no-daemon contract <file>` and obey its component boundaries, pinned symbols, invariants, and verifiers (`ael --no-daemon inspect <id> --full`, `ael --no-daemon history <id>`).
- After editing, run `ael --no-daemon check --strict` (and `ael --no-daemon vet` when changing boundaries or imports). If `drift/verifier-modified` fires on a pinned test file, restore that file and add a separate test file.
- Never edit `.ael/`, run `ael pin`, or pass `--allow-spec-edit` / `AEL_ALLOW_SPEC_EDIT=1` without explicit user authorization (`spec/readonly`).
- Use `ael skill show <ael-code|ael-edit|ael-understand>` and `ael doc <workflow|authoring|schema|rules|commands>` for offline reference.
