# Veilr docs

| Folder / file | Owner | Contents |
|---|---|---|
| `decisions/` | Track A (A's spikes) | One file per spike or design decision, for example `wda.md`, `screen-capture.md`, `vad.md`. |
| `testing/` | Track A | Manual test checklists, starting with `capture-matrix.md`. |
| `providers.md` | Track B | Provider adapter notes, endpoints and fixtures (B2-10). |

Product and engineering sources of truth live at the repo root: `Veilr_PRD.md`, `Veilr_SRS.md`, `plan.md` and `AGENTS.md`.

## Phase 0 notes

- **IPC wire format.** Struct fields are camelCase, unit enum variants are snake_case strings, tagged
  enums use a `type` field. See `crates/veilr-contract/src/lib.rs`. TS types are generated into
  `src/lib/bindings/` by `cargo test -p veilr-contract` (CI fails if they're stale).
- **Commands beyond the SRS §5.2.1 table.** `src/lib/ipc.ts` also defines `session_active`,
  `session_pending_recovery`, `session_resolve_recovery`, `listening_get`, `overlay_get` and
  `window_open`, which the windows need for initial state, the recovery prompt (B6-09) and
  opening Settings from the overlay.
- **Mocks.** `veilr-contract` feature `mock` (Rust) and `src/lib/ipc-mock/` (browser) back every
  service until the join.
