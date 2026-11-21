# Native record-file verification

Development evidence, 2026-11-15. **Not complete Origin migration, production,
release or whole-workspace qualification.** Original MX and N1 source and
production deployments were not changed.

## Implemented boundary

Record attachments now use PostgreSQL metadata and native N1 LINK transfers:
uploads, downloads, single ranges, media tickets, removal, immutable-history
retention/restoration, file filters and configured folder/filename layouts.
Role/account grants, creator/field privacy, filename/count limits, conditional
applicability and record revisions are rechecked server-side. Empty attachments
remain rejected. Administrator size policy is independent of bounded-memory
disk spooling, including when the configured file-size cap is disabled.

An upload intent binds its authenticated owner, record/field, operation UUID,
base revision, filename, size, MIME type, source SHA-256 and frozen virtual path.
Retries must match the original content, including same-size changed files.
An allocation never silently moves to another owner or gets a replacement key.
Ambiguous allocation replies remain held for reconciliation.

Native durable transfer/finalization happens outside database transactions.
Even when stat succeeds after a lost reply, Origin requires the idempotent
native finalize acknowledgement before publishing metadata. The native integrity
root is not labelled as the SHA-256 of raw file bytes. Record revision, current
and history references, upload receipt and pending event commit atomically.
Database failure retains the original confirmed native upload for exact retry.
Removing a current attachment does not purge historically retained bytes.

Authorization and a durable read pin share a transaction. The final response
chunk waits for native completion and pin release. A disconnected reader keeps
ownership until its worker finishes. Process failure can leave conservative
pins; they do not expire merely because a worker lease expires.

Media tickets live in PostgreSQL, work across instances and recheck current
permissions. Public `object_key` is a stable application compatibility locator,
not a LINK capability or configured internal path: folder/prefix values may
contain restricted fields. Configured paths remain internal metadata.

Authenticated periodic health inspection refreshes only enrolled matching pools;
it does not adopt unknown pools, discover physical capacity or change budgets.

## Retained evidence

All generated output is under the mounted HDD:

`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf`

The file-component test executable SHA-256 is
`2e8b5bf73e14bf17c84c46aa5f38510130450cc552706666fb8f9fa0101b19cd`.
The test uses two DML-only PostgreSQL pools and two real native N1 owners with
disposable 1+0 pools on the same HDD, not physically redundant storage. The
retained N1 staged02 fixture binary SHA-256 is
`b08686c7e392ae2fabe30632f56faaac306caddd4ac505fda2551952341eddc5`.
This does not claim that fixture is the latest N1 checkout or a qualified new
release. Pinned SDK provenance is unchanged.

`file_tests::real_postgres_record_native_files_history_permissions_and_recovery`
passed inside `logs/files-final-postgres-01.log`, covering:

- 100 distinct authenticated accounts simultaneously uploading and reading
  files through two HTTP instances and both N1 owners, comparing exact bytes.
- Exact replay, same-size changed-content rejection, ranges, cross-instance
  tickets, current privacy in reads/history/search, retained history and restore.
- PostgreSQL failures after native finalize and during business/event publication:
  rollback plus retry of the original allocation, without duplicate objects.
- A byte-transparent TCP proxy dropping two actual native finalize replies.
  Both attempts remain unpublished, including the stat-success retry; allowing
  the original acknowledgement publishes the same allocation.
- Configurable folders/prefixes, missing-value refusal, named archive dependencies,
  path freezing and no restricted path values in public metadata.

The reported post-provisioning scenario interval took **21.53 seconds**, including
the concurrent upload/read work and subsequent checks. It was not a narrowly
isolated transfer-only timer. The current harness now records that phase
separately. Earlier iterations reported
15.77 and 35.07 seconds under different concurrent test activity. These are not
matched benchmarks or latency guarantees; account provisioning and other checks
are outside that timed phase. This is not a full-workspace 100-user qualification.

Failed runs remain retained. The first file run caught a stream/pin-completion
ordering assertion and was corrected. An ordinary regression run from the source
directory lacked the private configuration fixture and poisoned its legacy
singleton; rerunning from the designated private fixture passed **274 tests,
0 failures, 15 opt-in tests ignored**. Native inbox regression also passed after
adding attachment delivery eligibility.

## Still held

Drive/resume/share/batch/Office, Collaboration/calls, imports/reports, shared live
browser/OS qualification, backup/updater recovery, original-MX conversion, production installation
and browser/fault qualification remain separate work. Native Office PDF preview
reuses the bounded inherited converter; real-document/browser qualification of
that whole route is still required. Unused-allocation loss and crashed-pin/staged
upload reconciliation must be verified across the complete application.
Passing this component does not open startup, release or the warning-free push gate.

Later local reruns retained two failures: concurrent downloads returned 503, and
another run exceeded the unchanged PostgreSQL statement timeout while waiting
for a storage-pool budget lock. Compilation/database creation were also active
on that shared test HDD; those attempts are not accepted capacity passes. An
unlocked-owner placement preference and cached-authentication concurrency changes
require their own final verification. A separate one-user diagnostic passed the
pre-init refusal, lost finalize acknowledgements, HTTP-disconnect ownership and
attachment-required approval/history checks (`logs/file-faults-workflow-01.log`,
13.31 seconds). That diagnostic is explicitly not a 100-user pass.

The later frozen executable identified in [asset verification](origin-assets-verification.md)
passed all **15** integration suites together in
`logs/native-assets-full-postgres-01.log`. Its 100-distinct-account native
upload/exact-byte-download phase completed in **15.844 seconds**, with no failed
measured file operations. The same run passed refusal/reply-loss/disconnect and
file-required approval/history checks. This supersedes neither the retained
failures nor the remaining full-workspace, browser and hardware qualifications.
