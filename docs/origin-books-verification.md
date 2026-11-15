# Native PostgreSQL operational books

15 November 2026 · [Current status](origin-status.md) · [Workflow checkpoint](origin-workflows-verification.md)

This private development checkpoint follows Origin commit
`a087ce2ecfe77438f773631a09ccbd4c5651ff04`. It ports the existing opt-in accounting
and inventory books without adding business features or changing original MX.
It is not completion of the database/storage migration or production qualification.

## Preserved behavior and native authority

New modules remain unconfigured: no accounts, items, balances, process or business
records are automatically created. Configuration revisions, whole-book operator
levels and module Read/Edit/Reports grants are checked on the server. Only module
configurators can change settings or create accounts/items. Amounts use the same
exact decimal-string parser and scaled integers as original MX; there is no float,
rounding, exponential notation or silent truncation.

Journal posting locks accounts in stable UID order and updates both balances,
immutable lines/header, audit and operation receipt in one transaction. A journal
must balance and remain within the supported exact-integer range. Reversal locks
its original header and appends a compensation exactly once; it never edits the
original evidence. Currency/precision cannot reinterpret already-posted amounts,
and a closed accounting period cannot move backwards.

Stock mutations lock their item, then any existing reservation, in a consistent
order. Concurrent requests cannot reserve/issue the same available units twice.
Reservation identity/quantity and completed decisions are immutable. Consumption
and release commit with balances, stock evidence, audit and receipt. Disabling
inventory retains historical reads and permits release of an old hold, not
consumption or new movements.

Source records are currently authorized and locked before posting, checked against
the supplied revision and optional completed approval stage, and captured in an
exact immutable snapshot. Subsequent edits invalidate old approval. Native foreign
keys bind source/snapshot/revision and prevent cross-module account/item ownership.
Whole-book access does not expose a restricted source record/snapshot pointer.

Database triggers reject mutation/deletion of evidence and late additions to a
published journal. A deferred native constraint refuses an empty, unbalanced or
oversized journal at commit. Per-book/per-kind counters retain their lock through
commit: a higher visible pagination sequence cannot overtake an uncommitted lower
one. This is not a global application writer queue. Reads remain bounded to 40
entries plus lookahead and never persist accounting or inventory changes.

Exact operation receipts preserve original reconciliation semantics: a current
authenticated actor may retrieve only their own previously committed receipt even
after book settings/module grants change. That does not authorize a new posting
or expose book contents. A changed payload with that same identity conflicts.

## Verification

The initial real PostgreSQL HTTP scenario passed in 15.20 seconds using two
independent DML-only pools and HTTP routers. It checks exact balances/overflow,
precision/input rejection, duplicate account codes, twelve exact simultaneous
retries, competing reversals, 100 overlapping journal posts, 100 competing stock
reservations for ten available units, competing releases, consumption and release
after disablement. It also checks immutable evidence, a deferred invalid-journal
commit, period/precision safeguards, approval-bound source snapshots, creator
privacy, revoked permissions, scoped reconciliation and pool reopening.

The reviewed scenario additionally refuses unknown journal accounts and late
post-publication lines, and holds a publication counter while a second pool waits;
rollback permits reuse without allowing a higher sequence to overtake it. A forced
failure at final event publication rolls back balances, headers/lines, audit,
receipts and counters together; retrying that exact request succeeds once.

These are synthetic concurrent requests from fixture accounts, **not 100 distinct
users, mixed full-workspace qualification, or an accounting-standard certification**.
Private evidence uses the `books-` prefix under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/logs/`. All generated
build/cache/fixture/database/temp data stay on the mounted HDD.

The reviewed checkpoint passes all ten real PostgreSQL/native integration suites
(237.26 seconds), 273 ordinary backend tests (13 gated tests ignored; 55.94
seconds), 409 frontend tests across 66 files and 12 setup tests (54.908 seconds).
The latter tests replay fresh isolated three-component preparation after
interruption, preserve sentinel data and verify runtime DML-only permissions;
they are not production installer qualification. The final synthetic book phase
completed its 100 overlapping journal posts in 3.230 seconds, without establishing
a general latency guarantee or whole-workspace capacity claim.

The verified development executable SHA-256 is
`ff5d070d390d3b6ff944262f8cb7cdf9b620e67748aa8f7c3adf807fa4891617`.
The private audit checks current port/status flags, 22 documentation link files,
credential redaction, private-file/sentinel safeguards, original logo/history,
the unchanged original MX/N1 worktrees and 31 pinned native-client files. Native
owner tests use the retained staged N1 executable already identified in the
preceding reports, not a newly rebuilt/latest-engine qualification claim.

## Still held

Record snapshots currently contain values only; native file consumers and their
retained LINK references are not integrated. File-bearing lifecycle/imports,
reports, Drive/Collaboration/Office, shared notification/live-event delivery,
PostgreSQL backup/restore, updater cutover, existing-MX migration and production
installation still require implementation and qualification. Multiple application
pools in a component test do not qualify stateless operation or general capacity.
Normal startup and all production, migration, multi-instance and release flags
remain held. Original MX and N1 source remain unchanged.
