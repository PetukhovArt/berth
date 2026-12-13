# Private review event source

Configure explicit scopes with `projectId` (for example `group/project`),
`reviewerId` as configured in Jig, and an absolute linked `worktree` path.
Use a private absolute `receipts` directory outside the watched worktrees.
The source checkout is not accepted. The local Git metadata and receipt
storage must be controlled by the trusted host.

Use `createPublisher({ scopes, store, deliver, deliverCompletion, gitBin, onError })`
with `createReceiptStore(receipts)`. Await `start()` to install OS watches
and catch up existing durable requests. Await `stop()` to stop watching.
The transport's `deliver(event)` resolves only after acknowledgment;
after a subscription is committed or a connection is restored, call
`notifySubscriberReady()`. No polling or network transport is included.
Delivery can repeat after a crash between acknowledgment and its local
receipt; consumers deduplicate by `eventId`.

The envelope contains IDs, base/head and timestamp, not a local path,
claim token, report or source code. An optional local `review.completed`
only signals that the response record landed; continuation must still
validate the request, exact base/HEAD, coordinator, reviewer, claim and
signature through Jig. The event grants no access to the repository.

Run with `node --test crates/berth/tests/review-events-publisher.test.mjs`.
Set `JIG_TEST_ENTRYPOINT` to an authorized absolute Jig `bin/jig.mjs`
to include the end-to-end request, claim and signed completion fixture.
