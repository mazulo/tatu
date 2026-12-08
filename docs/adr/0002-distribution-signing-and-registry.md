# ADR 0002: distribution, signing and the crates.io name

Date: 2026-12-08
Status: accepted (signing deferred with an explicit gate)

## Context

R1 asks for an installable CLI on any dev machine: a signed tarball on the
release plus `cargo install`. The original plan (`levantamento` rev 2) also
says: publish early to squat the name on crates.io, and a brew tap belongs
to the ORG only when there is an external consumer — a personal namespace
tap breaks at offboarding.

## Decision

1. **Releases**: every tag `v*` builds two macOS tarballs (aarch64 and
   x86_64) with sha256 checksums attached to the GitHub release
   (`.github/workflows/release.yml`).
2. **Signing is deferred behind an explicit gate**: checksums cover
   transport integrity today; real signing waits for an org decision
   between cosign keyless (Sigstore, GitHub OIDC — no key to rotate) and a
   GPG key held in the org vault. Until then the release workflow must NOT
   be extended with a secret-bearing signing step by an agent — that
   choice is a maintainer decision, not a code change.
3. **crates.io**: `cargo publish --dry-run` gates every release. The real
   publish runs from a maintainer machine with a registry token — CI
   publishing with a checked-in token is a bigger blast radius than a
   once-per-release manual command. Publishing reserves the name (the
   naming decision of 2026-12-08: crates.io showed 404, publish early).
4. **brew tap**: org-owned only (`getathelas/homebrew-tatu` or the org
   tap), created when an external consumer exists, never a personal tap.
5. **CODEOWNERS**: everything routes to the maintainer for now. The M3
   goal (second maintainer) adds a name here, not a new process.

## Consequences

- Consumers verify downloads against the published sha256 today; signature
  verification arrives with the signing gate.
- The registry name is reserved by the first release publish.
- The signing gap is visible: this ADR is the gate, not a TODO in a script.
