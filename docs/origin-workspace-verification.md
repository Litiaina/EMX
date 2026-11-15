# PostgreSQL workspace subset verification

15 November 2026 · [Status](origin-status.md) · [Earlier foundation](origin-postgres-verification.md)

**Verified development checkpoint, not a completed backend swap or a release.**
The database, storage and installation qualification flags remain false. Ordinary
server startup, update activation and release signing remain held. Original MX
and N1 source are unchanged. Only the private MX Origin repository is in scope.

## Implemented and tested subset

- Native PostgreSQL authentication, bootstrap, accounts, access/refresh tokens,
  role/email/password revocation, TOTP, recovery codes and administrator resets.
- PostgreSQL audit storage/listing with append-only enforcement.
- Blank-by-default module creation/listing, role caps and default-denied account
  grants, including revision conflict checks.
- Personal preferences, deployment appearance and independent upload policy.
- Ordered, checksummed migrations and read-only runtime schema verification with
  non-superuser DML credentials. Runtime credentials cannot create/upgrade schemas.
- A mandatory router gate that refuses unported routes rather than calling
  inherited SQLite handlers. The intended server path no longer initializes
  SQLite or starts the legacy checkpoint/outbox/Drive workers.
- Backend-independent relationship configuration validation, preserving existing
  link, lookup, incoming-total and auto-fill rules and typed source-read errors.
  This extraction is **not** a completed PostgreSQL field/record implementation.

These are the existing HTTP/domain contracts ported to a new backend, not new
workspace features or a claim that all application endpoints are operational.

## Verification environment

Source base: `5ba2ff8e7dc05b2929b9b8a89c972692fec93191`, plus the verified
PostgreSQL/workspace checkpoint. The tested development executable SHA-256 is:

`4e134fe7737dd1184222f12ed730f313bbd9ad0bfa0c1d945a5c05e42f81286c`.

Builds used the locked dependency graph, development/test profiles and the
existing HDD-only Cargo home/target. This is not an optimized release benchmark.
Source remains in the canonical `mx-origin` checkout; caches, temporary data,
synthetic databases and logs are on mounted `/mnt/HDD1TB001` (`/dev/sda1`, XFS).

PostgreSQL 17.11 ran unprivileged on a private Unix socket with `fsync`,
`synchronous_commit` and `full_page_writes` enabled. It allowed 40 connections
and 64 MiB shared buffers. The HTTP scenario used two independent eight-connection
pools and two loopback Axum routers, both with the actual non-superuser runtime
role. Bootstrap/JWT/password values were synthetic fixture credentials.

The native tests used two independent N1 processes/pools with 1+0 geometry,
both on the same HDD. The retained N1 executable SHA-256 is
`b08686c7e392ae2fabe30632f56faaac306caddd4ac505fda2551952341eddc5`.
It was not rebuilt from current N1 HEAD. The public client remains pinned to
`81a6cf6e93b7cd8f973b8dfa073260bc43be057a`. No latest-N1, independent-disk
redundancy, HA or physical-power-loss qualification is implied.

## Results

| Check | Result and limits |
| --- | --- |
| Locked backend build | Development executable and test executable built successfully; unused inherited/unported-code warnings remain visible |
| Ordinary backend regressions | 273 passed, 0 failed, 7 opt-in ignored; 118.21 seconds |
| Frontend regressions | 409 passed across 66 files; 11.85 seconds; no UI source changes |
| Real PostgreSQL HTTP/schema suite | 2 explicitly invoked opt-in tests passed; 75.37 seconds |
| Real PostgreSQL/federated N1 suite | 2 explicitly invoked opt-in tests passed; 47.51 seconds |
| Setup preparation | 12 passed, including a real fresh three-component preparation and interrupted/repeated setup; 19.986 seconds |
| CLI/provenance audit | Setup/runtime-file secret redaction and public-mode/symlink/FIFO/oversize refusal, six unchanged sentinel files, 31 pinned client files, original logo and links in 16 documents verified |
| Development metadata | Origin/frontend 1.0.0 metadata matched; unreleased status retained |

