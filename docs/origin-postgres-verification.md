# PostgreSQL/federation and deployment preparation verification

15 November 2026 · [Status](origin-status.md) · [Qualification gates](origin-qualification.md)

**Development foundation only. Not production or full-workspace qualification.**
No Origin release, service activation, migration of a production database,
commit or push is part of this checkpoint.

## Source, executables and isolation

Origin development base: `5ba2ff8e7dc05b2929b9b8a89c972692fec93191`, with
the local PostgreSQL/federation/setup changes described here. Original MX remained
clean at `0899dcedaa26ab8990f4c4a228aa574e45181194`; its ancestry and logo
bytes were checked. N1 source was not edited; its clean checkout had advanced
independently to `07fc734bcb4a7c67e3b6a79e1f881b289e5b87ac` at final inspection.
The 31 vendored public client/contract files still match the explicit pin
`81a6cf6e93b7cd8f973b8dfa073260bc43be057a`.

Origin development executable SHA-256:
`0f34842058acb5e6b7c66622f541470d740ccc4d2a89863a93ab1d9583d4692b`.
Rust development/test builds used the existing HDD Cargo home/target; this is
not an optimized release profile or capacity benchmark.

PostgreSQL **17.11**, extracted from Debian packages into the disposable fixture,
ran unprivileged over a private Unix socket. No host package installation or host
database was used. `fsync`, `synchronous_commit` and `full_page_writes` were on.
The cluster used 40 connections and 64 MiB shared buffers; the two independent
SQLx client pools each allowed eight connections.

Two actual independent N1 processes used the retained `litiaina-n1-staged02`
executable, SHA-256
`b08686c7e392ae2fabe30632f56faaac306caddd4ac505fda2551952341eddc5`.
It was **not freshly rebuilt from the current N1 checkout**. Each had its own
pool, signing material, fragment and loopback endpoint, with 1+0 geometry. Both
were on the same `/dev/sda1` XFS HDD; no independent-disk redundancy, HA or latest-N1
qualification is implied. Only these disposable fixtures disabled rate limiting;
application connection admission remained bounded.

All new caches, builds, temporary files, synthetic databases, member roots and
evidence were on mounted `/mnt/HDD1TB001`, not the source NVMe. Services started
for these tests were stopped afterward. No production services were changed.

## Verified outcomes

| Check | Result and scope |
| --- | --- |
| Backend regressions | 270 passed, 0 failed, 5 opt-in ignored; final ordinary run 62.37 seconds |
| Frontend regressions | 409 tests across 66 files passed; no frontend behavior changed |
| Product metadata | Origin/frontend 1.0.0 development metadata check passed; no release authorization |
| Real PostgreSQL/native tests | Two explicitly invoked opt-in tests passed, 27.11 seconds total |
| Concurrent metadata | 100 simultaneous independent object lifecycles through two PostgreSQL connection pools; 100 unique retained objects, both owners used, consistent pool accounting; 12.77 seconds in the final run |
| Idempotency/fencing | Concurrent same-operation reservation, changed fingerprint refusal, stale worker/receipt rejection, takeover of known allocation, held unknown allocation and late-key journal |
| Lifecycle races | Twenty concurrent reference-versus-retirement races: exactly one side won each; references/pins prevented unsafe retirement |
| Routing/registry | Cloned owner/pool rejection, immutable owner, draining/offline/read-only behavior, CAS endpoint changes and pool-identity refusal |
| Purge | Exclusive durable claims, expired/stale/wrong-owner acknowledgement refusal and exact-key replay/accounting |
| Real N1 bytes | 0, 7, 65,539 and 2,097,159-byte objects; LINK persisted before payload, durable parts/finalization, full SHA-256 and applicable range reads; wrong N1 owner rejected; both owners actually used |
| Retention | Actual native files retained by two references/read pin, then exact-owner purge/repeated purge and final 404 |
| Reopen/schema | Independent PostgreSQL reconnection preserved catalogue state; mismatched schema checksum and an unrelated populated database were refused |
| Setup suite | Ten setup guards and one explicitly enabled real three-component preparation case passed (11 total, 43.31 seconds) |
| Setup recovery | Injected exception after role/database creation resumed without credential rotation or initdb; repeat setup retained N1 config/credentials, PostgreSQL version-file inode and a runtime-inserted node row |
| Runtime access | Generated SCRAM credentials authenticated; wrong password, schema/public table creation, identity update, role creation and database creation rejected |
| Restart policy | Ordinary PostgreSQL starts retained the configured private socket/port and empty TCP listen address, with generated authentication policy |
| CLI safety | Version/status/help and refused startup/update preserved six sentinel config/environment/database files; setup refused public-mode files, symlinks and FIFO; errors did not echo test secrets |
| Documentation/provenance | Local links in 14 current entry-point documents, original logo, original MX clean tree and 31 pinned client files verified |

