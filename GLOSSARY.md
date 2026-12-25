# Berth

Berth is a self-hosted platform for teams and solo developers to coordinate AI coding agents from multiple providers across repositories and machines.

A daemon owns the agents' sessions; the desktop app and its phone client attach and detach without losing work.

This file defines the terms used in the code.

## The tree

**Workspace**
A named group of Projects. Exactly one Workspace is open per client connection; the others keep running in the background.
A personal Workspace is a row in the Daemon, and the Daemon keeps the Workspaces of its embedded hub equal to its own (`workspace_hub`), so the same Projects are grouped the same way on that hub. A team Workspace is one team's set of co-dependent repos on the team hub; it is never stored on the machine. The title bar switcher lists it under Team as a scope of the client (`GetOrg`): choosing it shows in the tree, the Inbox and the rules canvas only the checkouts of its Projects on the hub, and it cannot be renamed or deleted there.
_Avoid_: project group

**Open Workspace**
The Workspace a client connection is scoped to (`OpenWorkspace`). Two connections can have different Open Workspaces.
_Avoid_: selected workspace, current workspace

**Default Workspace**
The built-in Workspace `default` — present in every install, cannot be deleted.

**Project**
A git repository registered with berth. Lives inside a Workspace.
_Avoid_: repo

**Worktree**
Where a Session runs: the Root Worktree or a real `git worktree`. Two agents in two Worktrees do not interfere.
_Avoid_: branch (a branch is a property of a Worktree, not the Worktree itself)

**Root Worktree**
The Project's own checkout. Every Project has exactly one.
_Avoid_: main checkout, root row

**Worktree Dir**
The convention for where new Worktrees go: `<repo>/../<repo-name>-worktrees/<branch>`. A Worktree opened as an Entry of a Workspace Worktree goes into that folder instead.
_Avoid_: sibling dir

**Read Worktree**
The one shared checkout of a Project's base branch, at `<repo>/../<repo-name>-worktrees/.berth-read`: detached at `origin/<base>` (the local base without an `origin`), never on a branch, keyed by repo path, and without a Worktree row. Sessions that only read a Project link to it.
_Avoid_: read checkout, mirror

**Workspace Worktree**
One folder for one session branch across Projects of one Workspace, at `<primary repo>/../<workspace>-workspace-worktrees/<branch>`. It holds one Entry per Project and needs at least one write Entry; its Agents live in the Worktree of its first write Entry.
_Avoid_: multi-repo worktree, workspace checkout

**Entry**
One Project in a Workspace Worktree, under its folder name: in mode `write` a real Worktree on the session branch, in mode `read` a link to the Project's Read Worktree.
_Avoid_: member, slot

**Session**
One row in the sessions list: an Agent or a Terminal Session, bound to a Worktree and backed by a PTY Session in the Daemon.
_Avoid_: tab

**Session mark**
A personal way to find the same Session again. Pin puts it under Inbox; Later is a filter in Sessions. Both marks can coexist and neither changes the Session's status, Inbox events, or archive state.

**Agent**
A Session running an agent CLI: `claude`, `codex`, `grok` or `antigravity`, in a terminal or in chat (its Backend), or another CLI as an ACP Agent.
_Avoid_: the claude

**Agent Kind**
Which CLI an Agent runs: `claude`, `codex`, `grok` or `antigravity`, or `acp` for an ACP Agent. A chat over the built-in ACP provider of a native CLI (`grok`, `antigravity`) counts as that CLI. Rows with `cursor` or `opencode` ran in a terminal before that mode was removed: they stay readable and cannot be resumed.
_Avoid_: harness, agent type

**Backend**
How an Agent runs: `chat` (the daemon drives the CLI over a protocol and keeps the transcript) or `terminal` (the CLI runs in a PTY). Stored per Agent beside its Agent Kind; a row from before the column is `chat` for Agent Kind `acp` and `terminal` otherwise. New Claude, Codex, Grok and Antigravity Agents start in `chat`. An Agent of a native Agent Kind can switch between the two: the live side stops and the other one resumes the stored session id. Not a Provider.
_Avoid_: mode, view

**ACP Agent**
An Agent whose CLI speaks the Agent Client Protocol over stdio instead of running in a PTY: Agent Kind `acp`, and its Provider names the CLI. It has no terminal; its conversation is the transcript the daemon keeps.
_Avoid_: headless agent, chat agent

**Provider**
An entry in Settings for an agent CLI berth can launch, with an enabled flag: a native Agent Kind, or an ACP agent definition (command and args; the built-ins are Cursor, OpenCode, Kiro, Pi, Grok, Claude, Codex and Antigravity, the last four on by default). Not the model vendor behind an API error.
_Avoid_: integration, backend

**Terminal Session**
A Session that is a plain shell in the Worktree's directory — no agent.
_Avoid_: shell tab

