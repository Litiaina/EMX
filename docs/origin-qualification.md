# EMX qualification gates

[Documentation](README.md) · [Implementation status](origin-status.md)

**Release status: EMX 1.0.0-rc.1 test candidate in private qualification.**
The maintainer controls release approval. No inherited MX or N1 test count closes these gates.

## Test isolation

Source: the canonical EMX checkout. New Cargo/npm caches, builds, browser
profiles, temporary files, synthetic databases, object members and evidence:
task-private directories on mounted designated HDD storage. Verify the filesystem
with `findmnt` before writing. Never use production fragments or reuse original
MX/N1 member roots. Do not modify N1 source to hide an integration failure.

Record Origin/N1 commits, executable SHA-256s, dependency pin, compiler/profile,
EC geometry, actual physical failure domains, configuration and workload limits.
Keep failed attempts, refusals and timeout results. Do not count an ignored or
zero-case invocation as a pass.

## Required acceptance

| Gate | Evidence required |
| --- | --- |
| Identity/history | Full original ancestry preserved; separate product, service, config, DB, credentials, frontend and updater; no cross-product update |
| Direct contract | Actual N1 native NOA v2, explicit private-CA TLS validation; wrong CA/host rejection; no M1 process or NOA v1 storage fallback |
| Every file consumer | Record/current/history attachments, Drive/all versions/copies/shares/trash, Collaboration, Office, branding, photos, sounds and backups |
| Upload correctness | Empty/small/large and arbitrary tails, immutable key before payload, negotiated/aligned parts, repeated exact parts, changed-byte refusal, bounded memory and idempotent publication |
| Lifecycle | Concurrent writers, cancellation, missing unused allocation, lost ACKs, restart, reference-safe purge, history/shared/read/backup ownership and no resurrection |
| Business concurrency | Existing field conflicts, imports, account grants, restricted data, workflows/books, audit and notifications remain correct |
| Browsers/offline | Chromium/Brave/Firefox/WebKit at actual supported capabilities; offline LAN startup, previews, downloads, Office round trips and configured branding |
| Mixed 100 users | Defined hardware with 100 authenticated API accounts/live connections, active editing/imports/uploads/downloads, a real Office editor, maintenance and retained latency/CPU/RSS/I/O |
| Recovery | Process faults and controlled power-loss outcomes kept separate; byte/hash/version proof for every ACK, disk-full/quota pressure, corruption, unavailable members and connection loss |
| PostgreSQL parity | Every inherited SQLite route/transaction/query, conflict, restriction, report, import and outbox behavior ported without feature changes; unrelated database/identity refusal |
| Multi-instance/federation | Separate processes share PostgreSQL authority; stale-worker fencing, live replay, retained references, owner routing, node outage, endpoint replacement and held ambiguous allocation verified |
| Backup/restore | Matching PostgreSQL recovery point/LINK keys, N1 recovery state and credentials restored on independent targets; no claim that a database contains file bytes |
| Migration | Whole retained-reference inventory; copy/full readback SHA-256; resumable journal; final write pause/delta/cutover; source retention and post-cutover recovery |
| Packaging | Matching product/version/frontend, clean installation and independent signed updates; paired rollback before new work; no original-MX package accepted |
| First deployment | One offline-capable workflow installs/configures EMX, PostgreSQL and N1; generated least-privilege credentials; existing-data refusal; repeat/interrupted setup; mount-aware services, authenticated readiness and reboot proof |
| Dependencies | Review changes against the original lockfile, reconcile cache-driven version selections and qualify the final locked graph on supported targets |
| Human acceptance | Maintainer reviews populated EMX UI and failures; explicit decision on documented remaining limits |

100 API users are not 100 graphical Office renderers. A larger overload test
checks safe rejection/recovery, not an undocumented 1,000-user capacity promise.
Existing large-workbook/browser limitations remain unless separately fixed and
verified. Same-disk EC directories do not establish independent disk redundancy.

## RC.1 preparation checkpoint

The locked development build and this checkpoint use the existing `1.0.0`
product metadata. The frontend build checks that the Cargo and npm versions
match and validates the bundled offline Office assets.

- File links passed Chromium and Firefox browser checks covering copy, direct
  send, opening from a conversation, keeping the previous conversation open
  on close, and the unavailable-file state.
- The file-browser integration passed against PostgreSQL 17 and two local
  N1 owners on two XFS HDDs. The checks cover authorized record, chat, Drive
  history and workspace asset links, restricted attachments and revoked Drive
  grants. Links use the existing file access and byte-serving paths.
- The isolated preview checks passed for explicit database preparation, limited
  runtime roles and refusal of an ordinary database name. A separate
  Collaboration case verified 100 authenticated message senders.
