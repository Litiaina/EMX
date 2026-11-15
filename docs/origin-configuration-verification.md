# Native module, field and presentation/process configuration

15 November 2026 · [Status](origin-status.md) · [Prior record checkpoint](origin-records-verification.md)

This is an incremental backend port after private commit
`db910b06bfba57c059347363a79e9c84b0601cee`, not a release or the completed
PostgreSQL/N1 workspace migration. Original MX and N1 source are unchanged.

## Scope and preserved contracts

Native PostgreSQL handlers replace inherited HTTP handlers for module updates,
role permissions and record visibility; field updates, safe Text → Long text
conversion, system-field display settings and non-file archive checks; optional
module workspace layouts and process configuration. Public routes, payloads,
business definitions and stage identities retain the original MX contracts.

The sixth explicit migration adds blank layout/process configuration tables and
their immutable histories. Operational book settings have a separate table;
book commands are not activated by this migration. No CRM template, starter
module, workflow or business data is silently created.

Structural writes share the schema-only exclusion boundary with record writers.
The changed definition, uniqueness rebuild/formula backfill, revisions and pending
event commit or roll back together. Ordinary unrelated record saves do not take
an exclusive global writer lock. Configuration saves use their inherited revision
checks; no stale browser draft may replace another administrator's saved layout
or process. Runtime DML cannot update/delete configuration-history rows.

Validation and named cross-field dependencies are extracted into database-free
functions shared with inherited regression tests. No scratch SQLite database,
SQL translator, compatibility store or fallback connection is used by the port.

Archiving an attachment field remains explicitly unavailable until file-reference
and storage-layout consumers are ported. The implementation does not fake a
zero-file count. The regular server remains held, so there is no production path
that can insert file/storage-layout dependencies without their checks.

## Verified scenarios

The isolated HTTP scenario uses two independent PostgreSQL DML pools and loopback
routers on the designated HDD. It checks:

- In-place datatype widening retains record bytes; unsupported/stale conversions
  fail without changing the field.
- Enabling uniqueness over duplicate stored values returns a conflict and rolls
  back; a corrected dataset admits the index, rejects later duplicates, and can
  disable the index without deleting saved values.
- Formula changes backfill existing values; an invalid calculation rolls back
  both the definition and changed data.
- Archived field keys remain reserved, reactivation restores saved values, and
  formulas, cross-module display fields, stored links, layouts and process
  requirements produce named blockers rather than an opaque constraint error.
- Relationship cardinality changes with stored selections and module deactivation
  that would strand another module fail atomically.
- Boards require an enabled process; enabling a process over existing records
  requires explicit confirmation; stable stage identities cannot be reinterpreted.
- Twelve same-revision layout writers and twelve process writers produce one
  winner each, across both pools. History rows are immutable to runtime DML.
- Ordinary readers cannot edit definitions/layouts/processes; administration-only
  impact counts are not disclosed to those readers.
- Module identity/position/appearance/privacy/role settings and saved configurations
  survive closing both pools and reopening with the actual authenticated token.
- The inherited SQLite filename is never created. Unported sibling methods remain
  refused instead of accidentally activating inherited code at the same URL.

The initial focused scenario passed in 6.30 seconds before the additional reader
authorization cases were added. Broader reviewed reruns include those cases.
All generated PostgreSQL data, native test owners, build/cache/temp files and
evidence stay under the mounted `/mnt/HDD1TB001`; no host service or production
database is used. The two N1 fixtures use the same retained executable documented
in the prior record report, not a new claim about the latest N1 engine.

## Evidence and limits

Private logs are retained under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/logs/` with the
`configuration-` prefix. An early compile caught a stale variable name while
extracting the dependency checker; it was corrected before runtime verification
or committing the port. Failed attempts remain alongside reviewed runs.
The first broader rerun also caught a historical test still expecting module PUT
to be held. The native update correctly returned 200; the explicit refusal test
now targets the still-unported DELETE sibling on that URL instead. This does not
weaken the new native update/dependency tests.

Reviewed backend reruns pass all seven real PostgreSQL/native-owner/HTTP scenarios
(187.97 seconds) and all 273 ordinary backend regressions (61.84 seconds;
10 explicitly opt-in tests ignored). The seven-scenario run includes the actual
100-account identity and 100-actor record scenarios, not just mocked repositories.
Its early phases overlapped the development executable link on the same HDD;
retain these observations as correctness checks, not capacity benchmarks.

Fresh three-component preparation passes all twelve checks (24.595 seconds),
including interrupted preparation/replay and runtime DDL denial. Its private
fixture is `/mnt/HDD1TB001/mx-origin-tests/setup-configuration-20261115.hsaUXV`.
The CLI/private-file/source/vendor/docs audit also passes, preserving original MX,
N1, branding and all 31 pinned public-client files. The reviewed development
executable SHA-256 is
`3cde17c38b513503aa84fca05e4fbff9cdb74814c4bb899afd9f9204b4f226ab`.
The unchanged frontend regressions were rerun: 409 tests across 66 files pass
(2.39 seconds). This is not a replacement for the still-required full Origin
browser/file/workflow qualification.

Workflow **configuration** is not workflow decisions/queues, operational books or
notification delivery. Record lifecycle/import/report work, native file consumers,
shared multi-instance delivery/workers, PostgreSQL backup/restore, updater cutover,
existing-MX migration and the production installer remain separate unfinished
ports and qualification gates. SQLite still compiles only for inherited unported
components; it is not an alternative backend for the listed native handlers.

All whole-workspace, migration, production and release qualification flags remain
false. Nothing in this report authorizes a release tag, production activation or
repository visibility change.