The setup case initializes an independent N1 pool and validates it offline; it
does not start a production N1 or Origin service. Separate native tests above
exercise real N1 serving. Review-only systemd templates are not installed/reboot
proof. The setup interruption is an injected exception with orderly cleanup, not
a SIGKILL, physical power cut or storage-loss test.

## Failed attempts retained

- The umbrella SQLx crate resolved an optional SQLite native dependency that
  conflicted with inherited rusqlite. PostgreSQL-only SQLx core/driver crates
  resolved this without adding a second SQLite driver. The lockfile adds 37
  packages and removes none relative to this development base; the two
  `redox_syscall` versions coexist, not a hidden replacement. Earlier foundation
  dependency selections still require the review recorded in the older report.
- Initial extracted PostgreSQL tools lacked libpq; the matching library package
  was staged locally. No global package was installed to make a test pass.
- Initial Rust compile errors in the new foundation were corrected before the
  passing runs; compile failures remain in the logs.
- A native fixture initially purged each file before selecting the next owner.
  Deterministic budget ordering then legitimately reused one node. The test now
  retains all selected objects before cleanup and verifies both owners. This was
  a fixture assumption, not an N1 failure or an invented federation guarantee.
- Initial setup used an invalid password-bearing URL with an empty authority;
  it now supplies a valid authority and explicit private Unix-socket host.
- Setup initially omitted creation of the designated empty member directory;
  N1 correctly refused enrollment. Failed setup data was retained, not reset.
- Restart testing caught configuration that existed only as startup arguments.
  Setup now persists PostgreSQL policy in its own cluster. Reruns require a
  stopped cluster and refuse external automatic overrides before starting it.

## Evidence and remaining gates

Private evidence:

`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/`

Key files: `logs/backend-final.log`, `logs/frontend-unit.log`,
`logs/postgres-final-verified.log`, `logs/setup-restart-retest.log`,
`preparation-audit.json`, `logs/preparation-audit-final.log`.
The successful three-component fixture is
`/mnt/HDD1TB001/mx-origin-tests/setup-20261115.De1cgX/`.
Earlier setup fixtures/logs remain available. They contain private credentials;
never commit or publish them. Reproducing setup requires fresh disposable roots,
not reusing the installed fixtures as unmarked input.

**Not proven:** 100 complete workspace users, PostgreSQL business/API parity,
stateless multi-process application behavior, Office/browser workflows against
the new backend, full cancellation/restart reconciliation, native ambiguous-init
resolution, power-loss/disk-full/corruption recovery, backup/restore, existing-MX
migration, production package installation, dedicated-account systemd/reboot
activation or update rollback. First deployment must eventually install and
configure all three components, but the current tool still requires staged
trusted executables and only performs isolated development preparation.

The server/update gates and all production/multi-instance/first-deployment
qualification flags remain false. No user-count or production-readiness claim
may be based on these foundation results alone.
