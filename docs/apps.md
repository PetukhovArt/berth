# Apps

An App is a small page that runs in a Berth panel. It is one HTML document with its script and style
inline, and it reaches Berth only through the App Bridge: a closed list of tools, each behind a
permission the App names in its manifest. An App has no network, no other files and no secret storage.

Start one with `berth apps new <dir>`, check it with `berth apps check <dir>` and publish it with
`berth apps publish <dir>` ([command reference](cli.md#apps)).

## Opening an App

`Open App…` in the command palette, or the Apps button at the foot of the sidebar, lists the Apps you
can open; a click opens one in a dock panel. The panel header shows the App's title, its scope and
what it may do. A call the App may not make shows its reason at the foot of the panel, and the App
keeps running. An App that does not answer `ui/initialize` within 5 seconds shows an error; `Reload`
reads it again.

## Where an App lives

| Scope | Folder in the Hub Store | Hub | Who may save it |
|---|---|---|---|
| `personal` | `members/<member id>/apps/<name>/` | the hub on this machine | you |
| `workspace:<id>` | `workspaces/<id>/apps/<name>/` | the team hub | `store.team` holders |
| `org` | `org/apps/<name>/` | the team hub | `store.team` holders |

An App an Agent publishes waits for its owner to approve it in the Inbox. A name opens your personal
App first, then the App of the open team Workspace, then the Organization's. When one of them cannot
be opened, the next one opens with a notice that says why.

## The folder

```
review-queue/
  app.yaml      # the manifest
  index.html    # the App, one self-contained document
```

A fork of a default App also holds `base.html`, the default it was last based on. Any other file in the
folder fails the check.

`index.html` may be at most 256 KB. Put scripts, styles and images inline (`data:` URLs); a link to
another file or site does not load.

## The manifest

The format is [`app.schema.json`](app.schema.json), generated from the Rust types.

```yaml
v: 1
name: review-queue          # lowercase letters, digits and -; equals the folder name
title: Review queue         # shown in the panel header
scope: personal             # personal, workspace:<id> or org
bridge: 1                   # the App Bridge version the App was written for
permissions: [sessions.read, channels.read]
fork:                       # only on a fork of a default App
  of: board
  base: "<version of the default it was last based on>"
```

The App version is a hash of the manifest and `index.html`; `berth apps check` prints its first 12
characters.

## The App Bridge

This Berth speaks App Bridge 1. A manifest whose `bridge` this Berth does not speak fails the check.
The full list is pinned in [`app-bridge.json`](app-bridge.json).

| Permission | Lets the App | The publisher must hold |
|---|---|---|
| `sessions.read` | read your Sessions | nothing: it reads only your own machine |
| `channels.read` | read Channels | `channels.read` |
| `channels.post` | post to Channels | `channels.post` |
| `rules.read` | read rules and their runs | `rules.read` |
| `rules.write` | start your personal rules | `rules.write` |

| Tool | Needs | Returns |
|---|---|---|
| `sessions_list` | `sessions.read` | your Sessions: id, name, Agent Kind, status, Attention, Project and branch |
| `channels_list` | `channels.read` | the Channels you are in |
| `channel_read` | `channels.read` | the entries of one Channel |
| `channel_post` | `channels.post` | the posted entry, tagged `app` |
| `rule_runs` | `rules.read` | rules with their runs: each run's Event kind, time and step states |
| `event_emit` | `rules.write` | the id of the `app.called` Event queued for your personal rules |

`channel_read` takes `{"channel": "<key>", "after": <seq>}` (`after` may be left out), `channel_post`
takes `{"channel": "<key>", "content": "<text>"}`, `event_emit` takes
`{"action": "<name>", "data": <any JSON>}` (`data` may be left out), and the other tools take no
arguments.

`event_emit` sends the Event `app.called` with `app` (the App's name), `action` and `data` to the hub
on this machine, so a personal rule `on: app.called` can start on it and filter on the App and the
action. An App may emit once every 5 seconds; a call sooner is refused.

A call to a tool whose permission the manifest does not list is refused, and the reason names the App
and the missing permission. Every call goes out as you, so the hub also refuses what you may not do.
A post from an App never prompts an Agent, not even yours when it mentions one. An App calls a tool the way an MCP Apps page does: JSON-RPC 2.0 over
`postMessage` to its host, `ui/initialize` first, then `tools/call`. The starter `index.html` that
`berth apps new` writes holds a small client for this.

## Default Apps and forks

Berth ships one default App, `board`: a card for each of your Sessions with its status, and the open
questions of your Channels. A name you have no App for opens the default of that name.

`berth apps fork board` copies the default into your personal Apps with `base.html`, the default it
was copied from, and `fork` in the manifest. Change it there like any other App. When an update of
Berth ships a changed default, `berth apps list` marks the fork as behind, and
`berth apps rebase board` merges the new default into your changes with `git merge-file`. A clean
merge is saved with the new base; when you and the default changed the same lines, nothing is saved
and the marked `index.html` waits in `app-rebase/board/` in the data directory, beside `base.html`
and `default.html`.

The panel does the same: a default App's panel has `Fork`, a fork that is behind shows a notice with
`Rebase`, and a rebase that stops at conflicts offers `Resolve with an Agent`, which opens the New
Session form with a prompt that names the folder and ends with `berth apps publish`.

A fork that this Berth can no longer open, for example one written for an App Bridge version it does
not speak, opens as the default with a notice that says why.

## Secrets

An App runs in two nested frames with `sandbox="allow-scripts"`, and the outer one sets a Content
Security Policy that allows only inline script and style and `data:` and `blob:` images. The App
cannot fetch, load a file, open a window or navigate away. One leak remains: a
`<link rel="preconnect">` to a host still opens a connection to that host, so an App can send a short
string out in the host name. Open an App only if you trust whoever published it.

An App has no place for a secret. A key written into `index.html` is stored in clear text in the Hub
Store, where everyone who can read the Hub Store sees it. An App that needs an outside service asks a
rule to call it.