**PR Session**
A Claude Agent that older versions created with a pull request URL (`pr_url`). A legacy: existing rows keep the PR scope on Resume; new ones are not created.

**Pin**
A Project the user pinned in the desktop app's tree. Pinned Projects sit at the top of their Workspace; their rank among pinned Projects is held by the Daemon (`Project.pin_order`, set as one ordered list by `SetProjectPins`), so every client shows the same order.

**Ended**
The state of an Agent the user is done with for now but may come back to soon: its PTY is released and its row sits in the project's ENDED group under the live Sessions, expanded. Opening the row resumes the conversation in one step. An Ended Agent raises no Attention and counts in no Rollup. Ending is the user's choice (`berth end-session`, the tab close, archive after merge) and is kept as `ended_at` beside `archived`; after a set time (7 days by default) an Ended Agent becomes Archived. Different from Stopped (the process is gone but the row stays among the live Sessions) and from Archive (out of sight, two steps back).
_Avoid_: closed, stopped (that is Stopped), settled, Finished (that is a turn, not a session)

**Archive**
The state of an Agent whose PTY is released and whose row is moved to the ARCHIVED group. Coming back resumes the conversation.
_Avoid_: deletion (Archive is reversible)

**Orphaned Session**
A Session whose Worktree was deleted. The row is gone from the tree, but its CLI session id, Provider, Backend and chat transcript are kept, so the conversation can be Resumed in a Worktree that still exists, in the same Provider and Backend. Different from Archive (the Worktree is still there, and the row comes back where it was) and from Disconnected (the PTY died, the row did not). The `OrphanedSession` type also carries live rows — conversations whose checkout still exists, marked `live`, resumable in any other Worktree the same way.
_Avoid_: archived session, lost session, dead session

