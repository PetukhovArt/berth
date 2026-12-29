# Releasing

Two channels:

| Channel | Who it serves | Built by |
|---|---|---|
| GitHub release | the Windows desktop installer and the app's updater, `berth upgrade` on Windows, manual downloads | `.github/workflows/release.yml`, on a version bump |
| `cargo install --git` | macOS and Linux (`install.sh` runs it), source builds anywhere | nothing to do |

crates.io is not a channel: the workspace pulls a patched `vt100` through `[patch.crates-io]`, and
`cargo publish` refuses a patched dependency. `cargo install --git` is unaffected: it builds the
workspace as it stands, vendored fork and all.

Releases publish Windows x64 builds only for now: nobody is known to run the macOS or Linux builds, and
those runners were most of a release's wall time. The unix code stays in the crates and builds from
source ([getting started](getting-started.md#build-from-source)), but CI no longer lints or tests it.
Bringing a platform back means its entries in the `build` and `desktop` matrices with its packaging
steps, its `latest.json` entry and release files, a download in `install.sh`, and a runner for the
`clippy` and `test` jobs in `ci.yml`. A working copy built from a checkout (`scripts/install-app.ps1`,
`scripts/install-app.sh`) still updates by rebuilding `main`, see
[update and rollback](windows.md#update-and-rollback).

## Cutting a release

A release is a `version` bump in the root `Cargo.toml` (`[workspace.package]`) landing on `main`.
The `Weekly release` workflow (`.github/workflows/release-weekly.yml`) makes that bump every Monday
at 06:00 UTC:

- With nothing under `## Unreleased` in `CHANGELOG.md` there is no release that week.
- With CI on the head of `main` not green the week is skipped with a failed run.
- Otherwise it picks the version: the minor goes up when the section has an `Added`, `Changed` or
  `Removed` line, the patch when it holds fixes only. It bumps `Cargo.toml` and `Cargo.lock`, turns
  `## Unreleased` into `## <version> (<date>)` under a new empty `## Unreleased`, and pushes the
  commit `chore: release <version>` to `main`. No pull request is opened: the repository does not
  let GitHub Actions create one.

`main` takes changes only through a pull request its owner approved. The workflow gets past that
rule with the `RELEASE_DEPLOY_KEY` secret, a deploy key with write access that the `protect main`
ruleset lets through. A push made with it starts the `Release` workflow, which a push made with
`GITHUB_TOKEN` would not.

`gh workflow run release-weekly.yml` releases now, and `gh workflow run release-weekly.yml -f
dry_run=true` runs every step without pushing. A push that edits the workflow runs it as a dry run on
its own, so a broken workflow shows up then rather than on Monday. A bump by hand still works the same way, so do not
bump `version` as part of unrelated work.

The `Release` workflow does the rest in one run:

1. `gate` reads the version and asks whether `v<version>` is already tagged. On every other push to
   `main` it is, and the run stops there: a push that changes no version costs one 30-second job.
2. `build` compiles Windows x64 and uploads `berth-x86_64-pc-windows-msvc.zip`, the archive
   `berth upgrade` downloads.
3. `desktop` builds the desktop app with `--features updater,voice` (`voice` is the local speech engine)
   and `apps/desktop/src-tauri/tauri.release.conf.json`, which bundles `berth` beside the app and turns on
   the updater. The engine needs CMake and libclang, which the runner image carries; the job sets
   `LIBCLANG_PATH` and `CLANG_PATH` for LLVM and installs what is missing.
   `tauri.release.voice-windows.conf.json` also packs `sherpa-onnx-c-api.dll` and `onnxruntime.dll` into the
   installer next to the app. It uploads the installer, which is also the package the updater installs,
   with its signature:

   | Platform | Installer | Updater package |
   |---|---|---|
   | `windows-x86_64` | `berth-desktop-x86_64-windows-setup.exe` (NSIS, per user) | the same file |

4. `release` tags the commit, writes `latest.json` (version, this version's notes, and the URL and
   signature of the `windows-x86_64` updater package) and attaches it with the archives and installers to a
   GitHub release whose notes are this version's `CHANGELOG.md` section.

The installed app reads `https://github.com/PetukhovArt/berth/releases/latest/download/latest.json`, and
installed Windows apps read it forever, so its shape stays. A macOS or Linux app installed from an older
release finds no entry for its platform there, so its update check fails; its user moves to a build from
source.

Packages are signed with the updater key. Its public half is `plugins.updater.pubkey` in
`tauri.release.conf.json`; the private half is the `TAURI_SIGNING_PRIVATE_KEY` secret (with
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` when the key has one). Without the secret the `desktop` jobs fail.
A new key pair (`pnpm --filter @berth/desktop exec tauri signer generate`) means installed copies stop
accepting updates until their users install a release signed with the new key by hand.

The tag is the record of what shipped, not the trigger. It has to be, because a tag pushed with
`GITHUB_TOKEN` starts no workflow (GitHub's guard against a workflow triggering itself). Tagging by
hand still works and re-releases that exact commit; a tag whose version disagrees with `Cargo.toml`
fails the gate before anything is built.

To check the build without releasing, run the workflow from the Actions tab
(`workflow_dispatch`); it builds everything and skips the release job.

`install.sh` downloads no release asset: it runs `cargo install --git`, which needs the user's git
credentials while the repository is private.

## After a release

Upgrading while a daemon is running is safe: sessions keep running on the old binary until someone runs
`berth daemon stop`. `berth upgrade` says so, and refuses to replace a local `cargo build` unless passed
`--force`. It installs the version `latest.json` names, so the CLI and the desktop app stay on one
version.

The desktop app installed from a release updates itself as [getting started](getting-started.md#updates)
describes. Its daemon keeps running across the restart; only a release that changes the daemon protocol
makes the app restart the daemon onto the bundled `berth`.
