# Native PostgreSQL module workflows

15 November 2026 · [Current status](origin-status.md) · [Lifecycle checkpoint](origin-lifecycle-verification.md)

This private development checkpoint follows Origin commit
`832cd96b3f1ffe04812706fbcef1344beba64e58`. It ports existing CRM/ERP/accounting
process decisions and work queues, not new business behavior. It is not completion
of the database/storage swap or qualification for production use.

## Authority and transaction boundary

Each action rechecks the current authenticated account, active module, account/role
grants, record visibility, creator/reviewer policy and required fields. The action
must match the current record, process configuration and workflow revisions.
Configuration/stage identities retain the already-ported validation rules.

The owning record lock coordinates decisions with value edits and recoverable
Trash across independent application pools. There is no global workflow writer.
The decision, exact immutable record snapshot, workflow position, history,
payload-bound operation receipt and authorized recipient notification intents
commit or roll back together. Native foreign keys bind historical decisions to
their exact record/revision snapshot and saved configuration revision. Database
triggers refuse mutation of snapshots and decision history through runtime DML.

An exact repeated request returns the original event without another decision or
notification intent. Reusing that operation ID with a different payload conflicts.
Read paths never persist a workflow restart: an intervening record edit derives
the configured restart/changed state without mutating it.

Queues and history retain 40-entry pages with one lookahead. Search, account and
creator visibility, actionable filters and stage predicates apply before the page
limit. Stage totals share the same snapshot/predicates but exclude the cursor;
later pages do not silently shrink the full filtered count. Search values are
bound literal substrings, not interpolated SQL or wildcard expressions.
Queue cards share the loaded process configuration and permissions, and fetch
missing required values for the whole bounded page in one query. They do not
re-read configuration/authorization separately for every card/action. Tests
compare a batched card with standalone status and exercise twenty concurrent
40-card windows with totals.

## Verification scope

The first real PostgreSQL scenario passed in 19.49 seconds. It uses two HTTP
routers and two DML-only pools against an isolated database, and exercises all
three existing process kinds. Twelve simultaneous identical submissions per
kind produce exactly one event. Twenty different operation IDs competing for
the same expected revision permit exactly one decision. One hundred simultaneous
decisions on independent records completed in 1.477 seconds in that initial run.
These are synthetic requests from fixture accounts, **not 100 distinct users or
whole-workspace capacity qualification**.

The hardened scenario additionally checks forced final-publication failure and
rollback of snapshots/history/receipts/pending notifications; safe retry of that
same operation after removing the injected fault; 47-entry history pagination;
and ten unslept edit-versus-decision races. It also covers zero/false required
values, missing requirements/notes, reviewer separation, stale decisions after
edits, disabled-process history, stage counts across pages, creator isolation,
grant revocation with existing tokens, and persistence after reopening pools.

Builds, runtime databases, caches, logs and fixture data stay on the mounted HDD.
Private evidence uses the `workflow-` prefix under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/logs/`.

The final optimized checkpoint passes all nine real PostgreSQL/native suites
(192.70 seconds), 273 ordinary backend tests (12 gated tests ignored; 59.61
seconds), 409 frontend tests across 66 files, and 12 setup tests (22.002 seconds).
In that final synthetic workflow scenario, 100 independent concurrent decisions
completed in 904 ms and twenty concurrent forty-card windows with totals in
727 ms. These observations do not establish general latency or capacity guarantees.
The forced-failure and edit-race assertions pass in the same final scenario.

The development executable SHA-256 is
`29e007cbdc40d5bb0ca84d758778828196eb0be05a480d6c9c78c8a18ee19614`.
The final CLI/source audit checks all release/startup gates, original configuration/
database sentinels, credential redaction, private-file guards, 21 documentation
link files and the unchanged 31-file pinned N1 client. The two native owners use
the retained staged N1 executable from the prior checkpoint, not a newly rebuilt
or latest-engine qualification claim. Fresh isolated setup exercises all three
components and interruption/replay; it leaves its services stopped and does not
qualify production installation.

## Still held

Queued recipient intents are durable pending work, **not a delivery guarantee**.
The shared notification/live-event consumer, presence and replaceable worker
ownership require their own native integration. File requirements remain missing
while native attachment consumers are held; these tests contain no attachments.
Operational books, imports/reports, Drive/Collaboration/Office, PostgreSQL backup/
restore, updater cutover, existing-MX migration and production installation still
require implementation and qualification. Normal server startup, releases and
whole-workspace/multi-instance qualification remain held. Original MX and N1
source are not modified by this checkpoint.
