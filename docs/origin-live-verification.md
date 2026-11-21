# Shared live delivery verification

Development component evidence, 2026-11-15. This is not a completed Origin
migration, a production release, a browser/OS notification pass or a
whole-workspace capacity claim.

## Implemented boundary

PostgreSQL owns one-time WebSocket tickets, account authority, connection leases,
presence and the durable event log. A bounded publisher assigns delivery positions
after business transactions commit, so an earlier event ID that commits late is
not skipped. Publishing, cursor advancement and pending-job retirement are atomic.

Each application database instance uses a PostgreSQL listener for scoped wake-ups,
with authoritative catch-up after reconnect and a five-second safety poll. Wake-ups
contain no event bodies and are not authorization. Current account/module/record/
field permissions filter replay before paging. Private inbox messages are hydrated
through current inbox authorization, not broadcast to other accounts. A read
receipt suppresses an already-read desktop-alert replay.

Read snapshots do not take write-style account/relationship row locks. Mutation
admission still retains its authority and linked-target locks. Socket backpressure,
incoming message sizes, replay pages, heartbeat deadlines and reconnect grace are
bounded. Slow/disconnected clients do not own a database transaction.

## Retained evidence

Evidence root (mounted test HDD):

`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf`

`logs/live-integration-04.log` passed the real PostgreSQL/HTTP/WebSocket scenario
in **32.43 seconds**; its Node phase took **25,631 ms**. The retained reviewed
test executable is `artifacts/live-reviewed.uNHmg3/mx-origin-tests`, SHA-256:

`80e0de39e4948c7e9a8820ba580043e89bf00c22e6088a57a150777b209f46f1`

The scenario uses **100 distinct database accounts and real native WebSockets**
through two HTTP routers and independent DML-only PostgreSQL pools in **one Rust
process**. Fixture-signed sessions are used here; password/login concurrency is
covered separately. It checks cross-router publication, private delivery,
deduplication, read receipts, reconnect replay, permission changes, ticket
one-time consumption and revoked-session disconnection. It also checks the
late-commit ordering boundary directly.

The first two retained runs failed the unchanged 15-second notice-delivery
deadline. Their failures led to scoped listener wake-ups, read-only authorization
snapshots and recipient eligibility filtering before paging. The third run passed
delivery but caught a harness expectation of HTTP 200 for the existing HTTP 204
read-receipt contract; the harness was corrected. Failed logs remain available.

A subsequent broad run (`logs/live-readonly-final-postgres-01.log`) passed this
live scenario and 11 other suites but failed relationship preview because a
helper still took a mutation-only target lock. The helper was split into preview
and mutation paths; the focused configuration/relationship regression then
passed (`logs/read-snapshots-configuration-01.log`). These results must not be
represented as one all-green final run of the latest tree.

The later frozen executable identified in [asset verification](origin-assets-verification.md)
passed all **15** integration suites in one sequential run
(`logs/native-assets-full-postgres-01.log`). Its 100-socket scenario completed
the Node phase in **25,447 ms**, with the same stated one-process/browser limits.

## Still required

Separate OS-process application instances, real browser background/OS delivery,
Collaboration membership and file workflows, restart/fault qualification and the
full mixed-user workload remain required. The component pass does not open the
normal-server, production, release or warning-free push gates. Later local changes
must be tested again; the executable hash above identifies historical component
evidence, not every subsequent working-tree edit.
