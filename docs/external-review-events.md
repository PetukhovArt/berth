# External review events

Berth can relay an external pre-review request written by Jig from an
allowlisted candidate worktree. There is no model or vendor in its contract.
The relay wakes an MCP Events subscriber with a signed webhook. The subscriber
claims the review and returns an Ed25519-signed report through Jig. The
coordinator's event-based wait resumes after the receipt changes and only
verification of the pinned request, base, and HEAD admits a clean result.

## Start a private relay

Run this on the same host as the isolated Berth coordinator and linked
worktrees, with a trusted Git and Node 22 or newer:

    node apps/review-events/server.mjs /absolute/private/review-service.json

The service listens on 127.0.0.1 only. Use a separate authenticated TLS gateway
if a remote MCP client needs to reach it. The gateway must authenticate the
user, map identity to a configured principal, and supply that principal's
backend credential. Do not expose the Berth desktop, daemon, Git worktrees,
or backend tokens. Dot is not installed or subscribed by running this command.
A remote deployment and authorized plugin connection are separate steps.

Example fields for the private configuration:

    {
      "port": 4359,
      "stateDir": "/private/review-relay",
      "gitBin": "/usr/bin/git",
      "jigBin": "/private/jig/bin/jig.mjs",
      "berthBin": "/private/berth/bin/berth",
      "berthDataDir": "/private/berth-pilot",
      "allowedCallbackHosts": ["operator-approved.example"],
      "tokenHashes": {"review-principal": "<sha256 of a distinct random backend bearer token>"},
      "scopes": [{"principal": "review-principal", "projectId": "fixture/berth", "reviewerId": "reviewer-a"}],
      "worktrees": [{"projectId": "fixture/berth", "reviewerId": "reviewer-a", "worktree": "/private/fixture-candidate"}]
    }

Keep the state directory private to the relay account. On Windows protect it
with the account ACL. The subscription state contains callback signing secrets.
Only allowlist operator-controlled Git metadata and local Git configuration.
The relay pins the Git executable and disallows lazy fetching and prompts. Git
status can still use filters configured by the operator in the local repository.
The publisher receipt directory contains only event IDs. Use one relay process
per state directory. Callback hosts are matched exactly, require HTTPS and a
public IPv4 destination, and are re-resolved for each delivery. Redirects and
private network destinations are not followed. Confirm the real callback
hostname in the authorized plugin environment before enabling it.

## Subscribe and handle a request

Connect the authenticated endpoint at /mcp. It advertises review.requested,
with required projectId and reviewerId filters. A client creates or renews a
webhook subscription with events/subscribe and removes it with
events/unsubscribe. The callback must echo the signed verification challenge.
Other external runtimes may use the same event contract; the relay does not
choose a model. Lite and Full share the assigned reviewer and result format.

The webhook contains only eventId, timestamp, and the request, project, run,
reviewer, base SHA and head SHA identifiers. When it arrives, use review_read,
review_claim and review_complete with that project, reviewer, coordinator and
request ID. The webhook never contains repository contents, a claim, signing
credentials or the report. The webhook acknowledgment is not an approval.
Jig verifies the separate Ed25519 report and makes another review necessary
when the candidate changes.

A project and reviewer pair has one active callback in this pilot. To move it
to another callback, unsubscribe the old one first. A transient delivery error
retries only that event, with a bounded delay, the same event ID and a fresh
signature timestamp. HTTP 410 removes the subscription; HTTP 413 prevents
resending that event to the same subscription. A rejected webhook does not
approve, answer or close the review request.

The relay subscribes to OS notifications before a startup catch-up. A verified
new or renewed subscription triggers another catch-up after the subscription
response. Unacknowledged writes remain durable; a reconnect, a new queue event
or a restart can retry the same event ID. There is no scheduled scan or polling of
review state. If a webhook was acknowledged but the reviewer never claimed the request,
inspect the pending run instead of treating acknowledgment as a verdict. The
pilot requires an explicitly allowlisted worktree; it does not automatically add
projects or modify the shared Hub.

## Verify the relay

Run node --test 'crates/berth/tests/review-events-*.test.mjs'. For the real CLI
fixture, set JIG_TEST_ENTRYPOINT and BERTH_TEST_BIN to the reviewed local
executables. A test receiver is not a registered Dot plugin: confirm the actual
private subscription, one wake, the signed report, and continuation in an
isolated factory before enabling it for real work.
