---
name: mynote
description: Read and edit local mynote scratchpad blocks with the mynote CLI.
---

Pass `--json` on programmatic calls (`{ok, data, error, meta}`; offline writes exit `0` with `pending_offline`). MCP hosts can run `mynote mcp` (stdio).

- **Read**: `mynote ls --limit 20 --json` | `mynote search "<q|id>" --limit 20 --json` | `mynote block get <id> --json` (or `--raw`). Never decrypt locked blocks (`--json` exits `0` + `redacted: true`; `--raw`/human/non-TTY `--decrypt` exit `5`).
- **Write**: `mynote add "<text>" --buf scratch --json` (or stdin) | `mynote block update <id> --expected-head <op_id> --json < file` | `mynote share` for snapshots.
- **Conflicts**: On exit `4` (`HEAD_MISMATCH`/`CONFLICT_PRESENT`), fetch leaves with `mynote block get <id> --json`, merge, and pass each leaf via `--expected-head <op_id>`. `block delete` moves to trash only; run `mynote help agent` for exit codes.
