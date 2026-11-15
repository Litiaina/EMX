# Native PostgreSQL record lifecycle

15 November 2026 · [Status](origin-status.md) · [Previous relationship checkpoint](origin-relationships-verification.md)

This checkpoint follows private Origin commit
`dbef1e122c65ea1e595ab452cc56b576c809dd79`. It ports existing recoverable record
Trash, administrator restoration and historical **value** restoration to native
PostgreSQL. It is not the completed storage/database migration or production
release qualification. Original MX and N1 source remain unchanged.

## Transaction and concurrency boundaries

Trash takes a strong lock on its record before inspecting incoming relationships.
New selections pin their target with a compatible reader/key-share lock through
publication. Consequently, concurrent selection and Trash cannot both acknowledge
a dangling active relationship. Native database triggers supplement application
checks for active incoming links and restoration order.

Trash never deletes record values, unique-value ownership, history or N1 references.
Administrator restoration checks linked targets and writes its revision, complete
cell-revision boundary, history and pending event in the same transaction. Empty
and archived fields participate: a draft from before Trash/restoration must not
silently save through a formerly empty cell.

Value-version restoration rechecks current account/module/creator/field access,
validates active links and current configured form rules, and rebuilds uniqueness
transactionally. A conflict rolls back deletion of old cells, replacements,
revisions, history and pending events together. Auto-fill previews do not rewrite
the selected historical values. Historical snapshots with file references remain
explicitly refused until native file consumers are integrated.

The seventh explicit migration adds native lifecycle guards and a Trash index.
It does not reset data, delete a storage object or activate any file route. Existing
HTTP paths and response shapes are retained. Self-references remain recoverable
when the owning record itself is restored; they are not mistaken for an external
trashed target.

## Verification

An initial real PostgreSQL HTTP scenario passes in 10.91 seconds using two
independent DML-only pools and loopback routers. It checks:

- An active child prevents target deletion; native DML cannot bypass that guard.
- Recoverable Trash preserves displayed values/history and unique ownership.
- A child cannot be restored before its trashed parent; restoring in the correct
  order preserves the original relationship.
- Stale edits to previously empty cells fail after both Trash/restoration and a
  historical value restore.
- Historical uniqueness conflicts roll back, and resolving the conflicting value
  permits restoration without replacing another record.
- Changed form rules reject an invalid historical version with an inspectable
  conflict; ordinary readers cannot restore versions or use administrator Trash.
- A self-linked record can be trashed/restored without losing its self-reference.
- Ten cross-instance selection-versus-Trash races admit only one valid outcome:
  either deletion succeeds and selection is rejected, or publication succeeds and
  deletion conflicts. No injected sleeps or relaxed application deadlines are used.
- Native state and current authenticated access survive closing/reopening pools;
  the configured SQLite filename remains absent.

Private evidence is retained under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/logs/` with the
`lifecycle-` prefix. Builds, PostgreSQL data, native owner fixtures, caches and
temporary data remain on the designated mounted HDD. The retained two-owner N1
executable is unchanged from earlier reports, not a newly rebuilt engine claim.

The reviewed checkpoint also passes all eight real PostgreSQL/native integration
suites (132.05 seconds), 273 ordinary backend tests (11 explicitly gated tests
ignored), 409 frontend tests across 66 files, and 12 setup tests (24.625 seconds).
The setup exercise replays isolated three-component preparation after interruption,
checks DML-only runtime authentication/DDL denial, and preserves sentinels; it is
not production installer qualification. The final private audit checks startup and
release gates, secret redaction, configuration-file safeguards, documentation links,
vendored native protocol files, and unchanged original MX/N1 source.

The verified development binary SHA-256 is
`d53142944ee1c8775e32156689b7e21e72d2f82e765f07b1737552dc2a3ed054`.
These are bounded component tests, not a claim that the entire migrated workspace
or a production 100-user workload is qualified.

## Unfinished whole-application gates

The currently active record subset has no native attachment metadata consumers;
Trash file counts and history file arrays are not full file-restoration coverage.
Those routes stay gated and file-bearing version restoration refuses explicitly.
Imports/reports, workflow decisions/queues, operational books, Drive/Collaboration/
Office, notifications/shared workers, PostgreSQL backup/restore, updater cutover,
existing-MX migration and production installation still require implementation
and qualification. SQLite remains compiled for inherited unported components, not
as a fallback for these native APIs. Normal startup and all whole-workspace,
production, migration and release qualification flags remain false.
