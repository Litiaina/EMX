# Native relationship picker and preview APIs

15 November 2026 · [Status](origin-status.md) · [Configuration checkpoint](origin-configuration-verification.md)

This checkpoint follows private Origin commit
`1f4cd4866c9421c2bbf6d86ffd8627c0a7d71430`. It completes the existing relationship
picker, selection preview and reverse-link HTTP contracts on PostgreSQL; it does
not complete the application/storage migration or qualify a production release.

## Implementation

- Native, parameter-bound label search with literal wildcard escaping and the
  inherited fifty-item numbered pages.
- Selection and automatic copies reuse the native record-selection rules;
  lookup/rollup previews use current source values and viewer permissions. A
  preview does not create a temporary record, version or activity event.
- Reverse links join current module grants, creator isolation and field scopes
  in SQL **before** pagination. Hidden rows cannot leak through sparse pages or
  cross-module labels.
- Each request rechecks account authority and current module access in a
  repeatable-read transaction. A saved relationship ID, old grant, cursor/page
  number or client-side hidden control is not authorization.
- The mandatory method-specific port gate binds only native handlers. Unported
  sibling methods and file endpoints remain refused, never sent to SQLite.

## Verification

The real PostgreSQL HTTP scenario uses two independent DML-only pools/routers,
synthetic authenticated actors and private data on the designated HDD. It tests
literal `%`, `_` and `!` search, fifty-plus-three option pagination, empty and
invalid selections, automatic scalar copies, lookup previews, multiple-selection
totals, reverse links, field/creator privacy, denied and newly changed grants,
restricted automatic sources, no preview writes and persistence after reopening.
The configured SQLite filename remains absent.

An initial focused scenario passed in 12.37 seconds. The broader reviewed run
passed all seven real PostgreSQL/native-owner/HTTP scenarios in 131.16 seconds,
including separate 100-account identity and 100-actor record scenarios. The
multiple-selection total assertion was added afterward and is checked by the
subsequent focused run, which passes in 8.60 seconds. Ordinary backend regressions
also pass: 273 passed, 0 failed, 10 opt-in tests ignored (59.82 seconds).
The normal non-test application compiles with `cargo check --locked`.
These are development-profile correctness tests, not
100 concurrent graphical users or a full mixed Office/file workload.

Private evidence is retained under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/logs/` using the
`relationships-` prefix. Source is in the canonical Origin checkout; generated
builds, PostgreSQL data, fixtures and caches remain HDD-local. Original MX and N1
source, product artwork and pinned native-client files are unchanged.

## Remaining boundaries

Record trash/version restoration, imports/reports, workflow decisions/queues,
operational books, all native file consumers, notifications/shared workers,
PostgreSQL backup/restore, updater recovery, existing-MX migration and production
installation remain independent unfinished ports. Normal Origin startup and
all whole-workspace/production/release qualification flags remain held. The two
native-owner fixtures retain their recorded N1 executable; this checkpoint does
not claim a newly rebuilt/latest-N1 qualification.
