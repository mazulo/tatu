# Spike 0001: does `claude plugin install` work on a fresh machine, without login?

**Status:** resolved (2026-12-08). Answers plan §9.1 — yes, it works.

## Method

Fake-`HOME` experiment: `HOME=$(mktemp -d)` (no `~/.claude`, no credentials, no
interactive session ever opened), stdin closed, Claude Code 2.1.337.

```
HOME=$T claude plugin marketplace add anthropics/claude-plugins-official   # exit 0
HOME=$T claude plugin install commit-commands@claude-plugins-official       # exit 0
HOME=$T claude plugin install commit-commands@claude-plugins-official       # exit 0 (re-install ok)
HOME=$T claude plugin marketplace add anthropics/claude-plugins-official    # exit 0 (re-add ok)
```

## Results

1. **No login, no interactive session, no prompts.** All four operations
   exited 0 with stdin closed. `marketplace add` and `install` are
   non-interactive and idempotent (matches the official docs).
2. **State model — everything the provider needs to check is plain JSON:**

| File | Key | Shape |
|---|---|---|
| `~/.claude/settings.json` | `extraKnownMarketplaces` | `{ "<name>": { "source": { "source": "github", "repo": "owner/repo" } } }` |
| `~/.claude/settings.json` | `enabledPlugins` | `{ "plugin@marketplace": true \| false }` |
| `~/.claude/plugins/installed_plugins.json` | `plugins` | `{ "plugin@marketplace": [ { "scope": "user", "installPath": "...", "version": "1.0.1", "installedAt": ISO, "lastUpdated": ISO, "gitCommitSha": "..." } ] }` |
| `~/.claude/plugins/cache/<marketplace>/<plugin>/<version>/` | — | the installed payload |
| `~/.claude/plugins/marketplaces/<name>/` | — | marketplace catalog checkout |
| `~/.claude/plugins/known_marketplaces.json` | — | marketplace registry |

3. **Unattended caveat:** `install --help` shows `--json` reporting a
   marketplace-declared command (`shownCommand.sha256`) that a next run
   accepts via `--accept-command <sha256>`; some plugins (command-source or
   archive-fetching helpers) will need this two-step in CI/org mode. `-y`
   also exists.

## Provider implications (claude_marketplace / claude_plugin)

- `check` reads JSON only — no subprocess:
  - marketplace: `extraKnownMarketplaces` has the name with the right repo.
  - plugin: `installed_plugins.json` has the key **and `installPath` exists
    on disk** (payload integrity, not just registry rows), and
    `enabledPlugins` matches when the step asks for enable.
- `apply` shells to the CLI (`claude plugin marketplace add owner/repo`,
  `claude plugin install x@m --scope user`) — idempotent by construction,
  safe to re-run.
- enable can be a settings merge (`enabledPlugins`) or the CLI
  (`claude plugin enable x@m`); both converge.
- update path: `installed_plugins.json` carries `gitCommitSha`; a future
  `tatu update` compares it against the marketplace ref and runs
  `claude plugin update x@m` on drift.
