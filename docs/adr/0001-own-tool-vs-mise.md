# ADR 0001: own thin orchestrator vs adopting mise bootstrap

**Status:** proposed — must be decided before M1.

## Context

The setup-replication plan (rev 2) was adversarially reviewed; one finding
(kimi F8) flagged that rejecting [mise](https://mise.jdx.dev/cli/bootstrap.html)
was convenient rather than justified. mise bootstrap already delivers:
plan/apply, `--only`/`--skip`, `--dry-run`, `--from git@…`, files, repos,
packages, tools — in Rust — and is battle-tested for partial failure and
locking. What it does not have: providers for agent CLIs (Claude plugin
marketplaces, MCP config merges), which is the delta this tool exists for.

## Options

| | Own orchestrator (current) | mise bootstrap + tasks for agents | chezmoi scripts |
|---|---|---|---|
| Agent providers | native, typed | shell tasks (equivalent to `cmd`) | shell scripts |
| Partial-failure/concurrency hardening | we pay for it | already paid | none |
| Fleet adoption cost | new binary, zero lifestyle change | org must adopt mise config everywhere | dotfile users only |
| Update semantics (drift) | typed deep-equal per provider | mise's own | run_on_change hashes |
| Control over cmd policy (confirm, allowlist) | full | partial (task hooks) | none |

## Decision

Pending. Default: proceed with the own orchestrator (M0) and re-evaluate at
M1 gate with the working skeleton in hand. To flip to mise, the M1 providers
would become mise tasks and this repo becomes a config repo — the manifest
schema would be retired before it gains users.
