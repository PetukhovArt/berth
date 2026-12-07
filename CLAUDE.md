# Berth

A desktop app for running AI coding agents: a daemon owns the PTYs and outlives the app; the desktop
app (`apps/desktop`, UI in `apps/web`) and the one-shot `berth` commands agents run
(`crates/berth/src/client.rs`) talk to it over the daemon socket. That socket is an `AF_UNIX` socket on unix and a
loopback TCP listener plus a bearer token on Windows — one or the other, never layered, and hidden
behind one API in `crates/berth-core/src/transport.rs`. Code is the source of truth: read
`ARCHITECTURE.md` for the map and `GLOSSARY.md` for the vocabulary before touching IPC, hooks or the
daemon.
`GOTCHAS.md` is the standing traps — the platform quirks, required orderings and settled decisions
this project has already paid for, grouped by area. Read the sections your task touches before you
start, add a line when a task turns up a trap that will outlive it, and fix or delete a line the code
has outgrown. `.claude/hooks/gotchas.mjs` injects some matching lines per prompt; it is no substitute
for reading the file.

## Invariants
- `vendor/vt100` is a patched fork — don't bump or replace it.
- `registry.rs` grew huge by accretion. Adding to it: put the new code in a new module beside it and
  call it from there, rather than growing the file.
- `CHANGELOG.md` is for users, not for us. A change gets an entry under `## Unreleased` only if
  someone who runs `berth` would notice it — a feature, a fix, a changed key, a new install route.
  Refactors, tests, CI, docs, tooling and anything under `scripts/` get no entry.
- `CHANGELOG.md` follows the Claude Code changelog shape: `## <version>` and nothing below it, one
  flat bullet per change on a single line, each starting with `Added` / `Fixed` / `Changed` /
  `Removed`, sorted by that verb in the order Added, Changed, Fixed, Removed
  (`scripts/invariants.mjs` checks it). No `###` sections, no bold lead-ins, no em dashes. Platform-specific
  entries carry a `Windows:` prefix before the verb. Backticks for keys, settings and commands.
- Every text a user reads (`README.md`, `CHANGELOG.md`, `docs/`, release notes, PR bodies) is
  written without em dashes, bold lead-ins, forced groups of three, or sales language. The
  `humanizer` skill applies these rules when it is installed; the rules hold either way.
- `README.md` is the pitch: why, install, quickstart, key features. Detail lives in `docs/`
  (`getting-started.md`, `cli.md`, `configuration.md`, `windows.md`, `development.md`,
  `releasing.md`, `remote-access-tailscale.md`, `team-hub.md`, `macos.md`, `apps.md`). Put new user-facing writing
  in the right one instead of growing the README.
- `VISION.md` is the direction: category, users, layers in Now / Next / Later, non-goals, and the
  platform terms the code does not have yet. Hard-to-reverse decisions are ADRs in `docs/adr/`.
  A term moves from `VISION.md` to `GLOSSARY.md` when its code lands.
- `scripts/docs-drift.mjs` runs in CI: a new `berth` command or settings key needs its line in
  `docs/cli.md` or `docs/configuration.md` in the same commit.

## Dev workflow
**Never run freshly built code against your real daemon.** A dev instance needs its own runtime dir
and its own database, or an unfinished binary is driving your live sessions.

- **unix** — the Makefile is the whole workflow: `make dev` for the isolated instance, `make check`
  for fast feedback, `make ci` for the gate, `make help` for the rest.
- **Windows** — there is no `make`, and its dev targets are unix-only anyway. Call cargo directly,
  set the isolation env vars yourself, and use `scripts\update.ps1` to install and cut over. The
  commands are in `docs/windows.md`.

Work on `main` only: no feature branches, no worktrees, jig slots included. One exception: a factory
run (`factory/rules/`) builds on a temporary branch in its own worktree, shares the main checkout's
Rust build cache, and reaches `main` only by a fast-forward push that runs the pre-push checks.

Commit every finished fix or feature on your own, without being asked, once its checks pass: stage only
the files and hunks the task touched, since other sessions leave uncommitted work in the same checkout.

Never push with `--no-verify`, and never push a commit built outside the checkout's history (a
temporary index, `commit-tree`) to skip the hook: pre-push checks exactly the pushed commits in a
clean clone (`scripts/ci-fast.mjs`), so other sessions' uncommitted files cannot fail it. A red
pre-push is a red CI run caught early; fix it. `--no-verify` on a commit is still allowed when
pre-commit fails only on files you did not touch.

After pushing to `main`, wait for that push's CI run (`gh run watch <id> --exit-status`, in the
background, no polling loop) and fix a red run before starting other work.

The desktop app (`apps/`, `packages/`, `docker/`) has its own rules in `.claude/rules/desktop.md`.

## On-disk names
Paths, env vars and the hook tag are load-bearing on data that already exists on user machines:
`crates/berth-core/src/paths.rs` (runtime dir, socket, pidfile, endpoint file, data dir, database),
`crates/berth-core/src/env.rs` (env vars) and `crates/berth-daemon/src/hooks/installer.rs` (the hook
tag and the Cursor rule file). Changing any of them needs a migration, not a find-and-replace — the
tests pass either way, and existing installations lose their sessions, pins and settings.

The pacer → berth rename is the precedent: every old name sits in `crates/berth-core/src/legacy.rs`,
and `crates/berth-daemon/src/pacer_migration.rs` copies pacer's data dir into an absent berth one on
first start, never touching the old one. Keep it until nobody runs pacer 0.20 any more. The
Makefile's `dev-seed` target and `docs/configuration.md` quote the same paths, so keep the three in
step.

## Publishing
Releasing is automatic and described in `docs/releasing.md`: a `version` bump in the root
`Cargo.toml` landing on `main` builds the CLI and the desktop installers for every platform, tags the commit, publishes the GitHub release
— one workflow, no button. The `Weekly release` workflow makes that bump every Monday from the
`## Unreleased` entries, so never bump `version` by hand unless an extra release is what was asked
for; every other change leaves it alone.

Repository visibility stays a human decision: never change it on your own.

## Issues
Filing, triage, fixing and release of an issue follow `docs/issues.md`. Working one: read it with its
comments first; a bug fix starts with a failing test; the commit body ends with `Fixes #<n>`
(`Refs #<n>` for a part); a `CHANGELOG.md` line ends with `(#<n>)`; then label `fixed-on-main` and
comment the commits. Ask before posting to GitHub.

To file an issue, follow the `file-issue` skill (`.claude/skills/file-issue/SKILL.md`; Claude Code: `/file-issue`).

## Features backlog

Ideas not yet built are GitHub issues labelled `backlog` (`gh issue list --label backlog`): what is
built, what is missing with `file:line`, and where the idea comes from. File a new idea the same way,
per `docs/issues.md`. There are no milestones: the plan is the vision issue and `VISION.md`'s Now list.
