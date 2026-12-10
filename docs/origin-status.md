# EMX implementation status

[Documentation](README.md) · [Qualification gates](origin-qualification.md)

**Status: private development, unreleased. Target version: 1.0.0.**
No RC.1 or stable EMX release has been approved or published.
See the [foundation verification report](origin-foundation-verification.md) for
actual results and failures; it does not close the workspace qualification gates.
The newer [PostgreSQL/setup verification](origin-postgres-verification.md) records
the real database, two native owners and automated preparation checks separately.
The [native workspace checkpoint](origin-native-workspace-verification.md)
records the latest-engine regression, fault reruns, compiler checks and scoped
100-user component phases without claiming a complete-workspace pass.

## Implemented foundation

- Independent source checkout and origin remote: `Litiaina/EMX`.
- Full original MX ancestry from `0899dcedaa26ab8990f4c4a228aa574e45181194`.
  Original release tags/notes are historical provenance.
- Executable/package `litiaina-mx-origin`, independent configuration/secrets names,
  EMX branding defaults, authentication-storage keys and update product/feed.
- Pinned N1 public native client/contract at
  `81a6cf6e93b7cd8f973b8dfa073260bc43be057a`.
  No N1 engine internals or M1 dependency; see
  [client provenance](../vendor/n1-client/PROVENANCE.md).
- Verified-TLS native connection, bounded connection admission, scoped cached
  access tokens and explicit transport/upstream errors without secret echoing.
- Read-only CLI protocol/pool inspection; low-level direct allocation, aligned
  multipart writes, finalization, streamed download and purge primitives.
- Async PostgreSQL-only driver/pool with explicit verified TLS or local-only
  plaintext, session deadlines and sanitized error codes.
- Transactional, checksum-verified federation schema migration with an EMX
  product marker and refusal to modify unrelated populated databases.
- PostgreSQL storage-node/pool registry; immutable per-operation placement;
  row-locked logical budgets; draining/offline state and verified endpoint changes.
- Fenced upload claims, late-allocation observation journal, immutable part
  receipts, publication and retained references/pins with durable claimed purge jobs.
- Explicit private-file schema preparation and separate runtime DML grants;
  offline, journaled development preparation of PostgreSQL, EMX settings and
  an independent N1 pool. See [first setup](origin-first-deployment.md).
- Ordered, checksummed workspace migrations for accounts/security, append-only
  audit, blank module configuration, account grants and personal/deployment settings.
- Native PostgreSQL HTTP ports for authentication, account/security administration,
  audit, module creation/listing and account grants, personal preferences and
  deployment/upload policy. Argon2 work runs outside database connections/locks;
  recovery-code consumption and mutations commit or roll back together.
- Read-only runtime schema verification using DML-only credentials. The intended
  server path no longer initializes SQLite or starts its legacy workers.
- Mandatory API gate: unported routes return 503 in isolated tests rather than
  reaching inherited SQLite handlers. Normal server startup is separately held.
- Native field creation/schema reads/order, preserved relationship/formula/form-rule
  validation, archived-key reservation and transactional formula backfill.
- Native module updates/permissions/privacy, field updates including in-place
  Text → Long text, transactional uniqueness rebuilds, non-file archive/reactivation
  and named cross-field/layout/process dependencies. Native file/storage-layout
  dependencies now participate in attachment-field archive checks.
- Native opt-in workspace layout and process configuration, revision-checked saves,
  immutable configuration history and preserved stage identities.
- Native record data CRUD, recoverable Trash/restoration, metadata-only version
  restoration, history reads, same-transaction
  operation deduplication, uniqueness, sequences, per-cell revisions/history and
  pending events. Viewer-scoped linked labels/lookups/totals, restrictions, search,
  summaries and query-bound keyset/numbered navigation are implemented.
- Lifecycle changes advance empty/archived cell revisions, preserve unique-value
  ownership in Trash, reject active incoming links and validate historical values
  against current rules/permissions before restoring. Native retained-file
  references now participate in file-bearing version restoration.
- Native relationship option search/paging, no-write automatic-fill/lookup/rollup
  previews and reverse linked-record lists enforce current grants and field/creator
  visibility before pagination. See [relationship verification](origin-relationships-verification.md).
- Native workflow decisions/status/history and bounded work queues preserve
  current grants/creator rules, exact record/configuration/process revisions,
  immutable snapshot ownership, deduplicated requests and transactional pending
  notification intents. Browser/OS delivery remains unqualified; see
  [workflow verification](origin-workflows-verification.md).
- Native operational books preserve exact scaled-integer amounts, current operator
  permissions, locked balances, one-time reversals/reservation decisions, closed
  periods, reviewed source snapshots, immutable evidence and atomic retry receipts.
  Per-book/kind publication counters preserve bounded pagination order across
  instances; see [books verification](origin-books-verification.md).
- Native notification inbox/read receipts and bounded transactional delivery jobs
  work across independent PostgreSQL pools. Delivery checks permissions and
  preferences; current privacy filters inbox rows and counts before paging.
  Job progress, deduplication, inbox state and pending invalidations commit
  together, with retained/backed-off failed work; see
  [inbox verification](origin-notifications-verification.md).
- Native shared WebSocket tickets, commit-ordered replay and presence use
  PostgreSQL, with scoped wake-ups and current authorization. The
  [shared live verification](origin-live-verification.md) records 100 real sockets
  across two routers in one process, not a multi-process or browser/OS pass.
- Existing WebRTC call control now uses shared PostgreSQL rooms/session leases
  and private expiring signaling. Membership changes evict participation
  transactionally; older browser sessions cannot alter a replacement. See
  [call-control verification](origin-calls-verification.md), not media qualification.