- The Linux release build passed an end-to-end Drive send using PostgreSQL and
  native N1 over verified TLS. After a replacement upload, the recipient opened
  the original bytes from the message. Opening before access was granted and
  after it was revoked both showed the unavailable-file state. Ordinary
  production startup stayed held.
- The December 3 preparation run passed Chromium and Firefox checks for direct
  send from the Files and Drive menus and a chat attachment, adding a copied
  file link to a conversation, and rendering same-workspace links in record
  discussions. The file-link regression checks also exercised duplicate links,
  invalid external addresses, and closing a preview back to its conversation.
- The locked Rust all-target check reported zero warnings and errors. The
  frontend passed 427 unit tests, Svelte checking and offline Office asset
  verification. All 20 deployment tests passed, including the opt-in real
  PostgreSQL/N1 preparation test with interrupted setup, replay, runtime
  authentication and schema-write denial. This run used a disposable Linux
  fixture and did not exercise production systemd installation or reboot.
- The interface regression checks cover Files loading and retained selection
  during refresh, and the Display and refresh dialog on desktop and at 200%
  text size on mobile. The checks verify that settings actions stay visible,
  Cancel restores the previous text size, and keyboard focus returns to the
  opener. The populated development preview was also checked with PostgreSQL
  and N1 running.

Release approval still needs current-build evidence for the full mixed
workspace, production deployment and recovery, supported browser matrix and
signed installation/update paths. Original MX migration has its own
[cutover requirements](migration-and-releases.md). Record the separate
acceptance outcomes above before scheduling publication.

## December 12, 2026 target

The remaining release work includes deployment outside the development preview,
recovery on the intended hardware, signed installation and update rehearsals,
and mixed-load verification that includes a real Office editing session.

### Mixed API workload

`deploy/test_origin_mixed.mjs` checks 100 authenticated accounts against two
separate EMX processes using a shared PostgreSQL preview database and native N1.
All accounts open real WebSockets before the workload starts. Twenty accounts
each exercise record edits, Drive uploads, search, record attachments and chat.
The test checks record and message read-back, SHA-256 equality of uploaded and
downloaded files, and discoverability of the new attachments in Files. Requests
use a 30-second deadline and no application retry.

Use an empty preview on the test HDD. Supply a private `urls.json` with the two
loopback HTTPS URLs and a private `fixture-keys.json` containing the preview's
bootstrap `key`. Create an `artifacts/` directory for the results. Both EMX
processes must use the same preview database, JWT signing key and registered test
storage. Set `NODE_EXTRA_CA_CERTS` to the fixture certificate and run with Node
24 or newer.

```sh
export EMX_MIX_DIRECTORY=/mnt/HDD1TB001/mx-origin-tests/your-fixture
export EMX_MIX_CONFIRM=empty-local-preview
export NODE_EXTRA_CA_CERTS="$EMX_MIX_DIRECTORY/cert.pem"
node deploy/test_origin_mixed.mjs
```

The script refuses a populated workspace and writes `artifacts/mixed-results.json`.
For repeated activity, set `EMX_MIX_WAVES` to 1–60 and optionally set
`EMX_MIX_GAP_MS` to 0–30000 and `EMX_MIX_PAYLOAD_BYTES` to 1024–4194304. Defaults
are one wave, no gap and 16384 payload bytes. Waves reuse the 100 authenticated
accounts and their live connections. The result records the requested settings,
the elapsed time and socket count for each wave, and any operation failures.
Keep the complete result alongside the N1 and EMX build identities, rate-limit
settings and hardware profile. A short API burst can qualify that specific
workload only. The full gate also requires a sustained browser/Office workload,
concurrent imports, service interruption and recovery.

### December 11 operations and mixed-load checkpoint

- Two instances of the locked Linux release build shared PostgreSQL 17.11 on
  one XFS HDD and an N1 RC.2 1+0 owner on a separate XFS HDD. The successful
  run held 100 authenticated WebSockets across 12 waves, eight seconds apart.
  All 3,853 mixed requests finished in 184.531 s, with a 3.876 s p95, a
  7.977 s maximum and zero workload failures. All 480 Drive and record
  attachment readbacks matched their source hashes. Chromium opened the Office
  document in 7.912 s and verified three saved versions. A concurrent CSV
  import committed 119 rows and reported its one intentionally invalid date.
- The first run of that workload stopped in wave eight. Twenty uploads or
  initializations hit the 30-second deadline and two Drive part requests
  returned HTTP 429 at EMX's part admission limit. Build activity also wrote
  to the PostgreSQL HDD during that run. The clean repeat omitted that
  activity. The results establish the clean fixture's capacity and leave
  competing-I/O behavior open for qualification.
