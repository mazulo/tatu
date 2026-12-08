# tatu

**Tatu** — Brazilian Portuguese for *armadillo*, the animal that carries its house on its back.

A Rust CLI that makes every new machine home: idempotent, declarative setup
replication for Claude Code / Cursor. Point it at a `tatu.toml` manifest and it
converges the machine — brew taps/formulae/casks, agent plugin commands, MCP
config merges, files, and anything else that can be typed as a provider.

## Quick start

```bash
cargo install --path .
tatu doctor                 # check brew, gh, op, claude, cursor, node, uv, PATH
tatu plan                   # show drift without changing anything
tatu apply                  # converge (cmd steps ask for confirmation)
tatu apply --dry-run        # see exactly what would run
tatu apply --only brew      # just one group
tatu apply --yes            # unattended (skips cmd confirmation)
```

Layers — compose a manifest from a shared base plus personal deltas:

```bash
tatu plan --manifest base.toml --overlay personal.toml
tatu plan --manifest base.toml --overlay a.toml --overlay b.toml
```

Overlay steps REPLACE base steps by `id`; new ids append; `remove = [...]`
drops base steps. The `layers:` line reports every layer's effect. This is
how one shared base serves many machines — and how a personal manifest
stays out of what other people apply.

Manifest (`tatu.toml`):

```toml
schema_version = 1

[[step]]
id = "tap-commure"
group = "brew"
provider = "brew_tap"
name = "commure/packages"

[[step]]
id = "pkg-gh"
group = "brew"
after = ["tap-commure"]
provider = "brew_pkg"
name = "gh"
upgrade = true

[[step]]
id = "demo-hello"
group = "demo"
provider = "cmd"
run = "echo tatu was here > /tmp/tatu-demo"
check = "grep -q tatu /tmp/tatu-demo"
```

## Design rules

- **Convergent checks first.** Every declarative provider implements a real
  `check` (installed? tapped? drifted?), so re-running `apply` after a network
  drop never redoes work that already succeeded.
- **The journal is a cache, not the truth.** Only `cmd` steps use it. Their
  input hash covers the run command, the check command *and the contents of
  referenced files* — editing a script re-triggers its step. A recorded
  failure always re-runs.
- **`cmd` is second-class on purpose.** Arbitrary shell is an RCE vector when
  the manifest comes from a repo: `plan` prints every command, `apply`
  confirms each one unless `--yes`, and a future base layer will forbid `cmd`
  entirely.
- **Fail loud, fail narrow.** Apply stops at the first failure by default
  (`--continue-on-error` opts in), reports the step, the error and a hint, and
  exits non-zero.
- **No secrets in state.** The journal records hashes and statuses only.

## Environment

| Variable | Purpose |
|---|---|
| `TATU_STATE_DIR` | Override state dir (default `~/.local/state/tatu`) |
| `TATU_BREW_BIN` | Point brew providers at a fake binary (tests/CI fixtures) |

## Status

M0+M1: manifest schema (`schema_version` 1), `plan`/`diff`/`apply`/`doctor`,
journal, and providers `brew_tap`/`brew_pkg`/`cask`/`cmd` (M0) plus
`claude_marketplace`/`claude_plugin` (JSON-state checks, pre-login-safe apply),
`json_merge` (value-drift checks, additive-only, guarded), `file`
(managed-block), and `git_repo` (M1). See the roadmap in the project plan
(M0 personal → M1 agent providers → M2 failure UX → M3 org layers). Design
was adversarially reviewed before implementation; the blockers (secret
contract, drift-aware checks, concurrency with running CLIs, cmd policy) are
incorporated into the provider design above. Spikes:
`docs/spikes/0001` (Claude plugin CLI on a fresh machine),
`docs/spikes/0002` (Cursor Remote Rules are not replicable — use
git_repo + symlinks instead).
