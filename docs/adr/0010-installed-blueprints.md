# 0010. One harness blueprint serves multiple Projects

- Status: Accepted

## Context

Two installations of a blueprint wrote the same personal rule names. An issue
from one tracker could start work in the other repository.

## Decision

The harness owns the blueprint, role instructions and report contracts. Berth
installs a version, applies each Project's overrides, routes Events and runs
Agents. Each binding identifies a tracker, Workspace, forge and target Project.
The Project supplies its delivery policy and verification requirements.

The hub selects the Project before creating a Work Item. Its intake run records
the rule version. Later Events follow that installation and subagent reports
use the version on the run that started the Agent.

## Consequences

An update can serve new tickets while older tickets finish. The hub retains
earlier continuation rules. A live read of the harness checkout on every
Event would let a plugin update change the transitions of a running ticket.
Separate daemons per Project would duplicate provider and Machine settings.
