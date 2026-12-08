# AGENTS.md

Guidance for coding agents working on **tatu**. Keep this file updated whenever
architecture, design rules or commands change — treat editing it as part of the
change, not an afterthought.

## What tatu is

Tatu (Brazilian Portuguese for *armadillo*, the animal that carries its house
on its back) is a Rust CLI that makes every new machine home: it converges a
macOS dev machine to a declarative `tatu.toml` manifest — brew taps/formulae/
casks, agent plugin commands, MCP config merges, files, and anything else that
can be typed as a provider. Idempotent by design: safe to re-run after an
interrupted run. The design was adversarially reviewed before implementation
(see `docs/adr/`); the invariants below come from that review and are
non-negotiable.

## Commands

```bash
cargo build                      # build
cargo test                       # all tests (fast, no network beyond none)
cargo fmt                        # format before every commit
cargo run -- plan --manifest example/tatu.toml
./target/debug/tatu doctor       # prerequisites probe
./target/debug/tatu apply --manifest example/tatu.toml --only demo --yes
```

CI tests use `TATU_BREW_BIN` to point brew providers at a fake shell script.
Never run the real `brew install` from tests.

## Architecture

```
src/
  manifest.rs   tatu.toml schema (schema_version, [[step]] with typed providers)
  plan.rs       validate → filter groups (--only/--skip) → stable topo sort
  provider.rs   the Provider trait: check() -> CheckStatus, apply(&status)
  providers/
    brew.rs     brew_tap / brew_pkg / cask — convergent checks
    cmd.rs      arbitrary shell — deliberately second-class
  journal.rs    cmd-only cache: input hashes, failure semantics, atomic writes
  exec.rs       subprocess runner with timeouts + TATU_BREW_BIN override
  report.rs     plan tables, structured failure output, stderr tail truncation
  main.rs       clap CLI: plan / diff / apply / doctor
```

Data flow: `Manifest::load` → `plan::resolve` → for each step, `provider.check`
→ if not ok (or journal says failed) → `provider.apply` → journal record for
cmd steps. Exit code is non-zero when any step fails.

## Design invariants

1. **Convergent checks are the source of truth.** A declarative provider's
   `check` must compare real desired state (installed? tapped? drifted in
   VALUE, not just presence). The journal is a cache for `cmd` only and must
   never gate a convergent provider.
2. **Journal hash covers `run` + `check` + contents of referenced `files`.**
   A recorded `failed` always re-runs. State is disposable: corrupt or missing
   state must degrade to empty, never panic.
3. **`cmd` is second-class.** Not convergent by construction. Its `check` must
   test the step's EFFECT, never mere existence of a file another step ships.
   `plan` prints every command; `apply` confirms each cmd step unless `--yes`.
   Never record secrets in the journal or reports — hashes and statuses only.
4. **Fail loud, fail narrow.** Apply stops at the first failure unless
   `--continue-on-error`; errors are structured (step, provider, command, exit
   code, stderr tail, hint).
5. **`schema_version` gates the format.** Bump it on breaking manifest changes
   and fail loudly on mismatches — old binaries must not mis-parse new
   manifests.
6. **No new heavyweight dependencies** without an ADR. Current posture: no
   async runtime, no HTTP client, subprocess shelling only.

## Adding a provider

1. Add a variant to `manifest::Provider` (snake_case tag) and extend `kind()`.
2. Build it in `plan::build`.
3. Implement the `Provider` trait in `src/providers/`. Convergent: real
   `check`. If it cannot fully verify state, it belongs to the `cmd` class —
   reconsider.
4. Add parsing + behavior tests under `tests/` using the fixture pattern
   (env-var override like `TATU_BREW_BIN`, fake scripts in `tempfile` dirs).
5. Update the manifest sample in `example/tatu.toml` and this file if it
   changes the architecture.

## Repo conventions

- Rust edition 2024; `anyhow` at CLI boundaries, `thiserror` for library
  errors. Format with `cargo fmt` before committing.
- Commits: conventional style, subject ≤ 50 chars. **Never** add a
  Co-Authored-By trailer.
- `main` is protected: pushes require the Wiz Secret Scanner check, which only
  passes through a PR. Agents should open PRs assigned to @patrickmazulo; do
  not attempt direct pushes to `main`.
- Local files `.claude/`, `.cursor/`, `plans/`, `todos/` are gitignored on
  purpose: machine state and planning artifacts never belong in the repo.
