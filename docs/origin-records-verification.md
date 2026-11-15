# Native PostgreSQL field and record-data port

15 November 2026 · [Status](origin-status.md) · [Earlier workspace subset](origin-workspace-verification.md)

This checkpoint continues the backend replacement from private Origin commit
`2222657399443d498640474d791ba70bdefba7f7`. It is not a release, a completed
storage/database migration, or permission to deploy the partial application.
Original MX and N1 source remain unchanged.

## Implemented scope

The explicit fifth PostgreSQL migration adds native field definitions, schema
revisions, empty system-field configuration, records/cells, field revisions,
links, unique-value admission, auto-number sequences, history and client-operation
receipts. Composite foreign keys prevent a value belonging to a field in another
module. Archived fields retain their public keys. No starter module or business
fields are inserted. Existing database upgrades remain explicit and checksummed;
runtime DML credentials cannot apply migrations.

The ported HTTP subset covers:

- Field creation, schema reads and ordering, using the existing pure configuration,
  form-rule, privacy, relationship and formula validators. Formula creation
  recalculates existing records in bounded pages; definition, cell/revision changes
  and the schema event commit together or roll back together.
- Record creation, reads, full replacement and partial saves. Explicit operation
  identities bind actor, module and payload; replay returns the original resource
  without creating a second record, history entry or activity event.
- Native unique admission under concurrent saves, transactional auto numbers,
  per-cell conflicts including cleared values, independent stale-field merges,
  stale-controller conflicts, and revision-checked full replacement.
- Same-transaction history snapshots and pending activity events, plus scoped
  history list/detail reads. Unported history restoration remains blocked.
- Current record/field permissions, creator-only modules, restricted field/formula
  redaction and safe linked labels, auto-fill, lookups and incoming totals/filters.
- Numbered pages and query-bound keyset windows, literal search/filter patterns,
  configured column summaries and current authorization on each request.

Structural mutations use one schema-only advisory lock. Record mutations share
that lock and lock their own records/cells/sequences; there is no global FIFO
writer for unrelated record saves. This is not proof of unlimited throughput:
configured pool, lock and statement deadlines still apply.

The router allowlist distinguishes HTTP methods. A ported GET must not activate
an inherited SQLite DELETE or history-restore POST at the same path. Normal
server startup remains separately held.

## Test design and limits

Tests use real PostgreSQL 17.11 on the mounted `/mnt/HDD1TB001` XFS HDD, private
Unix sockets, synchronous commits, fsync and full-page writes. Two independent
eight-connection DML-only pools serve two loopback Axum routers. All generated
accounts, passwords, databases, member roots, caches and artifacts are synthetic
and HDD-local; production data and host services are not inputs.

The schema scenario checks blank defaults, concurrent creation/ordering, same-key
races including archived ownership, invalid types/references, linked configuration,
existing-record formula backfill and atomic rollback of an invalid calculation.

The record scenario verifies payload-bound replay and concurrent replay, failed
unique-save rollback, disjoint-field saves, same/cleared-cell conflicts, full
replacement revision checks, formula changes, linked labels/lookups/totals and
filtered totals, private fields in current/history/search responses, query-bound
cursors, grant/active-state checks and creator isolation. Twenty same-cell writers
yield one success; twenty competing unique values yield one creation.

One phase creates records concurrently for 100 distinct authenticated API actors
across both routers. Fixture actors share a synthetic password hash and receive
normal signed tokens; the separately rerun identity suite exercises 100 actual
account creations/password logins. This record phase is not 100 graphical users,
100 Office editors or a complete mixed storage/notification workload. Timings are
development-profile observations, not a hardware-independent service guarantee.

Both HTTP scenarios assert that the configured inherited SQLite file was never
created. The earlier PostgreSQL identity/schema-upgrade tests and federation/native
N1 tests are rerun separately from ordinary regressions. The N1 fixtures use the
retained executable `b08686c7…1952341eddc5`, not a freshly rebuilt current N1;
their independent 1+0 pools share one physical disk. No HA, disk redundancy,
latest-N1, physical-power-cut or complete recovery qualification is implied.

## Retained failures

- Initial parallel disposable database creation exceeded the ten-second statement
  limit while the disk-heavy inherited regression suite was running. These failures
  occurred before record writes. Integration/fixture creation is now run separately
  from that disk-intensive suite, without relaxing application request deadlines.
- An early HTTP fixture used `/schema/fields` instead of the inherited module
  creation endpoint `/fields`. The fixture and method-specific port gate now use
  the existing client contract. No new public endpoint was invented to hide it.
- A compile caught a domain helper still restricted to its old module. Its pure
  validation function is now crate-visible; no SQLite connection is used to adapt it.

Failed attempts remain in the private evidence alongside passing reruns, not
counted as successes or deleted to make the report look clean.

## Reviewed results

The final record-port checkpoint passed the following independent runs:

| Check | Result |
| --- | --- |
| Real PostgreSQL HTTP, migration and two-owner native suites | 6 passed, 0 failed; 140.13 s |
| Ordinary backend regressions | 273 passed, 0 failed, 9 opt-in tests ignored; 56.76 s |
| Frontend regressions | 409 passed across 66 files; 6.42 s |
| Fresh three-component preparation and safety/replay checks | 12 passed; 24.235 s |
| CLI/private-file/source/vendor/documentation audit | Passed; production flags remain false |

The 100-actor record-creation phase completed in 13.625 s on this development
fixture. The independent identity scenario completed in 60.620 s and the
federation metadata scenario in 10.049 s. These timings cover different work and
must not be combined into a mixed-workspace throughput claim.

The reviewed development executable SHA-256 was
`7ac76af1ba7bc2bc5092b6372ffc1340427c0577ab19cdc4dfb4e54aed594037`.
The fresh setup evidence is separately retained at
`/mnt/HDD1TB001/mx-origin-tests/setup-records-20261115.1Q88XF`.

## Evidence and remaining integration

Private evidence is retained under:
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/`.
Key runs use the `records-reviewed-*` log prefix. Earlier `records-*-first`,
`records-schema-http-second` and compile logs retain intermediate failures.
Never commit fixtures, database files, credentials, executable artifacts or logs.

The complete field update/archive dependency path, record trash/version restore,
imports/reports, file attachments, Drive, Collaboration, Office, notifications,
shared event delivery/workers, backup/restore, updater cutover, existing-MX data
migration and production all-three-component installer still require ports and
qualification. Record file/history payloads currently contain no native file
references because those consumers remain disabled. SQLite still compiles for
unported inherited code; it is not a selectable fallback for these APIs.

All production, full-workspace, federation/multi-instance, migration and first-
deployment qualification flags remain false. No release tag or package is made.
