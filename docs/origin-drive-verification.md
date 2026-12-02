# EMX native Drive verification

[Implementation status](origin-status.md) · [Qualification gates](origin-qualification.md)

Private development verification, 22 November 2026. This is not an EMX release,
production cutover, or a complete-workspace capacity certificate.

## Implementation covered

Drive's existing HTTP contracts now use PostgreSQL metadata and immutable native
N1 LINK objects. Virtual folders, names and sharing remain application metadata.
The original MX repository and N1 source were not changed.

- Resumable upload intents bind the account, operation, destination, loaded
  revision, name, size and source fingerprint. A part's first accepted SHA-256
  cannot change on retry. Native allocation identity and part receipts persist
  in PostgreSQL; an ambiguous initialization never creates a replacement object.
- Complete accepted parts and finalize workers keep ownership after HTTP
  disconnect. Incomplete request bodies receive a retryable interruption error;
  oversized parts are refused. Native I/O occurs outside SQL transactions.
- File publication checks current access, owner quota and the loaded revision
  after native finalize acknowledgement. A failed metadata transaction retains
  the same ready object for retry. Competing Office saves cannot overwrite one
  another silently. Historical versions and tickets retain their exact bytes.
- Small-file batches spool privately on the configured temporary disk. All
  expected multipart fields must arrive before work is admitted. Results remain
  per file, with immutable operations and verified source hashes.
- Copy and restore add retained references to existing immutable objects.
  Copies do not inherit sharing. Atomic multi-move, subtree selection deduplication,
  collision handling, revision checks, folder depth limits and quota checks remain.
- Download/range admission uses current inherited access; administrators do not
  bypass another account's private Drive. Guest links are scoped to their shared
  subtree and current revision. Expiry, revocation and Trash invalidate access;
  restoring from Trash does not reactivate old links. Guests receive no private
  ancestor, account, storage-owner or LINK metadata.
- Cancellation and expiry enqueue durable cleanup. An unavailable owner preserves
  the original placement and allocation budget, with bounded retry backoff.
  Only the owning N1 server's acknowledgement permits pending allocation budget
  to be released. A retained cancelled intent also discovers a late reservation
  if its initializer crashes before observing cancellation.

The replaced SQLite Drive HTTP handlers and old NOA-v1 transfer workers were
removed. Exercised synchronous SQLite behavior oracles remain test-only; they
are not server implementations or fallbacks.

## Real database and storage checks

The isolated fixture uses two HTTP routers and independent DML-only PostgreSQL
pools in one Rust process, plus two native N1 owners on the designated HDD.
Each native owner has a test 1+0 pool. This is not physical redundancy or a test
of multiple replaceable application OS processes.

The current N1 checkout was rebuilt with the release profile, without source
changes:

| Evidence | Value |
| --- | --- |
| N1 source commit | `8d7c248f7e52bf8997bacc12c6f8b225c8f7148f` |
| N1 binary | `1.0.0-RC.2`, LINK-v1, NOA v2, native n1/1 |
| N1 binary SHA-256 | `06d6f431474b62094c443eb452a1d90321f0038b7cc34a5d6f915fe90a760bbf` |
| Public client compatibility | Current native-client and LINK source matches EMX's pinned vendored client |

Both opt-in tests passed against that engine in a sequential run lasting 21.97 s:

- `real_postgres_drive_resume_office_versions_permissions_quota_cancel_and_recovery`
  checks multipart bytes, reselection and reopened-pool receipts, rejected changed
  parts, injected metadata rollback after native finalize, exact retry publication,
  private and shared downloads, historical ranges, Office version saves, competing
  saves, quota refusal, offline-owner cancellation backoff/recovery, expiry, late
  reservation cleanup, empty files and revoked tickets.
- `real_postgres_drive_batches_transfers_versions_public_scope_and_retention`
  checks batch retry and incomplete-body refusal, copy permissions and quota,
  shared native ownership, atomic move rollback, restore receipts, conversation
  membership, public scope/revision/expiry/revocation and original-file purge while
  copies remain downloadable.

The first latest-engine attempt failed before workload admission because its two
test service processes had stopped. That harness failure is retained; restarting
them as independent private test processes allowed the above run. Earlier tests
also exposed and fixed a multipart-field lifetime error and PostgreSQL integer
decoding in folder-depth checks. The failed runs are retained alongside passes.

## Capacity remains a separate gate

