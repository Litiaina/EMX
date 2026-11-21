# Native PostgreSQL notification inbox

15 November 2026 · [Status](origin-status.md) · [Compiler/push gate](origin-compiler-quality.md)

Private, uncommitted development after Origin `66d2d36`. This is a notification
backend port, not completion of the database/storage swap or a release candidate.

## Implemented and verified

Migration 10 adds account-private inboxes/read watermarks and restartable delivery
jobs. Jobs are queued in the originating record/workflow transaction, including
pending events from earlier development data. Workers use transaction-owned row
locks with `SKIP LOCKED` rather than process-local work ownership. Each batch
examines at most 64 accounts, and inbox inserts, deduplication, pending shared
invalidations and job progress commit together. Cancellation or failure rolls
them back together. Failed work is retained with backoff so a malformed job
cannot permanently block unrelated healthy work.

Read/role/account grants, creator-only record rules and restricted attachment
fields filter inbox rows **before** paging and unread counts. Delivery also
checks current preferences. Existing record-activity deduplication windows and
the HTTP response/query shapes are preserved. One account cannot acknowledge
another account's notice. Per-account delivery watermarks are commit-ordered,
including after a backwards clock correction; future delivery cannot be hidden
by an earlier read-all receipt.

The native HTTP/database scenario passes with two independent DML-only pools,
12 competing delivery tasks, a 130-recipient fan-out across multiple bounded
batches and repository replacement after its first committed batch. It also
tests a forced final-event failure and complete rollback, exact deduplication,
muted preferences, immediate grant/creator privacy changes, inbox catch-up,
read-all isolation, retained poisoned work followed by successful healthy work,
and account deletion with retained notification/source relationships.

All **11** PostgreSQL/native integration suites passed in **217.67 seconds**.
The concurrent record/account/book/workflow scenarios are component checks;
they are not a mixed, browser-driven full-workspace capacity certification.
Evidence is retained on the mounted HDD under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/logs/inbox-hardened-postgres.log`.
The earlier single-scenario pass and subsequent expanded verification remain
separate logs. An intermediate compile failure is retained and corrected, not
counted as a passing attempt.

## Still held

`notification.created` currently records a durable invalidation, not proof of a
shared WebSocket delivery or a displayed OS alert. The future live consumer must
authorize and load the current notification before producing the existing
frontend notification envelope; it must not send an internal invalidation as if
it were that full envelope. Shared live replay, presence, calls, Collaboration
membership/file delivery, browser-focus behavior and mixed-user testing still
need integration/qualification. Channel notices are denied until their native
membership checks are integrated.

Unported file consumers, Drive/Office, imports/reports, PostgreSQL backup/restore,
updater cutover, existing-MX migration and the production installer remain held.
The compiler/push gate still fails on unconnected runtime code; this report is
not a zero-warning claim. No blanket warning allowances were added and no
warnings are hidden. Original MX/N1 source and production services are unchanged.
No commit, push, tag, release or repository-publication change is authorized by
these test results alone.