Four of the seven opt-in backend tests were explicitly invoked above. The old
NOA-v1 fixture, optional host LibreOffice converter and earlier standalone native
fixture were not invoked in this checkpoint; they are not counted as passes.
The earlier [foundation report](origin-postgres-verification.md) retains its own
results, executable hashes and failed attempts. It is not overwritten by this run.

### Identity, security and configuration behavior

The HTTP test races twelve first-administrator requests across two routers and
requires exactly one account creation. It then creates, logs in and loads
sessions/preferences for 100 distinct accounts concurrently. It verifies actual
authorization, default-denied module access, role caps, duplicate-name module
creation, unique slugs/default positions, grant and preference revision races,
per-account preference isolation, and upload-policy preservation during branding
saves. Profile/security changes invalidate old tokens; self-service cannot grant
administrator access.

TOTP checks include pending expiry/cancellation, confirmation, recovery-code
regeneration, disable and administrator resets. Twenty concurrent uses of one
recovery code yield exactly one successful login. A failed unique-email mutation
rolls back recovery consumption. Account deletion, append-only audit and database
reopen checks pass. The inherited SQLite fixture filename remains absent
throughout: these HTTP operations do not open a SQLite fallback.

### Migrations, native ownership and durability boundaries

Read-only startup refuses an incomplete workspace schema without creating it.
Explicit ordered migrations preserve existing federation data. Tampered migration
checksums and unrelated populated databases are refused without resetting data.

The federation test runs 100 independent metadata lifecycles through two pools,
with immutable placement, reservation idempotency, worker fencing, retention/purge
races, draining/offline routing and reconnect checks. The native test uses both
actual N1 owners for 0, 7, 65,539 and 2,097,159-byte payloads and checks complete
hashes, applicable ranges, wrong-owner rejection, retained references/read pins
and exact-owner purge replay.

This is **not** 100 complete workspace users, 100 browsers/editors, a mixed
record/upload/Office soak, or proof of full multi-instance/stateless operation.

### First-setup checks and retained failure

The first setup invocation passed actual preparation/replay, but three safety
assertions and one read-only-plan test failed before reaching their intended
guard: the long generated test directory exceeded PostgreSQL's socket-path limit.
That failed run remains in `logs/workspace-checkpoint-setup.log`; it is not counted
as a passing suite. The fixture now uses a shorter generated name on the same HDD,
with an explicit test for overlong socket-path refusal. The runtime path limit
was not relaxed. All twelve setup tests passed on a new disposable installation:

`/mnt/HDD1TB001/mx-origin-tests/setup-workspace2-20261115.sWpC7q/`.

The suite verifies generated SCRAM runtime authentication, DDL/role/database
creation denial, no credential rotation or reinitialization on replay, retained
sentinel rows/N1 configuration and private policy after a plain PostgreSQL restart.
The interruption is an injected exception with orderly cleanup, not a physical
power cut. Services are not installed or activated by preparation.

## Private evidence and remaining work

Evidence root:
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf/`.

Logs: `logs/workspace-checkpoint-compile.log`,
`logs/workspace-checkpoint-build.log`, `logs/workspace-checkpoint-backend.log`,
`logs/workspace-checkpoint-frontend.log`, `logs/workspace-checkpoint-http.log`,
`logs/workspace-checkpoint-federation-native.log` and
`logs/workspace-checkpoint-setup.log`, `logs/workspace-checkpoint-setup-retest.log`
and `logs/workspace-checkpoint-audit.log`; the non-sensitive audit summary is
`workspace-checkpoint-audit.json`.

Fixtures contain private generated credentials and must not be committed or
published. Source tests/documentation, not databases, logs or executables, belong
in the development commit.

Records, field persistence/mutations, relationships at record runtime, reports,
imports, Collaboration, Drive, attachments, Office saves, notifications, shared
events/presence/workers, backups, updater recovery, existing-MX migration and
production installation/reboot behavior still need implementation and parity
qualification. SQLite remains a compiled dependency during that port; it is not
a selectable Origin runtime backend. No release or production deployment is
authorized by this checkpoint.
