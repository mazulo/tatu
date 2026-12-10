<p align="center">
  <img src="assets/logo.png" alt="Tatu" width="160" />
</p>

<h1 align="center">Tatu</h1>

<p align="center">
  <em>tatu</em>, Portuguese for armadillo: the animal that carries its house on its back.
</p>

<p align="center">
  A Rust CLI that makes every new machine home.<br/>
  Your whole agent setup, brew to watchdogs, from one declarative manifest.
</p>

<p align="center">
  <a href="https://github.com/mazulo/tatu/actions/workflows/ci.yml"><img src="https://github.com/mazulo/tatu/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <img src="https://img.shields.io/badge/rust-1.96%2B-DEA584?logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/tests-cargo--nextest-4479A1" alt="cargo-nextest" />
  <img src="https://img.shields.io/badge/platform-macOS-111111?logo=apple&logoColor=white" alt="macOS" />
</p>

---

Think of it as `brew bundle` with the agent layer on top. You point tatu at
a `tatu.toml` and it converges a bare macOS machine into a fully armed
Claude Code / Cursor workstation. If your internet dies mid run you just run
it again: whatever already worked gets detected and skipped. Being idempotent
by checking, not by remembering, is the whole point of the tool.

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

## Install

**Fastest — prebuilt binary** (macOS aarch64 and x86_64):

```bash
cargo binstall tatu
```

