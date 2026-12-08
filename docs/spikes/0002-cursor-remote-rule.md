# Spike 0002: can a Cursor Remote Rule be added programmatically?

**Status:** resolved (2026-12-08), negative answer. Answers plan §9.2 — do not
build on Remote Rules.

## Method

1. Docs research (cursor-guide agent, 2026-12-08): Cursor docs document
   Project Rules (`.cursor/rules/*.mdc`) and Team Rules (dashboard), but do
   **not** document "Remote Rule" storage, CLI, or config — all Unknown.
2. Local forensics on a machine where the agent-skills Remote Rule flow was
   exercised: the only traces of `getathelas/agent-skills` outside plain files
   are inside `~/Library/Application Support/Cursor/User/workspaceStorage/*/
   state.vscdb` — VS Code-style per-workspace SQLite, internal keys,
   undocumented, not portable.

## Results

A Remote Rule lives in Electron-internal, per-workspace SQLite state. There is
no documented file format, no CLI, and no global config to write. Tatu must not
model Remote Rules — a machine-replication tool cannot read or write them
reliably.

## What to use instead (Cursor-side org skills)

| Mechanism | Programmatic? | Notes |
|---|---|---|
| `skills` CLI (`npx skills add owner/repo -g --cursor`) | yes | installs to `~/.cursor/skills`; cross-agent; already used here |
| Cursor plugin marketplace checkout | yes (files) | `~/.cursor/plugins/marketplaces/<host>/<org>/<repo>/` is a plain checkout; this org already mirrors `getathelas/agent-skills` there |
| `git_repo` + `symlink` providers | yes | the pattern already used on this machine: checkout + `~/.cursor/skills/<name>` symlinks |
| `file` provider for `.cursor/rules/*.mdc` | yes | rules as versioned files, no remote-rule magic |

Recommendation for the manifest: model org skills on the Cursor side via the
`skills` CLI and/or `git_repo` + symlinks; Remote Rules stay a manual UI step
that tatu does not attempt to replicate.
