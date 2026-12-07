# Development

Everything below is the unix workflow. On Windows there is no `make`; the equivalents are in
[windows.md](windows.md#development-loop).

```sh
make help                 # every target
make check                # typecheck, the fastest feedback
make ci                   # the whole gate: fmt check, clippy, tests
cargo build --release     # → target/release/berth
cargo test                # unit + end-to-end suite (spawns real daemons/PTYs)
```

Never run freshly built code against your real daemon. `make dev` builds `berth`, starts a daemon on an
isolated instance (its own socket, database and app settings, one per checkout) and runs the desktop
app against it. `make dev AGENT=/bin/cat` stubs agent spawns. `make dev-seed` copies your real
projects and settings into the instance, `make dev-reset` wipes it, `make dev-ls` lists every
checkout's instance.

## Layout

| Crate | What it owns |
|---|---|
| `berth-core` | shared protocol, entities, paths, transport |
| `berth-daemon` | PTYs, SQLite, hook receiver, status engine |
| `berth-hub` | the team hub: members, roles, channels, events |
| `berth-transcripts` | reading Claude, Codex and Grok transcripts, and the conversation search index |
| `berth` | the binary: the daemon and its subcommands |

The desktop app is `apps/desktop` (the Tauri shell) and `apps/web` (its Vue UI), with shared UI in
`packages/`. `apps/model-router` is a small Node proxy that speaks the Anthropic API and forwards each
request along a chain of providers.

The desktop app's local speech engine is the `voice` cargo feature, off by default, so
`cargo build -p berth-desktop` and `make dev` need no extra tools. Pass `--features voice` to cargo or
`tauri dev` to build it in; what it needs is in [windows.md](windows.md#speech-engine) and
[macos.md](macos.md#desktop-working-copy), and what it does in [configuration](configuration.md#voice).

`factory/rules/` holds the rules that run this repository's own issues through the factory: an issue
labelled `factory-inbox` gets a `jig:triage` run, and its exit moves the Work Item and goes to the
issue's Channel. An issue to build gets a plan card from `jig:planner`; once the owner approves it,
`jig:examiner` writes hidden scenarios, `jig:implementer` builds the plan on the branch
`factory/<issue>` in its own Worktree, and `jig:verifier` checks the visible and the hidden
scenarios, with two rounds before the owner is asked. The Channel then shows the evidence, what was
not checked and the risk; a low risk is pushed to `main` fast-forward by policy, any other waits for
the owner, and a push the pre-push checks refuse goes back to the implementer once. An issue
triage splits gets a split card from `jig:splitter`; once the owner approves it, its slices become
child issues, and the ones for the factory come back through the intake label in their order. Publish them with `berth rules apply factory/rules/<file>.yaml` on a daemon whose
Workspace is bound to this repository (`berth tracker bind`) and has a project named `berth`.

`vendor/vt100` is a patched copy of the terminal parser, wired in through `[patch.crates-io]`; the
daemon's ConPTY unicode probe test rebuilds captured output with it. Don't bump or replace it.

[ARCHITECTURE.md](../ARCHITECTURE.md) is the map of how the pieces fit; [GLOSSARY.md](../GLOSSARY.md) is
the domain vocabulary. Read both before touching IPC, hooks or the daemon.

## Releases

[releasing.md](releasing.md) describes how a release happens and when `version` changes, and what it
ships: the Windows `berth` zip, the Windows desktop installer and the updater feed.
