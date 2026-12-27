# Configuration

berth keeps two kinds of settings: the daemon's, in `config.json` beside the database, and the desktop
app's own, in `~/.berth`.

## Where things live

| | Path |
|---|---|
| macOS | `~/Library/Application Support/dev.berth/` |
| Linux | `~/.local/share/berth/` (data), `~/.local/state/berth/` (logs) |
| Windows | `%APPDATA%\berth\data\` |

That directory holds `config.json`, `berth.db`, `search-index.db` (the desktop app's full-text index of Claude and Codex transcripts, a cache it rebuilds when missing), and a `state/` subdirectory with `daemon.log`. The hub the daemon runs for you keeps `embedded-hub.db` there, and `embedded-hub.store/` once something is saved to its Hub Store; `berth hub serve` keeps `hub.db` and `hub.store/` (see [Team hub](team-hub.md#hub-store)). `hub-store/` holds the daemon's own read-only copy of the Hub Store of each hub, one folder per hub, which `berth store sync` fetches; deleting it only makes the next fetch start over.

## Moving from pacer

berth was called pacer up to 0.20. The first time berth starts and finds no data directory of its own,
it copies pacer's over:

| | From | To |
|---|---|---|
| macOS | `~/Library/Application Support/dev.pacer/` | `~/Library/Application Support/dev.berth/` |
| Linux | `~/.local/share/pacer/` | `~/.local/share/berth/` |
| Windows | `%APPDATA%\pacer\data\` | `%APPDATA%\berth\data\` |

Your projects, workspaces, pins and settings come along, and `pacer.db` becomes `berth.db`. Logs,
database backups and the runtime directory stay behind. The copy happens once: when berth's directory
exists, pacer's is never read again. pacer's directory is never changed or deleted, so pacer keeps
working, and you remove it yourself when you no longer need it.

The copy is a snapshot of the moment berth first starts. Anything you do in pacer after that stays in
pacer, so stop pacer's daemon with `pacer kill` before berth's first start to carry everything over.

berth runs its own daemon (`%LOCALAPPDATA%\Berth\runtime` on Windows, `/tmp/berth-<uid>` or `$XDG_RUNTIME_DIR/berth`
elsewhere), so a running pacer daemon and its sessions are left alone. When berth starts a session in
a checkout, it replaces the hooks pacer installed there with its own.

Environment variables are spelled `BERTH_*` now. berth still reads the old `PACER_*` spelling of
`AGENT_CMD`, `LOG`, `INSTALL_URL` and the test timing knobs when the new one is unset.
`PACER_RUNTIME_DIR` and `PACER_DATA_DIR` are different: berth refuses to start while one is set
without its `BERTH_*` counterpart, because following it would put berth on pacer's daemon or
database. With both data variables set, berth copies from `PACER_DATA_DIR` into a `BERTH_DATA_DIR`
that does not exist yet.

## Daemon settings

The daemon reads `config.json` fresh on each use, so hand edits apply without a restart. A missing
file or a missing key means the default.

| Key | Default | What it does |
|---|---|---|
| `session_idle_timeout` | `5m` | how long an unwatched idle session keeps its terminal before it is released (`off` never releases). The desktop app sets it in its settings |
| `session_archive_after` | `7d` | how long an Ended session stays in the Ended group before it moves to the Archive (`off` keeps it there). The desktop app sets it in its settings |
| `restore_sessions` | `true` | start the sessions that were running when the daemon stopped again when it starts (agents resume their conversation). The desktop app's `sessions.restoreOnRestart` sets it |
| `prewarm` | `true` | while a new session form is open, start the agent it targets ahead of time so the session opens instantly. The daemon keeps one such agent at most, a few hundred MB for Claude, and stops it after 15 minutes if no session takes it. Older configs spell it `prewarm_agents`; the daemon renames the key on start. The desktop app's `daemon.prewarm` sets it |
| `claude_limits` | `false` | let the daemon read Claude Code's sign-in and ask Anthropic for your 5-hour and weekly usage every minute; off means no file read and no network call |
| `grok_limits` | `false` | let the daemon read the Grok CLI's sign-in (`$GROK_HOME/auth.json`) and ask xAI for your weekly or monthly subscription usage every minute, so the router counts Grok's limit like Claude's and Codex's; an API key sign-in has no such limit. The desktop app's `daemon.grokLimits` sets it |
| `checkpoints_claude` | `false` | take Checkpoints for Claude agents too; Claude Code has its own `/rewind`, so they are off by default. Other agents always take them, and Checkpoints already taken stay listed and restorable. The desktop app's `daemon.checkpointsClaude` sets it |
| `turn_summary` | `true` | when an Agent ends a turn without posting to its Channel (`berth post`, `berth channel post`), post the first 700 characters of its last message to the Channel of its branch as a summary; code blocks become `(code on screen)` and no model is called. Agents whose last message berth cannot read, such as Grok in a terminal, get none. The desktop app's `daemon.turnSummary` sets it |
| `channels` | `true` | allow this daemon and its embedded hub to create channels and post messages, including feedback requests and automatic turn summaries. Off, the desktop app hides the Channels section and `berth post` reports that Channels are off. Other members and rules running on a separate team hub use that hub's settings. The desktop app's `daemon.channels` sets it |
| `continue_after_limit` | `true` | when a usage limit stopped an Agent's turn and the reset time is known, type a short prompt asking it to continue a minute after the limit resets. An Agent you prompted in the meantime, archived, ended, or that the router moved to another Agent or model is left alone. Off, the Inbox row shows Continue now instead. The desktop app's `daemon.continueAfterLimit` sets it |
| `suggested_prompts` | `false` | read the next prompt Claude suggests in a terminal session when a turn ends, and show it in that session's Chat view (`Tab` fills it in, `Escape` hides it). Applies to sessions started after the change. The desktop app's `daemon.suggestedPrompts` sets it |
| `webhooks` | `false` | listen for webhook prompts (`berth webhook`); read when the daemon starts |
| `webhook_port` | `47821` | the port the webhook listener uses |
| `webhook_expose` | `false` | listen on all interfaces instead of `127.0.0.1` only; put it behind something you trust, since the secret is the only check |
| `hub_url` | none | the team hub the `berth channel` commands talk to; with `hub_url` and `hub_token` unset, channels live on your machine, on a hub the daemon runs itself. For example `http://hub.example:7843`, or `https://hub.example:7843` for a hub started with `--cert` and `--key`. The certificate must be trusted by the operating system or by `hub_ca` |
| `hub_ca` | none | path to a PEM file with the CA certificate (or the self-signed certificate itself) of an `https://` hub. berth trusts it in addition to the operating system's certificates, so a hub with a company-made certificate works without installing anything system-wide. `berth hub pair`, `devices`, `approve` and `revoke` read it too |
| `hub_token` | none | this device's token on the hub, from `berth hub pair` once an admin ran `berth hub approve` |
| `messenger_telegram_token`, `messenger_telegram_chat` | none | a Telegram bot token and the chat id to post to; both set turns the chat bridge on (see below) |
| `messenger_telegram_owner` | none | your Telegram user id; set next to the token and chat, text messages you send to the bot become prompts (see below). Nothing is taken while it is unset |
| `messenger_projects` | `[]` | names of the Projects whose factory cards go to the Telegram chat, each in its own topic, with buttons to answer them (see below) |
| `messenger_webhook_url` | none | an incoming-webhook URL to post `{"text": "..."}` to; set turns the chat bridge on |
| `channel_chain_limit` | `4` | how many Agent-authored messages in a row a channel delivers to Sessions before it stops, so two Agents cannot loop |
| `git_init_on_create` | `true` | `git init` a directory that `Add Project` creates because it did not exist |
| `machine_name` | the host name | the name of this machine on the hubs it registers on; a team hub refuses a name another Machine has (see Machines in [cli.md](cli.md#machines)) |
| `machine_labels` | `[]` | labels added to the ones berth finds, such as `["gpu", "vpn"]`; work that asks for a label goes only to a Machine that has it |
| `machine_accept` | `["own"]` | who may start Agents on this machine: `own` for your own member, `team` to offer it to the team (an admin approves it), or member ids |
| `machine_max_agents` | `4` | how many Agents this machine runs at once for work from a hub; a full Machine is skipped |
| `machine_semaphores` | `{}` | named semaphores this machine grants, with how many permits each, such as `{"cargo": 2, "stand": 1}`; a rule's `run_agent` step that names one waits for a free permit, and a name not listed here is not limited |
| `machine_projects_dir` | `machine-projects` in the data dir | where this machine clones a Project that work from a hub names and it has no copy of; the clone is added as a Project |
| `container_runtime` | `auto` | what runs container Agents: `auto` takes `docker`, else `podman`, from the PATH; `docker`, `podman` or another name; `off` offers no container isolation. Linux and macOS only: a Windows machine offers `isolation:host` only |
| `container_image` | none | the image a container Agent runs in, holding the harness CLIs (`docker/agent.Dockerfile` builds one); until it is set this machine offers no container isolation |
| `container_network` | `open` | `open` puts container Agents on the `berth-agents` bridge network, with traffic between containers off; they reach the internet and the LAN but not this machine's loopback. `none` gives them no network |
| `container_env` | `[]` | names of variables copied from the daemon's environment into each container Agent, such as `["ANTHROPIC_API_KEY", "GH_TOKEN"]`; nothing else from this machine enters: no `~/.ssh`, no `~/.claude`, no subscription login |
| `container_memory` | none | a memory cap for each container Agent, in the runtime's form, such as `4g` |
| `review_process` | `[]` | the command that knows the team's review process, as a list: the program and its first arguments, such as `["node", "/path/to/jig/bin/jig.mjs", "mr"]`. The daemon appends `status --json` to learn which of your merge requests the team sent back, and `handback <iid> --json` for a `deliver` step with `via: hand_back` (see below). Empty, GitLab merge requests raise no `forge.returned` and a hand back is `not_configured` |
| `model_rates` | `{}` | rates per million tokens by model id prefix, used to show a cost for sessions on your own sign-in, like `{"claude-sonnet": {"input": 3, "output": 15}}`; `cache_read`, `cache_write_5m` and `cache_write_1h` are optional. The longest matching prefix wins; berth has no prices of its own, and empty shows tokens only |
| `shared_setup` | none | a directory, or a git URL, holding the skills, MCP servers, hooks, Claude plugins and instructions berth installs into every project (see below) |
| `providers` | `{}` | which agents berth may start. `providers.acp.<id>` turns a chat (ACP) provider on or off with `enabled`, or defines one with `name`, `command`, `args` and `driver`; `providers.<kind>.enabled` set to `false` turns off a terminal agent such as `cursor`. Settings > Providers writes it (see [Chat or terminal](#chat-or-terminal)) |
| `coordinator_harness` | `{}` | project name (or repo folder name) to the harness the coordinator of its factory Work Items runs in, like `{"my-app": "codex"}`: one of the values `berth spawn --kind` takes. A project not listed gets Claude. Read when a coordinator starts. Only Claude runs the coordinator's commands without a permission prompt, and an Agent whose last message berth cannot read, such as Grok in a terminal, posts no answer to the Channel |
| `factory_profile` | `{}` | project name to factory profile, such as `{"my-app": "lite"}`. Unlisted projects use `full`. The blueprint must support the requested profile. |
| `worktree_base` | `{}` | project name (or repo folder name) to the branch a new worktree starts from, like `{"my-app": "develop"}`. A project not listed starts from `develop`, `main` or `master`, the first one it has. The branch is fetched from `origin` first; when the fetch fails the local branch is used. Applies to `berth worktree` without `--base` and to `New worktree…` in the desktop app, whose `sessions.worktreeBase` sets it |

## Shared setup

Keep the skills, MCP servers, hooks and instructions you want in every project in one directory or
git repository, and point `shared_setup` in `config.json` at it: a local path like
`"~/agent-setup"`, or a URL like `"https://github.com/you/agent-setup.git"` or
`"git@github.com:you/agent-setup.git"`. berth copies it into every checkout of every project,
translated to what each agent reads. It does so when you add a project, when berth creates a worktree,
when berth finds a worktree made outside it (by Claude's `EnterWorktree` or `git worktree add`), and
when you run `berth shared-setup sync`. Only that command fetches a repository (it clones it into
`shared-setup/` in the data directory the first time and pulls after that), so run it after you change
the repository.

The directory holds `berth-setup.toml` and the items it names:

```
agent-setup/
  berth-setup.toml
  skills/review/SKILL.md      # a skill is a directory with its files
  instructions/style.md       # instructions are one markdown file each
  hooks/format.json           # Claude Code hooks, the "hooks" object of a settings file
```

```toml
# Every agent in every project
[[set]]
skills = ["review"]
instructions = ["style"]
mcp = ["context7"]

# Claude only, and only in two projects
[[set]]
kinds = ["claude"]
projects = ["berth", "web-app"]
hooks = ["format"]
plugins = ["superpowers"]

[mcp.context7]
command = "npx"
args = ["-y", "@upstash/context7-mcp"]
env = { DEBUG = "0" }

[mcp.docs]
url = "https://example.com/mcp"

[plugins.superpowers]
marketplace = "superpowers-marketplace"
source = { source = "github", repo = "obra/superpowers-marketplace" }
```

A set says which items go to which agents (`kinds`: `claude`, `codex`, `cursor`, `opencode`, `grok`,
`acp`) in which projects (`projects`: the name shown in berth or the repository's folder name). Leave
either out to mean all of them. An item in several sets goes to every agent any of them names. An MCP
server is a `command` with optional `args` and `env`, or a `url`. A plugin names a Claude Code plugin
`marketplace`, the `plugin` in it (the table's name when left out) and, for a marketplace Claude Code
does not know yet, its `source` as Claude Code writes it in `extraKnownMarketplaces`.

Where each item lands in a checkout:

| Item | Claude | Cursor | Codex | OpenCode | Grok | ACP agents |
|---|---|---|---|---|---|---|
| skill | `.claude/skills/<name>/` | `.agents/skills/<name>/` | `.agents/skills/<name>/` | `.agents/skills/<name>/` | `.agents/skills/<name>/` | `.agents/skills/<name>/` |
| instructions | `.claude/rules/<name>.md` | `.cursor/rules/<name>.mdc`, always applied | `AGENTS.md` | `AGENTS.md` | `AGENTS.md` | `AGENTS.md` |
| MCP server | `.mcp.json` | `.cursor/mcp.json` | `.codex/config.toml` | `.opencode/opencode.json` | `.grok/config.toml` | passed to the agent when berth opens its session |
| hooks | `.claude/settings.local.json` | `.cursor/hooks.json` | `hooks.json` in Codex's home | run by berth in a chat session | `.grok/hooks/berth-shared.json` | run by berth in a chat session |
| plugin | `.claude/settings.json` | not installed | not installed | not installed | not installed | not installed |

`AGENTS.md` joins every instructions item in the order the sets name them. Codex reads
`.codex/config.toml` only in a folder you trusted. berth adds the servers it writes to `.mcp.json` to
`enabledMcpjsonServers` in `.claude/settings.local.json`, so Claude Code starts them without asking in
every checkout. An ACP agent gets its servers in the `session/new` request berth sends, and a `url`
server only when the agent says it supports HTTP servers.

Hooks are written in Claude Code's format and translated for each agent. An event the agent does not
have, a handler type it cannot run (Cursor and Codex run only `command` handlers), or a Cursor
matcher naming only tools Cursor lacks is left out, and `berth shared-setup sync` prints each one it
skipped. Cursor gets its own camelCase events (`PreToolUse` becomes `preToolUse`, `UserPromptSubmit`
becomes `beforeSubmitPrompt`) and its own tool names in matchers (`Bash` becomes `Shell`, `Edit`
becomes `Write`). Cursor and Grok read the hooks in `.claude/settings.local.json` themselves, and
Grok reads `.cursor/hooks.json` too, so berth writes a hook only once: a hook that goes to Claude is
not written again for Cursor or Grok, and one that goes to Cursor is not written again for Grok. The
same reading means a hook given to Claude alone also runs in Cursor and Grok, unless you turn their
third party imports off.

OpenCode and other ACP agents have no hooks file berth can write, so berth runs their hooks itself in
a chat session: `SessionStart` when the session opens, `UserPromptSubmit` when you send a prompt,
`PostToolUse` when a tool call completes and `Stop` when the turn ends. Only `command` handlers run,
in a POSIX shell (Git Bash on Windows; without it the hooks are skipped), with the event as JSON on
stdin. berth ignores their output and exit code, so such a hook cannot block a tool or a prompt. A
`PostToolUse` matcher matches the tool's kind: `Bash` is a command run, `Edit`, `Write` and
`MultiEdit` an edit, `Read` a read, `Grep` and `Glob` a search, `WebFetch` a fetch. berth reads the
hooks when it opens the session, so a changed setup reaches the next session. A chat whose CLI has
its own hooks file in berth's list (Cursor) gets the hook from that file and not again from berth.

Codex asks you to trust a hook file again in every folder, so berth puts the Codex hooks in
`hooks.json` in Codex's home (`$CODEX_HOME`, or `~/.codex`), the file it already uses for its own
status hooks, and only when that directory exists. Codex then asks once for each hook. Every hook
there starts with a check that runs it only in a repository whose `.git/berth-shared-hooks` names
it, which berth writes for the projects the sets give the hook to. Hook commands run in the
checkout, so a script they call needs an absolute path.

A plugin goes to Claude only. berth adds the marketplace to `extraKnownMarketplaces` and the plugin
to `enabledPlugins` in `.claude/settings.json`; Claude Code installs it when you trust the folder. If
the project commits `.claude/settings.json`, these keys show up as a change in `git status`.

berth copies files rather than linking them, and it remembers what it wrote in each checkout (in
`berth-setup.json` inside the checkout's git directory). A sync updates and removes only those files,
and only while they are still as berth wrote them. A file the project already has, or one you changed
after berth wrote it, is left alone and the sync names it, so a project overrides an item by keeping
its own file of the same name. The hooks berth adds to `.claude/settings.local.json`,
`.cursor/hooks.json` and Codex's `hooks.json` are marked `_berthShared` and replaced on every sync;
the rest of those files, and the hooks berth installs for its own status tracking, stay as they are.
The keys berth adds to `.claude/settings.json` and `.claude/settings.local.json` (`enabledPlugins`,
`extraKnownMarketplaces`, `enabledMcpjsonServers`) are remembered the same way: a sync removes one
only while it still holds what berth wrote, and a key you already set differently is left alone and
named. berth also lists the files it writes or creates in the repository's `.git/info/exclude`, so
they stay out of `git status` and out of commits. Remove `shared_setup` and run
`berth shared-setup sync` to take everything back out.

### Setup Bundles from the Hub Store

A Hub Store holds the same directories as Setup Bundles: `org/setup/<bundle>/` for the whole
Organization and `workspaces/<workspace id>/setup/<bundle>/` for one Workspace, each with its own
`berth-setup.toml`. A bundle named `default` goes into every checkout, beside the `shared_setup` key.
berth reads them in this order: the `shared_setup` key, `org/setup/default` of the hub on this
machine, `org/setup/default` of the team hub, then the `default` of the team hub Workspace that holds
the Project. A later source wins on an item two of them give: its skill, instructions, hook, MCP
server or plugin replaces the earlier one, and `berth shared-setup sync` prints each such item (the
daemon logs it). Items of different sources that share a file, such as the MCP servers in `.mcp.json`
or the instructions in `AGENTS.md`, all go into that file.

berth reads the bundles from the daemon's own copy of each Hub Store in `hub-store/` in the data
directory, so a new worktree gets them with the hub offline too. The daemon fetches that copy, and
the Workspace of each Project, when the hub stream connects, and lays the bundles into every project
and worktree when they changed; `berth store sync` fetches and lays them at once. A bundle berth
cannot read is left out and logged. A team bundle can carry hooks, which run on every member's
machine, so only a role with `store.team` (Admin by default) can save one.

## Chat or terminal

New Claude, Codex, Grok and Antigravity sessions start in Chat. Pick an agent once in New Session.
Use Switch to Terminal or Switch to Chat in the session menu to change how that agent runs.
The agent resumes its saved conversation when available. Terminal turns do not appear in the Chat history.

Antigravity runs over `agy acp` by default. A terminal Antigravity session reports its turns through hooks berth adds under `_berthManaged` in
`~/.gemini/config/hooks.json`; your own named hooks in that file stay as they are. berth starts
`agy` with `--dangerously-skip-permissions`, passes `--model`, `--effort` and `--prompt-interactive`,
resumes it with `--resume` after a restart, and reads the context meter and turn summary from its
transcript file.

Settings > Providers turns the chat off per agent. By hand it is `config.json`:

```json
{ "providers": { "acp": { "claude": { "enabled": false } } } }
```

This removes Claude from New Session. A `claude` that cannot run as a chat moves its
session to the terminal on its own, once, and says so in the chat.

### Separate Claude Code accounts

In the desktop app, go to Settings > Agents > Claude Code and choose Add profile. Name the
account, select Sign in, and run the copied command in your terminal. It runs Claude Code's
own login in that account's configuration directory. Return to Berth and select Done to check
the login. Berth stores the account name and identifier in `providers.claude_profiles`, but
does not copy or store Claude credentials.

For an Anthropic-compatible work server, open the edit dialog on a new, unsigned profile and
choose Open server settings.json. Set the URL and credential under
env. The template also sets CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC. This file accepts
only those gateway environment keys (and supports ANTHROPIC_API_KEY instead of a bearer token).
The configured status confirms the file is in place; it does not contact the server.

The work profile uses the main Claude user settings (including hooks) when a session starts
and shares user skills and other Claude assets. Only the work profile gets the gateway
environment. The original user settings and login stay unchanged. Choose the profile in
New Session. Resume keeps that profile and its isolated history. In the Resume picker,
Continue under another Claude profile creates a new session in the same project and leaves
the original unchanged. Sending a prompt in the copy sends the conversation history to the
selected profile.

Allowed Git origins in Add profile or Edit profile uses the registered projects' checkout
`origin` remotes (including SSH) and connector hosts. Search and expand the tree to select
individual repositories. A group checkbox selects known repositories; Include future
projects grants the entire namespace. Saved rules for offline projects are retained.
All projects is explicit and requires confirmation; an empty restricted selection cannot
be saved as unrestricted. A missing or invalid origin does not match a restricted profile.

Rules are stored in `providers.claude_profile_git_hosts` by profile ID. A bare host such as
`gitlab.example.com` or `github.com` permits that host; `github.com/owner/*` or
`gitlab.example.com/group/subgroup/*` permits a namespace; `gitlab.example.com/group/repo`
permits exactly one repository. Existing host and GitHub owner rules remain valid.
GitHub paths are case-insensitive; other hosts preserve path case. The default subscription
is not restricted by named-profile rules. These rules select the account for the Agent's
primary Project; they are not a filesystem sandbox or a policy for sibling Projects in a
multi-project Workspace Worktree. Named profile routing is for Chat, not terminal, team
model leases, containers or remote placement.

### Separate Codex accounts

In Settings > Agents > Codex, add an account, select Sign in and run the copied command in a
terminal. That command starts Codex login in the profile's own home with file-based credential
storage. Berth does not copy the default account's credentials. The account name and identifier
are saved in `providers.codex_profiles`.

Each named account keeps its own auth and SQLite database. Berth links the session and archive
directories to the main Codex home. It does not link SQLite databases or copy credentials.
Select the account in New Session or next to the model in an open Codex chat. Switching waits
for the current turn to finish and reopens the same thread, or keeps the old account if reopening fails.

## Chat bridge

The daemon can post a short message to a chat when an Agent starts waiting on you, when an Agent
finishes a turn, and when you save a Task note. With Telegram it also works the other way: text
messages you send to the bot become prompts for your Agents, and the answer comes back to the
chat. It is all off until you set the keys below in `config.json`. The desktop app writes the same
keys: Settings > Chat bridge has a field for each, a `Save` button and a `Send test message` button
that posts a test text through every route you filled in and shows the error if one fails.

```json
{
  "messenger_telegram_token": "123456:ABC-your-bot-token",
  "messenger_telegram_chat": "123456789",
  "messenger_telegram_owner": "123456789"
}
```

For Telegram, create a bot with `@BotFather`, add it to the chat, and use the chat id (a number,
negative for a group) as `messenger_telegram_chat`. For a company messenger that offers an incoming
webhook, such as Slack or Mattermost, set `messenger_webhook_url` instead: berth sends a `POST` with
the JSON body `{"text": "..."}`. Both can be set at once.

A message carries the Session title, the Project and the status, like `Needs feedback: fix login (api)`
or `Finished: fix login (api)`. A Task note goes out as its first 300 characters with the Project and
branch. The token and the webhook URL are secrets: they sit in `config.json` in plain text like
`hub_token`, so keep that file private. The daemon posts through `curl`, which must be on `PATH`, and
hands it the secret on stdin, not in its arguments. A failed post is logged in `daemon.log` and not
retried.

### Prompts from Telegram

`messenger_telegram_owner` is your own Telegram user id. Once it is set next to the token and the
chat, the daemon reads the bot's messages and takes the ones you send in that chat as if you had
typed them into berth. Messages from anyone else, or from another chat, are ignored and logged in
`daemon.log`; while the key is empty nothing is taken at all. In a private chat with the bot your
user id is the same number as the chat id. The daemon asks Telegram for new messages with
`getUpdates`, so the bot must have no webhook set and no other program may read its updates at the
same time. In a group, a bot sees only replies to its own messages and commands unless you turn its
privacy mode off with `/setprivacy` in `@BotFather`; a private chat with the bot has no such limit.

Where a message goes:

- A reply to one of the bot's messages goes to the Session that message was about. When that
  Session is busy, the message waits in a queue and is typed in when the current turn finishes. The
  daemon remembers which message belongs to which Session until it restarts; a reply to an older
  message is refused and nothing is sent.
- Any other message goes to the Session that most recently started waiting for input (Finished,
  Needs Feedback or never run). If every Session is busy or there is none, nothing is sent and the
  bot says so.
- A Session that waits on a permission or a question with options takes only an option number
  (`1`, `2`, ...); the bot lists the options when you send anything else.

The bot answers every message with where it went (`Sent to fix login (api).`). When that Session
finishes its turn the bot sends a summary of its last message, cut to about 700 characters, with
code blocks replaced by `(code on screen)`; when it waits on you, the bot sends what it asks. A
message older than 15 minutes, for example one sent while the computer was asleep, is not sent; the
bot tells you to send it again. The bot takes text only: it answers a voice note, a photo or a
file with `I take text messages only.` and sends nothing.

### Factory cards in Telegram

The chat only tells you about a card and offers a quick answer: the card itself, the questions and
new issues stay in berth. List a Project in `messenger_projects` to turn this on for it:

```json
{ "messenger_projects": ["api"] }
```

After each poll of a Workspace's bound tracker, the daemon sends every card of that tracker's Work
Items that it has not sent yet: the issue key, the card text (cut at 3500 characters) and two
buttons, `Approve` and `Reject`. When the chat is a forum group, each Project gets its own topic,
made the first time a card for it goes out; in an ordinary chat the cards go to the chat itself. A
card goes to the Project named like the tracker's repository, or else to the first listed Project of
that Workspace. A button press counts like the same answer in the Channel, and the card's buttons are
then removed. Only presses by `messenger_telegram_owner` are taken, so set it too. To reject with a
reason or to edit a card, answer it in berth.

### Team review process

Each team sends a merge request back to its author its own way: a tracker status, a label, a
reviewer. berth does not guess it. `review_process` names a command that knows it, and the daemon
runs that command in a checkout of the project with one of two requests:

- `status --json` prints a JSON list with one object per open merge request of yours: `iid`,
  `returned` (`true` when the team sent it back to you), `rounds` (how many times it was handed
  back so far) and `refs` (a short text, such as the tracker issue).
- `handback <iid> --json` sends that merge request back for review and prints `configured`
  (`false` when the process has no hand back), `lines`, `round` and `maxRounds`. A nonzero exit
  is a failure.

On GitLab the daemon reads your open merge requests of each bound project every minute. A failed
pipeline, a new review thread, a conflict and a merge become Events like on GitHub. A request the
`status` command reports `returned` becomes one `forge.returned` Event per round. An Event of a
merge request whose branch is `factory/<issue key>` carries that key as `work_item`.

## Mentions in team channels

With a hub in use, team or local, the daemon registers every Agent on the hub under its session
name, and a channel message that writes `@<name>` reaches that Agent. The name is matched in lower
case with spaces and punctuation as dashes, so the Agent "Fix Login Redirect" is
`@fix-login-redirect`. When people on the team have Agents with the same name, a mention goes to
the author's own Agent if the author has one. The Agent gets the message when it is idle: your own
message as an instruction, anyone else's as quoted information. Your own message that starts with
`/` once the mention is taken out, like `@fix-login-redirect /compact`, is typed as that command.
The daemon remembers the last mention it fetched, so mentions made while it was stopped arrive when
it starts again. Mentions and promoted messages still waiting for a busy Agent are kept in the
daemon's database too: a restart delivers them once the Agent is idle, and never twice.

## Editing a Factory Blueprint

Open **Settings > Factory > Configure** or **Configure** in Live flow.
The canvas starts with the installed revision. If its local snapshot is missing,
select a replacement Blueprint in **Project** before applying changes.

Select a step to edit its role, inputs, report and transitions. Use **+ Step**
to add an agent, an approval gate or an end state. Connect a new step by changing
the preceding transition's target, then add its own transition. The first matching
transition wins. Select a return arrow to set the maximum number of times the ticket
can take it. A loop between agents needs a limit or a human gate.

Choose **Hub · one session per step** under **Project** to let the Hub run the graph.
The installed Jig Blueprint supplies the starting state and the review contract.
Berth stores your changes with the project. Editing a project leaves the Jig templates
and other projects unchanged.

In this mode, choose an agent, account, model, effort and fallback agent on the
step. The fallback runs on a retry after failure. Named accounts require a daemon
that supports role profiles. Configure installs personal rules on the embedded
Hub, which runs steps on the daemon host. Steps with a Worktree input share the
same Machine. On a standalone Hub with a sandbox provider, a Blueprint can use
sandbox isolation for steps without a shared Worktree or a named Machine.

At an iteration limit, ask the owner or select a different target, including an
end state. Approval skips require a matching condition and explicit permission
in **Project**. Selecting a different snapshot clears this permission. Team review
always keeps the merge request and team merge gates.

On a review step with a Collector contract, select **Parallel review + Collector**.
Choose two or three reviewers. The Hub waits for all reports and combines duplicate
findings. Lite requires evidence and matching base and head commit IDs in the
reports. A required fix follows the review step's revision path.

In a single session, the coordinator receives the graph and any requested agent,
model and effort for each step. If it cannot delegate to that target, its instructions
require it to ask you. This choice applies to the project and leaves global routing alone.

Use **Simulate** to try report values, transitions and decisions without running
agents or installing rules. **Live** shows Work Items, assignments and the last
report. A cost estimate appears when all reported models have rates. On a phone,
collapse the details panel to see the graph, then tap a step to edit it.

Review the changes and choose **Save and apply** to install a revision for new tickets. Existing Work Items keep
their revision. **Cancel** discards your edits. To reuse an earlier revision,
choose its snapshot in **Project** and apply it.

## Router rules

`router.toml`, beside `config.json`, says what berth suggests when an Agent hits a provider error
or a usage limit. The daemon writes the default file on first start and rereads it when it changes.
Suggestions show under the Agent's row in the sidebar for an Agent that has a provider error or
has finished its turn or waits on you, never for one that is working normally. With the default
`mode = "suggest"` nothing switches until you click one. Settings → LLM Router edits the same file:
the fallback chain and each rule's conditions as rows joined by and / or, with not and groups. The
daemon validates and formats what you save, so hand edits and the editor stay in one compact shape.

```toml
schema_version = 1
mode = "suggest"
fallback = ["claude", "codex", "grok"]

[[rule]]
id = "fallback"
name = "Next agent in the fallback chain"
enabled = true
when = { any = [{ provider_error = { kinds = ["usage_limit", "overloaded", "server"] } }, { limit_used = { pct = 95.0 } }] }
then = [{ next_in_chain = {} }]
```

`fallback` entries are `kind` or `kind:model`. `next_in_chain` suggests the first entry after the
Agent's own one, skipping agents whose usage window is at 95% or more and agents that hit a usage
limit in any session since the daemon started, and never wraps around to the start. With no such entry
left, the Agent stays where it is. A usage limit marks its agent until the reset time the error named,
an hour when it named none, or until a turn of that agent ends without an error. Conditions are `all`, `any`, `not`, `provider_error` (`kinds`, `for_secs`), `limit_used`
(`pct`, `window_minutes`), `status`, `kind` and `model`. Actions are `next_in_chain`,
`switch_model = { model = "sonnet" }` and `continue_in = { kind = "codex", model = "..." }`. A
model downgrade such as opus to sonnet happens only through a rule you write, for example
`when = { all = [{ model = ["opus"] }, { provider_error = { kinds = ["overloaded"], for_secs = 60 } }] }`
with `then = [{ switch_model = { model = "sonnet" } }]`. A condition or action berth does not know
never matches, and it is kept as written when the file is saved. A file with a newer
`schema_version` is ignored in favour of the default rule.

`mode = "auto"` applies the suggestion without a click. It stays careful: one switch per Agent per
turn, no more hops along one task's chain of sessions than `fallback` has entries, a running Agent
only after its error has stayed on a screen that printed nothing else for 10 seconds, and a rule that
switched an Agent waits `auto_cooldown_secs` (default 600) before it switches that Agent again.
Continuing in another agent, by the router or by a click, ends the session it left. When an Agent moved because
of a usage limit, the session that took over offers to return to the original agent or model once
the limit has reset and its turn has ended. That offer is always a chip you click; berth never moves
a task back on its own. The offer lives in the daemon's memory and is gone after a daemon restart.

For a factory role placed on a Machine, the daemon checks a stage-specific chain, then the named
role's chain, then the global `fallback`. An explicit harness/model on the work still takes
precedence at launch. A chain item can be `kind`, `kind:model`, or `kind:model:effort`; use
`kind::effort` for the provider's default model. Use model and effort values the harness accepts.

```toml
[factory.stages]
verify = ["codex::high", "antigravity:gemini-4-neon-medium", "claude:sonnet:high"]

[factory.roles]
"jig:planner" = ["claude:opus:high", "codex::high"]
```

In auto mode an eligible provider failure can move a host role to a replacement on the same
worktree. The replacement keeps the role's original brief and report destination. An unavailable
replacement can be skipped before it owns the work. Once the daemon starts submitting the saved
brief, it does not replay an uncertain submission: the role records a blocked result for inspection.
This only runs where berth can confirm the replaced process group stopped. On Windows, only an
ACP role confined to a Job before the child resumed can hand off to another such role.
Native terminal roles are excluded because ConPTY attaches its Job after the child starts.
If the operating system refuses the Job, the original role can still run without handoff.
An interrupted dispatch is not resumed if the previous writer's process exit cannot be proved.
This does not move a role to
another Machine, switch from a leased account to a personal one, or change providers inside a
single agent conversation.

### Factory pre-review

In the LLM Router, choose who reviews the
candidate before verification in a single coordinator session. CLI is the
default. The Pre-review CLI chain controls a separate role launched by
Berth; a local reviewer invoked inside a single session still uses that
session's harness.

An external reviewer is a separate executor, not a provider in the
fallback chain. Selecting it without a reviewer connection leaves it
waiting. Set `factory.external_reviewer_id` to a stable identifier and
`factory.external_reviewer_public_key` to that reviewer's Ed25519 public
key (base64-encoded DER SubjectPublicKeyInfo). A display name is optional
in `factory.external_reviewer_name`. Never put a private key in Router
settings. A key alone does not start a reviewer: the worker also needs
access to the authorized worktree and must poll or receive handoff
notifications. Jig checks the reviewer identity, report signature and
candidate commit before advancing. Verification remains a separate step,
and no local reviewer is substituted if the external worker is offline.

The factory coordinator pins the selection for its session. New
settings apply to new sessions, not to an already selected reviewer.
`berth factory-review-route --project <name>` reports the selection.
A reviewer serving that handoff reads the pinned selection with
`berth factory-review-route --coordinator <id>`, which never falls
back to the current settings or creates a new route.

## Model router

`apps/model-router` is a small proxy for the Anthropic Messages API that runs on your machine. An agent
that talks to that API, such as Claude Code with `ANTHROPIC_BASE_URL=http://127.0.0.1:4466`, sends its
requests there, and the proxy forwards each one along a chain of upstream models, moving to the next on
a 408, 429, 500, 502, 503, 504 or 529 answer or a network error. It is not part of the desktop app or
the daemon: start it from a checkout with `pnpm --filter @berth/model-router start`.

It reads `~/.berth/routes.yaml` (`BERTH_ROUTES` names another file) on every request, so edits apply at
once. `apps/model-router/routes.example.yaml` is a starting point:

```yaml
providers:
  claude: { type: anthropic, base: https://api.anthropic.com, auth: passthrough }
  openrouter: { type: anthropic, base: https://openrouter.ai/api, key: OPENROUTER_API_KEY, auth: bearer, compat: true }

models:
  main: [claude/*, openrouter/google/gemma-4-31b-it:free]
  fast: [claude/*, openrouter/google/gemma-4-26b-a4b-it:free]

routes:
  - match: haiku
    use: fast
  - use: main
```

- A provider has a `base` URL and an `auth`: `passthrough` forwards the client's own headers, so a
  Claude sign-in keeps working, while `bearer` and `x-api-key` (the default) send the key from the
  environment variable `key` names. `compat: true` is for an upstream that only imitates the Anthropic
  API: the request loses `thinking`, `output_config` and `context_management`, and system messages are
  folded into user ones.
- A model is a named chain of `provider/model` targets; `provider/*` keeps the model the client asked
  for.
- Routes are tried in order. `match` is a case-insensitive regular expression against the requested
  model, and a route without one catches everything. `use` names a chain or a single target.

| Variable | Effect |
|---|---|
| `BERTH_ROUTES` | the routes file (default `~/.berth/routes.yaml`) |
| `BERTH_ROUTER_PORT` | the port it listens on (default 4466) |
| `BERTH_ROUTER_BIND` | the address it listens on (default `127.0.0.1`); an address other machines can reach needs `BERTH_ROUTER_KEY`, and without it the router refuses to start |
| `BERTH_ROUTER_KEY` | when set, a client must send it as `Authorization: Bearer` or `x-api-key` |
| `HTTPS_PROXY` | required: the router sends every upstream request through this proxy and refuses to start without it |

To share one router with a team, start it with `BERTH_ROUTER_BIND=0.0.0.0` and a `BERTH_ROUTER_KEY`,
then register it on the team hub as a gateway Model Account (see Model access in `docs/team-hub.md`):
`berth access account add corp-gateway --gateway http://<host>:4466`, with the key on stdin. A
member's Agent that uses that account gets the URL as `ANTHROPIC_BASE_URL` and the key as
`ANTHROPIC_AUTH_TOKEN`, which the router accepts as `Authorization: Bearer`.

## Desktop app settings

The desktop app keeps its own settings in `~/.berth/settings.json` and its key bindings in
`~/.berth/keymap.json`. Both are edited from the app's Settings, which can also open either file in
your editor; hand edits apply while the app runs. `BERTH_HOME` moves the directory.

The dock layout, which panels sit in which stack and how the splits are sized, is kept in
`~/.berth/layout.json` and rewritten about half a second after you drag a tab or a divider. A stack
lists panel ids in tab order and a split lists its children with sizes as fractions:

```json
{
  "version": 1,
  "dock": {
    "split": "row",
    "children": [
      { "size": 0.6, "tabs": ["agent:7f3a", "file:C:/repo/README.md"], "active": "agent:7f3a" },
      { "size": 0.4, "tabs": ["metrics", "search"] }
    ]
  },
  "focus": "agent:7f3a"
}
```

`split` is `row` for side by side and `column` for one above the other. Ids of panels that can no longer
be opened are dropped. Saving the file applies it within a couple of seconds, without restarting a
running terminal; an open panel the file leaves out joins the focused stack, and a file that does not
parse keeps the last valid layout and shows the error in Settings > Appearance. Reset layout there, or
in the command palette, moves every panel into one stack. A phone shows one stack and leaves the file
alone. With `sessions.restoreOnRestart` off the app starts with an empty dock and still writes the file.

Every key in `settings.json`, by the Settings page that shows it. A key marked "writes" is stored in the
daemon's `config.json` too, so it applies to every client of that daemon.

| Key | Default | Page | What it does |
|---|---|---|---|
| `theme` | `dark` | Appearance | color scheme: `dark`, `light`, or `system` to follow the OS |
| `ui.language` | `en` | App | interface language: `en` or `ru` (moved from Appearance) |
| `ui.time_format` | `system` | App | time display format: `system`, `24h`, `12h`, or `iso_utc` |
| `ui.font_size` | `14` | Appearance | base size of interface text in pixels, 12 to 20; the terminal has its own |
| `ui.phone_font_size` | `16` | Appearance | phone interface text size in pixels, 12 to 20 |
| `chat.phone_zoom` | `100` | Appearance | chat text size as a percentage of the phone interface font, 50 to 200 |
| `chat.zoom` | `100` | Appearance | chat text size in percent of the interface font, 50 to 200; in the chat, `Ctrl` with the wheel, `mod-=`, `mod--` and `mod-0` change it too |
| `app.externalEditor` | `system` | App | Windows editor for local links and files opened outside Berth. Choose `notepad++` to open a file at the line and column in its link. |
| `app.openLinks` | `berth` | App | where local Markdown and HTML links from chats open: `berth` shows them in a Berth panel (HTML loads its sibling styles, scripts and images), `system` sends every local file to the system app or `app.externalEditor`. The phone and remote web clients always use Berth for these files. |
| `ui.animations` | `true` | Appearance | smooth transitions between views and animated lists |
| `ui.mobile_gradient` | `soft` | Appearance | ambient background gradient behind chats and the workspace area (and the frosted navigation drawer on mobile), layered over the active theme: `soft`, `vivid` or `off` |
| `ui.statusAnimation` | `ripple` | Appearance | how a session shows its status in the tree and on its tab: `ripple`, `blink` or `row`; needs `ui.animations` |
| `workbench.tabs` | `scroll` | Appearance | `scroll` keeps one line of tabs per panel that scrolls sideways, `wrap` uses several lines, `projects` one compact line per project |
| `window.closeToTray` | `false` | App | closing the window hides Berth to the tray instead of quitting |
| `app.launchAtLogin` | `false` | App | start the app hidden when you sign in (see below) |
| `terminal.font_family` | the app's monospace font | Terminal | comma-separated font families, as in CSS `font-family` |
| `terminal.font_size` | `13` | Terminal | terminal text size in pixels, 8 to 32; `Ctrl` with the wheel, `mod-=`, `mod--` and `mod-0` change it too |
| `terminal.line_height` | `1` | Terminal | line height as a multiple of the font size, 1 to 2 |
| `terminal.scrollback` | `3000` | Terminal | scrollback lines each terminal keeps, up to 100000 |
| `terminal.evictHiddenAfter` | `10` | Terminal | minutes a hidden session tab keeps its terminal; after that it frees it and reconnects with history when shown again. `0` keeps terminals |
| `terminal.cursor_blink` | `true` | Terminal | blinking cursor |
| `terminal.option_as_meta` | `true` on macOS, `false` elsewhere | Terminal | on macOS, Option+key sends Esc+key, so Option+B, Option+F and Option+Backspace work by word; off, Option types accented characters |
| `sessions.default_profile` | empty | Agents | stable provider ID of the default Chat profile, including named accounts. Empty uses the legacy `sessions.default_kind` built-in ID. If the selected profile is unavailable or restricted, choose an eligible profile; Berth does not silently select a different account. |
| `sessions.profile_defaults` | `{}` | Agents | model and effort overrides by exact provider ID, e.g. `{"claude":{"model":"sonnet","effort":"high"}}`. Fields may be omitted to inherit the profile's own defaults. An explicit empty object resets an ID and shadows legacy defaults. |
| `sessions.default_kind` | `claude` | Legacy | built-in default when `sessions.default_profile` is unset. Old terminal suffixes and shell defaults are normalized. |
| `sessions.agent_kind_defaults` | `{}` | Legacy | read only for the corresponding built-in ID when no explicit profile defaults exist; named accounts do not inherit another account's settings. |
| `sessions.default_model` | empty | Legacy | model for the legacy built-in ID when it has neither profile defaults nor an Agent Kind entry. |
| `sessions.default_effort` | empty | Legacy | effort for the legacy built-in ID when it has neither profile defaults nor an Agent Kind entry. |
| `sessions.focusMode` | `true` | Sessions | hide model thinking in chat and show responses, questions and compact tool summaries; toggle anytime with `/focus` or `chat.toggleFocus` |
| `sessions.first_view` | `chat` | Sessions | open the current agent backend or its `channel` when available. Legacy `agent` and `terminal` values select the current backend. |
| `sessions.mrPrompt` | empty | Sessions | first prompt of a session opened from a merge request, with `{url}`, `{title}`, `{description}`, `{branch}`, `{target}`, `{issue}` and `{author}`; empty uses the built-in prompt in the interface language |
| `sessions.mrEndedSession` | `ask` | Sessions | what Open in session does when the merge request's worktree has an ended session and no live one: `ask`, `continue` the ended one, or start a `new` one |
| `sessions.worktreeBase` | `{}` | Sessions | writes `worktree_base` |
| `sessions.archiveOnMerge` | `false` | Sessions | when the merge request of a worktree is merged, its idle sessions move to Ended and leave the Inbox; a session across several Projects waits until the merge requests of all its write Projects are merged |
| `sessions.archiveOnClose` | `true` | Sessions | closing an agent's tab ends its session; off, the close button asks what to do |
| `sessions.externalDays` | `14` | Sessions | how many days back the tree shows Claude Code and Codex sessions started outside Berth; `0` hides them |
| `cleanup.staleDays` | `30` | Sessions | Cleanup offers an unmerged worktree once it has had no commits and no sessions for this many days |
| `sessions.restoreOnRestart` | `true` | Sessions | reopens the session tabs that were open after a restart, and writes `restore_sessions` |
| `daemon.gitInitOnCreate` | `true` | Sessions | writes `git_init_on_create` |
| `daemon.prewarm` | `true` | Sessions | writes `prewarm` |
| `daemon.claudeLimits` | `false` | Agents | writes `claude_limits` (moved from Sessions) |
| `daemon.grokLimits` | `false` | Agents | writes `grok_limits` (moved from Sessions) |
| `daemon.checkpointsClaude` | `false` | Agents | writes `checkpoints_claude` (moved from Sessions) |
| `daemon.turnSummary` | `true` | Chat bridge | writes `turn_summary` (moved from Sessions) |
| `daemon.channels` | `true` | Chat bridge | writes `channels` (moved from Sessions) |
| `daemon.continueAfterLimit` | `true` | LLM Router | writes `continue_after_limit` (moved from Sessions) |
| `daemon.suggestedPrompts` | `false` | Sessions | writes `suggested_prompts` |
| `sessions.unloadIdleAfter` | `5m` | Sessions | writes `session_idle_timeout`: `off`, `1m`, `5m`, `15m`, `30m` or `1h` |
| `sessions.archiveEndedAfter` | `7d` | Sessions | writes `session_archive_after`: `off`, `1d`, `3d`, `7d`, `14d` or `30d` |
| `workbench.hot` | `titlebar` | Appearance | session keys: `Alt+1` to `Alt+9` focus the Nth live session and `Ctrl+Tab` switches between recent ones; `off` turns them off (moved from Sessions) |
| `voice.model` | `handy-computer/parakeet-ultra-gguf` | Voice | local dictation model id (see [Voice](#voice)) |
| `voice.language` | `auto` | Voice | recognition language: `auto` where supported or an ISO language code |
| `voice.microphone` | `""` | Voice | preferred input device name; empty uses the system default |
| `voice.wakePhrase` | `hey berth` | Voice | the words that start a spoken prompt while the wake word is on (see [Voice](#voice)) |
| `voice.filterSilence` | `true` | Voice | trim silent stretches with Silero VAD before transcription |
| `voice.removeFillers` | `false` | Voice | strip spoken hesitation filler words from transcripts |
| `voice.streaming` | `true` | Voice | stream partial transcripts while speaking on models that support streaming |
| `voice.acceleration` | `auto` | Voice | compute hardware for local speech inference: `auto`, `cpu` or `gpu:<device>` |
| `voice.unloadAfter` | `10m` | Voice | idle unload timer for loaded speech weights: `never`, `immediately`, `2m`, `5m`, `10m`, `15m` or `1h` |
| `voice.dictionary` | `{}` | Voice | personal preferred spellings mapping canonical term to comma-separated spoken variants |
| `voice.cleanup.enabled` | `false` | Voice | opt-in LLM transcript cleanup pass after local transcription; audio is never sent |
| `voice.cleanup.provider` | `anthropic_api` | Voice | cleanup provider: `anthropic_api`, `openai_api`, `openrouter`, `grok` or `custom` |
| `voice.cleanup.model` | `""` | Voice | optional model override for transcript cleanup (required for `custom`) |
| `voice.cleanup.customUrl` | `""` | Voice | OpenAI-compatible base URL when `voice.cleanup.provider` is `custom` |
| `voice.cleanup.sendDraftContext` | `false` | Voice | include up to 400 characters around the chat cursor when running transcript cleanup |
| `voice.cleanup.prompt` | `""` | Voice | optional custom system prompt override for transcript cleanup |
| `notifications.needsFeedback` | `true` | Notifications | notify when an Agent waits for an answer: a toast while the window is focused and the session is not open, a system notification while it is not focused, and a push to the phone when push is on |
| `notifications.finished` | `true` | Notifications | the same for an Agent that finished a turn nobody has seen |
| `notifications.crashed` | `true` | Notifications | the same for an Agent that exited with an error |
| `notifications.limit` | `true` | Notifications | the same for an Agent that stopped on a usage limit |
| `notifications.channelQuestion` | `true` | Notifications | the same, once per question, when one of your Agents posts a question or an approval to its Channel (`berth post --kind question` or `--kind approval`); clicking it opens the Channel. Questions already open when the app starts stay quiet |
| `notifications.reviewRequested` | `true` | Notifications | the same when you have been a reviewer of an open merge request in a connected GitHub or GitLab for 3 minutes; the desktop app checks every 2 minutes, also while its window is hidden. Requests already waiting when the app starts and drafts stay quiet; clicking it opens the review |
| `notifications.reviewQueued` | `true` | Notifications | the same when a merge request of someone else has been assigned to you for 3 minutes |
| `notifications.ownMrDiscussion` | `true` | Notifications | the same when new unresolved threads open on your own merge request; threads that open within one minute come as one notification |
| `notifications.ownMrChangesRequested` | `true` | Notifications | the same when a reviewer has requested changes on your own merge request for 3 minutes (GitHub, or GitLab 17.2 and later) |
| `notifications.channelUnread` | `true` | Notifications | the same when people post to a Channel you are in; the desktop app checks every 30 seconds, and messages within one minute come as one notification with their count. Posts of your own Agents and messages waiting when the app starts stay quiet; clicking it opens the Channel |
| `notifications.taskAssigned` | `true` | Notifications | the same when an unresolved Jira task has been assigned to you for 3 minutes; the desktop app checks every 2 minutes, also while its window is hidden. Tasks already assigned when the app starts stay quiet; clicking it opens the task |
| `notifications.taskStatus` | `true` | Notifications | the same when a task assigned to you has been in a new status for 3 minutes |
| `notifications.taskMention` | `true` | Notifications | the same when someone mentions you in a comment on a Jira task updated in the last 7 days; mentions within one minute come as one notification with their count |
| `files.autoSave` | `off` | App | `off` saves with `mod-s`, `onBlur` saves when the editor loses focus, `afterDelay` one second after the last edit |
| `tree.jiraProjects` | `{}` | Connectors | Jira key to project name, like `{"APP": "my-app"}`, so a Jira issue links to a project when no branch of it names the issue |
| `connectors.trackerWriteBack` | `false` | Connectors | when an Agent finishes, post its status and branch as a comment on the Jira issue whose key is in the branch name, or the GitLab issue whose number starts it |
| `connectors.autoReconnect` | `true` | Connectors | while the network is up, retry unreachable connectors every 15 seconds for up to 5 minutes and re-check working ones every 5 minutes; a rejected token is not retried |
| `remote.enabled` | `false` | Remote access | serve Berth to a phone or a browser (see [remote access](remote-access-tailscale.md)) |
| `remote.bind` | `localhost` | Remote access | where it listens: `localhost`, `lan`, `tailscale` (the machine's 100.x address) or `tailscale-https` (localhost, published with `tailscale serve`) |
| `remote.port` | `4477` | Remote access | TCP port of the remote access server, 1024 to 65535 |
| `remote.ssh` | empty | Remote access | `ssh` destination of another machine whose Daemon the desktop app shows; empty is this machine; applies at the next app start; `BERTH_REMOTE` wins over it (see [Berth on another machine](#berth-on-another-machine)) |
| `app.autoUpdate` | `true` | Updates | every 10 minutes check for a newer version and get it ready in the background, then offer a restart |
| `app.sourceRepo` | empty | Updates | the berth checkout a working copy builds `main` from; empty means the checkout this build came from |
| `diagnostics.send` | `false` | Legacy (not shown) | Accepted for compatibility, but ignored; no reports are sent |

Internal keys, read from neither file: `worktree_default_bases`.
It is the built-in list of branches a new worktree falls back to (`develop`, `main`, `master`), kept
in the daemon defaults that the daemon and the desktop app share.

`app.launchAtLogin` (Settings > App, off by default) starts the app when you sign in to the
computer. It opens hidden, so the tray or menu bar icon is the only sign of it, and it never takes
focus. The setting follows the real login item: remove the item in the system's startup settings and
the switch shows off. The item is a `Berth` value in
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` on Windows, a `dev.berth.desktop` launch agent
in `~/Library/LaunchAgents` on macOS and `~/.config/autostart/Berth.desktop` on Linux. On Windows and
macOS it starts the working copy's `app/current` launcher, so an update does not break it.

### Diagnostics

The Settings page no longer includes Diagnostics or an option to send reports to GitHub.
Existing `diagnostics.send` values in `settings.json` remain readable for compatibility but
no longer have any effect. The native local report APIs remain available and do not send
the report anywhere.

The App settings page also includes a desktop-only button to reopen the Welcome page.
Settings are organized into four navigation groups (Workspace, Agents & Automation,
Integrations & Access, and Team & System) while preserving all existing category IDs and
configuration key names.

### Voice

The desktop app on Windows and macOS, when it was built with the local speech engine (the installers from
the GitHub releases have it; the install script builds it in when it finds LLVM and CMake, see [windows.md](windows.md#speech-engine) and
[macos.md](macos.md)), recognises speech on your computer: dictation runs
[transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) defaulting to Parakeet Ultra
(`handy-computer/parakeet-ultra-gguf`, 25 languages including English and Russian) with Silero VAD
silence filtering, and the wake word runs a
[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) keyword spotter. Nothing you say leaves the
machine unless you explicitly enable optional text-only transcript cleanup. Models cache in
`%LOCALAPPDATA%\dev.berth.desktop\voice` on Windows or
`~/Library/Application Support/dev.berth.desktop/voice` on macOS, are verified by size and SHA-256,
and are reused across recordings, memory unloads and restarts without re-downloading. Settings > `Voice`
lets you search, filter, sort, download, select, remove, link local `.gguf` files or folders, test any
installed model with the microphone, configure personal and per-repo `.berth/voice-dictionary.json`
dictionaries, and manage hardware, idle unload and optional transcript cleanup. The macOS app asks for
microphone access the first time.

Silence filtering uses batch recognition. Turn it off to use streaming on a supported model.
The wake word model can be downloaded or repaired separately in Settings > `Voice`.
After an upgrade, default dictation can reuse the verified Whisper `ggml-base.bin` already on
disk until Parakeet is installed. It keeps the old file and does not change the selected model
setting. An explicit alternative or microphone test still uses the model you selected.
Install wake word files separately before going offline if you use hands-free dictation.

The phone client in a browser, the Linux desktop app, and a desktop app built without the engine use the speech recognition built into the
browser engine instead, so voice input works there only where that engine offers it (Chrome, Edge and
Safari do; some webviews do not, and then the voice controls stay hidden or report that speech
recognition is unavailable).

- In Chat, select the microphone or press `mod-shift-space` (the `voice.pushToTalk` action) to start
  dictation. Use Stop or press the shortcut again to insert editable text into the draft without
  sending it. Cancel discards the recording. Change the shortcut in Settings > Keys.
- The separate Voice mode control sends each spoken phrase as a chat prompt after a pause and reads
  the answer aloud where speech playback is available. You can mute the microphone, stop playback,
  or leave Voice mode without stopping the agent. Bind `voice.chatMode` in Settings > Keys if desired.
- The wake word is off until you run `Wake word: listen for the wake phrase for the Session in
  view` from the command palette (`voice.wakeWord`). The microphone then stays on for that one
  Session: say the wake phrase (setting `voice.wakePhrase`, default `hey berth`) and then your
  prompt, and it is sent when you pause. A bar at the bottom of the window shows that the microphone
  is listening; its `Turn off` button, or the same command again, stops it. It does not survive an
  app restart. The desktop app's keyword spotter knows English words only, so there the wake phrase
  has to be English; the prompt after it can be in any language.

## Environment

| Variable | Effect |
|---|---|
| `BERTH_LOG` | `RUST_LOG`-style filter for the daemon log (`BERTH_LOG=debug`) |
| `BERTH_DATA_DIR` | data dir (database, config, logs), which is how tests and parallel instances isolate themselves |
| `BERTH_RUNTIME_DIR` | runtime dir holding the socket / endpoint file and pidfile |
| `BERTH_METRICS_SAMPLE_MS` | how often the daemon samples CPU, memory and token use; tests shorten it |
| `BERTH_IDLE_REAP_MS` | how often the daemon looks for idle sessions to unload (default 15000); tests shorten it |
| `BERTH_WORKTREE_SYNC_MS` | how often the daemon looks for worktrees made outside berth (default 2000); tests shorten it |
| `BERTH_AGENT_CMD` | replace every agent CLI with one command line, taken verbatim (`make dev AGENT=/bin/cat`) |
| `BERTH_INSTALL_URL` | install-script URL used by `berth upgrade` |
| `BERTH_HOME` | the desktop app's settings directory (default `~/.berth`) |
| `BERTH_SECRETS` | `file` makes the desktop app keep connector secrets in `secrets.json` in its settings directory instead of the system keychain, which dev runs use; `berth-server` also takes `auto` (the default) and `keyring` |
| `BERTH_APP_ROOT` | install root of the desktop working copy, moved for a test (see [Windows](windows.md) and [macOS](macos.md)) |
| `BERTH_REMOTE` | `ssh` destination of another machine; the desktop app shows that machine's Daemon instead of the local one (see below) |
| `BERTH_SANDBOX` | set by the team hub in a cloud sandbox to its Sandbox Provider id: the daemon runs the one Agent placed on it, pushes its branch, posts the result and tells the hub the run ended (see [cloud sandboxes](team-hub.md#cloud-sandboxes)) |
| `BERTH_MACHINE_ID` | the Machine id the hub made for a cloud sandbox; it wins over the one the daemon keeps |
| `BERTH_SANDBOX_DEADLINE` | when a cloud sandbox's time is up, in ms since the Unix epoch; the run ends 2 minutes before |
| `BERTH_HUB_URL`, `BERTH_HUB_TOKEN` | the hub a cloud sandbox joins and its token, read only by the Sandbox Image's entrypoint, which writes them to `config.json` |

### Berth on another machine

Enter `user@host` (or a `Host` name from your ssh config) in Settings > Remote access > Remote machine
(ssh), the `remote.ssh` setting, then press Restart in that row. The app reads the setting once at start.
`BERTH_REMOTE=user@host` in the environment the desktop app starts from does the same and wins over the
setting; the row then says so. A value that starts with `-` is refused, because `ssh` would read it as an
option. The row is shown only in the desktop app, not on a phone or in a browser. The app runs your own `ssh` binary twice: once to start the Daemon on
the server and learn its socket (`berth socket`), installing berth with `install.sh` first when the
server has none, and once as a `-L` forward from a local port or socket to that Daemon socket. berth
stores no ssh credentials. Login must work without a prompt (`BatchMode`): an ssh key, agent or
certificate, and a host key already in `known_hosts`.

The server must be a Linux or macOS machine. Sessions, terminals and their output come from the server;
what the app does on the local disk (opening files, git, worktree cleanup) still looks at this machine's
paths. A server whose berth is older than the app shows as incompatible: run `berth upgrade` there.
Empty the setting and restart, or unset the variable, to go back to the local Daemon.

The daemon passes its absolute `BERTH_RUNTIME_DIR` to local agents and terminals. This keeps
`berth` commands connected to the same daemon even if a shell changes its temporary directory.
Set a separate `BERTH_RUNTIME_DIR` and `BERTH_DATA_DIR` when running an isolated instance.

Agent PTYs additionally carry `BERTH_AGENT_ID`, `BERTH_API_URL` and `BERTH_API_TOKEN` so hooks and
`berth rename` / `worktree` / `enter` / `spawn` can find their own session. They are scrubbed from plain
terminals. The process of a Claude chat carries `BERTH_AGENT_ID` alone, which is all those commands need.
Codex can filter the environment of the shells it runs (`shell_environment_policy`), so berth passes
`BERTH_AGENT_ID`, `BERTH_RUNTIME_DIR` and, when set, `BERTH_DATA_DIR` through its `set` table. An
`include_only` list that omits them still removes them.
