# Command reference

The `berth` command runs the daemon and the commands agents and scripts run against it. The interface
you work in is the desktop app; see [getting started](getting-started.md). A bare `berth` prints help,
and `berth <command> --help` describes one command.

## Projects

```sh
berth add <dir>          # add a repo as a project, named after its root directory
berth add .              # same, for the repo you're in (bare `berth <dir>` / `berth .` also work)
```

A directory whose name matches a command needs the long form or a `./` prefix.

## Daemon

```sh
berth daemon             # run the daemon (normally started for you)
berth daemon --foreground  # stay attached to the terminal instead of logging to file, for debugging
berth kill               # stop the daemon and all sessions cleanly
berth socket             # start the daemon when none runs and print its socket path
```

A command that needs the daemon starts one from its own binary when none is running. The installed
desktop app starts `berth daemon` from the `berth` it ships with, next to its own executable; a working
copy or a build from source starts the `berth` on your `PATH`. The desktop app runs `berth socket` over
ssh to reach a daemon on another machine (see [Berth on another machine](configuration.md#berth-on-another-machine)).

## Run by agents

These exist so a session can act on its own tree; you rarely type them yourself.

```sh
berth rename <title>     # title the current session (--force to retitle a named one)
berth worktree [name] [--base <ref>]
                         # move the current session into a worktree of its project, creating the
                         # branch if it's new. No name invents one; --base picks the start point,
                         # otherwise worktree_base in config.json does (develop, main or master)
berth enter <dir>        # move the current session into the repo at <dir>, adding it as a project
                         # when berth does not have it; the conversation resumes there
berth end-session        # end the current session once its turn ends: it moves to Ended in the
                         # Sessions tree, where opening it resumes the conversation, and to the
                         # Archive after session_archive_after; warns about scheduled prompts
                         # aimed at it
berth spawn <task> [--kind <claude|codex|grok|antigravity>] [--worktree <branch> [--base <ref>]]
                         # start a new agent session beside the current one, in the same worktree,
                         # opening on <task>; --kind defaults to this session's agent kind.
                         # --worktree starts it in that branch's worktree of the project instead,
                         # creating the branch and worktree like `berth worktree` when there is
                         # none (--base picks the start point); the current session stays put
berth post [--kind summary|question|result|approval] [--channel <key>] [--option <text>]... <text...>
                         # post to the Channel of the current session's worktree (see Team channels)
berth workspace-worktree write <project>
                         # in a session across several Projects: make <project> writable. A read
                         # Project gets a worktree on the session branch in its place, carrying the
                         # uncommitted changes of the shared read checkout; another Project of the
                         # Workspace is added with a worktree. <project> is a name or a directory
berth workspace-worktree read <project>
                         # add a Project of the Workspace to the session to read: a link to the
                         # shared read-only checkout of its base branch
berth workspace-worktree refresh
                         # fetch the base branch of the session's read Projects and move their shared
                         # checkout to it; one with uncommitted changes stays where it is
```

## Scheduled prompts and webhooks

A prompt can be typed into a session, or start a new one, at a set time or when a webhook is called.
The target is `--agent <id>` (the default is the session the command runs in) or `--worktree <id>`
with an optional `--kind`, which starts a new session on the prompt each time.

```sh
berth schedule <prompt> --in <span> [--every <span>] [--name <n>] [--agent <id> | --worktree <id> [--kind <k>]]
                         # spans are like 30m, 2h, 1d; --every is at least 60s
berth webhook <prompt> [--name <n>] [--agent <id> | --worktree <id> [--kind <k>]]
                         # prints the hook's path and its secret, once
berth webhook check <file>
                         # check a declarative webhook YAML file (`webhook.schema.json`); needs no daemon
berth triggers [--remove <id>]
                         # list them as JSON, or delete one
```

These commands are short forms of [rules](#rules): each schedule or webhook is a personal rule with
one `send_prompt` step, named `<name> (<id>)`, on the hub that runs inside your daemon, so it also
shows in `berth rules list`. `berth triggers --remove` deletes the rule. Schedules and webhooks saved
by an older berth turn into rules the first time the daemon starts, with the same time, target,
prompt, webhook path and secret; the old copy is kept but no longer runs.

The rules canvas in the desktop app makes the same rules with its Schedule and Webhook templates. A
rule that gets a second step, on the canvas or in YAML, drops out of `berth triggers`, since a trigger
is one `send_prompt` step, and stays in `berth rules list`.

A one-time schedule runs once and then drops out of `berth triggers`; its rule stays in
`berth rules list` until you remove it. Schedules survive a restart: a run missed while the daemon was
down happens once when it starts, never once per missed period. A repeating schedule is re-armed
after its run. When the prompt cannot be delivered, for example because the Agent is gone, the reason
goes to the Channel `rules`.

A webhook is off until `"webhooks": true` is set in the config file (see
[configuration](configuration.md)). It then listens on `127.0.0.1` only, on `webhook_port`. Each hook
has its own secret. Call it with `POST /hooks/<id>` and the header `X-Berth-Secret: <secret>` (or
`Authorization: Bearer <secret>`). A wrong secret gets `401`. `X-Berth-Delivery: <id>` makes a repeat
of the same delivery a no-op, and a hook runs at most once every 5 seconds and not while its previous
prompt is still being delivered. The request body is
ignored: a hook only ever sends the prompt you saved, and never runs a command.

## Rules

A rule is a Trigger, which picks the Events it cares about, and a Reaction, a chain of steps from a
closed set: `post` to a Channel, `ask` in the Inbox, `wait` for a span or an Event, `if` on a
condition, `send_prompt` to an Agent, and `run_agent` to start an Agent on a Machine the hub
picks (`project`, `branch`, `base`, `prompt`, `harness`, `on: { machine: <name> }` or
`on: { label: [..] }`, `isolation`). A new `branch` starts from `base`, fetched from origin first,
or from the Project's configured base when `base` is left out. A workspace rule's `run_agent` runs in a container; `isolation: host` there needs
`machines.host_unattended`, and a personal rule's Agent on the host goes only to your own Machines.
`isolation: sandbox` starts the Agent in a cloud sandbox of the team hub (see
[cloud sandboxes](team-hub.md#cloud-sandboxes)); publishing it needs `machines.sandbox`, and the step
fails when the provider runs its `max_live` sandboxes already.

A Trigger with `work_item: "{{payload.issue.key}}"` ties each Event to a Work Item, the hub's record
of one task across runs. The hub makes the Work Item in state `new` the first time it sees the key.
The filter can read `work_item.state` as it was when the Event came, steps can read
`work_item.key`, and the step `transition: { from: <state>, to: <state> }` moves the Work Item only
while it is still in `from`; otherwise the step fails and the Work Item's log keeps the refusal. Only
one run per Work Item is live, across all rules: an Event for a key with a live run starts nothing,
and `min_interval` counts per key and only when the rule sets it. The state is read from the log, so
it survives a restart. `GET /work-items` on the hub lists them, and `GET /work-items/log?key=<key>`
returns one with its log; both need `rules.write`. After a split, the epic's Work Item lists its
slices in `children` with their states, and each slice names the epic in `parent`.

A `run_agent` step with `role: <agent>` runs a role, such as `jig:triage`. Claude Code starts with
`--agent <role>`; every harness gets `JIG_ROLE=<role>` and `OTEL_RESOURCE_ATTRIBUTES` with
`berth.role`, `berth.stage`, `berth.task` and `berth.workspace`, so its telemetry carries them. The
step ends when the Agent ends its turn with a role report: a `STATUS:` line and one fenced `json` block
that ends the last message, with `status`, `summary`, `evidence`, `notChecked`, `decisions` and
`questions`. The step output holds the report as `report`, its status as `status`, the Machine it ran on as
`machine` and the report as text as `text`, so a later step reads `steps.<id>.report.<field>`
or posts `{{steps.<id>.text}}`: a verifier's evidence, failures and what was not checked, an
implementer's risk and commits, an examiner's hidden scenarios. `on: { machine:
"{{steps.<id>.machine}}" }` runs a later step on the same Machine, and the same `branch` there
reuses the Worktree. A run that ends without a valid report, or whose Agent crashes, is
retried twice from a new session; the third failure fails the step. Once the daemon has read the
report, or given up on an invalid one, it ends the Agent's session as `berth end-session` does.
With `stage: <name>` and a Work Item, the report and its `decisions` go to the Work Item's log, the
next role prompt starts with the decisions recorded so far (a stage other than examine and verify
gets its prompt with every finding that names a hidden scenario cut out), and a later run of the same stage
resumes the same session on the same Machine, taking it out of Ended or the Archive first; any
other role run of the Work Item goes to the Machine of its first report. A role
run starts on the host or in a sandbox, not in a container. Before a Claude role run starts,
its folder is marked trusted in Claude's config, so an unattended run does not stop at Claude's trust
prompt in a new Worktree. A role run with `stage` and a Work Item is named `<issue> · <stage>`, such as
`frontend#813 · plan` for `group/frontend#813`, keeps that name instead of titling itself, and posts
in the Work Item's Channel. A new session for a stage the Work Item already ran gets a number, such
as `frontend#813 · verify · 2`.

The step `card: { from: <step id> }` turns the role report of that earlier `run_agent` step into a
plan card: the goal, the done criterion, the agent's decisions (D1, D2, ...), its questions (Q1,
Q2, ...) with their options and recommendation, open topics and the acceptance scenarios. The card
goes to the Work Item's Channel as a question in the Inbox, with `approve` and `reject`, and the
run goes on without waiting. The Work Item reads as waiting while its card is open. Answer with the
card's buttons, or in its field with a line `approve` or `reject`, plus a line `Q<n>: <answer>` per question and
`D<n>: <your choice>` per decision you override (a number past the card's decisions adds a new one); a question left open takes its recommendation.
With `--mirror comments` the card is also posted to the issue, and a comment there from someone on
the allowlist that starts a line with `approve` or `reject` answers it the same way. The first
answer settles the card: the Work Item's log gets an `answered` entry and one `decision` entry by
`human` per override, and a `work_item.answered` Event (`work_item`, `approved`, `source`,
`text`, `answers`, `overrides`, and `plan`: the report the card showed) starts the next run. A later answer is posted to the Channel as
late and logged as `late_answer`; it changes nothing. A new card on the same Work Item replaces
the open one.

A card from a split report (`slices`) is a split card: each slice as `S<n>. <title> [factory|person,
after S<m>]`. A line `S<n>: factory` or `S<n>: person` in the answer changes that slice's mark, and
the Event's `plan` holds the slices as the owner left them. The step `create_issues: { parent:
"{{work_item.key}}", slices: payload.plan.slices }` then creates them, on the owner's daemon that
binds the parent's tracker, as child issues of the parent in their order: each linked to the
parent, blocked by the issues of its `blockedBy` slices with the tracker's own link, and labelled
with the intake label when it is for the factory. Where the tracker has no blocking link, a line
`Blocked by: <keys>` in each body holds the order instead and the step's `text` says so. Its
outcome is `created` with `issues` (`n`, `key`, `for`), `order_in_body` and `text`.

A card can also show a report a run did not make: `card: { report: payload.reports.verify.report,
also: [payload.reports.implement.report], stage: verify }` shows the report at `report`, with the
fields it lacks filled in from each `also`. A report with neither a goal nor slices shows as its
status, summary, verdict, risk, what was not checked and its questions. The `work_item.answered`
Event names the card's `stage` (the stage of step `from` when the card does not set it) and carries
`reports`, the role reports the run that posted the card had at hand.

A run that ends `done` after it moved its Work Item makes a `work_item.entered` Event: `work_item`,
`from`, `to`, `reports` (the latest role report of each stage on the way, as `text`, `report`,
`machine` and `agent`, carried from Event to Event), `answer` (the owner's last card answer on the
way) and `moves` (how many times the Work Item moved from each state to each other, so
`payload.moves.verify.implement` counts the returns from verification). A rule on it with a filter on
`work_item.state` runs the work of the state the Work Item entered.

### Factory blueprints

```
berth blueprint check <file> [--override <file>]
berth blueprint install <file> --bindings <bindings.json> [--dry-run]
berth blueprint compile <file> [--override <file>] --project <name> [--semaphore <name>]... [--no-skip] [--team-review [--to <branch>]]
berth blueprint apply <file> [--override <file>] --project <name> [--semaphore <name>]... [--no-skip] [--team-review [--to <branch>]]
berth factory-review-route [--project <name> | --coordinator <id>]
```

`berth factory-review-route` prints the pre-review executor as JSON. In a
factory coordinator, `--project` selects the project profile and pins the
route for the session. A reviewer uses `--coordinator` to read that
existing selection without changing it.

A blueprint is a factory written once, in the format a harness publishes as a JSON Schema
(`blueprint: 1`, such as jig's `blueprints/factory.json`): its states (`work`, `human`, `end`), the
stage that runs a role in each work state with the report fields its exits switch on, the gates
that wait for the owner, and the events that move a ticket. Berth reads only that format, as JSON or
YAML. `check` prints each problem with its file and line: a state, stage or input the blueprint does
not define, a role whose report schema is missing from the blueprint's repository, a human state
without a gate, a version other than 1. `compile` prints the rules it makes, and `apply` publishes
them as your personal rules, each a new version of the rule with its name (`<blueprint>: <part>`),
so the hub keeps every version. `--override` reads a project's changes: a state, stage or gate with
the id of one in the blueprint replaces it, one with a new id is added, and its events replace the
blueprint's events of the same `on`; only the rules of what it changes change.

Use `install` to share a blueprint across Projects. Start with `--dry-run` to print the
compiled rules. The bindings file uses Workspace IDs from the tracker bindings and the
Project names that Machines resolve. The optional coordinator applies to single-session
blueprints. A Project can replace it. Omitting both lets the router choose.

```json
{
  "coordinator": {"harness": "codex", "effort": "high"},
  "projects": [
    {"workspace": "default", "project": "api", "tracker": "github:org/api"},
    {"workspace": "web", "project": "client", "tracker": "gitlab:git.example.org/org/client",
     "team_review": true, "to": "develop", "override": "client.yaml"}
  ]
}
```

Each entry takes an optional `override` relative to the bindings file, `semaphores`,
`allow_skip` (default false) and `forge` (required for Jira). Give each Project a
distinct tracker path and forge path. Work Item keys omit the host. Configure the
Workspace trackers separately with `berth tracker bind`.

Finish existing Work Items and disable old unscoped rules before migrating.
Install saves the source, overlay and compiled rules under `blueprints/<revision>.json`
in the local data directory. It publishes continuation rules before intake. If approval
is pending, approve the rules in the Inbox and repeat the command. Each Project switches
when its intake rule goes live. Run install again with the original inputs to roll back.
Omitting a Project leaves its installation active. Keep previous continuation rules
until all their Work Items finish. The snapshot covers rules and excludes external agent
executables, credentials and plugin files.

The rules are ordinary ones. An event becomes a rule on its tracker or forge Event per state in its
`in` (`ticket.taken` from `new`), with a `transition` to its `to`, its `stage` or its `ask`. Each
stage with a state becomes a rule on `work_item.entered` in that state: a `run_agent` with the
role, the stage and a prompt built from its `inputs` (another stage's report from
`payload.reports`, the owner's answer, the ticket, the worktree), then its exits in order, as `if` steps
on the report fields: `to` moves the Work Item, `ask` posts a card of the report, `post` posts a
field to the ticket's Channel, and `rounds` lets the exit fire that many times by
`payload.moves`, then asks instead. Every stage of a Work Item runs in one worktree on the branch
`factory/<key>`, which its first stage creates, on the Machine of that first stage. A gate becomes a rule that posts a card of the reports it shows,
or moves on by itself when its `skip` holds (never with `--no-skip`), and a rule on the answer
that moves to `approve` or `reject`. An answer to an `ask` card moves the Work Item to `closed`
only when it says `reject`; any other answer, a question back included, runs the stage again with it. Handing the issue over again moves a
`closed` Work Item back to `new`, so the factory takes it from the first stage. State and stage ids become a-z, 0-9 and
`_`, so `plan-review` is the state `plan_review`. With `"session": "single"` one Agent runs every
stage as a role subagent, and its `run_agent` carries `follow_roles`: when the Agent starts a
stage's role, the Work Item moves to that stage's state, and when the role ends with its report, the
stage's first matching exit with a `to` moves it on (an `ask` exit leaves it where it is, the owner
answers in the session). Berth reads the role and its report from the hooks of Claude Code, Codex,
Grok and Antigravity, in the terminal and in the chat view, so Factory and Work show the stage and
the role that runs now. A blueprint names no runner, so what a runner does
beyond the roles (merging a merge request, creating split tickets) stays in hand-written rules;
`mr.returned` and `mr.merged` reach a Work Item once forge Events name it.

`--team-review` is for a project whose team reviews merge requests. The first gate in a state of
an `mr.returned` or `mr.merged` event that shows a stage with a worktree is the merge request
card: entering it pushes the branch and opens the merge request (`deliver` with `via: open`)
into `--to` (`main` when left out), the branch the Work Item's worktree starts from,
and the card shows its link with the description, risk and what was not checked. `approve` hands
it back for review the team's way (`via: hand_back`) and moves on; `reject` with a note returns it
to the factory, so the stage it goes back to gets the note. A later such gate posts no card: the
team merges, and `mr.merged` ends the Work Item. The stage an `mr.returned` event runs posts the
replies of its report that are not drafts (`reply_threads`) and shows the drafts on a card (stage
`<stage>_replies`): `approve` sends them, a line `T<n>: <text>` sends that text in place of draft
`n`, and `reject` runs the stage again to fix those threads instead. Nothing written for
colleagues is posted before the owner sends it.

A run never merges on its own; the step `deliver` does, on the Machine of the Agent of its `from`
step, and only for a personal rule whose every `require` condition holds. Each condition has a
`name` and a `cond` over the steps before it, for example the implementer's
`steps.build.report.risk.level` or the verifier's verdict. With `via: push` (the default, for
repositories where work goes straight to `main`) the branch checked out in the Agent's Worktree is
rebased on `to` and pushed fast-forward, so the repository's own pre-push checks run; then the
branch is deleted. Left out, `to` is the branch new Worktrees of the Project start from: its
`worktree_base` setting, or the first of `develop`, `main` and `master` it has. The step's `to`
holds the branch it delivered to, such as `{{steps.ship.to}}`. With `via: merge_request` the open pull request of the branch is merged once every check
on its head commit is green. With `via: open` the branch is pushed (the pre-push checks run) and its
merge request into `to` opened with `title` and `body`, or the open one found, on GitHub or, with
`glab`, on GitLab; the outcome is `opened` with `merge_request` (`forge`, `project`, `iid`,
`url`), or `checks_failed`. With `via: hand_back` the daemon runs the `review_process` command
(see [configuration](configuration.md)) with `handback <iid> --json` in the Worktree: `handed_back`
with `round` and `max_rounds`, or `not_configured` when no `review_process` is set or the team
process has no handback. `from` may name the path of a stage in `payload.reports`, such as
`payload.reports.implement`, to deliver the work of an Agent an earlier run started.

The step `reply_threads: { report: steps.fix.report, drafts: false }` posts, on the owner's daemon,
the replies of a review-thread report (`mr`: `forge`, `project`, `iid`; `threads`: `thread`,
`reply`, `draft`) on the merge request's threads: with `drafts: false` those that are not drafts,
with `drafts: true` the drafts, such as `payload.plan` after the owner approved a draft card. Its
outcome is `replied` with `posted` and `waiting`, the drafts it held back. With `via: discard` nothing is delivered: the work is dropped, for any
rule. A Worktree a rule's run made is removed with its branch, and the Agents in it stopped, once its
work is delivered by push or discarded. The step's `outcome` is `delivered`, `held` with `failed` (the names of
the conditions that do not hold, `a personal project` among them for a Workspace rule),
`conflict` when the rebase conflicts, `checks_failed` with the push's `error` when it is refused, or `discarded`; only
`delivered` changes the repository. Branch on the outcome with `if`: an `ask` makes the Work Item
wait for the owner, a `transition` sends it back to implement.

People and Agents write rules in YAML. The format is
[`rules.schema.json`](rules.schema.json), generated from the Rust types. Put comments in `note`
fields: berth keeps a rule as data and writes its YAML from that, so `#` comments are not kept.

```sh
berth rules check <file>
                         # prints each problem as <file>:<line>:<column>: <reason>
berth rules test <file> --event <json|file> [--answer <option>]
                         # dry run: prints each input and the commands it gives, as JSON lines
berth rules apply <file>
                         # check, then publish as your personal rule: a new version of your rule
                         # with the same name, or a new rule; prints its id and version;
                         # a rule with scope workspace:<id> goes to the team hub
berth rules list         # your published rules: id, status, version, scope and name, and the last
                         # Event that started no run since the last run, with the reason
berth rules rm <id>      # delete one of your rules with all its versions
berth rules retry <key>  # run the failed stage of a Work Item again: its last run is yours, failed
                         # (an offline Machine, a VPN down), and the Work Item has not moved since;
                         # a run that moved its Work Item before it failed goes on from its failed step
                         # a failed stage logs `run_failed` and posts its reason and this command
                         # in the Work Item's Channel
berth rules decide <key> <text>
                         # record a decision in the Work Item's log; the stages that run after it
                         # get it in their prompt
berth rules tell <key> <text>
                         # send text to the live stage session of the Work Item and post it in its
                         # Channel; refused when there is none, and for the implement stage when
                         # the text names hidden scenarios
berth rules propose <key> <answer>
                         # post a ready answer to the Work Item's open plan card in its Channel;
                         # your click on the confirm button sends it to the card as your answer
```

A Work Item's coordinator runs `berth rules retry`, `decide`, `tell`, `propose` and `berth channel read`
without a permission prompt; other Agents get the prompt as before.

`berth rules test` starts the rule with the Event, if the Trigger takes it, and plays every step
without doing it: a `post` or `send_prompt` counts as delivered, an `ask` gets `--answer` or its
first option, and every `wait` runs to its end or its timeout. The Event is JSON with `id`, `at_ms`,
`kind`, `payload` and `source` (`{"watcher": "forge", "instance": ""}`); an Event line from the
daemon log works as it is. Text that comes from the Event reaches an Agent in `«»` with a line saying
it is information only.

```yaml
v: 1
name: fix red pipeline
trigger:
  on: forge.pipeline_failed
  source: { forge: { project: org/app } }
  filter: { not: { in: [payload.failed_jobs, ["lint"]] } }
  min_interval: 10m
reaction:
  steps:
    - send_prompt:
        to: { agent_on_branch: "{{payload.merge_request.project}}" }
        text: "Pipeline {{payload.pipeline}} failed"
    - wait: { id: green, until: { on: forge.merged }, timeout: 1h }
    - if:
        cond: { eq: [steps.green.outcome, timeout] }
        then:
          - ask: { text: "Fixer stuck?", options: [retry, stop] }
```

A filter is a tree of `all`, `any`, `not`, `eq`, `in`, `glob`, `gt`, `lt` and `exists` over paths:
`payload.<field>` of the Event, `event.id`, `event.kind`, `event.at_ms`, `event.source.watcher`, and
`steps.<id>.outcome` of an earlier step that has an `id`. Text can hold the same paths as
`{{path}}`. In the filter of a `wait until` or an `if`, a value can hold `{{path}}` too, filled in when
the step starts, which ties the awaited Event to the one that started the run.

`berth rules apply` publishes to the hub that runs inside your daemon on this machine, which keeps
each rule as data with every version it had, and the hub's audit log records each publish and
delete. Publishing needs `rules.write`. Only `scope: personal` is taken for now.

When an Agent runs `berth rules apply` from its session, the version does not go live yet: the hub
posts an approval request to the Channel `rules` with the YAML diff against the live version, or the
whole rule if it is new, which shows in your Inbox. With a team hub set, a personal rule's request
opens its Channel `rules` on this machine, where you answer it. Approve makes that version live and logs
`rule.approved`; Reject leaves the live version as it was. A role with `rules.autopublish` skips the
wait. When you publish a version of the rule yourself while an Agent's version waits, the request
closes and a later Approve changes nothing.

The hub runs a rule whose Trigger is `schedule.due` with a `schedule` source: once at `at_ms`, then
every `every`, and a rule made by `berth webhook` on `webhook.called` when its hook is called. A rule
on `hub.mention` (a Channel message that mentions one of your Agents) or `messenger.message` (a
message you send the chat bridge bot) starts on those Events, a personal rule on `app.called` starts
when an App calls `event_emit` ([apps](apps.md)), and a `wait until` on one of these
kinds goes on when a matching Event comes; that Event then starts no new run of the same rule. Your
daemon keeps each such Event until the hub has taken it, so one that comes while the hub is down starts its rule later, once, and one a day old is
dropped. The `tracker.*` and `forge.*` Events of the [issue tracker](#issue-tracker) reach rules too; other Events do not reach rules yet. An Event that comes while a run of its rule is still
going, or within the rule's `min_interval` after the last run started (60 s when the rule sets none,
no gap for a schedule), starts no run; the hub keeps the last such Event of each rule with the reason,
and `berth rules list` prints it under the rule. The hub records each step before the next one,
so after berth restarts a run goes on from the step it was at and never repeats a finished one; a
run with `on_restart: abandon` ends instead. A `post` goes to its Channel as you, and the hub makes
the Channel if it does not exist; an `@name` in its text mentions that Agent as your own message
would. A mention that a rule's post makes never starts that same rule again, and when rules start
each other through their posts, the third in a chain is the last: the Event that would start a
fourth starts no run, and `berth rules list` shows why. An `ask` posts the question to the Channel
`rules` and waits for your answer there, as the option's number or its text. Your daemon picks up a `send_prompt` within
5 seconds and types it into the Agent at most once. With several daemons of yours on one hub, only the
daemon that holds the Agent (or a live Agent on the branch) takes the prompt, and when none takes it
within a minute the step fails: if berth stops while it types, the step ends as
`unknown` and the prompt is not typed again. When a step fails, the run stops, and with
`on_error: notify_owner` the reason goes to the Channel `rules`. A run whose publisher no longer
holds `rules.write`, or `channels.post` for a `post` or an `ask`, stops and turns its rule off until
you publish it again.

## Issue tracker

`berth tracker` reads and writes the issue tracker bound to a Workspace. The daemon uses the tokens of
your Connectors (Settings > Connectors: a saved token, or the `gh` or `glab` sign-in), so it works
while the desktop app is closed. A call from an Agent is scoped to the Agent's Workspace; from a
shell, to `--workspace <id|name>` or the open Workspace. Every command prints JSON. berth drives
GitHub, GitLab and Jira issues, self-hosted GitLab and Jira Server or Data Center included.

```sh
berth tracker bind [--project <name>]
                   --tracker github:<owner>/<repo>|gitlab:<host>/<group>/<project>|jira:<host>/<KEY>
                   [--forge github:<owner>/<repo>|gitlab:<host>/<group>/<project>]...
                   [--link branch|title|closes] [--mirror labels,comments] [--allow <login>]...
                   [--label <name>]
                         # the Workspace's default tracker (or one Project's tracker inside it), its forges,
                         # how a merge request names its task, what the factory may write back, whose label
                         # counts, and the label that hands an issue over (factory-inbox by default)
berth tracker unbind [--project <name>]
                         # remove the Workspace default tracker binding (or one Project's binding)
berth tracker binding [--project <name>]
                         # show the Workspace default binding and per-Project bindings (or one Project's)
berth tracker get <key>  # one issue with its comments; a key is #12, <owner>/<repo>#12, <group>/<project>#12 or KEY-12
berth tracker search <query> [--project <owner>/<repo>]
berth tracker create <title> [--body <text>] [--project <owner>/<repo>] [--parent <key>] [--label <name>]...
                         # --parent links the new issue as a sub-issue of that one
berth tracker comment <key> <text>
berth tracker label <key> [--add <name>]... [--remove <name>]...
berth tracker link <key> <to> --kind parent|blocked-by
```

A GitLab binding names the host and the project's full path, subgroups included:
`gitlab:gitlab.example.com/team/web/app`. A GitLab that serves plain HTTP only is written
`gitlab:http://gitlab.example.com/team/web/app`. On GitLab, `--parent` and `link --kind parent`
make a "relates to" link, since GitLab Free has no parent issues, and `search` reads `label:<name>`,
`is:open` and `is:closed` and searches the rest of the query as text. The merge request Events
below and the Work canvas read GitHub only for now.

A Jira binding names the host and the project key: `jira:jira.example.com/APP`, or
`jira:http://jira.example.com/APP` for plain HTTP. The daemon signs in with a Jira Connector's
token (with its email, as basic auth on Jira Cloud), or else with `JIRA_API_TOKEN` as a personal
access token. A new issue gets the type `Task`, or the project's first type that is not a sub-task.
`--parent` makes a `Parent-Child` link where the Jira has that link type and a `Relates` link
where it does not; `blocked-by` makes a `Blocks` link. `search` turns `label:<name>`, `is:open`
and `is:closed` into JQL and searches the rest as text. When a project's screens hide the labels
field, `label` is refused with that reason and the binding's `--mirror labels` is turned off.

A key or `--project` outside the bound tracker and forges is refused. `comment` needs `--mirror
comments` and `label` (or `create --label`) needs `--mirror labels`; without them the call is refused
and says which right is off. Agents get the same calls as the `berth_tracker` MCP tool, without
`bind`.

With `--mirror`, the daemon also shows the factory's progress on each issue that has a Work Item.
With `labels`, the issue gets `factory-working` while its Work Item is being worked on, and
`factory-waiting` while a run of the Work Item waits for your answer to an `ask`. With
`comments`, it gets a comment when the factory takes it, naming the Channel, and another when the
label is removed and the factory stops. When the issue is closed, for example by a merged pull
request that closes it, both labels go away and no comment is added. Every comment and label change
the daemon makes with your token is logged, and each comment ends with a "Posted by the berth
factory" line. `berth tracker comment` adds the same line. The factory's own comments never make a
`tracker.issue_commented` Event.

`bind` makes the label in the tracker and every forge where it is missing, and its `problems` list
each repository where it could not. The daemon then polls the bound tracker every minute, while the
desktop app is closed too, and turns what it sees into Events for rules:

| Event | When |
| --- | --- |
| `tracker.issue_taken` | someone on the allowlist (the token's owner when the allowlist is empty) set the label; an issue blocked by an open issue waits until its blockers are closed |
| `tracker.issue_offered` | someone else set the label; a rule can `ask` whether to take it |
| `tracker.issue_closed` | a labelled issue was closed |
| `tracker.issue_released` | the label was removed |
| `tracker.issue_edited` | the description changed |
| `tracker.issue_commented` | a comment was added; the payload also holds `comment` (`author`, `body`) and `allowed`, whether its author is on the allowlist |

The payload holds `workspace`, `issue` (`key`, `title`, `state`, `body`, `labels`, `url`) and
`actor`, the login that set the label. Name the Work Item with `work_item: "{{payload.issue.key}}"`.
The Event id is built from the issue key and the time GitHub last changed the issue, so a change seen
twice, or by two daemons, starts one run. A `tracker.issue_closed` or `tracker.issue_released` Event
that reaches a Work Item ends its live run, and the Work Item's log records `run_stopped`.

The daemon also watches the pull requests in the bound repositories every minute: those you opened,
and those you are asked to review. It needs no desktop app.

| Event | When |
| --- | --- |
| `forge.thread_opened` | someone else opened a review thread on your pull request |
| `forge.returned` | a reviewer requested changes |
| `forge.pipeline_failed` | a check run of the head commit failed |
| `forge.conflicts` | the pull request no longer merges cleanly |
| `forge.merge_request_merged` | your pull request was merged |
| `forge.review_requested` | you are asked to review a pull request; again after a new push |

Each payload holds `merge_request` (`connector` `github`, `project`, `number`) and `label`
(`<owner>/<repo>#<n>`); a trigger with `source: { forge: { project: <owner>/<repo> } }` takes one
repository only.

The Work canvas in the desktop app (the sidebar button, or `Open the Work canvas` in the command
palette) draws the open issues of the bound tracker that involve you, an epic beside its sub-issues,
and your pull requests beside the issues they close or whose key their branch holds. The colour of
each node says whose move it is: yours, CI's, a reviewer's, ready to merge, or the factory's while
its Work Item is in a run. It reads again every minute while it is in view. Clicking an issue the
factory works on opens its Channel, any other issue opens in the browser, and a pull request opens
its review.

## Agent Definitions

An Agent Definition names a role an Agent plays: its harness, model, effort, the text put around the
task prompt and a Setup Bundle. It is a YAML file named after the Definition; the format is
[`definition.schema.json`](definition.schema.json), generated from the Rust types.

```sh
berth definitions check <file>
                         # prints each problem as <file>:<line>:<column>: <reason>; needs no daemon
berth definitions apply <file>
                         # check, then publish it: personal on the hub on this machine,
                         # workspace:<id> or org on the team hub
berth definitions list   # the Definitions in the daemon's copy of each Hub Store: scope, name,
                         # harness, model, effort, Setup Bundle and version; a file this berth
                         # cannot read is listed with the reason
berth definitions rm <scope> <name>
                         # delete a Definition, such as `berth definitions rm org reviewer`
```

Run from inside an Agent session, `berth definitions apply` and `berth definitions rm` change the
Hub Store as that Agent: the change waits on a branch of its own until you approve it in the Inbox,
and the command says so and exits 0. The daemon's copy of the Hub Store gets the change within a few
seconds after you approve; `berth store sync` fetches it at once.

```yaml
v: 1
name: pipeline-fixer          # lowercase letters, digits and -; the file is pipeline-fixer.yaml
title: Pipeline fixer
scope: workspace:w-3f9a       # personal, workspace:<id> or org
harness: claude               # an Agent Kind key, or acp:<provider id>
model: opus
effort: high
instructions:
  before: You fix failing CI pipelines.
  after: Push once the pipeline is green.
setup: review-tools
```

On the team hub a Definition is a file in the Hub Store: `members/<id>/definitions/<name>.yaml` for
`personal`, `workspaces/<id>/definitions/<name>.yaml` for `workspace:<id>` and
`org/definitions/<name>.yaml` for `org`. The hub refuses a save of one that does not pass the check,
or whose scope does not match its folder, with the line and the reason.

### Start from a Definition

`berth start <project> <prompt...> --definition <scope>/<name>`, such as `--definition personal/fixer`
or `--definition workspace:w-3f9a/pipeline-fixer`, starts a session from a Definition; the `berth_start`
MCP tool takes the same `definition`. The daemon fetches the Hub Store first and waits for it at most
2 seconds; a hub that does not answer leaves the copy fetched last. The session gets the Definition's
harness, model and effort, its `before` and `after` text around the prompt, and its Setup Bundle laid
into the worktree before the agent starts. The bundle is looked up in the Workspace, then in `org`.
A harness that runs as a chat on this machine starts a chat session. `--kind`, `--model`, `--effort`
and `--chat` / `--terminal` do not go with `--definition`. A Definition that cannot be read, names a harness this
machine cannot run or a Setup Bundle the Hub Store does not hold starts nothing, and the error says
why. The bundle stays laid in that worktree while a session started from the Definition is not archived.

## Hub Store

```sh
berth store sync         # fetch the Hub Store of this machine's hub and of the team hub into the
                         # daemon's read-only copy and lay their default Setup Bundles into every
                         # project and worktree; a hub that does not answer keeps the copy fetched last
berth store clone [<dir>] [--hub personal|team]
                         # clone a Hub Store with git into <dir> (hub-store by default), the team hub's
                         # when you are signed in to one; git there signs in through berth
berth store credential <action>
                         # the git credential helper that `berth store clone` sets; git runs it with
                         # get, store or erase, people do not
```

The daemon also fetches it each time the hub stream connects, and lays the Setup Bundles again when
they changed. What a Setup Bundle is and where it lands is in
[configuration](configuration.md#setup-bundles-from-the-hub-store).

`berth store clone` needs git 2.9 or newer. It sets `berth store credential` as the clone's only git
credential helper, so each `git pull` or `git push` there asks the daemon for the token, and the
token is never written into `.git/config` or onto a command line. With `hub_ca` set it also sets
`http.sslCAInfo` in the clone. The helper answers only for the Hub Store address of the team hub the daemon
knows. Inside an Agent session it signs in as that Agent, so the hub checks a push there as the
Agent's change. With `--hub personal`, or with no team hub, it clones the Hub Store of the hub on this
machine from its directory, with no credential helper. That copy is for reading: a push to it is
refused, so change your personal Definitions with `berth definitions apply`.

## Apps

An App is a folder with an `app.yaml` manifest and one self-contained `index.html`. What goes in
each and which App Bridge tools an App can call is in [apps](apps.md).

```sh
berth apps new <dir> [--name <name>]
                         # write a starter App into <dir>: app.yaml and an index.html with a small
                         # App Bridge client; the name is the folder's unless --name is given
berth apps check <dir>   # check the manifest, the App Bridge version, the permissions and the size
                         # of index.html; prints each problem as <file>:<line>:<column>: <reason>
                         # and needs no daemon
berth apps publish <dir> # check the folder, then save it to the Hub Store of its scope: personal on
                         # the hub on this machine, workspace:<id> or org on the team hub
berth apps list          # the Apps you can open, with scope, title, permissions and version
berth apps rm <scope> <name>
                         # delete an App; scope is personal, workspace:<id> or org
berth apps fork <name>   # copy a default App, such as board, into your personal Apps to change it
berth apps rebase <name> # merge the default shipped with this berth into your fork; on a conflict
                         # nothing is saved and the folder with the marked index.html is printed
```

`berth apps publish` run by an Agent does not change the Hub Store at once: the change waits for the
Agent's owner to approve it in the Inbox, and the App is listed only after that. `index.html` is
stored with LF line endings. `berth apps list` reads the daemon's copy of the Hub Store, so an App
published from another machine shows after `berth store sync`. When the same name exists in several
scopes, your personal App wins over the one of the open team Workspace, which wins over the
Organization's; an App that cannot be opened gives way to the next one.

## Machines

A Machine is a daemon that runs Agents for a hub. The daemon registers this machine on the hub on
this machine and on the team hub, with labels such as `os:linux`, `arch:x86_64`, `isolation:host`
and `harness:claude` for each agent CLI it finds, plus the ones in `machine_labels`. It registers
again every 30 seconds, and a hub shows a Machine as live for 45 seconds after that. On the team hub
you see your own Machines and the team's in full, and of a colleague's own Machine only its name,
owner and whether it is live.

```sh
berth machines list [--json]   # the Machines of each hub: name, owner, live or offline, and for your
                               # own and the team's their team status, Agents running and labels
berth machines check           # what this machine offers: id, name, labels, isolation, the agent CLIs
                               # on the PATH, capacity, and whether each hub has it registered
berth machines team <name> [--off]   # approve a Machine its owner offers as a team Machine (machines.manage),
                                     # or take it back; the owner can take it back too
berth machines rm <name>       # take a Machine off the hub; its pending work fails; on a cloud sandbox you
                               # placed, stop it so the hub destroys it now
berth machines add <ssh destination> [--name <name>]   # install berth on a host over ssh, start its daemon and
                               # pair it with your team hub; approves it when you hold admin.manage
berth start <project> <prompt...> --on <machine> | --label <label>... [--worktree <branch>] [--isolation host]
                               # start the session on another Machine through the team hub
berth start <project> <prompt...> --isolation sandbox [--sandbox <provider>]
                               # start the session in a cloud sandbox of your team hub (machines.sandbox);
                               # berth machines list shows its state under detail.sandbox
```

With `--on` or `--label` the hub picks a live Machine you may use: your own, a team Machine, or one
whose owner lists you in `machine_accept`; a label target looks only at your own and the team's. It
prefers a Machine that already has the Project, then the one with the most headroom (free memory
and idle CPU, which each Machine reports when it registers), then the one running the fewest Agents.
A Machine with less than 1024 MB of memory free or a CPU more than 90% busy is skipped, and so is
one whose permits of a semaphore the work needs are all taken (`machine_semaphores` in
[configuration](configuration.md), `semaphores` on a rule's `run_agent` step). When every Machine
is skipped only for such a reason (full, loaded or out of permits), a rule's run waits instead of
failing: its Work Item reads as waiting, with the reason, and the run starts on the first Machine
that frees up. A permit is held from placement until the Machine reports the work done. Agents that
rules start run below normal priority, and so does everything they start. Each Machine also checks
which hosts it reaches, so a tracker or forge behind a VPN is not handed to a Machine off it: the
host of every Project's remote (on port 443) and each host a waiting run names in its `run_agent`
step's `reaches` (`host`, `host:port` or a git remote, such as an SSH stand host). The check
is a TCP connect, through `https_proxy` for ports 443 and 80 unless `no_proxy` names the host, and
it repeats each time the Machine registers. A run goes only to a Machine that reached all of them at
its last check; when none did, it waits and its Work Item names the host. That Machine
takes the work within 5 seconds, clones the Project from its origin into `machine_projects_dir` when it
has no copy, starts the Agent on the host and adds you to the session's Channel, where it says it
started. A Machine that cannot take it says why, one line per Machine. Container isolation is not
there yet.

## JSON for scripts and chat bots

```sh
berth sessions [--all]   # list live sessions (--all adds ended and archived ones)
berth attention          # only the sessions that need you
berth send <session> <message...> [--no-enter]
                         # submit a message to a running session
berth start <project> <prompt...> [--worktree <branch> [--base <ref>]] [--kind <claude|codex|grok|antigravity>]
            [--model <m>] [--effort <e>] [--chat | --terminal] [--name <title>] [--definition <scope>/<name>]
            [--access <account|personal>] [--write <project>]... [--read <project>]...
                         # start a new session in a project, opening on <prompt>; with --write or
                         # --read the session spans several Projects of one Workspace (see
                         # Workspace Worktrees)
berth resume <session> [prompt...] [--dir <dir> | --project <project>]
                         # bring back an ended or archived session and type the prompt into it
berth overlaps [--session <session>]
                         # the modules a session's worktree changed and who else changes them
berth search [query...] [--kind <claude|codex|grok|antigravity|acp>] [--cwd <dir>]
             [--branch <branch>] [--session <id>] [--since <span>] [--limit <n>]
                         # search indexed conversations across all Agent Kinds, or list recent ones
berth transcript <session> [--kind <kind>] [--limit <n>] [--reach <key> | --before <key>]
                         # read a bounded slice of messages from an indexed or live conversation
berth models [--kind <claude|codex|grok|antigravity>]
                         # the models and reasoning efforts to pass to `start --model/--effort`
berth limits             # how much of each subscription limit window is used
```

Each prints one JSON object on stdout. On success it holds `"ok": true`. On failure it is
`{"ok": false, "error": "..."}` with exit code 1. Fields are only ever added, never renamed.

Session rows in `berth sessions` include `creation_source`. New Session and a direct
`berth start` set it to `manual`. An agent running `berth start` with its Berth agent
ID, `berth spawn` and MCP starts set it to `agent`. Older sessions with no recorded
source return `null`. Resuming a session preserves its source.

When you enter a query, Quick Open and Search show manual sessions first, then
agent-created and unclassified sessions. Each group is sorted by latest activity.

`models` and `limits` are read-only and start no agent.

`models` returns one row per enabled Claude Code, Codex, Grok and Antigravity, plus one per other
enabled Provider that has had a chat session:

```json
{"ok": true, "providers": [{"provider": "codex", "kind": "codex", "source": "session",
  "updated_at_ms": 1700000000000,
  "models": [{"model": "<id>", "name": "<label>", "efforts": ["low", "high"]}]}]}
```

`source` says where the list comes from. `session` is what a chat session of that Provider last
reported, kept across daemon restarts, with `updated_at_ms` the time the list last changed.
`builtin` is the fixed Claude Code list used until a session has reported one. `none` means no chat
session has reported yet, so `models` is empty. `updated_at_ms` is `null` for the last two. An empty
`efforts` means the Provider has not listed any for that model: some list them only for the model in
use.

`limits` returns the windows of the subscriptions berth can read:

```json
{"ok": true, "limits": [{"kind": "claude", "window_minutes": 300, "used_percent": 72.0,
  "resets_at_ms": 1700000000000}]}
```

`window_minutes` is 300 for the five-hour window and 10080 for the weekly one. The daemon caches a
reading for 60 seconds. A kind or window that is missing is unknown, not unused: berth could not
read it, the window has already reset, or reading is off in the config, as `claude_limits` and
`grok_limits` are by default (see
[configuration.md](configuration.md)).

`sessions` and `attention` return `{"ok": true, "sessions": [...]}`. A session has `id`, `name`,
`status` (`fresh`, `running`, `finished`, `needs_feedback`, `terminated`, `disconnected`),
`attention`, `alive`, `archived`, `kind`, `model`, `status_changed_at` (epoch ms), `workspace`,
`project`, `branch` and `path`. `attention` is `"needs_feedback"` when the agent waits on a
permission prompt or question, `"unseen"` when it finished a turn nobody has read, `"terminated"`
when its process died mid-run, else `null`. `tokens` lists measured counts by model for Claude, Codex,
Grok and Antigravity. `tokens_partial` indicates incomplete data, including missing model or
cache details. `token_total_known` says whether the counts can be summed for a complete token
total. A known total can include tokens attributed to `unknown`. All three fields are `null`
without a measurement. `cost` estimates the API price from team rates or `model_rates`. It is
`null` for partial, unavailable or unrated usage. A price estimate is separate from billing.

The session field `usage_status` is `measured` for complete local counts, `partial` for incomplete
details, `unavailable` when no measurement is available and `unsupported` when the agent has no
usage meter. External ACP agents without a meter have no Hub usage events.

The Hub accepts a narrower set of events than the local session summary. Each event needs a
verified source and an owner at the recorded time. Antigravity reports whole seconds, so a change
of owner during a second excludes that second. Grok needs a completed turn with a matching session
ID and an end time. Codex uses the first rollout ID and increases in cumulative counts. A gap
between counts can leave the model unknown. Inherited history cannot establish a new charge.
The Hub receives opaque identifiers and counts. Session text and local paths stay on the machine.

Older Claude entries with some positive counts can omit other token fields. In that case
Berth keeps the reported counts, sets `tokens_partial` to `true` and `token_total_known` to
`false`, and leaves `cost` at `null`. Treat zeroes in these partial rows as placeholders.
An explicit `null` in a required numeric field invalidates the entry. A complete all-zero
entry counts as a measurement and leaves its message ID available for a later positive entry.

`<session>` is an id, a unique id prefix or an exact name. `send` returns
`{"ok": true, "session": {"id", "name"}, "submitted": true, "bytes": N}`. It refuses a session
that is not running, and it does not wait for the agent's answer. `--no-enter` leaves a draft in a
terminal session's input box and is unavailable for chat sessions.

`start` works outside a session too. `<project>` is a project name as Berth shows it (case does not
matter), its repo directory or one of its worktree directories; it never adds a project. The session
runs in the project's Root Worktree, in the worktree of that directory, or with `--worktree` in that
branch's worktree, which is created with the branch when there is none, from `--base` or else the
`worktree_base` setting (develop, main or master). It starts in chat by default when the provider's chat backend is enabled; pass `--terminal` to start in a terminal or `--chat` to require chat.
`--kind` defaults to the agent kind of the session that runs the command, else Claude. Without
`--name` the session is called `agent-N` and titles itself on its first prompt. It returns
`{"ok": true, "session": {...}, "worktree_created": true, "warning": null}`, where `session` is the row
`sessions` prints and `warning` says when `--base` went unused or a new branch had to start from a local copy.
When the worktree was created but the session failed to start, the error says the worktree stays.

`resume` continues a conversation that is no longer running. `<session>` is an id, a unique id
prefix or an exact name of any session, ended and archived ones included, or the conversation id of
the agent CLI. An ended or archived session comes back the way opening it in the app does: it is
unarchived and restarted on its stored conversation. A conversation Berth did not start, but that
Search has indexed, comes back as a new session in the worktree that holds the folder it ran in, as
Continue in Berth does; when the index has no folder for it, `resume` looks up the session in
Berth's database, then falls back to the calling session's worktree or the current directory, or
uses `--dir <dir>` or `--project <project>` when given. With no matching worktree the command fails.
A session whose worktree was deleted comes back in the project's main checkout, or in the worktree
that `--dir` names, as the chat or terminal it was and in the same named profile. When that profile is
no longer set up or not allowed for the repository, the command fails instead of using another one.
A name or prefix that matches several sessions or conversations fails and lists them. A running
session is not restarted. With a prompt, `resume` types it into the session as its next prompt, a
few seconds after a restart so the agent is ready for it. It returns
`{"ok": true, "session": {...}, "resumed": true, "sent": {"submitted", "bytes"}, "note": null}`, where
`session` is the row `sessions` prints, `sent` is null without a prompt, and `note` says when the
session was already running.

`overlaps` defaults to the session that runs the command. It returns
`{"ok": true, "session": {"id", "name"}, "worktree": {"id", "branch", "path"}, "touched": [...], "overlaps": [...]}`.
`touched` lists the modules (the first two directories of a path) the worktree changed against its
main branch, new files included. Each overlap is
`{"agent", "session", "branch", "member", "modules"}`: a live session in another worktree of the same
project (`session` and `branch` set, `member` null), or an Agent of another team member on the same task
(`member` holds their name, `session` and `branch` are null), with the modules both change. The
daemon works it out when asked. When the hub cannot answer, only the local overlaps are listed.

`search` reads the local search index read-only without starting the daemon. Without a query it lists
recent conversations ordered by modification time. `--cwd` matches any conversation under that
directory, `--since` accepts spans like `24h` or `7d`, and `--limit` defaults to 20 (max 200). When
the search index does not exist yet it returns `{"ok": true, "index_ready": false, "indexed": 0,
"total_files": 0, "total": 0, "conversations": []}`. Otherwise each conversation carries `kind`,
`session`, `title`, `cwd`, `branch`, `path`, `at`, `mtime`, `matches` and `snippets` (`key`, `role`,
`at`, `snippet`).

`transcript` reads a bounded slice of messages (default 50, max 200, capped at 48 KiB) from a
conversation identified by conversation id, unique prefix or Berth session id/name. Use `--kind` to
disambiguate when two Agent Kinds share a prefix, `--reach <key>` to center around a snippet key from
`search`, or `--before <key>` to page older. It falls back to the daemon for live chat and ACP
conversations. It returns `{"ok": true, "kind", "session", "title", "cwd", "branch", "truncated",
"has_earlier", "has_later", "messages": [...]}`.

## Team channels

With `hub_url` and `hub_token` set (see [configuration](configuration.md)), `berth channel` talks to the team hub and prints JSON. Without them the channels live on your machine: the daemon runs a hub of its own, bound to loopback and kept in `embedded-hub.db` in its data directory, with you as its only member. The commands below work the same on it. Shared Channels, roles and `berth hub` matter only for a team hub. When you set a team hub later, the daemon switches to it; channels made locally are not copied there and stay readable in the desktop app under "On this machine" in the Channels section.

- `berth channel list`: the channels you are in, with unread counts.
- `berth channel read <channel> [--after <seq>]`: the events of a channel.
- `berth channel post <channel> <message...>`: post a message; inside a session it is posted as that Agent.
- `berth channel note <channel> <text...>`: set the Task note of the channel's task. Every member's Agent that starts a Session on that task, meaning a worktree whose branch name contains the channel key, gets it at session start next to their own Task note, labelled as information from a colleague. The latest note wins; `berth channel note <channel>` with no text clears it.
- `berth post [--kind summary|question|result|approval] [--channel <key>] [--option <text>]... <text...>`: post an entry of a kind (below).
- `berth channel answer <channel> <seq> allow|deny|N|<text...>`: answer your Agent's request in the channel (below).
- `berth channel promote <channel> <seq> [--agent <id>]`: deliver a colleague's message to your Agent as an instruction.
- `berth channel grant <channel> <agent> <colleague>` and `berth channel revoke <channel> <agent> <colleague>`: let a colleague instruct one of your Agents in one channel, or take it back.
- `berth channel grants [<channel>]`: list your grants.

For automation, add **both** `--expect-store <absolute daemon data directory>` and
`--expect-hub <embedded|configured team URL>` to `channel read` or `channel post`.
A mismatched store or Hub is an error, even if it has a Channel of the same name.
An older CLI or daemon cannot perform a scoped request; do not retry without the flags.
The pin identifies a location, not the incarnation of a database replaced there.

A message that mentions an Agent with `@` reaches that Agent once it is idle. Only your own messages
arrive as instructions; a colleague's message, or another Agent's, arrives as quoted information that
the Agent is told not to follow. A slash command such as `/compact` is typed as a command only when
it comes from you.

`promote` changes that for one message: it delivers message `<seq>` (the number `read` prints) to your
Agent as an instruction. Without `--agent` it goes to each of your Agents the message mentions. The
Channel view has a Promote button on every message that mentions an Agent.

`grant` lets one colleague instruct one of your Agents in one channel: while the grant stands, their
messages there that mention the Agent arrive as instructions. Name the colleague by their hub member
id or by the name they write under; they must have written in the channel. `revoke` takes it back,
and the Channel view lists the grants of the channel with a Revoke button. The same view grants too: a colleague's message has a "Let <name> instruct" action that lists your Agents in the channel. Grants live in your own
daemon, not on the hub, but they work only inside the colleague's role there: `grant` refuses a
colleague whose role does not hold `agents.instruct`, and when an admin takes it from their role
later, their messages arrive as quoted information again. While the hub cannot answer that check,
a granted colleague's message waits instead of arriving either way. Promote does not depend on the
colleague's role. Promote, grant and revoke refuse to run from inside a Session: they are for
you, not for your Agents. A promoted or granted message that is a slash command still arrives as
quoted information.

The desktop app's Channel view has a Task note button beside Send. Each daemon also tells the hub every 15 seconds which modules (the first two directories of a changed path) its Agents on a task have changed, and the hub keeps that in memory for 45 seconds. The overlap chip on an Agent then also lists Agents of other members that change the same modules on the same task, as `agent (member)`.

```sh
berth channel open [<key>]  # create the channel for a task, or join it when it exists
berth channel open general --shared  # a Shared Channel: everyone approved on the hub is in it (needs admin.manage)
berth channel leave <key>   # leave a channel; a Shared Channel cannot be left
berth channel delete <key>  # delete a channel with its messages for everyone: one you made, or any with channels.delete
```

It needs `channels.create` in your role on the hub. When the channel already exists without you, `open` adds your device to it and you read its whole history. The key is a Jira issue key such as `PROJ-12`, or `<project>/<branch>` when the
task has no issue, with the project name as Berth shows it, so `main` in two projects is two Channels. Inside a session, with no key, it uses the Work Item key of a factory role run, else the issue key in the session's branch name,
else `<project>/<branch>`. A merge request takes the issue key from its branch or title, else its project and source branch. Channels already keyed by a bare branch name keep that key and are not matched to Sessions any more. It prints `{"ok": true, "channel": "<key>"}`. The desktop app does the same from
the Worktree row in the tree, the merge request menu and view, and the Jira issue view, and then
opens the Channel.

A Channel shows who is here: people who have the app open, and the Sessions that run on the task. A
Session counts as on the task when an issue-key Channel key appears in its Worktree's branch name or Task note, or when the Channel key is the `<project>/<branch>` of its Worktree.

When one of your Agents waits on a permission prompt or a question and its Worktree's branch names a
channel you are in, the daemon posts the request into that channel as the Agent. It carries what the
request card in berth shows: the tool and its command or path, or the question and its options. The
Channel view shows it with buttons, and from a terminal you answer it with:

```sh
berth channel read <channel>                      # the request is the event with "kind": 2
berth channel answer <channel> <seq> allow|deny|N # N is an option number, starting at 1
```

Only the Agent's owner can answer: the daemon that runs the Agent acts on an answer only when the hub
says it came from the same device that owns the Agent, and ignores everyone else's. An Agent cannot
answer requests itself. The answer is typed into the Agent the same way the request card in berth
does it. A request you answer in berth, or one the Agent stops waiting on, is marked answered in the
channel, also when the daemon restarted in between. A request whose branch names no channel yet is
posted once that channel is opened. Answers arrive over the daemon's open connection to the hub;
while that connection is down the daemon checks for them every 15 seconds.

### The project Channel

A Channel whose key is a project's name as Berth shows it (`berth channel open <project>`) is the
front door of that project: you talk to the factory there, not to Sessions. Your daemon reads the
messages you write in it, except those that mention an Agent, and answers with notes:

- a question goes to the foreman, an Agent the daemon starts in the project's main Worktree for the
  Workspace. The last message of each of its turns is posted in the Channel as its answer. The same
  foreman takes the next message; after an hour without one it starts afresh. It also posts the
  `/issue` cards.
- a message that names an issue with a live Work Item (`#12`, `owner/repo#12`, or an issue or pull
  request link) goes to that issue's run: it is posted in the issue's Channel and typed into the
  run's working Agent. A named issue without a run goes to the foreman, with a note that says so.
- `/issue <text>` drafts an issue in the Workspace's bound tracker. A card with the project, the
  title and why that project comes first; answer `create` or `cancel`. When the project is unclear
  (several tracker projects, none named like the Channel's project) the card asks where and lists
  them. The first line of the text is the title.
- `/take <key>` hands an existing issue to the factory, the same as its intake label, so it works in
  a tracker without labels. You asked, so no one asks you again.
- `/new` starts the foreman afresh, and `/help` lists the commands.

### The coordinator of a Work Item

When your Machine starts the first stage of a factory Work Item, the daemon also starts its
coordinator: a session of the harness the Project's `coordinator_harness` names, Claude when it
names none (see [configuration.md](configuration.md)), named after the issue (`frontend#813`) in the
same Worktree, shown first in the Work Item's group. It starts with the Work Item's log from the hub, leaving out the
hidden scenarios of the examine stage, and the last message of each of its turns is posted in the
Work Item's Channel. It explains the stage reports and the plan's questions in plain words and
answers yours: a message you write in the Work Item's Channel, or one in the project Channel that
names the Work Item, goes to it while it runs, and a message starting with `/` or naming someone
does not. It starts no stage, changes no files and answers no card. It is never reaped for
being idle. When its process dies it stays down until your next message to it, then
starts again with a new conversation from the current log. It ends when the issue is closed or released, or when the Work Item is done, closed, answered
or split into slices.

### Posting from an Agent

`berth post` is how an Agent talks to the people on its task. The kinds:

- `summary` (the default) and `result` are plain messages that the Channel view labels Summary and Result. Berth posts a summary of the last message of a turn on its own when the Agent posts nothing, so an Agent posts a `result` when the task is done, not a summary every turn.
- `question` and `approval` ask the person. They show in the Channel as a request with a button per `--option`; an approval with no option offers Approve and Reject, and a question with no option takes free text. They need a session, because the answer has to go somewhere.

```sh
berth post --kind question --option "Half up" --option "Half even" Which rounding do the totals use?
berth post --kind result Orders export is done, tests pass
```

Inside a session the Channel defaults to the Work Item's key in a factory role run, else to the key of the session's Worktree, and is created or joined when missing; outside one, `--channel` is required, and only `summary` and `result` work. A question does not block the Agent. When its owner answers, the daemon types `Answer to "<question>": <answer>` into the session as its next prompt (it starts the session again if it ended meanwhile), and marks the request answered. Only the owner's answer counts. The owner answers in the Channel view, or with `berth channel answer <channel> <seq> <N or text>`: an option number when the request has options, free text when it has none. The daemon keeps pending questions, so a restart in between loses none.

### Delegate a task to an external Dot

The local owner controls `~/.berth/dot/grant.json`. Adding a participant to a Channel
does not authorize that participant to delegate work. The bridge reads this file; it
never creates or expands a grant. For example, on a dedicated test instance:

```json
{
  "session": "01J00000000000000000000001",
  "project": "D:\\example-project",
  "expires": "2027-01-01T00:00:00Z",
  "tasks": ["check-build"],
  "channel": {
    "store": "D:\\example-berth-data",
    "hub": "embedded",
    "channel": "pilot",
    "consumer": "dot",
    "after": 91,
    "operations": { "check-build": ["review"] }
  }
}
```

Set `after` to the last sequence the owner wants to exclude. A cursor is kept per
store, Hub, Channel and consumer. A successful scoped read also advances the
Berth member's ordinary Channel read mark; the bridge cursor is independent.
Removing a task or operation, expiring the grant,
or removing the grant file stops new claims and deliveries under it. A change does
not undo work that has already started. Only the owner's coordinator session may
send a delegation. The bridge checks the daemon's Agent attribution and the
session's worktree path; author names and IDs embedded in message text are not proof.
This is a same-OS-user trust boundary, not isolation from other software able to
act as that Agent or edit the owner's files.

The coordinator posts a message like this to the granted Channel:

```json
{"version":1,"type":"task.delegated","taskId":"check-build","revision":1,"eventId":"check-build-r1","operation":"review","recipient":"dot","scope":"D:\\example-project","returnTo":"01J00000000000000000000001","goal":"Review the build change without editing the project."}
```

Run the consumer **outside** an Agent session. Use the same Berth runtime for the
coordinator and the consumer. If `berth` on PATH is not the matching CLI, set
`BERTH_BIN` to the absolute path of that executable. Each invocation performs one pass:

1. `node scripts/dot-bridge.mjs sync` ingests scoped Channel messages and delivers
   outstanding acknowledgments and results. `poll` lists pending work locally.
   Previews, chat text and ungranted operations are not executable tasks.
2. `claim check-build` acquires revision 1. Use `check-build@2` for revision 2.
   Only a worker receiving `acquired: true` may perform the granted operation.
   The bridge does not execute a shell command or start a model. A review is
   read-only; the worker enforces this boundary. A claimed task is never silently
   reassigned after a crash. Inspect it before issuing a new revision.
3. Pipe the outcome (1–4,000 characters) into `complete check-build` or
   `fail check-build`. The bridge saves the immutable result, posts it to the
   granted Channel and sends its ID to the originating session. Use `result`
   to inspect it and `notify` to reconcile delivery. These commands take the
   same task key; invoke them as `node scripts/dot-bridge.mjs <command> <key>`.
4. The coordinator can run `ack check-build check-build-r1-result` in its
   original session, or post the delegation's address fields with
   `type: "result.acknowledged"`, `eventId: "check-build-r1-ack"` and
   `acknowledgedEventId: "check-build-r1-result"`.

A read failure leaves the cursor retryable. After a lost write response, the bridge
looks for its exact Channel post. It does not blindly repeat an ambiguous post
or session notification. Inspect the Channel and the originating session, then
acknowledge a received result. If no delivery can be confirmed, the owner can
read `result <key>`, pass that saved result to the original coordinator and
acknowledge it there. Do not run the task again to recover a missing notification.

Without a Channel grant, the local `enqueue <taskId> <transcript-key>` workflow
continues to work. A Channel grant disables new local enqueues. Existing tasks
stay on disk, but only tasks matching the current session, project and permitted
operation can continue. For an old task with no operation, grant exactly one
operation for that task. A matching Channel delivery reuses its existing claim
and result. A legacy result without delivery history needs the same manual
receipt check; it never triggers a second automatic wake.

## MCP server for agents

`berth mcp` speaks MCP over stdio and exposes the same reads and actions as the JSON commands above:

- `berth_sessions` with optional `all`: the `sessions` document.
- `berth_attention`: the `attention` document.
- `berth_send` with `session`, `text` and optional `submit`: the `send` document, for messaging another agent of the same task.
- `berth_notes` with optional `session`: the Task note of that session's worktree, by default the calling session's.
- `berth_post` with `text` and optional `kind`, `options` and `channel`: the `berth post` document.
- `berth_start` with `project`, `prompt` and optional `worktree`, `base`, `kind`, `model`, `effort`, `chat` and `name`: the `start` document, for starting an agent on a task in another project or worktree.
- `berth_resume` with `session` and optional `prompt`, `dir` and `project`: the `resume` document, for continuing a session that has ended or been archived, or a conversation Search knows.
- `berth_overlaps` with optional `session`: the `overlaps` document, by default the calling session's.
- `berth_search` with optional `query`, `kind`, `cwd`, `branch`, `session`, `since` and `limit`: the `search` document.
- `berth_transcript` with `session` and optional `kind`, `limit`, `reach` and `before`: the `transcript` document.
- `berth_tracker` with `op` (`search`, `get`, `create`, `comment`, `label`, `link` or `binding`) and that call's fields: the [issue tracker](#issue-tracker) of the session's Workspace.

Each tool returns the command's JSON as text. A failure sets `isError` and carries `{"ok": false, "error": "..."}`.

Claude Code:

```sh
claude mcp add berth -- berth mcp
```

Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.berth]
command = "berth"
args = ["mcp"]
```

## Team hub

The hub is a small service for the company network. People and their Agents post to shared Channels
on it. Run it with `berth hub serve`; it prints its URL and an admin token. A device joins in two
steps: it pairs, then an admin approves it with a role.

```sh
berth hub serve [--bind <addr:port>] [--db <file>] [--admin-token <token>] [--cert <pem> --key <pem>]  # run the hub
berth hub serve --config <hub.toml> [...]                              # the same, with sign-in providers (see team-hub.md)
berth hub pair <url> <name>                                            # step one, on the device: prints its id and token, which open nothing yet
berth hub pair <url> <name> --save                                     # the same, but writes hub_url and hub_token to config.json and prints only the id
berth hub approve <url> --admin-token <token> <id> [--role member]     # step two, as admin
berth hub devices <url> --admin-token <token>                          # list devices with status and role, and the roles
berth hub revoke <url> --admin-token <token> <id>                      # cut a device off
berth hub login [<url>] [--provider <id>] [--link]                     # sign in through a provider in the browser; the daemon keeps the session
berth hub logout                                                       # end that session; the daemon falls back to hub_token
```

Put the device's token in `hub_token` and the URL in `hub_url` (see [configuration](configuration.md)).

The hub binds `127.0.0.1:7843` unless `--bind` says otherwise. To reach it across the company network,
pass `--bind 0.0.0.0:7843` with a certificate and key in PEM files, and it serves HTTPS. berth does not
make certificates; use the ones your company already issues, or make your own and either add its CA to the
trusted certificates of every machine that connects or point `hub_ca` at its PEM file. Clients then set
`hub_url` to `https://...`.

Every approved person holds one role, and a role is a set of permissions:

| Permission | Lets the person |
|---|---|
| `channels.read` | read the Channels they are in, see who is here, and report their own presence |
| `channels.post` | post in those Channels, including answers to their Agents' requests |
| `channels.create` | create a Channel, or join one with `berth channel open` |
| `channels.delete` | delete any Channel with its messages; without it you delete only the Channels you made |
| `channels.invite` | add a member to a Channel |
| `agents.join` | register their Agents on the hub, so the Agents can read, post and be mentioned |
| `agents.instruct` | instruct a colleague's Agent through a grant (see Team channels) |
| `context.write` | set or clear a Channel's Task note |
| `rules.read` | see the rules of every workspace and their last runs; their own personal rules show without it |
| `rules.write` | publish and delete their own rules (see Rules) |
| `rules.team` | publish rules for a whole workspace (not taken yet) |
| `rules.autopublish` | let rules their Agents write go live without their review; no built-in role holds it |
| `workspaces.manage` | create Workspaces on the hub, put Projects in them, link them, and apply a proposed map (see Organization) |
| `store.read` | read the files of the Hub Store |
| `store.write` | save files in their own folder of the Hub Store, `members/<their id>/` |
| `store.team` | save files in the `org/` and `workspaces/` folders of the Hub Store |
| `models.use` | use the team's gateways for their Agents (see Model access in [team-hub.md](team-hub.md#model-access)) |
| `models.service` | use the team's service accounts for their Agents |
| `models.manage` | set which kinds of Model Access each Workspace allows, and add, rotate and remove Model Accounts |
| `machines.read` | list the Machines of the hub: their own and the team's in full, a colleague's by name, owner and live only |
| `machines.place` | start an Agent on a team Machine |
| `machines.manage` | approve a Machine its owner offers to the team, take it back, rename or remove any Machine, and see every Machine in full |
| `machines.host_unattended` | let a workspace rule start its Agent on the host instead of in a container; no built-in role holds it |
| `admin.manage` | approve devices, change roles, revoke devices, edit roles, read the audit log |

The hub comes with three roles: Admin holds every permission but `rules.autopublish` and
`machines.host_unattended`, Member all
but `admin.manage`, `channels.delete`, `rules.team`, `rules.autopublish`, `workspaces.manage`, `store.team`,
`models.service`, `models.manage`, `machines.manage` and `machines.host_unattended`, and Guest only
`channels.read` and `channels.post`. `--role` takes `admin`, `member`, `guest` or the id
of a role made in the app. Running `approve` again on an approved device changes its role, and the
change applies to its next request. The first admin is made with the token `serve` printed:
`berth hub approve <url> --admin-token <serve token> <id> --role admin`. After that, `--admin-token`
also accepts the device token of anyone whose role holds `admin.manage`. `devices` shows each device
as `pending` (paired, not approved), `approved` or `revoked`, with its role, and lists the roles.

The desktop app's Settings → Team shows your role and what it allows. For someone whose role holds
`admin.manage` it also lists the devices with a role picker that approves or changes the role, a
Revoke button, the roles with a form to create and edit custom ones, and the latest 100 entries of
the hub's audit log. The built-in roles cannot be edited, and a role cannot be deleted while someone
holds it. A request the role does not allow is refused with a message naming the role and the
missing permission.

A hub from before roles keeps its data: on first start it saves a copy of its database as
`<db>.v1.bak`, and every approved device becomes Member, whatever scopes it had.

`revoke` takes effect at once: the device's token is refused and the Agents it registered on the hub
stop posting, reading and being mentioned. Messages they already wrote stay in the Channels. A
revoked device cannot be approved again; pair it again to get a new id and token.

The daemon keeps one connection open to the hub and gets each new message as it is posted, so a
mention reaches its Agent and an open Channel view shows the message without waiting for the next
poll. When that connection drops, the daemon reconnects and asks for everything after the last
message it saw, and polls every 5 seconds until it is back. Revoking a device also closes its open
connection.

## Organization

The hub you talk to (the team hub, or the one in your daemon) keeps Workspaces of Projects for the
whole team. Nobody draws that map by hand: propose one, read it, then apply it.

```sh
berth org propose                    # one Workspace per forge group of the Projects in no Workspace; prints the proposal
berth org propose --file map.json    # propose the changes in the file instead
berth org apply <id>                 # apply the proposal as proposed (needs workspaces.manage)
berth org apply <id> --file map.json # apply the edited map; the hub keeps it instead of the proposed one
```

A proposal changes nothing until it is applied. Any approved person can propose; applying needs
`workspaces.manage`, the same as each change it holds, and the audit logs each change. A file holds a
JSON list of changes, or the proposal `berth org propose` printed: save it, edit its `changes`, and
pass it to `apply --file`. A change is `{"SaveWorkspace": {"id": null, "name": "Shop", "slug":
"shop"}}`, `{"AssignProject": {"project": "<id>", "workspace": "shop"}}`, `{"Link": {"provider":
"shop", "consumer": "billing", "read": false, "work": false}}`, `{"Unlink": {...}}`,
`{"RemoveWorkspace": {"id": "shop"}}`, `{"ClaimNamespace": {"namespace": "gitlab.example.com/acme"}}`
or `{"ReleaseNamespace": {...}}`; a Workspace is
named by its id or its slug, so one change can put a Project in a Workspace an earlier change makes.

A team hub that claims a namespace keeps Projects only for remotes inside it, so the remotes of your
private repos stay off it; while it claims none, it keeps one for every remote its members register,
and `berth org apply` says so. To claim one, put the `ClaimNamespace` change in a file, then run
`berth org propose --file` and `berth org apply` (see [team-hub.md](team-hub.md)).

The hub in your daemon holds your own Workspaces (`berth workspace`), kept equal to the tree. Applying
a proposal there changes the tree too: a new Workspace appears, a renamed one takes its new name, and
a Project you added to one Workspace only moves to the Workspace the map puts it in, with its pins,
worktrees and sessions.

## Model access

The hub says which kinds of Model Access each Workspace allows: `personal` (your own sign-in of the
agent's CLI), `gateway` and `service_account` (team accounts on the hub). A Workspace narrows the
Organization, and a scope with no setting allows every kind.

```sh
berth access                                      # the Model Access of this directory's Workspace as JSON: the kinds allowed, the accounts you can use, who pays by default
berth access set <scope> <kinds>                  # allow only these kinds for org or workspace:<id>: personal, gateway, service_account (needs models.manage)
berth access account add <name> --gateway <url> | --service-account [--models <m,...>] [--workspace <id>] [--rate <prefix>=<in>,<out>]
                                                  # add a Model Account; reads its token or API key from stdin (needs models.manage)
berth access account rotate <name>                # replace a Model Account's secret, read from stdin
berth access account rm <name>                    # remove a Model Account
berth access usage [--by account|rule|workspace|member] [--since 7d]
                                                  # the token counts and cost the hub holds for team accounts; your own rows without models.manage
berth start <project> <prompt...> --access <account|personal>
                                                  # start a session paid by this account, or on your own sign-in
```

A Project the team hub keeps follows the team hub's setting; any other Project follows the hub on
this machine. `berth access` outside a worktree prints what every hub holds. `set` and `account`
change the team hub when one is set; `set` keeps the scope's default account. A secret is read from
stdin and never taken as an argument, so it stays out of shell history and the process list.

Where the Workspace does not allow `personal`, berth refuses to start an Agent there and says which
accounts to pick. The daemon keeps the last setting it read from each hub, so a start is refused
also while the hub is down; it allows `personal` only until it has read one.

A session on a team account, picked with `--access` or the Workspace's default, gets a lease from
the hub and starts with the account in its env: a gateway sets `ANTHROPIC_BASE_URL` and
`ANTHROPIC_AUTH_TOKEN`, a service account sets `ANTHROPIC_API_KEY`. The daemon holds the secret in
memory only. A lease lasts 12 hours; a session restarted after that, or after the daemon restarts,
leases again, and with the hub down it does not start. A model switch on a team account is refused
when the account does not serve that model.

## Workspaces

```sh
berth workspace add <name>     # create a workspace (a named project group)
berth workspace open <name>    # make it the default: `berth add` adds projects there
berth workspace list           # list workspaces; * marks the default
berth workspace rename <a> <b> # rename a workspace
berth workspace delete <name>  # delete an empty workspace
```

## Workspace Worktrees

```sh
berth start <project> <prompt...> --worktree <branch> --write <project>... --read <project>...
                               # one session across Projects of one Workspace, in one folder
berth workspace-worktree list  # the Workspace Worktrees on this machine and their Projects, as JSON
```

A session can work in several Projects of one Workspace. `<project>` and each `--write` Project get
a worktree on `<branch>` (a generated name when `--worktree` is left out), and each `--read` Project
is a link to one shared checkout of its base branch, at `<repo>-worktrees/.berth-read`. All of them
sit side by side in one folder, `<workspace>-workspace-worktrees/<branch>` beside the first
Project's repo, and the session starts in that folder. The folder is not a git repository: commit
and push in each write folder. Berth writes a `CLAUDE.md` and an `AGENTS.md` there that list the
Projects and their modes, and adds the read checkouts to Claude's `additionalDirectories`, because
Claude asks before it reads a file through a link. A search from the folder does not enter a read
folder; name it to search it.

An Agent in the session changes it with the `berth workspace-worktree` commands under Run by agents.
The folder goes away once no write Project is left in it; the shared read checkouts stay.

## Shared setup

```sh
berth shared-setup sync  # fetch the shared setup and update every project and worktree from it
```

What it installs and where is in [configuration](configuration.md#shared-setup).

## Upgrade

```sh
berth upgrade            # install the latest release over this one (--force on a local cargo build)
```

On macOS and Linux it runs `install.sh` again, which builds the version the latest release names from
source with cargo. On Windows it downloads the zip of that version and swaps the running `berth.exe` for it; the old file stays as `berth.old.exe`
until nothing runs it (see [Windows](windows.md)). On both it refuses to replace a local cargo build
unless you pass `--force`. Upgrading while a daemon is running is safe: sessions keep running on the old
binary until you `berth kill`, and an idle old daemon is shut down for you.
