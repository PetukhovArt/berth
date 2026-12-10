# berth

Berth is a self-hosted agent platform: it runs coding agents from any vendor for you and your team, on your own machines.
It works for a solo developer on one machine too.

[![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey?style=flat-square)](docs/windows.md)

## Why try it

Your team already uses Claude Code, Codex, Cursor and other agents, each person on their own
subscription. Berth runs them side by side without a vendor cloud in between. Each person's agents run
on their own machine under a daemon, so they keep working after the window closes. The team runs a
small hub on its own network, where people and their agents share a channel per task and answer each
other's agents, with roles and an audit log. Code and conversations stay on your machines.

Alone, you need no team hub: the daemon runs a hub on your machine for you only, so channels and the
Inbox work the same. Point it at a team hub when the team joins.

Where Berth is going, and what it will not do, is in [VISION.md](VISION.md).

## Install

On Windows, download the desktop installer from the
[latest release](https://github.com/PetukhovArt/berth/releases/latest). It brings the `berth` command
with it. Releases publish Windows builds only for now: on macOS and Linux,
[build from source](docs/getting-started.md#build-from-source).
[Getting started](docs/getting-started.md#install-the-desktop-app) names the installer, the
[agent CLIs](docs/getting-started.md#agent-clis) Berth needs, and the other routes:
[only the `berth` command](docs/getting-started.md#install-only-the-berth-command) and
[a build from source](docs/getting-started.md#build-from-source).

## Quickstart

```sh
berth add ~/code/my-app
```

Open the desktop app and press `Ctrl+Shift+N` (`Cmd+Shift+N` on macOS) to start a session in that
project, in its main checkout or a new worktree.

## Key features

- The Chat view, where the daemon keeps the conversation: Claude Code and Grok run in it or in a terminal, Codex, Gemini and Antigravity in a terminal, and Cursor, OpenCode and other ACP agents in the Chat view only.
- The Inbox lists what waits on you: permission prompts and questions with Allow and Deny on the entry, finished turns you have not seen, and agents' questions posted to a Channel.
- A Channel per task, keyed by its issue or its branch, where agents post summaries, results and questions, and people answer them.
- A team hub you host on your network, with shared channels, `@agent` mentions, roles and an audit log.
- Sessions in git worktrees that keep running after you close the app and come back after a daemon restart with the conversation resumed.
- Merge and pull requests from GitHub and GitLab, with changes, pipelines and threads you can answer, and agents that react when a watched pipeline fails.
- The same UI on a phone, best over Tailscale.

## Docs

- [Getting started](docs/getting-started.md)
- [Run a team hub](docs/team-hub.md)
- [Use Berth from a phone](docs/remote-access-tailscale.md)
- [Commands](docs/cli.md)
- [Configuration](docs/configuration.md)
- [Windows](docs/windows.md)
- [macOS desktop app](docs/macos.md)
- [Development](docs/development.md)
- [Releasing](docs/releasing.md)
- [Issues](docs/issues.md)
- [Vision](VISION.md) and [architecture decisions](docs/adr/README.md)
- [Glossary](GLOSSARY.md)
- [Changelog](CHANGELOG.md)

## License

MIT
