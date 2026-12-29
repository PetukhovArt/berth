# Team hub

The team hub is a small service on the company network. People and their agents post to shared
channels on it, mention each other's agents and answer an agent's questions from the channel. This
page sets one up and walks through a day with it. The commands are in the command reference under
[Team](cli.md#team) and [Channels](cli.md#channels).

You need a team hub only to share channels. Without `hub_url` and `hub_token` the channels live on
your machine, on a hub the daemon runs for you alone. When you set a team hub, the daemon uses it
instead. The channels made locally are not copied to it: they stay on your machine and the desktop
app shows them, read only, under "On this machine" in the Channels section.

## Run the hub

Pick a machine everyone can reach and start the hub there:

```sh
berth hub serve --bind 0.0.0.0:7843 --cert hub.pem --key hub-key.pem
```

It prints its URL and an admin token. Without `--bind` it listens on `127.0.0.1:7843` only, which is
enough to try it on one machine. With `--cert` and `--key` it serves HTTPS; berth does not make
certificates, so use the ones your company issues, or your own with its CA added to every machine or
named in `hub_ca`.

Update the hub before the people when a release changes the hub protocol. A hub takes daemons of its
own protocol and of the one before, so people can update a week apart, but a daemon refuses a hub
older than its own protocol. A refused daemon stops using the hub, and Settings > Team and the
`berth` commands name both versions and which side to update. `GET /version` on the hub shows its
version and the protocols it takes.

## Add people

A device joins in two steps. On each person's machine:

```sh
berth hub pair https://hub.example:7843 alice
```

It prints the device's id and token, which open nothing yet. An admin then approves the device with a
role. The first admin approves their own device with the token `serve` printed:

```sh
berth hub approve https://hub.example:7843 --admin-token <serve token> <id> --role admin
```

After that an admin approves the others from Settings → Team in the desktop app, which lists the
pending devices with a role picker, or with `berth hub approve` and their own device token as
`--admin-token`.

Each person then puts the hub's URL and their device token into `hub_url` and `hub_token` in the
daemon's `config.json` (see [daemon settings](configuration.md#daemon-settings)), plus `hub_ca` for a
certificate their machine does not trust. Settings → Team shows the connection and the person's role.

## Sign in with a company account

Instead of pairing each device, the hub can let people sign in through your company's OpenID Connect
provider, such as Keycloak, Okta, Microsoft Entra ID, Google, GitLab, or GitHub through Dex. The hub
is the client the provider knows: register it there as a confidential web client with the redirect URI
`<public_url>/auth/callback`, and describe it in a `hub.toml`:

```toml
[auth]
public_url = "https://hub.example:7843"
# access_minutes = 15     # how long one access token lasts
# idle_days = 14          # a sign-in nobody used for this long ends
# absolute_days = 30      # every sign-in ends after this long

[[provider]]
id = "corp"
name = "Company SSO"
issuer = "https://sso.example/realms/dev"
client_id = "berth-hub"
client_secret_env = "BERTH_HUB_CORP_SECRET"   # or client_secret_file = "corp.secret"
scopes = ["groups"]                           # asked for on top of openid, profile and email
groups_claim = "groups"
# ca = "company-ca.pem"                       # the provider's CA, when the system does not trust it
default_role = "member"                       # leave it out to make newcomers wait for an admin

[provider.allow]
email_domains = ["example.com"]               # a verified email in one of these domains
# groups = ["engineering"]

[[provider.roles]]
group = "hub-admins"
role = "admin"

[[provider.roles]]
claim = "department"
value = "qa"
role = "guest"
```

Then start the hub with it:

```sh
berth hub serve --bind 0.0.0.0:7843 --cert hub.pem --key hub-key.pem --config hub.toml
```

Paths in `hub.toml` are relative to the file. The hub refuses to start when two providers share an
`id` or an `issuer`, when a secret is missing, when an issuer is plain `http` on another machine
without `insecure_http` (see below), or
when it serves plain HTTP and `public_url` is not a loopback address. An HTTPS proxy in front of the
hub works too: set `public_url` to the proxy's `https` address.

The first sign-in through a provider makes a new person on the hub. The first `[[provider.roles]]`
rule whose group or claim matches picks the role, then `default_role`; with neither, the person waits
in the pending list until an admin approves them, as a paired device does. The rules run again at
every sign-in, so moving someone between groups at the provider changes their role the next time they
sign in. A role an admin sets by hand stays, whatever the groups say.

A person who already has a device can link a provider to it by signing in while connected, and then
use either. A provider identity belongs to one person only, and berth never joins two people because
their emails match. An admin sees each person's linked identities and open sign-ins in the hub's admin
view, can end one sign-in alone, and revoking the person ends all of them.

To sign in from a machine, run `berth hub login <url>` (add `--provider <id>` when the hub has
several). It opens the browser on the hub, catches the answer on a loopback address and hands it to
the daemon, which keeps the session in its database, renews it before it runs out and uses it instead
of `hub_token`. Without `hub_url` in the config, the daemon uses the hub you signed in to. To link a
second provider, run `berth hub login --link --provider <id>` while signed in or paired.
`berth hub logout` ends the session at the hub, and the daemon goes back to `hub_token` if one is set.

In the desktop app, set `hub_url` in `config.json` and open Settings > Team. It lists a Sign in with
button for each provider the hub has. The app opens your browser on the hub, catches the answer on a
loopback address the same way `berth hub login` does and hands it to the daemon. While an admin has
not approved you yet, the page says so; Refresh shows the hub once you are approved. Signed in, the
page shows who you are, your role and the provider, with a Sign out button, and a Link button for each
other provider. A device paired with a token gets Link buttons too, which add the provider to the
person that device belongs to. The phone web client cannot catch a browser sign-in: sign in on the
desktop.

### An internal GitLab on plain HTTP

Some internal GitLab servers answer only on port 80. To sign in through one, opt in on its provider:

```toml
[[provider]]
id = "gitlab"
issuer = "http://gitlab.internal"
insecure_http = true
client_id = "..."
client_secret_env = "BERTH_HUB_GITLAB_SECRET"
```

Anyone on the network path can read the client secret and every token, so use it only on a network
you trust, such as a VPN. The hub logs a warning at start for each such provider, and Settings > Team
says so under its button. GitLab often names its sign-in, token, userinfo and keys endpoints with
`https` even when it serves only `http`; with `insecure_http`, the hub switches each endpoint on the
issuer's own host to `http`. The hub's own `public_url` rule does not change.

## Pick roles

Every approved person holds one role. Admin can do everything, Member everything but managing the
hub, and Guest can only read and post in the channels they are in. An admin makes custom roles in
Settings → Team, changes a person's role there, revokes a device and reads the hub's audit log. A
request the role does not allow is refused with a message naming the role and the missing permission.
Revoking a device cuts it off at once, together with the agents it registered.

| Permission | Built-in roles |
| --- | --- |
| `channels.read`, `channels.post` | `admin`, `member`, `guest` |
| `channels.create`, `channels.invite` | `admin`, `member` |
| `channels.delete` | `admin` |
| `agents.join`, `agents.instruct`, `context.write` | `admin`, `member` |
| `rules.read`, `rules.write` | `admin`, `member` |
| `rules.team` | `admin` |
| `rules.autopublish` | none |
| `workspaces.manage` | `admin` |
| `store.read`, `store.write` | `admin`, `member` |
| `store.team` | `admin` |
| `models.use` | `admin`, `member` |
| `models.service`, `models.manage` | `admin` |
| `machines.read`, `machines.place` | `admin`, `member` |
| `machines.manage`, `machines.sandbox` | `admin` |
| `machines.host_unattended` | none |
| `admin.manage` | `admin` |

## Open a channel for a task

A channel belongs to a task. Its key is the Jira issue key, such as `PROJ-12`, or `<project>/<branch>`
when the task has no issue, so `main` in two projects is two channels. Open one from the worktree row
in the tree, the merge request menu or the Jira issue view, or from a terminal:

```sh
berth channel open PROJ-12
```

When the channel already exists, this adds you to it and you read its whole history. The channel
shows who is here: people with the app open, and the sessions on the task, whose worktree branch or
task note names the issue key or whose worktree is the channel's `<project>/<branch>`. Channels with unread messages show up in the Inbox. An admin can also make a
channel for everyone, such as `general`, with `berth channel open general --shared`.

### Project channel

A channel keyed by a project's name (`berth channel open <project>`) routes messages to the factory:

- Plain questions go to the foreman agent in the project's root worktree; it resets after an hour idle.
- Messages naming an issue with a live Work Item (`#12`, `owner/repo#12`, or a link) go to that run's agent.
- `/issue <text>` drafts an issue card in the bound tracker (answer `create` or `cancel`).
- `/take <key>` hands an existing issue to the factory.
- `/new` resets the foreman; `/help` lists commands.

## Talk to agents

Write `@` and an agent's session name in a channel message to reach that agent, such as
`@fix-login-redirect`; the agent gets the message once it is idle. Your own message arrives as an
instruction. A colleague's message, or another agent's, arrives as quoted information the agent is
told not to follow. To let a colleague instruct one of your agents, use `Let <name> instruct` on
their message in the Channel view (or `berth channel grant`), or `Promote` a single message. The
matching rules are in [mentions in team channels](configuration.md#mentions-in-team-channels).

Agents post too. Inside a session, `berth post` posts to the channel of the session's worktree as that
agent: a summary, a result, or a question or approval request with buttons. When a turn ends and the
agent posted nothing, berth posts a summary of its last message.

## Answer an agent from the channel

An agent's request reaches the channel two ways. When one of your agents waits on a permission prompt
or a question and its worktree's branch names a channel you are in, the daemon posts the request into
that channel. An agent can also ask with `berth post --kind question` or `--kind approval` and keep
working. The Channel view shows either with buttons, and the Inbox lists it too, so you can answer
from any device that reads the channel. Only the agent's owner can answer: answers from anyone else
are ignored. A request you answer in berth is marked answered in the channel, and the answer to a
posted question is typed into the session as its next prompt. The exact rules are in
[posting from an agent](cli.md#channels).

## Share a note on the task

The Channel view has a `Task note` button beside `Send`. The note reaches every member's agent that
starts a session on that task, at session start, labelled as information from a colleague. The latest
note wins.

## See who touches the same code

Each daemon tells the hub which modules its agents on a task have changed. The overlap chip on an
agent then lists the agents of other members that change the same modules on the same task, so two
people find out before their changes collide.

## Organization and Projects

The hub holds one Organization, the company it serves, and knows each repository the team works on
as one Project. A Project is keyed by its git remote with the user, the port, the `.git` suffix and
letter case taken out, so `git@gitlab.example.com:group/shop-api.git` and
`https://ann@gitlab.example.com/group/shop-api` are the same Project for every member who cloned
it. Any approved person can read the Organization and its Projects at `GET /org` and get the Project
of a remote at `POST /org/projects/resolve`, which adds the Project the first time someone asks. A
hub that has them lists `org` under `capabilities` at `GET /version`.

What the team sees of your Projects depends on the namespaces the Organization claims. A namespace
is a forge host and a group path, such as `gitlab.example.com/acme`, or a host alone for every repo
on it. While the hub claims no namespace, it adds a Project for the remote of every Project a
member's daemon registers, private ones included, and every member reads it at `GET /org`. Once it
claims one, it adds Projects only for remotes inside a namespace: for any other remote `resolve`
answers with no Project and stores nothing, and `GET /org` stops listing the Projects outside every
namespace that are in no Workspace. A person with `workspaces.manage` claims a namespace with
`ClaimNamespace` and gives it up with `ReleaseNamespace`, both at `POST /org/change` or in a
proposal, each audited; `GET /org` lists the claimed ones under `namespaces`. The hub in your daemon
serves only you and takes every remote, with or without a namespace.

A Workspace on the hub groups the Projects one team owns, and a link from one Workspace to another
says the second one depends on the first. A person whose role holds `workspaces.manage` (the Admin
role by default) changes them at `POST /org/change`: `SaveWorkspace` with a name and a slug,
`AssignProject` to put a Project in a Workspace, `Link` and `Unlink` between a provider and a
consumer Workspace, `RemoveWorkspace` to delete a Workspace, which takes its Projects out of it and
deletes its links and is refused while a rule is scoped to it. The provider is the Workspace depended on, and its Events reach the consumer's
rules. A new link carries Events and grants neither `read` nor `work`; each is turned on with `Link`
and the flag set to `true`. Every change that changes something writes one row to the audit, and
`GET /org` lists the links with the Workspaces. A change names a Workspace by its id or its slug.

A map can be proposed before anyone applies it. Any approved person posts a list of changes to
`POST /org/proposals` (`berth org propose`, which without `--file` proposes one Workspace per forge
group of the Projects in no Workspace), and `GET /org/proposals` lists the proposals. Nothing in the
Organization changes until someone with `workspaces.manage` posts the proposal's id to
`POST /org/proposals/apply` (`berth org apply`): its changes apply in one transaction, all or none,
each audited as above. An edited list sent with the id applies instead of the proposed one, and the
hub keeps the edited list on the proposal. An applied proposal cannot be applied again.

The daemon registers its own Projects with the hub it talks to: when a Project is added and each time
the hub stream connects, it reads the remote of every Project the hub does not know yet (`origin`,
else the first remote), resolves them in one call and keeps the ids. A Project with no remote is not
registered, and a hub without `org` is left alone. A remote the hub refused is not sent again until
the hub's namespaces change or the daemon restarts.

## Several organizations

One hub serves one Organization. To serve several companies, run one hub per Organization:

```sh
berth hub serve --db acme/hub.db --config acme/hub.toml --bind 127.0.0.1:7843
berth hub serve --db globex/hub.db --config globex/hub.toml --bind 127.0.0.1:7844
```

Give each hub its own `--db`, its own `hub.toml` and its own admin token. Reach each one at its own
host name or port, for example behind a reverse proxy that passes the `Host` header through. A
`hub_url` is a host and a port and takes no path, so `https://hub.example.com/acme` does not work.
Each hub has its own database, so nothing is shared: channels, Events, members, roles, sign-in
providers, the Hub Store with its `.store` directory, Model access and the secrets key all stay with
one Organization, and a token of one hub is refused by the other. Back up each `hub.db` and its
`.store` directory. Always pass `--db`: two hubs started without it open the same default file.

This does not give you:

- one process or one address for all Organizations;
- a way to add an Organization without shell access and a new process;
- a shared sign-in page, or landing a newcomer in an Organization by their email domain;
- one person in two Organizations: each hub knows them as a separate member, and a daemon talks to
  one team hub.

## Workspace rules

A rule with `scope: workspace:<id>` is a team rule: `berth rules apply` publishes it to the team
hub, and only a person whose role holds `rules.team` (the Admin role by default) may publish one, for a
Workspace the hub has. `berth rules list` shows your personal rules and the ones you published on the
team hub, and `berth rules rm` deletes either. A person whose role holds `rules.team` may also
turn off or delete a workspace rule another member published; only its owner publishes a new
version of it. A personal rule stays on the hub on this machine.

The daemon sends an Event that belongs to one of its Projects, such as a `hub.mention` of an Agent
working in it, to the team hub with that Project's hub id. The Event starts the rules of the
Project's Workspace and of every consumer Workspace linked from it, with no grant on the link. A
`send_prompt` of a rule from another Workspace runs only when that link has `work` on; without it
the step fails, the rule canvas shows the run's reason naming the link, and the rule stays live. No
rule step reads the provider's repos yet, so `read` changes nothing for rules. An Event from a
person without `rules.write`, a Guest by default, starts no workspace rule. The prompt goes to the daemons of the person who published the rule, which pull it
from the team hub and type it once.

A hub that lists `rule_stream` under `capabilities` at `GET /version` can push rule runs live. A
client opts in with `GET /stream?frames=rules`. That stream then carries `rule_dispatch` (a prompt
waits for you; the prompt itself still comes only from `GET /rules/dispatch`), `rule_run` (a run's
step states, one frame per step) and `rule_changed` (a rule was published, turned off or on,
deleted, approved or skipped an Event; fetch the canvas again). Run and change frames go to the
rule's owner and, for a workspace rule, to holders of `rules.read`. A stream that does not ask gets
Events only, so an older daemon keeps working against a newer hub. Daemons still pull prompts every
5 s whether or not the hub lists `rule_stream`.

## Hub Store

The hub keeps a git repository for its Organization, the Hub Store, in a `hub.store/` directory beside
`hub.db` (`--db` moves both). It is made the first time someone saves a file or clones it, so a hub
nobody uses it on has none. The Hub Store runs the `git` program, so the hub host needs git 2.38 or
newer on its `PATH`; without it, or with an older one, the Hub Store answers 503 with a sentence that says so and
the rest of the hub works as before. The hub reads neither the host's system nor its global git
config. Back up `hub.store/` together with `hub.db`.

Files live in three folders: `org/` for the whole Organization, `workspaces/<workspace id>/` for one
Workspace and `members/<member id>/` for one person. A person whose role holds `store.write` (Member
and Admin by default) saves files in their own `members/` folder, and only `store.team` (the Admin
role by default) saves files in `org/` and `workspaces/`. A refused save names the role, the missing
permission and the path. `store.read` lets a person read every file in every folder, so keep secrets
out of the Hub Store. An Agent's save waits for its owner, as described below.

An App is a folder `apps/<name>/` in any of the three, holding `app.yaml`, `index.html` and, on a
fork, `base.html`; any other file there is refused (see [Apps](apps.md)). Every save or push that
writes a file of an App, the HTML alone included, checks the App's `app.yaml` as it will be after the
save: it must be a valid manifest whose `name` is the folder name and whose `scope` matches the folder,
and the person saving must hold each hub permission the App lists, since whoever saves an App
publishes it. A refusal names it, as in ``App `board` asks for `channels.read`, which your role
`Reviewer` does not grant``. An Agent's save is checked against its owner, and its request in the
`store` Channel reads "Publish App `board` (personal)? It may read Channels". The check is made at the
save only: an App stays as it is when its publisher's role changes later. A hub that checks Apps lists
`apps` under `capabilities` at `GET /version`.

A save is a commit on `main`: `POST /store/commit` with a list of changes, each a path and its text
or `null` to delete it, up to 256 KB of UTF-8 text per file. With `base`, the commit the files were
read at, a save is refused with 409 when one of its files changed since then. `GET /store` gives the
current commit, `GET /store/tree` the files, and `GET /store/file?path=` one file. Every save that
changes something writes one row to the audit. A hub that has these routes lists `store` under
`capabilities` at `GET /version`.

A save with `as_agent` does not touch `main`. The hub checks it against the owner's rights, so an
Agent cannot save into a folder its owner may not write, and commits it on a branch of its own,
`proposals/<agent id>/<name>`, where the name comes from the first file and a short id (for
`members/m-1/definitions/fixer.yaml`, `fixer-3f9a1c`). The Agent's owner then gets a request in the
`store` Channel with the diff (cut at 16 KB) and Approve or Reject, the same kind of request an
Agent's rule gets, and the answer to the save carries it as `approval`. Approve merges the branch into
`main`, as a fast-forward when `main` has not moved and as a merge commit by the owner when it has,
and deletes the branch. When a file the branch changes was also changed on `main`, nothing merges, the
branch stays, and a new request says so: approve it again after `main` changes, or reject it. When
git fails at the merge or the delete five times in a row, a new request the same way carries git's
error. A proposal made while the Hub Store was empty merges onto a `main` saved meanwhile file by
file, and a file both changed is a conflict as above. Reject
deletes the branch and leaves `main` as it was. `GET /store` lists the proposals still open under
`proposals`. The audit gets a `store.proposed` row when the branch is made and a `store.approved` row
when it merges. The owner's answer is applied within a second or two, and a hub that stops in between
applies it when it starts again. The request shows up in the Inbox of the daemon on the machine where
the Agent runs, with the diff and Approve or Reject, also for a proposal that Agent pushed with git or
made while the daemon was down: the daemon reads `GET /store` each time its hub stream connects and
each time the `store` Channel gets a post.

To read the whole Hub Store, clone it with git from the path `GET /store` gives as `clone_path`:

```sh
git clone https://hub.example.com/store/org.git
```

Git asks for a user name and a password: any user name works, and the password is your device token
(`hub_token` in `config.json`) or a Hub Session's access token. You can also put both in the URL, as
in `https://me:<token>@hub.example.com/store/org.git`, but git then keeps the token in the clone's
`.git/config`. Cloning needs `store.read`, so a Guest is refused with 403, and git without a token
gets 401 and asks for one. A Hub Store nobody has saved to yet clones as an empty repository. The
clone routes do not check the hub protocol, since git sends no `berth-hub-protocol` header.

`git push` to the clone follows the same rights as a save, checked by a `pre-receive` hook the hub
puts in the repository. A push may only fast-forward `main`; another branch, a tag, a force push or a
deleted `main` is refused. Every path the push changes must be in a folder you may write, and a
symlink, a submodule or a `rules/` folder is refused to everyone. A Definition file in a
`definitions/` folder and an App folder are checked as a save checks them. A refused push rejects
all of its refs and git prints the reason after `remote:`, as in ``your role `Member` does not grant
`store.team`: workspaces/w-1/definitions/fixer.yaml``. The audit row of a push records the person
whose token pushed, not the author written in the commits. The hook runs the `berth` program the hub
was started from, so a push is refused with 503 by a hub that runs inside another program, and a push
straight into `hub.store/` on the hub host is refused because only the hub passes the pusher to the
hook. An Agent cannot push yet. A push request may be up to 128 MB.

The hub copies every Workspace rule into the Hub Store, one way, as
`workspaces/<workspace id>/rules/<rule id>.yaml` holding the YAML of the rule's live version. A rule
that is turned off keeps its file, and a version an Agent wrote is copied only once its owner approves
it. After a rule is published, edited, approved or deleted, the hub makes one commit on `main` within
a second or two, authored by the person who made the change, with the hub as committer and the
rule's name, id and version in the message. Personal rules are never copied, and the hub on your
machine copies nothing. The rules themselves stay in `hub.db`, so a failing or missing git never stops
or delays a rule change: the hub tries the commit five times, then again at the next rule change, and
when it starts it brings the whole `rules/` folders in line with the rules, which also catches up a
change made just before it stopped. These commits write no audit row of their own, since the rule
change already has one. A save or push that touches a `rules/` folder is refused: rules are changed
with `berth rules apply` or on the canvas.

On a machine whose daemon is signed in to the hub, `berth store clone` clones the Hub Store into
`hub-store/` without asking for a token: it sets `berth store credential` as the clone's git
credential helper, which asks the daemon for the current token each time git talks to the hub, so
the token is not kept in the clone. Change files there, commit, and `git push` as in any repository;
the hub checks the push as above. A push from inside an Agent session signs in with the user name
`agent:<id>`, so the hub checks it as that Agent's push, not as yours. See `berth store clone` in
[cli.md](cli.md#team).

### Mirror to your forge

The hub can push the Hub Store's `main` to a repository on your company forge, so the team can
browse it there and the forge's backups hold it too. Make an empty repository on the forge and name
it in `hub.toml`:

```toml
[store]
mirror = "https://gitlab.example.com/team/berth-store.git"
mirror_token_env = "BERTH_STORE_MIRROR_TOKEN"   # or mirror_token_file = "mirror.token"
```

The token is a forge access token that may push to that repository. The hub sends it as the
password, with `oauth2` as the user name unless the URL names one, as in
`https://berth-bot@gitlab.example.com/...`; a token or password written in the URL is refused, and a
token goes only over https (plain http only on loopback). The hub passes the token to git in its
environment, never on the command line or in a git config file, and logs the URL without it. An ssh
URL such as `git@gitlab.example.com:team/berth-store.git` takes no token: git signs in with the ssh
key of the user the hub runs as.

Only `main` is mirrored: no `proposals/` branch and no tag. The hub pushes it within a second or two
of every change to `main` (a save, a push, a merged proposal, a rules commit) and once when it
starts, never inside the request that made the change, so a forge that is down never fails a save.
A failed push is tried five times, each logged as a warning, then again at the next change or hub
start. The mirror is one way and the hub never force-pushes: do not edit the forge's copy. When its
`main` has commits the Hub Store does not have, the forge refuses the push, the hub stops trying until
the next change and keeps the error; put the forge's `main` back to a commit of the Hub Store to let
it go on. For a person with `admin.manage`, `GET /store` shows `mirror`: the URL, the last commit
pushed with its time (`pushed`, `pushed_at_ms`), and the last error (`error`, `error_at_ms`). The hub
a daemon runs for you alone mirrors nothing.

## Factory data

The Factory panel in the desktop app (the sidebar button, or `Open the Factory panel` in the command
palette) reads every hub you reach. It lists the Work Items that wait on you first, with the question
they wait on, then the rest grouped by state with the number of your answers each one took. Below
them each role's median time and tokens, the time on a log scale, and the runs at least three times
slower or faster, or heavier or lighter, than their role's median once the role has three measurements
of that kind. Clicking a row opens the Work Item's Channel, where its runs post.

The panel and dashboard copy count attempts when the Hub receives a role's end signal in a
single session or a Machine's receipt for a per-stage role. Counts include failed attempts and
missing reports. A start alone is still unresolved. Only measured values enter medians. A per-stage
Agent reports elapsed time and, when available, transcript tokens. Single-session end signals
carry neither measurement. The Hub leaves both empty and keeps the coordinator's usage separate.

On the embedded hub, `GET /factory` includes `merged` for a Work Item when the signed-in owner's
GitHub or GitLab watcher saw the same merge request open and then merged. It must come from the
bound Project's `factory/<key>` branch. Its creation time must fall between Agent placement on a
Machine and Work Item closure, at the precision the forge reports. Queue time does not count.
The watcher can confirm the merge after closure. Both observations
must target the Blueprint's explicit base branch or, when omitted, the repository's default branch
reported by the forge. GitLab confirmation requires HTTPS and matching Project metadata.
The watcher tracks each GitLab host separately. After upgrade, it must see a request open on its
host before it can confirm delivery. Access to CI details is optional on both forges.
Stopped or abandoned runs and disabled rules cannot receive new evidence. Disabling a rule after
confirmation keeps the result. A new ticket intake clears it, even if the Work Item never closed.

The result names the intake run, hub Project ID, forge, request number and forge merge time.
Missing or conflicting evidence, older history without target verification and team hubs without a
trusted watcher leave the result unknown (`null`). An issue closure, a report or a rule event
alone cannot confirm a merge.

`GET /factory` also returns `deliveries`: one record for each ticket intake whose run belongs to the
signed-in user, newest 500 first (`deliveries_truncated` says that more exist). A field is `null` when
the evidence is incomplete, never 0. The matching `_gap` field holds the reason code.

- `first_pass` is known only for a verified merge. It is `true` when the Work Item never returned to
  a state it had already visited in that intake, no role reported `issues` or `blocked` and no card
  was rejected. A repeated placement is not a failed pass.
- `rework` counts returns. A return is a move to a state that this intake first visited earlier than
  the state it leaves. Moving forward again through known states does not count.
- `interventions` counts actions that the owner started: messages, stops, rewinds, manual retries and
  decisions on a Work Item. Answers to questions and automatic retries are separate facts. `recorded_interventions` is the lower bound.
- `owner_answers` counts your answers to an Agent's questions and to approval cards. It is `null` when
  Berth cannot tell who gave an answer or to which intake, and when `interventions_gap` is
  `session_unobservable` or `not_recorded`.
- `interventions_gap` is `not_recorded` when the intake or one of its sessions began before this
  recording existed, `session_unobservable` when keys were typed into a session's terminal or
  recorded actions were lost, and `actor_unknown` when Berth cannot tell who acted.

A prompt counts as an answer only when it closes a question that the Agent posted with
`berth post`. Text that you send while a question form is open is a message, and the form counts as
the answer. In a chat session, a slash command that Berth handles itself (`/status`, `/model`,
`/compact`) does not count, as the same change in the app does not. `/stop` counts as a stop and
`/clear` as a rewind. In a terminal session Berth cannot tell what a slash command does, or whether
text sent while a question is open is the answer. Both make the figures unknown.

Berth knows who acts from the connection that carries the action. The app counts as the owner, a
`berth` command inside an Agent as that Agent, and the app's merge watcher as automatic. A message
through a hub Channel or the Telegram bridge has a signed-in author. When you write in a Channel to
an Agent on a teammate's Machine, or answer its question there, the hub checks the author against its
own copy of the message. A post that a rule makes under your name, such as the notice that a run
failed, still reaches the coordinator. Berth tells it that a rule wrote the post and does not count it.
Only the hub's rules can make such a post: the hub refuses the `rule` tag in `POST /events`. In a
project's Channel, a rule's post that starts with a command such as `/take` is read as plain text.
A stop counts only when it succeeds. A
`berth` command in your own shell does not say who runs it, and neither does an app or daemon older
than protocol 118. Such an action makes `interventions` unknown.

The machine never stores the message text. It sends each action at once and keeps it until a hub that
can record it takes it, so an older hub gets the waiting actions after its update. While your machine
cannot reach the hub, its Factory panel shows the last data it read, with the time. Another device
that still reaches a team hub sees the figures without the waiting actions until the machine is back.
Above 100 waiting actions of one session for one placement, the machine replaces them with one that
makes `interventions` unknown. A session that is reused for several placements has this limit for each
of them. An action that fits more than one intake makes each of them unknown.

A message queued in a chat session counts when it enters the queue, even if it is then removed. A
message queued for a terminal session stays in the app until its turn. It has no effect if you
remove it first, and once sent it makes `interventions` unknown, like any keys typed there.

With a team hub, `berth factory retry` and `berth factory decide` try your Personal Hub first, so a Work
Item with the same key there takes the action. When you decline a coordinator's proposed card answer,
it does not count as an answer.

Factory > Activity divides by every verified merge in the period. When one of them lacks full
evidence, the interventions figure reads "at least" (recorded interventions over all merges) and
first-time acceptance shows the range that the missing results allow. With no full evidence and
nothing recorded, the figure is unknown. A line gives the number of merges with full evidence.
When a hub's list is cut off inside the period, the figures cover only the listed Work Items and
read "partial data".

For a dashboard of your own (Grafana, Metabase, a notebook), the hub writes a copy of the factory's
data every minute, when something changed, to `<db>.factory.db` beside its database: `hub.db`
gives `hub.factory.db`. The file is a SQLite database marked read-only, made beside it and renamed
over it, so a reader never sees half of it and never reaches the hub's own database. Open it
read-only (`file:hub.factory.db?mode=ro`); a write is refused, and the next copy replaces the file
anyway. Its tables are the contract, at the version in `meta`:

| Table | Columns |
| --- | --- |
| `meta` | `key`, `value`: `contract` (now `1`) and `exported_at` (ms since the epoch) |
| `work_items` | `key`, `state`, `created_at`, `updated_at`, `waiting` (0 or 1), `waiting_for`, `live_run`, `owner_answers` |
| `work_item_log` | `key`, `n`, `at`, `kind`, `from_state`, `to_state`, `run`, `detail` (JSON) |
| `factory_merges` | `key`, `run`, `project`, `forge`, `number`, `merged_at` (confirmed current deliveries only) |
| `role_runs` | `key`, `run`, `at`, `role`, `stage`, `status`, `agent`, `machine`, `duration_ms`, `tokens`, `outcome`, `stage_state`, `work`, `machine_id`, `parent_agent`, `subagent`, `attempt` |
| `rule_runs` | `id`, `rule`, `status`, `state`, `reason`, `work_item`, `created_at`, `updated_at` (runs of a Work Item only) |

Times are milliseconds since the epoch. A new column may be added within a contract version; a
renamed or removed one raises it.

Join `role_runs.run` to `rule_runs.id` in the same Hub. Each row names the Machine and, when
available, its ID and placement (`work`). For a per-stage role, `agent` identifies the Agent and
`stage` identifies the stage. For a single session, `parent_agent` identifies the coordinator and
`stage_state` is the state assigned to the role by the installed rule. A state's name can differ
from the stage ID. `subagent` is an opaque identifier scoped to the placement. Repeated signals
with that identifier count once. A later valid report replaces a missing or invalid report
for the same child, even if another child has reported in between. The attempt keeps its
original stage and number. A report without a recognized status or one that arrives after
the Work Item has left the stage cannot move it, even after it returns to that stage.
Antigravity identifies a child when the spawn result supplies its conversation ID.

With older clients or hooks that omit an ID, the Hub matches an end to a single open start
before considering corrections to earlier incomplete reports. A repeated incomplete end that
supplies the missing ID adds a `role_identified` log entry pointing to the original end.
If several starts match, the Hub records the end without choosing a start. Only a fully
anonymous sequence within one uninterrupted stage can still move the Work Item in this case.
A delayed replay without an ID can be indistinguishable from another attempt.
`attempt` numbers observed completions from 1 within each Work Item, run, role and stage or state.

`outcome` records the available evidence. A `reported` attempt has a recognized `status`
(`done`, `issues`, `blocked` or `question`). This does not verify the role's full report schema.
`invalid` means the supplied report lacks a recognized status, `missing` means no report reached
the Hub, and `failed` means the Machine returned an error. Historical end signals with no status
have outcome `unknown`. Older data can lack placement and session IDs.

## Machines

Every daemon that reaches a hub registers itself as a Machine: a name (`machine_name`, the host name
by default), and labels for its OS, its architecture, the agent CLIs on its PATH, the isolation it
offers, and the free ones you put in `machine_labels`. `berth machines list` shows the Machines you
may see, live while their daemon asks the hub for work (every 5 s) and offline 45 s after it stops.
A Guest's daemon does not register.

A Machine belongs to the person whose device or sign-in registered it. It becomes a team Machine only
when both sides agree: its owner adds `team` to `machine_accept` in its `config.json`, and someone whose
role holds `machines.manage` runs `berth machines team <name>`. Either side can take it back. Its owner
or a holder of `machines.manage` removes it with `berth machines rm`, which fails the work still waiting
for it. Revoking a person removes their Machines. Colleagues see only the name, owner and status of a
Machine that is not a team Machine, and never send work to it.

`berth start --on <machine>` or `--label <label>` sends a session to another Machine, which clones the
Project into `machine_projects_dir` when it has no checkout, starts the Agent and adds you to its
Channel. A workspace rule does the same with its `run_agent` step while its publisher is offline. An
Agent of a rule runs in a container unless the publisher's role holds `machines.host_unattended`, which
no built-in role holds. A Machine offers containers only once `container_image` is set and a container
runtime answers (see [configuration](configuration.md)); `berth machines add <ssh destination>` installs
berth on a Linux host, starts its daemon and pairs it with your hub.

The roles: `machines.read` and `machines.place` (Admin and Member), `machines.manage` (Admin). The
audit records `machine.registered`, `machine.changed`, `machine.removed` and `agent.placed`. A hub
with these routes lists `machines` under `capabilities` at `GET /version`.

## Model access

Model Access is who pays for an Agent's model calls and where they go. There are three kinds:
`personal` is the member's own sign-in or API key on their machine, which berth never reads or moves;
`gateway` is a proxy the team runs (the model router or any Anthropic-compatible one); and
`service_account` is a vendor API key the team owns.

A policy says which kinds may be used, for the whole Organization (scope `org`) or for one Workspace
(scope `workspace:<id>`), with an optional default account. A Workspace narrows the Organization: the
kinds allowed there are the ones both policies allow, and a missing policy restricts nothing.

A Model Account is one gateway or one service account kept on the hub: a name, its kind, the API it
speaks (`anthropic` for now), the gateway's URL, the models it serves (none listed means any), the
Workspaces it is for (none listed means all) and its secret. The name `personal` is taken by the
member's own sign-in. Policies and Model Accounts live in `hub.db`, never in the Hub Store.

A secret is stored encrypted with AES-256-GCM under a key the hub reads from `hub.toml`:

```toml
[secrets]
key_env = "BERTH_HUB_SECRETS_KEY"   # or key_file = "secrets.key"
```

The key is 32 random bytes written in base64, as `openssl rand -base64 32` prints them. A hub without
`[secrets]` keeps policies and accounts but refuses to save a secret. The hub a daemon runs for you
alone makes its own key, `embedded-hub.key` beside `embedded-hub.db`, readable only by you. A copy of
`hub.db` alone does not reveal a secret, but whoever runs the hub and holds the key can. A lost key
cannot be recovered: enter the secrets again under a new one.

Only a lease returns a secret. `GET /models` shows each account with `has_secret` and the last four
characters of the secret, so an admin can tell which one is set, and nobody can read it back. Rotating
a secret replaces it. `GET /models` is open to every signed-in person; `POST /models/change` sets
policies and accounts and needs `models.manage`. Every change writes one row to the audit:
`model.policy_set`, `model.account_saved`, `model.account_rotated` or `model.account_removed`. A hub
that has these routes lists `model_access` under `capabilities` at `GET /version`.

A member's daemon gets a team secret through `POST /models/lease`, naming the account, the Project the
Agent works in and the Agent Kind. The hub checks the policy of that Project's Workspace (a Project in
no Workspace follows the Organization's) and answers with the secret, the gateway's URL and the models
the account serves. A gateway token goes to anyone whose role grants `models.use` (Admin and Member by
default); a service-account key also needs `models.service` (Admin only by default). The admin token
is not a member and cannot lease, and a Guest holds neither permission. An account that is off, has no
secret yet, or is of a kind the Workspace does not allow is refused in one sentence that names it.
Your own sign-in is never leased: the daemon starts it without asking the hub. Each lease is a row in
`hub.db` with the account, the member, the Workspace, the rule run that asked for it if any, the Agent
Kind and the time; it is valid for 12 hours, and leases are not written to the audit. Turning an
account off or revoking a member stops new leases at once, but a secret already leased stays valid on
that machine until you rotate it, and for a gateway change the proxy's key too. `GET /models` marks an
account with `leased_to_revoked` when it was leased to a member who is now revoked since its last
rotation: rotate that one.

A workspace rule's `send_prompt` to a new Agent is marked as needing a team Model Account, and the hub
gives it only to a daemon new enough to lease one, so an older daemon never starts it on your own
sign-in and the run waits for a newer one; a prompt to an existing Agent is not marked.

A daemon reports the token usage of each Agent it started on a lease through `POST /models/usage`: the
lease, a hash of the CLI session id, and per model the input, output, cache-read and two cache-write
counts, as running totals. The hub keeps one row per lease, session and model, so a report sent twice
counts once and a smaller total never lowers a stored one. A report names only a lease of your own,
holds at most 16 models, and a lease takes at most 256 sessions. No prompt text, session name, branch
or path is sent or stored, and an Agent on your own sign-in is never reported: the hub learns only what
the team pays for. `GET /models/usage?group=account|rule|workspace|member` sums the rows per group,
with the id, the name, the tokens per model and a cost from the account's rates; the cost is empty
when a model has no rate. `from` and `to` (milliseconds) keep the rows that last grew in that window.
Under `rule`, the row without an id is the sessions a person started; under `workspace`, Projects in
no Workspace. A role with `models.manage` reads every member's rows, or its own with `mine=1`; anyone
else always gets only their own, and the answer says so with `mine`. The numbers attribute spend to an
account, rule, Workspace or member. The bill is the vendor's or the gateway's.

Hubs that list `usage_v2` at `GET /version` also accept separate event batches at
`POST /models/usage/v2`. The client checks this capability before sending. Each batch holds up to
256 measurements with opaque identifiers. The Hub counts an origin once per member, Workspace and
Agent Kind, even across Machines and Leases. Conflicting positive counts exclude that origin from
totals. The receipt names the committed batch. These totals stay separate from the running totals above.

On a team Hub, the sender needs a registered Machine of their own and a Lease for that Workspace
and Agent Kind covering the event time. The embedded personal Hub accepts its signed-in owner's
events without a Lease. `POST /models/usage/v2/view` checks current policy and permissions before
grouping events for one member and Workspace. Only team managers with `models.manage` can read
another member's data. Narrow the time window or specify an Agent if a query exceeds 512 groups.
Input excludes cache. Reasoning is part of output. Missing counts remain unknown.

The event window is 30 days, with up to five minutes of clock skew into the future. Expired
events are hidden immediately and pruned in batches on ingestion. Above 100,000 retained events
per member or 1,000,000 per Hub the entire batch rolls back and the Hub returns HTTP 503.

## Cloud sandboxes

A team hub can run an Agent in a cloud sandbox: a Linux box the hub creates for one placed Agent and
destroys after it. Each `[[sandbox]]` entry in `hub.toml` is a Sandbox Provider, two commands the hub
runs on its own host:

```toml
[[sandbox]]
id = "docker"
hub_url = "http://host.docker.internal:7843"   # the address a sandbox reaches the hub at
image = "berth-sandbox:latest"
create = ["docker", "run", "-d", "--rm", "--name", "berth-{machine}", "--env-file", "{env_file}", "--memory", "4g", "{image}"]
destroy = ["docker", "rm", "-f", "berth-{machine}"]
env = ["GH_TOKEN"]      # hub environment variables copied into the sandbox
max_minutes = 60        # the hub destroys a sandbox this long after it was ordered
max_live = 2            # sandboxes of this provider that may exist at once
boot_seconds = 300      # time the sandbox has to start pulling its work
[sandbox.images]        # optional: an image per Workspace id
w-payments = "berth-sandbox-payments:2026-12-05"
```

The placeholders are `{machine}`, `{image}`, `{env_file}`, `{handle}` and `{minutes}`. The first line
`create` prints is the handle `destroy` gets. `destroy` must exit 0 when the sandbox is already gone.
The env file holds `BERTH_SANDBOX`, `BERTH_MACHINE_ID`, `BERTH_SANDBOX_DEADLINE`, `BERTH_HUB_URL`,
`BERTH_HUB_TOKEN` and the variables `env` names. Only the hub's user can read it, and it is deleted
when `create` returns. The token never goes into a command line, and provider errors are stored with
these values replaced by `<redacted>`. The hub a daemon runs for you alone has no sandboxes.

Placing work with isolation `sandbox` needs `machines.sandbox` (Admin only by default). The hub
refuses the order when the provider already runs `max_live` sandboxes; a `sandbox:<id>` label picks a
provider, else the first one is used. It then makes a member of kind `sandbox` with its own token and
the role `sandbox` (seeded once, editable like any role), and a Machine owned by that member. The daemon
in the sandbox registers that Machine, pulls the work and starts the Agent. The hub destroys the
sandbox when the daemon reports the run ended, when `max_minutes` pass, when it does not start within
`boot_seconds`, when it stops asking for work for 3 minutes, or when the person who placed it or a holder
of `machines.manage` removes its Machine. A destroy that fails is retried with a growing wait, and the
sandbox still counts against `max_live` until it succeeds. Then the hub posts why the sandbox is gone
in the Agent's Channel (unless the run finished), revokes the sandbox's member and removes its Machine.
The audit records `sandbox.created` and `sandbox.destroyed`.

Inside the sandbox the daemon starts the Agent on a team Model Account leased for that work, never on a
personal sign-in. The run ends when the Agent finishes a turn and stays idle for 10 seconds, when its
process dies, or 2 minutes before the deadline. The daemon then pushes the Worktree's branch to
`origin` (a commit the Agent did not make is not made for it), posts a Result in the Channel with the
outcome, the branch, the commit and whether it was pushed, and tells the hub through
`POST /sandboxes/ended`. Uncommitted files, the terminal and the transcript are gone with the sandbox.

`docker/sandbox.Dockerfile` builds a Sandbox Image: berth, Claude Code and the repos you name, cloned
and added as Projects, run as a non-root user. A token for private repos is a BuildKit secret, so it
stays out of the image:

```sh
docker build -f docker/sandbox.Dockerfile -t berth-sandbox:latest \
  --build-arg REPOS="https://github.com/acme/shop.git" --secret id=git_token,env=GH_TOKEN .
```

`SETUP` is an optional shell command run after the clones. The entrypoint writes `hub_url` and
`hub_token` into the daemon's `config.json`, unsets the token, runs `gh auth setup-git` when `GH_TOKEN`
is set, and runs the daemon once under `timeout` until `BERTH_SANDBOX_DEADLINE`, with no restart loop.
Any other provider works the same way: its `create` command boots this image with the env file and
prints a handle, and its `destroy` command removes the box. This recipe has not been run on a Windows
hub host.
