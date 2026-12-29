<!-- Generated from crates/berth. Run BERTH_DOCS_BLESS=1 cargo test -p berth cli_docs_match_code to update. -->
# Command reference

Grouped help: `berth help <topic>` or `berth help --all`. Flags: `berth <cmd> --help`.
Global `--json` requests JSON output; JSON commands print `{"ok": true, ...}` on stdout, or `{"ok": false, "error": "..."}` with exit 1.
`<session>` accepts an id, a unique id prefix, or an exact name.

## Session

```sh
berth rename <title...> [--force]             # title current session
berth worktree [name...] [--base <ref>]       # move current session to a worktree (stops turn)
berth enter <dir>                             # move current session to another repo (stops turn)
berth spawn <task...> [options]               # start a sibling agent session in this worktree
berth end [session]                           # end current session after turn, or end <session>
berth workspace-worktree write <project>      # make project writable in session
berth workspace-worktree read <project>       # add read-only project to session
berth workspace-worktree refresh              # update shared read checkouts
berth workspace-worktree list                 # list workspace worktrees (JSON)
berth start <project> <prompt...> [options]   # start a session in a project (JSON)
berth resume <session> [prompt...] [options]  # resume stopped session or conversation (JSON)
berth send <session> <text...> [--no-enter]   # send message to running session (JSON)
berth sessions [--all]                        # list sessions (JSON)
berth attention                               # list sessions waiting on you (JSON)
berth overlaps [--session <session>]          # list overlapping module edits (JSON)
berth search [query...] [options]             # search indexed conversations (JSON)
berth transcript <session> [options]          # read conversation messages (JSON)
berth models [--kind <kind>]                  # list available models and efforts (JSON)
berth limits                                  # show subscription limit windows (JSON)
```

## Channels

```sh
berth post <text...> [options]          # post summary, result, question, or approval (JSON)
berth channel list                      # list channels and unread counts
berth channel open [key] [--shared]     # create or join a channel
berth channel leave <channel>           # leave a channel
berth channel delete <channel>          # delete a channel and its history
berth channel read <channel> [options]  # read events after seq
berth channel note <channel> [text...]  # set or clear channel task note
berth channel answer <channel> <request> <answer...>  # answer agent request (allow|deny|N|text)
berth channel promote <channel> <seq> [options]  # forward colleague message as instruction
berth channel grant <channel> <agent> <colleague>  # allow colleague to instruct your agent
berth channel revoke <channel> <agent> <colleague>  # revoke colleague instruct grant
berth channel grants [channel]          # list instruct grants
```

## Automation

```sh
berth schedule <prompt...> --in <span> [options]  # schedule a prompt once or on an interval
berth webhook [prompt...] [options]          # create webhook prompt (needs webhooks: true)
berth webhook check <file>                   # validate webhook YAML file
berth triggers [--remove <id>]               # list schedules/webhooks (JSON) or remove one
berth rules check <file>                     # validate rule YAML file
berth rules test <file> --event <json|file> [options]  # dry-run rule against an event (JSONL)
berth rules apply <file>                     # validate and publish rule
berth rules list                             # list published rules
berth rules rm <id>                          # delete a rule and its versions
berth blueprint install <file> --bindings <bindings> [options]  # install blueprint with project bindings
berth blueprint check <file> [options]       # validate blueprint file
berth blueprint compile <file> --project <project> [options]  # print compiled rule YAML
berth blueprint apply <file> --project <project> [options]  # compile and publish blueprint rules
berth factory retry <key>                    # retry failed stage of a work item
berth factory decide <key> <text>            # record decision on a work item
berth factory tell <key> <text>              # message live stage session of work item
berth factory propose <key> <answer>         # propose answer to open plan card
berth factory review-route [options]         # show factory pre-review executor (JSON)
berth tracker search <query> [options]       # search bound tracker issues
berth tracker get <key>                      # get issue and comments
berth tracker create <title> [options]       # create issue
berth tracker comment <key> <body>           # comment on issue (needs mirror comments)
berth tracker label <key> [options]          # add/remove labels (needs mirror labels)
berth tracker link <key> <to> --kind <kind>  # link two issues (parent|blocked-by)
berth tracker bind --tracker <github:owner/repo|gitlab:host/group/project|jira:host/key> [options]  # bind workspace or project tracker
berth tracker unbind [--project <project>]   # remove tracker binding
berth tracker binding [--project <project>]  # show tracker binding
```

## Team

```sh
berth hub serve [options]                   # run the team hub server
berth hub pair <url> <name> [--save]        # register device with hub (prints token)
berth hub approve <url> <id> --admin-token <admin_token> [options]  # approve device or update its role
berth hub devices <url> --admin-token <admin_token>  # list hub devices and roles
berth hub login [url] [options]             # sign in via browser provider
berth hub logout                            # sign out and end hub session
berth hub revoke <url> <id> --admin-token <admin_token>  # revoke device access immediately
berth machines list                         # list machines on each hub
berth machines check                        # show what this machine offers
berth machines team <name> [--off]          # approve or revoke team machine
berth machines rm <name>                    # remove machine from hub
berth machines add <destination> [options]  # install berth over ssh and pair machine
berth store sync                            # fetch Hub Store copies now
berth store clone [dir] [--hub <hub>]       # clone Hub Store with git
berth store credential <action>             # git credential helper (used by git)
berth org propose [--file <file>]           # propose workspace/project map (JSON)
berth org apply <id> [--file <file>]        # apply org proposal (workspaces.manage)
berth definitions check <file>              # validate definition YAML file
berth definitions apply <file>              # validate and publish definition
berth definitions list                      # list definitions from Hub Store copy
berth definitions rm <scope> <name>         # delete definition by scope and name
berth apps new <dir> [--name <name>]        # scaffold a starter App folder
berth apps check <dir>                      # validate App folder and manifest
berth apps publish <dir>                    # validate and publish App to Hub Store
berth apps list                             # list Apps from Hub Store copy
berth apps rm <scope> <name>                # delete App by scope and name
berth apps fork <name>                      # fork default App into personal scope
berth apps rebase <name>                    # rebase forked App onto bundled default
berth access                                # show workspace model access (JSON)
berth access set <scope> <kinds...>         # set allowed model access kinds
berth access account add <name> [options]   # add gateway or service account (secret on stdin)
berth access account rotate <name>          # rotate account secret (stdin)
berth access account rm <name>              # remove model account
berth access usage [options]                # show team account token usage and cost
```

## System

```sh
berth add [path]                          # add a git repo as a project (or berth <dir>)
berth workspace add <name>                # create workspace
berth workspace open <name>               # set default workspace
berth workspace list                      # list workspaces (* marks default)
berth workspace delete <name>             # delete empty workspace
berth workspace rename <name> <new_name>  # rename workspace
berth daemon [--foreground]               # run the daemon
berth daemon stop                         # stop the daemon and all sessions
berth socket                              # ensure daemon runs and print socket path
berth shared-setup sync                   # fetch and apply shared_setup
berth mcp                                 # serve MCP tools over stdio
berth upgrade [--force]                   # install latest release over this binary
```

See also: [configuration](configuration.md), [team hub](team-hub.md), [apps](apps.md), [rules schema](rules.schema.json), [webhook schema](webhook.schema.json), [definition schema](definition.schema.json), [app schema](app.schema.json).
