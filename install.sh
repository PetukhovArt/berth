#!/bin/sh
# berth installer — installs or updates the `berth` binary.
#
#   curl -fsSL https://raw.githubusercontent.com/PetukhovArt/berth/main/install.sh | sh
#
# Running it again updates in place.
set -eu

REPO="PetukhovArt/berth"
SOURCE_DOCS="https://github.com/$REPO/blob/main/docs/getting-started.md#build-from-source"

say() { printf '%s\n' "$*"; }
err() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

check_os() {
    case "$(uname -s)" in
    Darwin | Linux) ;;
    # This script is the unix path. berth itself runs on Windows too — it is
    # installed there from the release zip or with cargo, neither of which
    # needs a shell.
    *) err "this installer is for macOS and Linux. On Windows: cargo install --git https://github.com/$REPO berth --locked (see docs/windows.md)" ;;
    esac
}

install_from_source() {
    say "berth releases publish Windows builds only for now: there is no $(uname -s) build to download."
    command -v cargo >/dev/null 2>&1 ||
        err "build berth from source instead: get Rust from https://rustup.rs and re-run this script, or see $SOURCE_DOCS"
    say "building from source with cargo (this takes a few minutes)..."
    if [ -n "${BERTH_VERSION:-}" ]; then
        cargo install --git "https://github.com/$REPO" --tag "v${BERTH_VERSION#v}" berth --locked --force
    else
        cargo install --git "https://github.com/$REPO" berth --locked --force
    fi
}

main() {
    check_os
    install_from_source
    installed="$HOME/.cargo/bin/berth"

    version=$("$installed" --version 2>/dev/null || echo berth)
    say "installed $version → $installed"

    bin_dir=$(dirname "$installed")
    case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) say "note: $bin_dir is not on your PATH — add: export PATH=\"$bin_dir:\$PATH\"" ;;
    esac

    # Replacing the file doesn't touch an already-running daemon: sessions keep
    # running on the old binary until it's restarted, and `berth kill` is the
    # user's call because it stops every session. `berth upgrade` handles this
    # itself (shutting down an idle daemon) and suppresses the note via
    # BERTH_UPGRADE_HANDOFF.
    if [ -z "${BERTH_UPGRADE_HANDOFF:-}" ] && pgrep -f 'berth daemon' >/dev/null 2>&1; then
        say "note: a berth daemon from the previous version is still running."
        say "      run 'berth kill' to restart onto the new one (stops all sessions)."
    fi
}

main
