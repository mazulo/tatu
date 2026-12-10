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
cargo nextest run --profile ci   # fast test runner (the CI profile: 1 retry)
cargo fmt                        # format before every commit
cargo clippy --all-targets -- -D warnings   # CI enforces this
cargo deny check                 # licenses + advisories (deny.toml)
./target/debug/tatu plan --manifest example/tatu.toml
./target/debug/tatu plan --manifest example/tatu.toml --overlay example/overlay-demo.toml
./target/debug/tatu doctor       # prerequisites probe
./target/debug/tatu doctor --coverage --manifest example/tatu.toml
                                 # + audit against docs/surfaces.md
                                 # (exit 1 lists uncovered surfaces)
./target/debug/tatu doctor --coverage --drift --home ~/.copy-for-tests
                                 # + machine items no step targets
./target/debug/tatu apply --manifest example/tatu.toml --only demo --yes
./target/debug/tatu update --manifest example/tatu.toml   # brew upgrade per
                                                          # policy + plugin
                                                          # updates
./target/debug/tatu submit --manifest example/tatu.toml --yes
                                 # ships the manifest to the curator as a
                                 # secret gist via gh; masked lines shown
                                 # before send; manifest-only; prints the URL
./target/debug/tatu submit --manifest tatu.toml --repo agent-setup --yes
                                 # repo channel: private GitHub repo with
                                 # manifest + files/ (secret gate on files/,
                                 # confirmation, create-or-update)
```

CI (`.github/workflows/ci.yml`) runs on every PR and push to main: one
blocking job (fmt + clippy -D warnings + nextest, ubuntu, rust-cache,
target < 10 min) and one parallel audit lane (cargo-deny + cargo-machete).
CI tests use `TATU_BREW_BIN` to point brew providers at a fake shell
script; never run the real `brew install` from tests. Toolchain is pinned
in `rust-toolchain.toml` (stable, minimal profile). Every tag `v*` builds
macOS tarballs + sha256 checksums and gates `cargo publish --dry-run`
(`.github/workflows/release.yml`); signing is deferred behind ADR 0002 —
do not add a secret-bearing signing step without that decision.

## Architecture

```
src/
  manifest.rs   tatu.toml schema (schema_version, [[step]] with typed providers)
  plan.rs       validate → filter groups (--only/--skip) → stable topo sort
  provider.rs   the Provider trait: check() -> CheckStatus, apply(&status)
  providers/
    brew.rs     brew_tap / brew_pkg / cask — convergent checks
    claude.rs   claude_marketplace / claude_plugin — checks read plain JSON
                (~/.claude/settings.json + installed_plugins.json); apply shells
                to the claude CLI (idempotent, works pre-login — see
                docs/spikes/0001)
    jsonmerge.rs json_merge — deep-equal drift on values, additive-only merge,
                atomic write + .tatu-bak backup, guarded while apps run
    file.rs     file — managed-block insert (default) or whole-file with force
    gitrepo.rs  git_repo — clone missing checkouts; never re-points remotes
    cron.rs     cron — marked block inside the user's crontab, multiset
                compare, apply rewrites only the block (crontab -)
    launchd.rs  launchd — one plist+label per step, bootout+bootstrap,
                $HOME templating, atomic write
    cmd.rs      arbitrary shell — deliberately second-class
  journal.rs    cmd-only cache: input hashes, failure semantics, atomic writes
  exec.rs       subprocess runner with timeouts + TATU_BREW_BIN override
  fsutil.rs    atomic_write
  flags.rs      --force runtime flag (guards)
  report.rs     plan tables, structured failure output, stderr tail truncation
  coverage.rs   the checked-in surface catalog (docs/surfaces.md, embedded):
                covered = a convergent step targets the path; drives
                doctor --coverage and tests/coverage.rs
  submit.rs     submit — one-shot manifest send as a secret gist via gh
                (validate → redact → show masked lines → confirm →
                gh gist create); manifest-only, files/ never ship
  main.rs       clap CLI: plan / diff / apply / update / submit / doctor (with
                --coverage, --secrets, the catalog audit) / init (init has
                --all, --force, --dump for golden snapshots)
```

Data flow: `Manifest::load_layers` (base + overlays) → `plan::resolve` → for
each step, `provider.check` → if not ok (or journal says failed) →
`provider.apply` → journal record for cmd steps. `init` scans a machine
(`collect_from(home)` for the filesystem surfaces, `collect` adds brew,
plugin registries and crontab) and renders a manifest plus `files/` sources.
Skipped entries (symlinks, plugin-owned) are reported, never silent.
`coverage.rs` holds the checked-in surface catalog (docs/surfaces.md,
embedded at compile time) plus the per-key coverage specs (paths × convergent
provider kinds); it drives `doctor --coverage` and the coverage test.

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
6. **`json_merge` is additive-only and guarded.** Check compares VALUES
   (deep-equal), never just key presence; apply never removes keys the dev
   added, writes atomically with a `.tatu-bak` backup, and refuses to run
   while Claude Code or Cursor is open (they rewrite these files on exit) —
   `--force` overrides. op:// references must land as references: the
   post-check rolls the backup back if a reference comes out resolved.
7. **`file` never silently overwrites dev-owned content.** Default mode
   writes only inside `# >>> tatu:<id> >>>` managed markers; `whole` mode
   requires `force = true` to replace a diverging target.
8. **`git_repo` never re-points remotes or overwrites existing directories** —
   drift that is not a plain missing checkout is a hard error.
9. **Claude plugin state is read, not trusted.** Checks read the JSON state
   files AND verify the payload directory exists on disk (registry rows can
   lie). Apply uses the CLI, never hand-writes `~/.claude/settings.json`.
10. **Layer semantics (base + overlays).** `--overlay FILE` (repeatable):
    a layer's steps REPLACE accumulated steps by `id`; new ids append;
    `remove = [...]` drops accumulated steps (unknown id = error, typos must
    not pass silently); duplicate ids within ONE layer are an error; every
    layer must match the base's `schema_version`. The merged manifest is
    validated as a whole. Personal/team splits ride on this mechanism.
11. **No new heavyweight dependencies** without an ADR. Current posture: no
    async runtime, no HTTP client, subprocess shelling only.
12. **The catalog defines coverage.** docs/surfaces.md (every row keyed,
    parsed by `src/coverage.rs`) is the only definition of covered. The
    collector never defines covered: `doctor --coverage` counts a surface
    only when a step with a convergent provider targets its path, and cmd
    never counts. Covered rows must have a SurfaceSpec; filesystem rows
    must also have a fixture item and a collector proof in
    tests/coverage.rs.
13. **Uninstall derives ownership from live state.** `tatu uninstall`
    removes only what tatu still owns (managed markers, exact content
    match); diverged files are kept with a reason. The journal never
    decides ownership. brew removal is opt-in (`--packages`); without
    `--yes` uninstall is a plan pass.
14. **`submit` is an egress surface.** The gist copy is redacted and
    the masked lines are shown before the user confirms; the shipped text
    must re-parse as the same manifest (same step ids) or the send aborts.
    `files/` payloads never ship through the gist. The `--repo` channel
    ships `files/` inside a private repo, but only behind a secret-shape
    scan of every file (findings are shown and block `--yes` outright)
    and an explicit confirmation. `cmd` steps are flagged, never trusted.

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