- Dashboard configuration, grouped measures, attachment presence, account
  activity and CSV exports use PostgreSQL. Reports apply current module and
  field permissions before aggregation. Attachment CSVs identify files by
  their workspace attachment IDs. CSV exports are limited to 100,000 rows
  and 32 MiB.
- A repository-local [compiler/push gate](origin-compiler-quality.md) rejects
  warning-heavy source. Retired SQLite HTTP duplicates are removed and tested
  oracles are test-only. Still-unconnected runtime components keep the gate
  closed; passing component tests does not override it.
- Native record-file uploads/downloads, ranges, shared preview tickets,
  retained history/restoration, filters and configured folder/filename layouts
  now have PostgreSQL/native LINK implementations. The
  [file verification report](origin-files-verification.md) records 100 distinct
  file users and interrupted-publication tests, not whole-workspace readiness.
- PostgreSQL spreadsheet imports reuse native record validation and publish
  each record, history version, audit entry and import receipt atomically.
  A failed row remains inspectable and correctable. A failed database batch
  rolls back and can be resumed from its last committed progress.
- Profile photos, deployment logos and custom notification sounds now use native
  objects with revision-bound transactional metadata, current access checks and
  retained read ownership. See [asset verification](origin-assets-verification.md).
- A read-only [Files workspace](origin-files-workspace.md) unifies published
  record, Drive, conversation and asset references with account overrides,
  current source authorization and bounded native ZIP exports. Its
  [feature verification](origin-files-workspace-verification.md) is not complete
  runtime/release qualification. SFTP and WebDAV are not implemented.
- The prior SQLite catalogue is retained as a prototype/regression reference;
  PostgreSQL is now the ONLY intended EMX runtime database, not a fallback.

This is a partial business API port, not the complete database/storage swap.
Native conversations, shared-file transfers and Drive now use PostgreSQL and
N1 LINK, including resumable uploads, batches, Office versions, metadata copies,
range reads and scoped sharing. See [Drive verification](origin-drive-verification.md).
Workspace search finds modules by name and ranks matching records. The workspace
and record-list searches use PostgreSQL indexes for partial matches, including
select labels and linked display fields marked searchable in the target module.
Words in a Contains query can match across fields in the same record. Searches
check module, record, field and attachment access before returning matches.
SQLite remains a compiled dependency because
imports and other inherited components still need porting, alongside exercised
regression oracles.
The existing named
NOA v1 adapter and its unit tests remain inherited source, not an EMX backend.
The [workspace verification report](origin-workspace-verification.md) separates
the tested account/configuration subset from full-workspace qualification.
The subsequent [record-data verification](origin-records-verification.md) covers
native fields and core records separately from file/lifecycle completion.
The [configuration verification](origin-configuration-verification.md) records
module/field mutation and layout/process configuration checks separately.
See also the [native record lifecycle verification](origin-lifecycle-verification.md).

## Held or incomplete

- Qualifying [managed backups](origin-recovery.md) and [signed updates](updates.md)
  on the intended deployment topology, including reboot and recovery across
  separate machines.
- Completing workspace integration and qualifying all native uploads/downloads,
  range/preview responses, Drive resume, batches and Office saves together.
- Atomic registration/removal of every business/history/shared-file reference.
- Qualifying shared live replay/presence and worker ownership across separate,
  replaceable OS-process instances, including browser/OS notification delivery.
- Cancellation ownership, read/backup pins and restart reconciliation throughout
  the complete application, including the unused-allocation-loss boundary.
- Operational native connection-pool/reuse tuning and complete bounded-memory
  streaming under real clients. A connection limit alone is not such a proof.
- Fully specified EMX runtime configuration, service deployment and updater
  activation against the new storage identity.
- Qualified all-three-component installer: trusted offline packages, dedicated
  OS identities, production N1 members, registration and ordered systemd/reboot
  behavior. Development preparation is not production installation.
- Original-MX inventory/copy/hash verification, staged cutover and recovery.
- Full browser and fault qualification. The current release build passed the
  scoped 100-user workload and managed backup/update rehearsals.
  [December 11 qualification](origin-qualification.md#december-11-operations-and-mixed-load-checkpoint).

EMX requires an explicit server entry point. Use `--origin-managed` with a
signed initial slot and paired recovery configuration for a managed installation.
The diagnostic CLI commands include `--version`, `--help`,
`--origin-status` and `--origin-storage-check`; explicit deployment preparation
also supports `--origin-database-prepare PRIVATE_SETTINGS_JSON` and the read-only
`--origin-database-check PRIVATE_RUNTIME_SETTINGS_JSON`. Native owner enrollment,
state and verified endpoint changes use
`--origin-storage-configure PRIVATE_RUNTIME_SETTINGS_JSON PRIVATE_STORAGE_JSON`;
see [storage configuration](origin-storage-configuration.md). No production DB is imported,
no production service is restarted and no original N1 roots are enrolled.

For local browser review, `--origin-preview PRIVATE_RUNTIME_SETTINGS_JSON`
explicitly starts an [isolated development preview](origin-local-preview.md).
It requires a prepared, locally connected `origin_preview_<UUID hex>` database
and unprivileged runtime role. The preview exposes PostgreSQL readiness and live
workspace updates. Use the managed preview entry point for update and backup
rehearsals.

## Version, privacy and release

`1.0.0` identifies development of a new product; it is not stable certification.
Do not create `v1.0.0`, `v1.0.0-rc.1`, GitHub Releases, signed packages or
public visibility as a side effect of implementation or tests. Release approval
and repository-publication approval are explicit separate gates.
The original MX signing trust must not be treated as EMX release authority.
