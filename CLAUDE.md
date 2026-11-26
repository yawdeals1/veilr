# CLAUDE.md

All project instructions live in `AGENTS.md` so every coding agent shares one source. Read it first:

@AGENTS.md

## Claude Code specifics

- At the start of a session, run `git branch --show-current` to find your track (Track A, Track B, or Phase 0), then follow "Step 2: pick the next task" in `AGENTS.md`.
- When running two sessions in parallel, use the two git worktrees from `plan.md` §1.2 (`..\veilr-a` on `track-a`, `..\veilr-b` on `track-b`). Never switch a worktree to the other track's branch.
- Don't commit or push unless the human asks. When you do commit, use the task-ID message format from `AGENTS.md`.
- Use the dedicated Read/Edit/Grep tools for files. The shell is PowerShell on Windows.