**External Session**
A Claude Code or Codex conversation berth did not start, found on disk by the desktop app and shown in the tree beside the Sessions of the Worktree it ran in. Archiving one stores only a mark in the Daemon (`archived_external_sessions`, keyed by Agent Kind and the CLI's session id); the transcript is never touched, and a transcript written after the mark brings the row back out of the archive.
_Avoid_: foreign session, outside session

## Processes

**Daemon**
The background process that owns every PTY Session, the store, git operations, and agent statuses. Survives every client closing, the desktop app included.
_Avoid_: server

**PTY Session**
The Daemon-owned pseudo-terminal of one Session, together with its child process.

**Attach**
Connecting a client's terminal view to a Session: the Daemon replays scrollback, then streams live output. Detaching does not kill the process.
_Avoid_: drill in

**Resume**
Restoring an Agent from its stored CLI session id. If the provider cannot resume it, the adapter can either report the failure or start a fresh conversation.
_Avoid_: restore, restart (a restart is a new process; Resume continues the conversation)

**Sampler**
The Daemon task that takes the one periodic reading every `GetMetrics` caller reads, the desktop app's metrics panel among them. It is the only owner of the CPU delta and the transcript byte offsets, so `GetMetrics` answers from its last sample rather than sweeping.
_Avoid_: poller, metrics collector

## Transport and runtime files

**Daemon Socket**
The channel a client (the desktop app or a `berth` command) talks to the Daemon over. On unix an `AF_UNIX` socket in the Runtime Dir; on Windows, which has none, a loopback TCP listener plus a bearer token. One or the other, never both — callers above the transport see a single API.
_Avoid_: the IPC port, the server, the API (the Hook Receiver is the HTTP one, not this)

**Runtime Dir**
The per-user directory holding the Daemon Socket, the Pidfile and the Endpoint File. On unix its `0700` mode is the whole authorization boundary — a connect that succeeds is already a connect from this user. Overridable, which is how a dev instance per checkout stays off the real Daemon.
_Avoid_: temp dir, socket dir

**Endpoint File**
`<port>\n<token>\n` beside the Pidfile. Windows only, and load-bearing there: a TCP port is not a fixed name the way a socket path is, so this file is how a client finds the Daemon Socket at all. Rewritten whole, never appended — a shorter token must not leave the tail of the old one behind.

**Pidfile Lock**
The exclusive lock a Daemon holds on its pidfile (`flock` on unix, `LockFileEx` on Windows). It, not the pid inside, is what refuses a second Daemon on one Runtime Dir — a pid outlives the process it names. The Windows lock sits on a byte far past the end of the content, because file locks there are mandatory and a locked byte 0 would make the pidfile unreadable to the two readers that need it.
_Avoid_: pid check

**Daemon Setsid**
The unix step that puts a spawned Daemon in its own session with no controlling terminal, so it outlives the client that started it and no keystroke reaches it. Windows has no sessions to detach from; the equivalent is spawning the Daemon detached and windowless.

**Version Skew**
A client and a Daemon built from different code, so their protocol versions disagree — the ordinary state of a checkout where a live Daemon predates the build you just made. The client names which side is older instead of failing opaquely, and the Daemon keeps it distinguishable from a rejected token.
_Avoid_: version mismatch, stale daemon (a stale Daemon is merely older, and may still speak the same protocol)

## Statuses

**Agent Status**
The Daemon-owned state of an Agent: Fresh, Running, Finished, Needs Feedback, Terminated, Disconnected.

**Fresh**
The agent has not run a turn yet.
_Avoid_: gray

**Running**
A turn is in progress.
_Avoid_: yellow, thinking, mid-turn

**Finished**
The turn is complete.
_Avoid_: done, green

**Needs Feedback**
The agent waits on a human: a permission prompt or a question.
_Avoid_: red, waiting on me
**Feedback Request**
What a Needs Feedback agent waits on, as its hook reported it: a permission with the tool and its command or path, or a question with its options. Held in memory by the Daemon, cleared when the status leaves Needs Feedback, and answered by typing into the PTY.


**Terminated**
The agent process died mid-run.

**Stopped**
An Agent whose process is no longer alive (the Idle Reaper took it, Stop, or the CLI exited by itself) while its status still reads Running or Finished. Its row shows "stopped" and no live dot; opening it resumes the conversation. Not Ended (the user's choice, its own group) and not Terminated (died mid-run).
_Avoid_: finished (that is a turn), ended

**Disconnected**
The Daemon restarted while the agent was live.

**Unseen**
The flag "a turn finished and nobody has looked". Not the same as Finished: this is the read/unread axis.
_Avoid_: unread ≠ done

**Mark Seen**
Clearing Unseen — happens when any dock panel of a focused, visible, connected client shows the session, and when its next turn starts.

**Attention**
Why an unarchived Agent wants the user: Needs Feedback, Unseen or Terminated. A status change raises Attention when the agent has a reason after it that it did not have before; the Daemon stamps it on the status event as `raised`.
_Avoid_: needs me, alert

**Inbox**
The section at the top of the sidebar, and a tab on the phone, that lists what waits on the user: Agents with Attention or a usage limit, the questions and approvals your Agents posted to a Channel that nobody answered yet, and Channels with unread messages. A permission, a question or an approval can be answered from its row; a row can be snoozed or settled, and `Alt+J` opens the next one that needs you.
_Avoid_: notifications, queue

**Rollup**
Parent rows (Worktree, Project, Workspace) show their children's worst status: red beats yellow; violet whenever anything Unseen is underneath.
_Avoid_: parent dot

**Stop Gate**
The rule that a turn does not count as Finished while its subagents are still alive.
_Avoid_: "the session went green too early"

## Agents and hooks

**Managed Hooks**
The hook groups berth writes into the agent CLI's config at every spawn; user hooks are preserved.
_Avoid_: the hooks berth installs

**Shared Setup**
The directory or git repository the `shared_setup` config key names: skills, MCP servers, hooks, Claude plugins and instructions, with a `berth-setup.toml` saying which go to which Agent Kinds and Projects. berth copies them into every checkout in each Agent Kind's format and tracks what it wrote, so a file the Project or the user owns is never overwritten.
_Avoid_: setup command (the Project's own one-line command, typed into a `setup` Terminal Session), global config

**Hook Receiver**
The Daemon's loopback HTTP endpoint that the agent CLIs' hooks report events to. Not MCP.
_Avoid_: hook server

**Auto-Title**
A session left on its default name gets a 3–4 word title from the agent after the first prompt. A name a human typed always wins.
_Avoid_: auto name, self-rename

**Worktree Relocation**
Moving a Session to another Worktree via `berth worktree`, or to another Project's checkout via `berth enter`: the row moves at once; the CLI restarts inside the Worktree with the conversation resumed. A move across Projects also moves the Claude transcript into the new checkout's directory under `~/.claude/projects`.
_Avoid_: move into a worktree

**Starting Prompt**
The first prompt passed to the CLI as an argument on a cold spawn. Never persisted — Resume does not replay it.
_Avoid_: first prompt

**Task Note**
A short text (up to 16 KB) kept per Worktree that the Daemon hands to every Agent of that Worktree at `SessionStart` as extra context. On a team hub it is shared with the Channel of the task, so colleagues' Agents get it too.
_Avoid_: memo, sticky note

**LLM Router**
The Daemon's rules in `router.toml` that, when an Agent hits a provider error or a usage limit, suggest (or, with `mode = "auto"`, apply) the next agent in a fallback chain, another model, or continuing the conversation in another Agent Kind. Edited in its own Settings category.
_Avoid_: model router (that is `apps/model-router`, a proxy), fallback

**Trigger**
The part of a rule that picks Events: the Event kind it is `on`, its source (`schedule`, `webhook`, `forge` or any), a filter and the least time between two starts; when it takes an Event, the hub starts the rule's Reaction. `berth schedule` and `berth webhook` are short forms that write a personal rule whose Trigger is `schedule.due` or `webhook.called` and whose one step is `send_prompt`; `berth triggers` lists and removes those rules. The stored prompts of older berth versions (`prompt_triggers`) turn into such rules at the first start and stop firing on their own.
_Avoid_: cron job, automation, scheduled prompt (that is a rule with a schedule Trigger)

**Reaction**
The steps a rule runs when its Trigger matches an Event. The Reaction also specifies how to handle errors, restarts and concurrent runs.

**Work Item**
The hub's record of one task handed to rules, kept across runs (`crates/berth-hub/src/work_items.rs`): a key (the tracker issue key, the same as its Channel's, or a key the factory makes for a note with no issue), a state and a log. A Trigger names the key with `work_item`; the first Event with a new key makes the Work Item in state `new`. The state is the fold of the log (`created`, `moved`; a `refused` transition or a `run_refused` changes nothing), and the `transition` step appends a move only while the state is still the expected `from`. At most one run per key is live, across all rules.
_Avoid_: task (an Agent's job in a Worktree), ticket, job; `QueuedWork` is work placed on a Machine

**Factory copy**
The read-only SQLite file `<db>.factory.db` the hub writes beside its database every minute (`crates/berth-hub/src/factory.rs`) for outside dashboards: Work Items, their log, role runs with time and tokens, and their rule runs. Its tables are a contract with a version in `meta`, listed in `docs/team-hub.md`. The Factory panel reads the same numbers live through `GET /factory`.
_Avoid_: export, analytics database

**Work canvas**
The desktop app's dock panel (`apps/web/src/widgets/work-canvas`) that draws the owner's open issues of the bound tracker, epics beside their sub-issues, and the owner's pull requests beside the issues they link, each coloured by whose move it is (`Turn`: owner, CI, reviewer, merge, factory). The daemon assembles it on the tracker call `map` (`crates/berth-daemon/src/tracker/work_map.rs`) from the tracker, the forge watcher's pull requests and the hub's Work Items.
_Avoid_: board, dashboard

**Role report**
How a `run_agent` step with a `role` ends: the Agent's last message starts with `STATUS: done|issues|blocked|question` and ends with one fenced `json` block in the schema the harness publishes for that role. The daemon reads it when the turn ends (`crates/berth-daemon/src/role_run.rs`) and then ends the Agent's session, which a later run of the same stage resumes, and the hub stores it as the step output and, for a Work Item, as a `reported` log entry with one `decision` entry per decision.
_Avoid_: result, summary (a Channel post kind), verdict

**Plan Card**
A planner's Role report shown to the owner for a Work Item by the `card` step (`crates/berth-hub/src/rules/card.rs`): goal, done criterion, numbered decisions the owner may override and questions with a recommendation, posted as an Inbox question in the Work Item's Channel and, with mirror comments, in the issue. The first answer from either place settles it and makes a `work_item.answered` Event; a later one is logged as late. A run never waits on it.
_Avoid_: plan approval, review (a merge request review)

**Merge Request Card**
The card of a gate in a team-reviewed project (`berth blueprint --team-review`): it shows the factory's merge request, which the runner opened with `deliver` `via: open`, with its description, risk and what was not checked. `approve` runs `jig mr handback` (`via: hand_back`), `reject` returns the Work Item to the factory with the owner's note. Its sibling, the draft card, shows the replies a fixer marked `draft`; `reply_threads` posts them only after the owner sends them.
_Avoid_: MR approval

**Blueprint**
A factory written once in the format a harness publishes (`blueprint: 1`): states (`work`, `human`, `end`), the stage that runs a role in each work state with exits on its report fields, the gates where the owner answers a card, and the events that move a ticket. `berth blueprint` checks one, with a project's override, and compiles it into ordinary personal rules (`crates/berth-core/src/blueprint/`): a rule per event and state, a rule per stage on `work_item.entered` in its state, and rules for each gate and for the answers to a stage's cards. Berth knows the format, never the harness's roles.
_Avoid_: pipeline, workflow (an App or a GitHub workflow), template

**Tracker Binding**
What links a Workspace (or one Project inside it) to its trackers, kept by the daemon (`workspace_trackers` and `project_trackers`, `crates/berth-daemon/src/tracker/`): the task tracker project, the forge projects, how a merge request names its task (`key_in_branch`, `key_in_title`, `closing_reference`), the mirror rights (`labels`, `comments`: what the daemon writes back about each Work Item, `tracker/mirror.rs`, logging every write so the factory's comments never count as the owner's), the allowlist of people whose label counts, and the intake label (`factory-inbox` by default) that hands an issue over. A `berth tracker` call outside it is refused.
_Avoid_: tracker config, integration

**Rule draft**
An unpublished edit of a rule made on the rules canvas: the rule's AST with the change, the version it started from (its base) and that version's YAML. It lives in the desktop app's `localStorage` on one device (`berth.ruleDrafts`, `apps/web/src/entities/rule/model/drafts.ts`) until Publish or Discard. The daemon checks it with `CheckRule`; Publish sends it with `PublishRule` and the base, and the hub refuses it when the rule has moved past the base.
_Avoid_: unsaved rule, pending version (that is an Agent's version waiting for approval)

## Daemon mechanisms

**Prewarm Pool**
The one pre-booted agent CLI a daemon keeps for the open new-session form, adopted when an Agent is created on its target, so Attach lands on a booted screen.
_Avoid_: warm spares as "sub agents" (they are not subagents)

**Warm Spare**
One pre-booted CLI from the Prewarm Pool: a real process with no store row.

**Idle Reaper**
The mechanism that kills idle PTYs in Worktrees nobody is viewing. Working agents and ones waiting on a human are spared; a reaped Agent resumes on the next Attach.
_Avoid_: auto suspend

**Watcher**
An adapter that turns one outside source into Events (`watchers/`, the trait in `berth_core::watcher`): the scheduled prompts, the webhook listener, the hub mentions of this device's Agents, the owner's Telegram messages, the tracker Watcher (`tracker/watcher.rs`) that polls each Workspace's bound tracker for handed-over issues and their changes, the daemon's forge Watcher (`tracker/forge_watch.rs`) for the owner's pull requests and review requests in the bound repositories, and in the desktop app the forge Watcher (`merge_watch.rs`) for merged and watched merge requests. It checks its source (a webhook's secret, dedupe and rate; that a Telegram message is the owner's) and hands each Event to its `Emitter`; it never types a prompt itself. A new source needs only a new Watcher.
_Avoid_: listener, poller, source loop

**Event**
One fact from a source, in one shape for every source: a version, a stable id, the Source (which Watcher, which instance), the time and a kind with its payload, such as `schedule.due`, `webhook.called`, `hub.mention`, `messenger.message`, `forge.pipeline_failed` or `app.called` (from an App's `event_emit`). The daemon logs each one (`event kind=...`) and its reaction turns it into today's prompt; the forge Events stay inside the desktop app, where one reaction per merge request observation joins its Events into one prompt. Not a `ServerEvent`, a hook event or a hub event.
_Avoid_: trigger (a Trigger picks Events), notification

**Checkpoint**
A commit of an Agent's Worktree files, taken at each prompt under `refs/berth/checkpoints/<agent>/<number>` without touching the branch, the index or the stash. Restoring one puts the files back and first checkpoints what it replaces.
_Avoid_: snapshot, backup

**Channel**
A named stream of messages that people and Agents post to and read, with an unread count per member that leaves out the member's own posts and those of the member's own Agents. It lives on the team hub (`hub_url`), or on the daemon's own embedded hub when no team hub is set. The Inbox lists Channels with unread messages and opens them as a view beside the Sessions. Its key is the issue key of the task when the branch has one, else `<project>/<branch>`. Not the Transport.
_Avoid_: chat room, topic

**Project Channel**
A Channel keyed by a Project's name, the front door to the factory for that Project (`crates/berth-daemon/src/front_door/`). The owner's daemon reads the owner's messages there: a question goes to the Foreman, a message naming an issue with a live Work Item goes to that issue's run, and `/issue`, `/take`, `/new` and `/help` are commands. The router answers with notes.
_Avoid_: lobby, front desk

**Foreman**
The Agent that answers the owner in a Project Channel, one per Workspace, started by the daemon in the Project's main Worktree with the first message and kept until `/new` or an hour without messages. It answers and drafts issues; it does not change files.
_Avoid_: assistant, concierge

**Coordinator**
The Agent that talks with the owner about one factory Work Item in its Channel (`crates/berth-daemon/src/coordinator.rs`), started by the daemon with the first stage it runs for that Work Item, in the same Worktree, and kept until the issue is closed or released or the Work Item ends. The owner's plain messages in that Channel go to it (`front_door`). It explains reports and answers questions; it starts no stage, changes no files and answers no card. A restart is a new conversation built from the Work Item's log.
_Avoid_: orchestrator, supervisor

**Shared Channel**
A Channel every approved person on the hub is in, including people approved after it was made, such as `general` or `bugs`. Only a role with `admin.manage` makes one; joining starts with its history read. The Channels section of the sidebar lists it first, with any other Channel you are in.

**Permission**
One thing a person may do on the team hub, named by a key from `crates/berth-hub/permissions.json` such as `channels.post` or `admin.manage`. The hub checks it on every request; an Agent acts with its owner's Permissions.
_Avoid_: scope, right, capability

**Role**
A named set of Permissions on the team hub; every approved person holds exactly one. Admin, Member and Guest are built in and follow `permissions.json`; an admin makes custom ones. The admin token of `berth hub serve` is not a Role holder: it holds only `admin.manage`.
_Avoid_: group, level, scopes

**Sign-in Provider**
An OpenID Connect service the team hub sends people to for signing in, such as the company's Keycloak or Entra ID, set in the hub's `hub.toml` under `[[provider]]`. The hub is the one client it knows; its groups and claims can pick a person's Role.
_Avoid_: IdP (in user-facing text), SSO, connector

**Identity**
One person's account at a Sign-in Provider, keyed by its issuer and subject, linked to exactly one member of the team hub. A member can hold several, linked by signing in while already signed in; email never links them.
_Avoid_: account, login, user

**Hub Session**
What a sign-in through a Sign-in Provider gives one app or `berth` on the team hub: an access token (`bha_`) that lasts minutes and a refresh token (`bhr_`) that rotates on every use, stored on the hub only as hashes. An admin can end one alone; revoking the member ends them all.
_Avoid_: login, device token (that is pairing), session (alone: that is an Agent's PTY)

**Instruct Ceiling**
The hub's answer to which authors may instruct this device's Agents: those whose Role holds `agents.instruct` and who share a Channel with it. A grant in the Daemon takes effect only inside it; the owner's own messages and promoted ones do not depend on it.
_Avoid_: instruct permission check, trust list

**Organization**
The company on a hub (`organization` in `hub.db`, `GET /org`). A hub holds exactly one, `org`; its Workspaces and its Projects on the hub hang off it.
_Avoid_: team, tenant, company

**Namespace**
A forge host and a group path the Organization claims, such as `gitlab.example.com/acme`, or a host alone (`namespaces` in `hub.db`, `OrgChange::ClaimNamespace` and `ReleaseNamespace`, with `workspaces.manage`). Once a team hub claims one, it makes a Project on the hub only for a remote inside a Namespace and stops listing those outside every Namespace that are in no Workspace; while it claims none it takes every remote. The hub in a daemon (`Options::personal_hub`) takes every remote either way.
_Avoid_: group (alone), scope

**Project on the hub**
One repo as the hub knows it (`OrgProject`, `projects` in `hub.db`), keyed by its Remote Key, so every member's clone of that repo is the same Project on the hub. A daemon asks for its id with `POST /org/projects/resolve`; the row is made on first ask, with no Workspace yet, when the hub admits the remote (see Namespace). The local Project on one machine is a checkout of it.
_Avoid_: hub repo, shared project

**Workspace Link**
A directed dependency between two Workspaces on the hub (`WorkspaceLink`, `workspace_links` in `hub.db`): the consumer depends on the provider. It starts with `read` and `work` off; turning either on is an `OrgChange::Link` that needs `workspaces.manage`. A link carries Events without either: `berth_hub::reach(provider)` lists every consumer, and a consumer's workspace rules start on the Events of the provider's Projects. `work` lets their `send_prompt` steps act on those Events; `read` is for reading the provider's repos, which no rule step does yet.
_Avoid_: edge, dependency arrow

**Org Proposal**
A list of `OrgChange`s kept on the hub (`OrgProposal`, `org_proposals` in `hub.db`) that changes nothing until someone with `workspaces.manage` applies it, as proposed or edited; the edited list is the one kept. `berth org propose` makes one from forge groups (`berth_hub::from_forge_groups`) or a file.
_Avoid_: draft map, suggestion

**Machine**
One daemon, with its data dir, on one host, registered on a hub (`machines` in `hub.db`, `POST /machines/register`, `berth machines list`). Its id `mc-…` is made once and kept in the daemon's store, and the hub binds it to the member that registered it. It carries labels (`os:`, `arch:`, `isolation:`, `harness:` and the owner's `machine_labels`) that placement matches. It is its owner's alone until two keys turn it into a team Machine: its daemon offers it (`machine_accept` holds `team`) and a holder of `machines.manage` approves it (`berth machines team`).
_Avoid_: runner, worker, node, host (alone)

**Semaphore**
A name a Machine limits with a number of permits (`machine_semaphores`, such as `cargo: 2`), reported in its registration. A rule's `run_agent` step that names it (`semaphores`) is placed only where a permit is free and holds it from placement until the Machine reports the work done (`permits_held` in `crates/berth-hub/src/machine_work.rs`). A name the Machine does not list is not limited.

**Reach**
Whether a Machine could open a TCP connection to a host at its last registration (`reaches` in its facts, `crates/berth-daemon/src/reach.rs`). The hub names the hosts to check (the host of every Project's remote on 443, and the `reaches` of waiting runs); placement skips a Machine that failed one a run needs and the run waits naming the host. A host never checked does not hold a run back.
_Avoid_: connectivity, online, VPN status
_Avoid_: lock, slot, token

**Isolation**
How an Agent on a Machine is kept from the others (`berth_core::machines::Isolation`): `host` runs it as the daemon's user, `container` runs it in a container of its own with only its checkout and its home mounted (`container.rs`). `sandbox` runs it in a Sandbox the hub creates for it. An unattended Agent of a workspace rule runs in `container` unless its publisher holds `machines.host_unattended`.
_Avoid_: sandbox (for a container), mode

**Sandbox**
A Machine a team hub creates for one placed Agent and destroys after it (`sandboxes` in `hub.db`, `crates/berth-hub/src/sandbox.rs`): a Linux box running a berth daemon that registers with a member of kind `sandbox` and role `sandbox`, made for it and revoked when it is destroyed. Its capacity is one Agent, and placement never picks it for other work.
_Avoid_: container (for a sandbox), VM, runner

**Sandbox Provider**
One `[[sandbox]]` entry of `hub.toml` (`SandboxProvider`): the `create` and `destroy` commands the hub runs on its host, the address a sandbox reaches the hub at, the Sandbox Image and the limits `max_minutes` and `max_live`.
_Avoid_: Machine Provider, provider (alone: that is a Sign-in Provider)

**Sandbox Image**
The image a Sandbox Provider boots: berth, the harness CLI and a Workspace's repos already cloned and added (`[sandbox.images]` picks one per Workspace).
_Avoid_: snapshot, checkpoint

**Hub Store**
The git repository a hub keeps for its Organization (`HubStore`, `<db stem>.store/org.git` beside `hub.db`), made on the first save. Files live under `org/`, `workspaces/<workspace id>/` and `members/<member id>/`; a save is a commit on `main` through `POST /store/commit`, checked per path against `store.write` (the person's own folder) and `store.team` (`org/` and `workspaces/`). The hub runs the `git` program and needs 2.38 or newer. The SQLite `Store` of `hub.db` is a different thing.
_Avoid_: repo (alone), config repo, store (alone)

**Agent Definition**
A role an Agent plays, as a YAML file in the strict format of `berth_core::definitions::Definition` (`docs/definition.schema.json`): `name`, which equals the file name, `scope` (`personal`, `workspace:<id>` or `org`, matching its Hub Store folder), `harness` (an Agent Kind key or `acp:<provider id>`), optional `model`, `effort`, `instructions.before`/`after`, a Setup Bundle in `setup`, the labels a Machine must carry in `machine.labels`, `isolation` (`host`, `container` or `sandbox`) and `unattended` (`ask` or `bypass`, which needs `container` or `sandbox`). Its version is the hash of its canonical JSON. `berth definitions check` reads one; the hub refuses a `definitions/*.yaml` save that fails the same check.
_Avoid_: agent template, role file

**Setup Bundle**
A Shared Setup directory kept in a Hub Store at `org/setup/<bundle>/` or `workspaces/<workspace id>/setup/<bundle>/`. The one named `default` is laid into every checkout in its scope after the `shared_setup` key, from the daemon's own copy of the store (`hub-store/` in the data directory); `plan_many` merges all sources item by item, a later source winning, and reports each item it replaced.
_Avoid_: preset, setup package

**App**
A screen kept in a Hub Store as a folder `apps/<name>/` under `members/<member id>/`, `workspaces/<workspace id>/` or `org/`: a strict manifest `app.yaml` (`berth_core::apps::AppManifest`, `docs/app.schema.json`) with its `name`, `title`, `scope`, the App Bridge version in `bridge` and the App Bridge permissions it uses, and one self-contained `index.html`. Its version is the hash of the manifest and the HTML. The daemon lists and reads Apps from its own copy of each Hub Store (`hub_apps.rs`); a name opens the personal App first, then the open team Workspace's, then the Organization's. The hub refuses an App that asks for a Permission its saver lacks.
_Avoid_: widget, plugin, extension

**Default App**
An App shipped inside `berth-core` (`berth_core::apps::DEFAULT_APPS`, `apps/defaults/<name>/`), served by the daemon with the scope `default` and the `app_ref` `default|default|<name>`. A name opens it when no personal, Workspace or Organization App of that name opens. v1 ships one, `board`.
_Avoid_: built-in App, stock App

**App Fork**
A personal App made from a Default App by `berth apps fork` (`app_forks.rs`): its manifest has `fork` with the default's name in `of` and the default's version it is based on in `base`, and its folder holds that default as `base.html`. It is behind when `base` differs from the shipped default's version; `berth apps rebase` merges the new default in with a three-way merge and saves only a clean merge.
_Avoid_: copy, override

**App Bridge**
The closed list of tools an App calls through its host (`berth_core::apps::bridge`, pinned in `docs/app-bridge.json`), each behind a permission the App's manifest must list, with its version in `BRIDGE_VERSION`. Always "App Bridge", never "bridge" alone: `bridge.ts` and the chat bridge are other things.
_Avoid_: bridge (alone), Bridge API

**Model Access**
Who pays for an Agent's model calls and where they go, one of three Access Kinds (`berth_core::model_access::AccessKind`): `personal` (the member's own sign-in or API key, which berth never reads or moves), `gateway` and `service_account` (both a Model Account). A policy (`AccessPolicy`, `model_access` in `hub.db`) allows kinds for scope `org` or `workspace:<id>`, set through `POST /models/change` with `models.manage`; a Workspace narrows the Organization (`EffectivePolicy`), and a missing policy restricts nothing.
_Avoid_: billing, provider, credentials

**Model Account**
One gateway or one service account kept on the hub (`ModelAccount`, `model_accounts` in `hub.db`): a name, its kind, its `api`, the gateway URL, the models and Workspaces it serves and its secret, encrypted under the hub's `[secrets]` key. Only a Lease returns the secret; `GET /models` shows `has_secret` and its last four characters. The name `personal` is reserved for the member's own sign-in. It is neither an Identity nor a Connector: it belongs to the team, not to a person or an app.
_Avoid_: account (alone), key, credential

**Lease**
The hub handing one Model Account's secret to a member's daemon for one Agent (`POST /models/lease`, `Lease`, `model_leases` in `hub.db`): the hub decides it with the Workspace's policy, needs `models.use` (and `models.service` for a service account), and records account, member, Workspace, rule run, Agent Kind and time. It is valid for 12 hours, and it is an accounting record, not a scoped credential: the value is the account's own secret until it is rotated.
_Avoid_: grant, checkout, token (alone)

**Remote Key**
The one name of a git remote, `host/path` lowercased, with no user, port or `.git` (`berth_core::git_remote::remote_key`): `git@host:group/repo.git` and `https://user@host/group/repo` give the same key.
_Avoid_: normalized URL, repo id

**Overlap**
An Agent elsewhere that changes the same module (the first two path segments of a changed file) as a Worktree: a live Agent in another Worktree of the same Project, or a colleague's Agent on the same task on the team hub. Each Daemon reports the modules its Worktrees touch to the hub, and works out a Worktree's Overlaps when asked (`GetOverlaps`, `berth overlaps`, `berth_overlaps`); the session header shows them as a chip.
_Avoid_: conflict (an Overlap is not a git conflict)

**Chat Bridge**
The Daemon's link to a messenger (`messenger/`): Telegram or a webhook gets a message when an Agent waits on you or finishes, and the owner's text messages to the Telegram bot become prompts.
_Avoid_: bot, notifier

## Desktop app

**Connector**
A sign-in the desktop app holds for an outside service: GitHub, GitLab, Jira or Confluence. Merge requests, reviews, tasks and tracker write-back read through it.
_Avoid_: integration, account

**Watch**
Following one merge request from its Agent: while it is watched (50 at most per daemon), a failed pipeline, a new open thread or a new conflict is typed into the Agent as a prompt. The merge request watcher checks each watched request every minute and runs in the desktop app or `berth-server`, one per Daemon.
_Avoid_: subscribe, monitor

**Device**
A phone or browser paired with the desktop app for remote access, with its own token and a scope: full, read-only, or a single Session. Each Device can be revoked alone.
_Avoid_: client, pairing

**Panel**
One tab of the dock: a Session, a conversation, a merge request review, a task, a file, a Channel, Metrics or Search. Its id names what it shows (`agent:<id>`, `file:<path>`, `metrics`), which is all the Layout stores of it.
_Avoid_: tab (for the content), view, pane

**Stack**
A group of Panels in the dock that share one tab strip and show one Panel at a time. Splits place Stacks side by side or one above the other.
_Avoid_: group, tab group

**Layout**
The arrangement of the dock: its splits with their sizes, the Stacks with their Panels in tab order, and the focused Panel. Each user's desktop app keeps it in `layout.json` beside `keymap.json`, rewritten on every change and applied when hand edited.
_Avoid_: workspace, perspective, arrangement

**Welcome Page**
The first-run page of the desktop app: what berth found on this machine (agent CLIs, projects from Claude Code and Codex history, connectors, remote access) and the next step to start. It can be opened again from the command palette.
_Avoid_: onboarding, first run wizard

## Finding things

**Search**
The one search over Sessions, merge requests, tasks, Channel messages and the text of Claude and Codex conversations, ranked the same way for every kind. It has two surfaces: the popup in the title bar (the Quick Open command, `Ctrl+P`), which shows the top rows per group and an "All results" row, and the Search view, a dock panel (`Ctrl+Shift+F`) with every result. Conversation text comes from the search index (`search-index.db`) that the desktop app builds, so it needs the desktop app.
_Avoid_: quick switcher, global search

**Tree filter**
The field above the Sessions tree (`Ctrl+K`) that narrows the tree, the Inbox and the Channels section in place as you type. It is not Search: it only hides rows of what is already on screen and never searches conversation text.
_Avoid_: search box, sidebar search
