<p align="center">
  <img src="assets/logo.png" alt="Tatu" width="160" />
</p>

<h1 align="center">Tatu</h1>

<p align="center">
  <em>n. Brazilian Portuguese for <strong>armadillo</strong> — the animal that carries its house on its back.</em>
</p>

<p align="center">
  A Rust CLI that makes every new machine home.<br/>
  Your whole agent setup — brew, plugins, MCP, skills, rules, hooks, watchdogs — from one declarative manifest.
</p>

<p align="center">
  <a href="https://github.com/getathelas/tatu/actions/workflows/ci.yml"><img src="https://github.com/getathelas/tatu/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <img src="https://img.shields.io/badge/rust-1.96%2B-DEA584?logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/tests-cargo--nextest-4479A1" alt="cargo-nextest" />
  <img src="https://img.shields.io/badge/platform-macOS-111111?logo=apple&logoColor=white" alt="macOS" />
</p>

---

Think of it as `brew bundle` **plus** the agent layer: `tatu` reads a
`tatu.toml` manifest and converges a bare macOS machine into a fully armed
Claude Code / Cursor workstation. If a network drop kills the run, you run
it again — everything that already succeeded is detected and skipped. That
property (idempotence by *checking*, not by remembering) is the whole point.

```console
$ tatu init --manifest tatu.toml
inventory: 8 taps, 54 formulae, 7 casks, 9 marketplaces, 11 plugins, ...
  (checkbox picker: type to filter, → select all, space to toggle)
wrote tatu.toml (194 steps) + files/

$ tatu plan --manifest tatu.toml
layers: tatu.toml (194 steps) -> 194 steps
ok       tap-commure                     brew      brew_tap
ok       plugin-chisle                   claude    claude_plugin
ok       mcp-cursor                      mcp       json_merge
missing  launchd-com-cursor-cost-cache   launchd   launchd
ok       cron-entries                    cron      cron: 3 managed entries

$ tatu apply --manifest tatu.toml
applied 12, already ok 182, failed 0
```

## The loop

| Command | What it does |
|---|---|
| `tatu init` | Scans a real machine and **builds** the manifest: one checkbox list per category (rules, commands, skills, hooks, agents, launchd, crontab…), searchable. Only what you mark becomes a step. |
| `tatu plan` | **Reviews** drift without touching anything — shows Ok / Missing / Drift with the exact JSON paths that differ. |
| `tatu apply` | **Converges** the machine. Checks run before every step; `cmd` steps confirm before running. |
| `--overlay FILE` | **Composes**: layers merge by step id (replace / add / `remove`), so one shared base serves a whole team while personal deltas stay personal. |

## What it manages

Brew taps, formulae and casks · Claude Code marketplaces and plugins (state
read from JSON, payload verified on disk) · MCP servers in `mcp.json` and
`~/.claude.json` (additive merge, never drops a dev's own servers) · rules
and commands (files) · skills and agents (directories, tree-hash checked) ·
hook scripts and registries · **crontab** (marked block, multiset compare —
your personal cron lines are untouchable) · **launchd agents** (plist +
label in one step, `bootout`+`bootstrap`, `$HOME` templating) · git
checkouts · arbitrary commands (second-class, confirm-first).

Every surface has a row in [`docs/surfaces.md`](docs/surfaces.md) — the
canonical map of what a setup even *is* — and a fixture in the
[coverage test](tests/coverage.rs) that fails CI if a surface loses support.

## Boring in the right places

- **Convergent checks, not a script.** Every provider answers "is the
  desired state already present?" before doing anything. Re-runs cost
  seconds, not reinstalls.
- **The journal is a cache, not the truth.** Only `cmd` steps use it; their
  input hash covers the command *and the files it references*, and a
  recorded failure always re-runs.
- **It guards the files it shares with live apps.** `json_merge` refuses to
  run while Claude or Cursor is open (they rewrite those files on exit),
  writes atomically, and leaves a `.tatu-bak`.
- **Secrets are your call, loudly.** MCP sources ship with their env values
  when you choose them; `plan` prints the exact paths that look like
  plaintext secrets and tells you to keep the manifest repo private.
- **CI is the showroom.** fmt + clippy `-D warnings` + nextest + cargo-deny
  + cargo-machete on every PR, green in under a minute, plus the org's Wiz
  scanners — this repo eats its own cooking.

## Why a team should care

Your routing rules, model floors and cost watchdogs are how spend moves to
cost-effective models. If they take an afternoon to install, every new
machine ships slow defaults. With tatu, "set up like the team" is two
commands: clone the shared base manifest, `tatu apply`. New hires skip a
day of yak-shaving; your team's stack ships as a *reviewed* file instead of
a Slack thread.

## Repo tour

| Path | What |
|---|---|
| [`AGENTS.md`](AGENTS.md) | Design rules and architecture for coding agents working on tatu |
| [`docs/surfaces.md`](docs/surfaces.md) | The canonical config-surface map with coverage status |
| [`docs/spikes/`](docs/spikes/) | Verified research: plugin CLI on a fresh machine; why Cursor Remote Rules are not replicable |
| [`docs/adr/`](docs/adr/) | Architecture decisions (e.g. own orchestrator vs adopting mise) |
| [`example/`](example/) | A runnable manifest + an overlay demo |
| [`tests/coverage.rs`](tests/coverage.rs) | The anti-blind-spot guard: one fixture item per surface |

## Numbers

194 steps generated from a real developer machine · full `plan` in 1.7s ·
40 tests in ~0.5s · CI (test + audit lanes) under a minute ·
`tatu init --dump` for golden-snapshot diffs.

## Status

M0 skeleton → M1 agent providers → **interactive builder, layers, cron and
launchd (done)** → next: `doctor --coverage`, P2 surfaces (`~/.config`,
gitconfig, zshrc blocks), op:// secret references with runtime-resolving
launchers. macOS-first; Linux where the providers allow.

MIT.