These Drive tests are correctness checks, not 100-user or Office browser-rendering
benchmarks. The subsequent 100-member collaboration upload/download run against
the latest engine still failed the unchanged 30-second client deadline: 20 clients
timed out. The diagnostic rerun showed exclusive conversation admission locks and
WAL synchronization waits. No native admission error was logged in that run.

File admission and reader pins have therefore been changed to shared conversation
and message ownership. Membership removal, message deletion and publication keep
exclusive ownership. A regression checks that two admissions coexist while an
exclusive mutation is blocked. The unchanged workload then passed: all 100
distinct members uploaded a 16 KiB file and downloaded its exact bytes through
two routers/pools and two native owners in **20.757193146 s**. No workload retries,
deadline increase, compilation or competing database tests ran in that measured
phase. The whole test, including correctness setup and fault checks, took 35.04 s.
The current N1 binary above served that run; the test's older generic output
disclaimer does not identify its engine binary. Keep both failed and successful
runs. This component result does not qualify mixed whole-workspace load, multiple
application OS processes, or more than 100 active people.

A later full regression run retained **19 passes and two failures**: 14 requests
failed in the repeated 100-member file case, and the 100-socket notification
scenario missed a deadline. The single pass above was not repeatable evidence.
Subsequent changes release native slots before SQL receipt commits, reuse only
healthy authenticated connections, discard cancelled/partial frames, and remove
an unused foreground `NOTIFY` that imposed global commit contention. Dedicated
connection-isolation and storage-operator checks passed. Full regression and
repeated capacity results are recorded in the subsequent
[native workspace checkpoint](origin-native-workspace-verification.md), including
the successful repeated 100-member case, retained fixture failures and corrected
fault rerun. Those results still do not establish complete-workspace readiness.

## Upload interruption and reselection

EMX's upload handlers return HTTP 408 with `upload_stalled` when the
next request data takes more than 60 seconds to arrive. The deadline
applies during receipt of Drive parts, Drive batches, record attachments,
Collaboration files and workspace assets. It resets as data arrives.
Native publication uses its own deadlines after a complete body is admitted.
Drive shows the failure reason while it retries, and retains acknowledged parts.

Drive status includes the SHA-256 of each acknowledged part confirmed by N1.
The browser checks those parts against the reselected file before sending
missing parts or requesting publication. It reads one part at a time and
leaves the pending upload available if the file differs. A batch retry
continues to bind the complete file's SHA-256 to its original operation.
Collaboration retains each attachment's operation ID within its pending send
so a retry can recover the acknowledgement of an already saved file. Database
lock, statement and pool deadlines return HTTP 503 with
`upload_database_busy` and the operation ID when available.

### 3 December 2026 HDD run

- The isolated HTTPS preview used PostgreSQL and the N1 `1.0.0-RC.2`
  native LINK endpoint. A stalled Drive part returned structured HTTP 408
  after about 64 seconds and produced no receipt. With the same upload
  operation, the client resumed after reconnect, published 1 GiB in 183
  seconds of active transfer, and verified the entire download by SHA-256.
  The pool refused a request beyond its configured logical budget with HTTP 507.
- Chromium and Firefox rejected reselection with matching metadata and
  changed bytes. Both resumed with the correct file, sent only the missing
  part, and downloaded the original bytes. Both browsers also recovered
  a lost Collaboration upload acknowledgement with one message and one
  attachment, retaining the original attachment ID and bytes.
- Both native Drive scenarios, record attachment and Collaboration fault
  scenarios, and Files isolation/ZIP tests passed against two N1 owners.
  The asset retry scenario passed after its timing assertion was corrected
  to compare against the time before cleanup. The frontend build and test
  suites passed.
- Two bursts of 100 distinct Collaboration members shared 16 KiB attachments
  to the same message and downloaded them through the other application
  router. With the existing 30-second request deadline, 85 and 87 workers
  failed. PostgreSQL logged timeouts in storage-pool reservation. The repeat's
  samples showed waits on pool-row locks and synchronous WAL writes on the
  shared HDD. This workload remains unqualified.

Private evidence is under
`/mnt/HDD1TB001/mx-origin-tests/emx-upload-hardening.uMB6kuAq/artifacts/`.
Mixed-workspace concurrency, the 15 GiB case and power-loss recovery remain
outside this run.

## Remaining release gates

Full-workspace integration, imports/reports, backup/updater recovery, deployment
activation, original-MX conversion and mixed-load qualification remain separate
work. Unknown lost-allocation responses and crashed persistent read pins remain
conservative reconciliation boundaries. SFTP and WebDAV are not implemented.
Normal EMX startup and release remain held; see the implementation status.