- Managed user systemd tests exercised first-slot provisioning, scheduled
  paired capture, and a manual backup from Chromium that remained in history
  after reload. A package with a modified signed file was refused. A forced
  worker interruption during activation preserved maintenance. Replay with
  the original recovery plan restored the old frontend, PostgreSQL data and
  all 67,017 attachment bytes. The rollback also passed with restored
  PostgreSQL data and N1 members on the second physical HDD. Initial native
  storage enrollment resumed through an injected setup interruption without
  duplicating the owner or its pool.
- The signed loopback feed offered version 1.0.1 while the configured
  maintenance window was closed. Once the window was open, the real systemd
  path unit drove discovery, download, paired capture and activation. The
  binary and frontend matched, and the new process returned all 67,017
  original attachment bytes. A separate check authenticated to the real
  private EMX release list. Download of a private GitHub release asset
  remains open until a signed asset is available.
- A separate managed rollback killed N1 after it began writing a member.
  Maintenance remained active. The next worker run resumed the same N1
  snapshot, then the recovery helper exited immediately after PostgreSQL
  committed. A further worker run recognized the committed receipt and
  verified the prior application, records and all 67,017 attachment bytes
  before reopening access. A truncated archive producer also left real
  PostgreSQL with an empty target and no receipt.
- The locked Rust all-target check had zero compiler warnings or errors.
  The Rust suite passed 273 tests, with 31 ignored. The first run had 14
  fixture failures because its working directory lacked `mx-origin.config`.
  The repeat supplied the isolated fixture configuration. The frontend
  passed 432 unit tests and its Svelte check. The real PostgreSQL and N1
  deployment suite passed all 22 tests.
- Six additional opt-in tests used a fresh PostgreSQL cluster on the test
  HDD. They passed workspace authentication and concurrency, field validation
  and backfill, import recovery, workflow decisions, balances and reservations,
  and federation concurrency.
- An isolated Debian 13 guest with system systemd restored the paired archive
  onto its own virtual disk and started PostgreSQL, N1 and managed EMX. It
  confirmed the administrator login, the writable N1 pool and the SHA-256 of
  the 67,017-byte attachment. After a guest reboot with a different kernel
  boot ID, the same checks passed without restoring the data again.

The test HDD retains the mixed results and resource samples in
`rc1-mix-ops.NnLpvV` and `rc1-mix-ops-retry.qm2CWh`. Operations are under
`rc1-operations.0wNx4d`. Boot and PostgreSQL evidence are under the
`current-rc1-reboot` and `business-check-path` pointers. Physical power-loss
durability and paired maintenance on the intended deployment topology still
need their own acceptance.

### Exact RC.1 package rehearsal

The staged checkout used commit `114f77c` with `1.0.0-rc.1` release metadata.
Its locked optimized binary and matching frontend were packaged with a
qualification signing key. The managed service installed that package into
its first slot. The scheduled and Chromium-initiated backups both completed
with verified PostgreSQL and N1 recovery points.

The exact candidate binary and frontend then ran on two EMX instances with
PostgreSQL and N1 data on separate XFS HDDs. The run held 100 authenticated
WebSockets through 12 waves and completed all 3,853 mixed requests in
183.854 s. Request p95 was 4.058 s and the maximum was 8.904 s, with zero
workload failures. It verified 480 file downloads by hash and three Chromium
Office saves. The concurrent CSV import saved 119 rows and reported its
one intentionally invalid row.

The package and checksums are retained under `rc1-package.38TdU2` and the
load evidence under `rc1-candidate-load.RV0uxb`. The test key establishes the
installation proof. Published packages require the deployment's EMX release
signing identity.

### December 4 two-drive qualification

The same release-built EMX candidate and N1 1.0.0-RC.2 completed both 100-user
bursts with 320 successful requests each. The single-drive fixture held
PostgreSQL and N1's member on one XFS HDD. The split fixture placed PostgreSQL
on `/mnt/HDD1TB001` and N1's 1+0 member on `/mnt/HDD1TB002`, confirmed as separate
physical disks.

| Fixture | Burst time | Request p95 | Slowest request |
| --- | ---: | ---: | ---: |
| Single HDD | 8.250 s | 3.999 s | 5.372 s |
| Separate HDDs | 7.766 s | 3.948 s | 4.367 s |

The separate-drive fixture also held all 100 authenticated WebSockets through
12 waves with eight seconds between waves. It completed **3,853 requests in
172.972 s** with **zero workload failures**, a **3.460 s p95** and a **5.808 s
maximum**. All 480 Drive and attachment downloads matched their uploaded
SHA-256 digests. The workload used 256 KiB payloads, saved three successive
versions in a Chromium Office editor and verified the typed edits in the
downloaded versions. A concurrent CSV import saved 119 rows and reported the
one intentionally invalid date.

The reusable runner also completed all **1,280 requests** across four waves
after preparing the split fixture with `--n1-storage-root`. It retained all
100 sockets and verified all 160 file readbacks at a 3.637 s request p95.

