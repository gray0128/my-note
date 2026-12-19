---
name: mynote
description: Read and edit local mynote scratchpad blocks with the mynote CLI.
---

Pass `--json` on every programmatic call (`{ok, data, error, meta}`; offline writes exit `0` with `pending_offline`).

- **Read**: `mynote ls --limit 20 --json` | `mynote search "<query>" --limit 20 --json` | `mynote block get <id> --json` (or `--raw`). Never attempt to decrypt locked blocks (`is_locked: true`, `redacted: true`, exit `5`).
- **Write**: `mynote add "<text>" --buf scratch --json` (or stdin) | `mynote block update <id> --expected-head <op_id> --json < file`.
- **Conflicts**: On exit `4` (`HEAD_MISMATCH` / `CONFLICT_PRESENT`), inspect all leaves via `mynote block get <id> --json`, merge content, and pass every leaf with repeatable `--expected-head <op_id>`. `block delete` moves to trash only; run `mynote help agent` for exit codes.