[cargo-binstall](https://github.com/cargo-bins/cargo-binstall) fetches the
tarball from [releases](https://github.com/mazulo/tatu/releases) instead of
compiling: a 3-second install instead of a build. Get the tool once with
`brew install cargo-binstall` (or `cargo install cargo-binstall`), then the
same command updates tatu on every future version.

**From crates.io (compiles from source):**

```bash
cargo install tatu --locked
```

**Prebuilt tarball, no cargo involved:** download from
[releases](https://github.com/mazulo/tatu/releases), verify with the
attached `.sha256` (`shasum -a 256 -c tatu-v*-<target>.tar.gz.sha256`),
untar and put `tatu` on your PATH.

**From source:**

```bash
git clone git@github.com:mazulo/tatu.git && cd tatu
cargo install --path .
```

**First run:**

```bash
tatu doctor                                # probes brew, gh, op, claude, cursor, PATH
tatu plan --manifest example/tatu.toml    # read-only, runs against the example
```

Doctor tells you what's missing before anything runs. The example manifest
is checked in, so `plan` is completely safe to try. After that, `tatu init`
builds a manifest from your own machine: everything it lists is a checkbox,
what you don't mark doesn't exist.

## The loop

| Command | What it does |
|---|---|
| `tatu init` | Scans a real machine and builds the manifest. One checkbox list per category (rules, commands, skills, hooks, agents, launchd, crontab, scripts, agent skills, config dirs, git and shell files), searchable. Only what you mark becomes a step. `--all` skips prompts, `--force` overwrites, `--dump` prints the inventory as JSON. |
| `tatu doctor` | Checks prerequisites and environment health before you invest time in a run. `--coverage` audits the manifest against the catalog in docs/surfaces.md: every covered surface must have a convergent step targeting it (`[coverage] waive` marks deliberate gaps). `--drift` adds machine items no step targets. `--secrets` validates op:// references and lists plaintext tokens. `--access` validates identity and logins for real (gh, op, git, ssh) and prints the manual checklist no CLI can check. |
| `tatu plan` | Reviews drift without touching anything. Shows ok / missing / drift with the exact JSON paths that differ. |
| `tatu apply` | Converges the machine. Checks run before every step, and cmd steps ask for confirmation before running. `--only brew,claude` / `--skip mcp` pick groups; `--dry-run` shows what would run; `--force` skips the running-app guard. |
| `tatu update` | Pulls the latest upstream versions: `brew upgrade` for formulae with `upgrade = true` (pinned steps stay pinned), `claude plugin update` for healthy installs. Installs nothing, runs no cmd steps. |
| `tatu uninstall` | Removes what the manifest ships — but only what tatu still owns: managed blocks, verbatim files, matching trees. Diverged files are kept with a reason, brew stays installed unless `--packages`. Without `--yes` it only prints what would go. |
| `tatu submit` | Ships your manifest to the curator as a **secret gist** via `gh` and prints the link to hand over. The shipped copy is validated and redacted (tokens, emails, op:// refs are masked — the exact masked lines are shown before sending); `files/` payloads never leave your machine; cmd steps are flagged; overlay layers are rejected. Run `tatu doctor --access` first if `gh` is not logged in. |
| `--overlay FILE` | Composes layers by step id (replace, add, `remove`), so one shared base serves a whole team while personal deltas stay personal. |

A personal overlay is just a small file on top of the base:

```toml
# mine.toml: my delta on the team base
remove = ["demo-hello"]          # not on my machine

[[step]]
id = "pkg-gh"                    # replaces the base step with this id
group = "brew"
provider = "brew_pkg"
name = "gh"
upgrade = false
```

```bash
tatu apply --manifest base.toml --overlay mine.toml
```

## CLI reference

Every command takes `--manifest <FILE>` (default: `tatu.toml`) and the
repeatable `--overlay <FILE>` — layers merge by step id: the same id
replaces the accumulated step, new ids append, `remove = [...]` drops base
steps. Where listed, `--only a,b` / `--skip a,b` filter by group.

```text
tatu plan    [--only ..] [--skip ..]
tatu diff    [--only ..] [--skip ..]
tatu apply   [--only ..] [--skip ..] [--dry-run] [--yes]
             [--continue-on-error] [--force]
             [--report-issue [--issue-repo OWNER/NAME]]
tatu update  [--only ..] [--skip ..] [--dry-run]
tatu uninstall [--only ..] [--skip ..] [--yes] [--packages]
tatu doctor  [--coverage [--drift] [--home DIR]] [--secrets] [--access]
tatu init    [--all] [--force] [--dump]
tatu submit  [--note TEXT] [--yes]
```

What the non-obvious flags do:

| Flag | Command | Meaning |
|---|---|---|
| `--dry-run` | apply, update | Show what would run, change nothing |
| `--yes` | apply | Stop asking before each `cmd` step |
| `--yes` | uninstall | Actually remove (default: print what would go) |
| `--yes` | submit | Skip the pre-send confirmation |
| `--continue-on-error` | apply | Keep going after a failure (default: stop at the first) |
| `--force` | apply | Skip the running-app guard on `json_merge` (Claude/Cursor open) |
| `--report-issue` | apply | Open a GitHub issue with the redacted failure report, via `gh` |
| `--packages` | uninstall | Also uninstall brew formulae/casks and untap (off by default) |
| `--coverage` | doctor | Audit the manifest against the [surface catalog](docs/surfaces.md) |
| `--drift` | doctor | With `--coverage`: list machine items no step targets |
| `--secrets` | doctor | Validate op:// references with `op read`; list plaintext secrets |
| `--access` | doctor | Check gh/op/git/ssh for real; print the manual checklist |
| `--all` | init | Non-interactive: take everything found |
| `--force` | init | Overwrite an existing manifest |
| `--dump` | init | Print the machine inventory as JSON and exit |
| `--note` | submit | Short note appended to the gist description |
| `--repo NAME` | submit | Ship to a private GitHub repo of that name (manifest + files/) instead of a gist; secret-shape scan on files/ gates the push, existing repos get an update push |

`--yes` means something different per command, on purpose — read it as
"no more questions" for that command's gate, not one shared switch.

## What it manages

Brew taps, formulae and casks. Claude Code marketplaces and plugins (state
read from JSON, payload verified on disk). MCP servers in `mcp.json` and
`~/.claude.json`, merged additively so a dev's own servers are never
dropped. Rules and commands as files. Skills and agents as directories with
tree hash checks. Hook scripts and registries. Crontab, as a marked block
compared as a multiset: your personal cron lines are untouchable. Launchd
agents, plist and label in one step, with bootout + bootstrap and `$HOME`
templating. Git checkouts. And arbitrary commands, which are second class
on purpose: they confirm before running.

Every surface has a row in [`docs/surfaces.md`](docs/surfaces.md), the
canonical map of what a setup even is, and a fixture in the
[coverage test](tests/coverage.rs) that fails CI if a surface loses support.

## Boring in the right places

- **Convergent checks, not a script.** Every provider answers "is the
  desired state already here?" before doing anything. Re runs cost seconds,
  not reinstalls.
- **The journal is a cache, not the truth.** Only cmd steps use it. Their
  input hash covers the command and the files it references, and a recorded
  failure always runs again.
- **It respects files it shares with live apps.** `json_merge` refuses to
  run while Claude or Cursor is open (they rewrite those files on exit),
  writes atomically, and leaves a `.tatu-bak` behind.
- **Secrets are your call, loudly.** op:// (1Password) references are the
  storage form tatu understands: json_merge never persists a resolved
  value (a post-check rolls the write back if a reference lands resolved),
  `doctor --secrets` validates every reference with `op read` and lists
  plaintext values with exact paths, and failure reports are redacted
  before they can go anywhere.
- **CI is the showroom.** fmt + clippy `-D warnings` + nextest + cargo-deny
  + cargo-machete on every PR, green in under a minute, plus the org's Wiz
  scanners. This repo eats its own cooking.

## Why a team should care

Your routing rules, model floors and cost watchdogs are how spend moves to
cost effective models. If they take an afternoon to install, every new
machine ships slow defaults. With tatu, "set up like the team" is two
commands: clone the shared base manifest, `tatu apply`. New hires skip a
day of yak shaving, and the team's stack ships as a reviewed file instead of
a Slack thread.

## Repo tour

| Path | What |
|---|---|
| [`AGENTS.md`](AGENTS.md) | Design rules and architecture for coding agents working on tatu |
| [`docs/surfaces.md`](docs/surfaces.md) | The canonical config surface map with coverage status |
| [`docs/spikes/`](docs/spikes/) | Verified research: plugin CLI on a fresh machine; why Cursor Remote Rules are not replicable |
| [`docs/adr/`](docs/adr/) | Architecture decisions (own orchestrator vs adopting mise; distribution, signing and the registry gate) |
| [`CODEOWNERS`](CODEOWNERS) | Everything routes to the maintainer until M3 adds a second one |
| [Releases](https://github.com/mazulo/tatu/releases) | Prebuilt macOS tarballs with sha256 checksums on every tag |
| [`example/`](example/) | A runnable manifest plus an overlay demo |
| [`tests/coverage.rs`](tests/coverage.rs) | The anti blind spot guard: one fixture item per surface |

## Numbers

194 steps generated from a real developer machine. Full `plan` in 1.7s.
81 tests in about three seconds. CI, test and audit lanes, under a minute.
`tatu init --dump` for golden snapshot diffs.

## Status

M0 skeleton, then M1 agent providers, then the interactive builder, layers,
cron and launchd, then the catalog audit (`doctor --coverage`), the op://
secret contract with `doctor --secrets`, P2 surfaces (scripts, agent
skills, config dirs, git and shell files), `tatu update`, `tatu uninstall`
and `doctor --access`: done. Remaining M3 items are org-shaped: the
manifest signing gate (ADR 0002), shared vault, the beta with five devs
and a second maintainer. macOS first, Linux where the providers allow.

MIT.