These fixtures used PostgreSQL 17.11, EMX’s HTTP limiter disabled, and N1’s
authentication rate and burst set to 100 each with its other limits retained.
The reports are retained under `rc1-exact.6VZiws`, `rc1-dual-disk.41p1ii`, and
the `current-rc1-dual-sustained` and `current-rc1-dual-setup` run pointers on the
test HDD. This establishes the outcome for the tested workloads. Production rate
limits, prolonged load, service interruption and recovery still require
qualification.

### December 3 mixed-run result

The development binary passed this short workload with PostgreSQL 17.11 and
release-built N1 1.0.0-RC.2. Two EMX processes and a single 1+0 N1 owner shared
an XFS HDD on a Ryzen 5 PRO 4650U host with approximately 15 GiB RAM.

- 100 authenticated users held live connections throughout the mixed phase.
  All **320 requests** completed in **7.790 seconds**, with a **3.516-second
  p95** and **5.701-second maximum**. All 40 Drive and attachment downloads
  matched their source SHA-256 digests.
- The first attempt returned 60 permission denials from missing fixture grants
  and seven native HTTP 429 responses during Drive initialization or part
  uploads. The corrected run explicitly granted the test users module access
  and raised N1's test authentication rate and burst from `2/5` to `100/100`.
  Its rate limiter stayed enabled and the other N1 rate limits stayed at their
  fixture defaults. No upload was retried by the test.
- The workflow check confirms administrators can still request the exact count
  of records affected by configuration changes. Ordinary workflow views can
  load the same definition and revision without counting the module's records.

The results and both hardware profiles are retained under the test HDD's
`rc1-mix.UAcAHX` and `rc1-mix.GuRZEA` directories. This run covers the tuned,
short API workload. Sustained user activity, Office editing, fresh production
installation, signed activation and full recovery still need release evidence.

### December 4 release-build checkpoint

- An earlier short burst on the HDD held 100 live connections and attempted 282
  requests. Fourteen uploads timed out and six Drive requests returned HTTP 429
  or 503. A separate final tally assertion also failed. The p95 was 28.780 s.
  Keep this run alongside later passes.
- A locked Linux release build repeated the two-process, 100-account test with
  PostgreSQL 17.11 and N1 RC.2. All 320 requests and download hash checks passed
  in 8.990 s at a 4.420 s p95. Both EMX processes, PostgreSQL and the 1+0 N1
  owner shared one XFS HDD. Authentication rate and burst were 100 each, with
  N1's other fixture limits retained. The short burst does not qualify
  sustained use, service interruption, or a production topology.
- A second workload used that binary and the polished frontend for three
  bursts across the same 100 accounts and WebSockets. It completed all 973
  requests in 35.131 s at a 4.513 s p95. A real Chromium Office editor saved
  three distinct versions and each readback contained the expected edits.
  A concurrent CSV import saved 119 rows and flagged the one invalid date.
  The initial attempt also verified two Office saves and the CSV import,
  then flagged 20 valid HTTP 200 responses when reusing direct conversations.
  The corrected test expects 201 for creation and 200 for reuse.
- The populated preview retained all 8,125 imported XLSX rows. The browser
  regression verified the **View module records** action, paged saved rows,
  delayed results during filter changes and the correction form on a synthetic
  failed row in Chromium, Firefox, Brave and WebKit. It included a 320 px
  viewport at 200% text size. The frontend passed 432 unit tests, Svelte checking
  and verification of the bundled Office assets.
- All 20 deployment tests passed with the real three-component preparation
  case enabled. Interrupted preparation resumed with the original roles and
  database, and the runtime role could write application data but could not
  change schema. Production service provisioning and reboot still need a
  rehearsal.
- A paired restore on the same host used a separate PostgreSQL cluster and
  two fresh N1 roots. It verified all 517,507 bytes across a record attachment
  and two Drive versions, plus catalogue parity and authenticated reads.
  The guard rejected live source clients, live N1 owners, an occupied target,
  a modified archive and an incorrect catalogue hash. The first run reached
  the PostgreSQL guard before disconnected sessions had cleared. The rerun
  waited for PostgreSQL to become idle before testing the N1 guard. Physical
  failure domains and interrupted restore still need qualification.

The test HDD retains exact build hashes, request outcomes and resource samples.
The earlier failed burst and the release-build burst are in
`dec12-mix.opbNR7` and `rc1-polish.CJNUZn`. The Office workload attempts are
in `rc1-mixed-office.TrDeRY` and `rc1-mixed-office.OrqEwY`.

## Release decision

Only after the required gates have explicit outcomes may the maintainer authorize
an EMX release candidate. Publishing RC.1 or making the repository public must
not happen automatically after a build, commit, push, tag or successful subtest.
