# Native workspace verification checkpoint

[Implementation status](origin-status.md) · [Qualification gates](origin-qualification.md)

Private development checkpoint, 22 November 2026. No Origin release, production
cutover or complete-workspace capacity certification follows from these results.
Original MX and N1 source remain unchanged. Tests, builds, logs and databases
reside under the designated HDD fixture:
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf`.

## Scope and engine identity

This checkpoint ports notification delivery, shared live state, record files,
workspace assets, conversations and Drive to PostgreSQL and native N1 LINK. The
read-only Files workspace adds source-authorized browsing and complete bounded
ZIP exports. An explicit private-file CLI configures native storage owners.
Twenty-three ordered, checksummed PostgreSQL migrations are registered.

The fixture runs PostgreSQL 17.11 and two independent release-built N1 owners,
each with a 1+0 test pool. Two HTTP routers use separate DML-only database pools
inside one Rust process. PostgreSQL and both owners share the same HDD. This is
neither physical redundancy nor a separate-application-process qualification.

| Engine evidence | Identity |
| --- | --- |
| Unmodified N1 source commit | `8d7c248f7e52bf8997bacc12c6f8b225c8f7148f` |
| Release executable | `litiaina-n1 1.0.0-RC.2`, LINK-v1, NOA v2, native n1/1 |
| Executable SHA-256 | `06d6f431474b62094c443eb452a1d90321f0038b7cc34a5d6f915fe90a760bbf` |
| Origin public client pin | `81a6cf6e93b7cd8f973b8dfa073260bc43be057a` |

The current N1 native-client and LINK source matches the vendored public-client
source. Origin uses that public contract; it does not embed engine internals.

## Final checks

| Check | Result and retained log |
| --- | --- |
| Locked all-target Rust compiler gate | Zero warnings/errors; successful completion. `native-final-compiler-gate-01.json` |
| Ordinary backend tests | 275 passed, 26 opt-in/external tests ignored. `native-final-ordinary-01.log` |
| Native PostgreSQL suite | 21 passed, two fault-fixture failures in the full run; corrected focused rerun below closes those two failures. `native-all-latest-n1-02.log` |
| Corrected native fault/pool scenarios | Three passed, including both failed scenarios and connection-cancellation isolation. `native-fault-fixture-recovery-03.log` |
| Frontend unit tests | 421 passed across 68 files. `native-final-frontend-tests-01.log` |
| Svelte checking | Zero errors/warnings. `native-final-svelte-check-01.log` |
| Python setup/quality tests | 16 tests, OK, one optional real-installer test skipped. `native-final-python-tests-02.log` |
| Controlled Files browser scenario | Chromium and Firefox passed, 23 requests each. `native-final-files-browser-02.log`, artifacts `files-ui-beESbK` |
| Optimized frontend and offline assets | Build succeeded; all 14 assets verified. Existing large-chunk advisory remains. `native-final-vite-build-01.log`, `native-final-built-assets-01.log` |
| Normal executable and operator CLI | Build, version/help/status and private registry state change passed. `native-final-cli-build-01.log`, `native-final-cli-storage-smoke-01.log` |

All 23 distinct native scenarios have passing results across the full run and
the focused rerun. **There is no single 23/23 successful full-run result.** The
ordinary backend suite includes inherited SQLite regression oracles; its count
must not be described as 275 PostgreSQL runtime scenarios. Browser checks use
controlled API responses, not a running complete Origin application.

## Concurrency and recovery evidence

The final full native run includes these successful component phases, using
unchanged 30-second client deadlines and no application-write retries:

- 100 distinct conversation members each upload a 16 KiB attachment and download
  its exact bytes through two routers/database pools and two native owners:
  **29.458313639 seconds** for the measured phase.
- 100 distinct conversation message senders: **10.281933763 seconds**.
- 100 real WebSockets exercise private notification delivery, hydration, replay,
  duplicate prevention and revocation: **22,838 milliseconds** for the Node
  scenario. This is not browser/OS notification proof.

The corrected fault rerun also passes 100 distinct logged-in record-file users,
with exact-byte downloads through both routers/pools and native owners:
**16.938237935 seconds** for its measured phase. The three-test rerun takes
156.41 seconds including setup, correctness and intentional fault injection.

Native admission limits and deadlines were not increased. Changes remove
unnecessary exclusive conversation admission, release native slots before SQL
receipt commits, reuse only complete healthy authenticated connections, and
discard interrupted or cancelled frames. A read-only Ping checks idle connections
before reuse; application mutations are not silently retried. Removing an unused
foreground PostgreSQL NOTIFY avoids global notification-queue commit contention;
the real commit-ordered publication channel and polling remain.

The 29.46-second conversation phase has little margin on this shared HDD. These
passes do not establish a mixed whole-workspace guarantee, separate replaceable
application processes, more than 100 users, or 100 graphical Office editors.

## Retained failures and fixture corrections

Earlier full-suite evidence (`native-all-latest-n1-01.log`) records 19 passes and
two failures: repeated 100-user conversation-file requests and the live-socket
deadline. The optimizations above precede the final full native run; both of
those workloads then pass. Earlier failures remain evidence, not passing runs.

The final full run's two failures are in its transport-fault fixture. After
healthy connection reuse was added, refusing only new TCP accepts did not make
already pooled connections unavailable. The fixture now refuses traffic on
existing connections too, resets its finalize marker per reply, and aborts/joins
idle proxy sockets during teardown after transfer workers finish. The original
outage, lost-acknowledgement, immutable identity, changed-content and exact-byte
assertions remain. Both corrected scenarios pass in the focused rerun. No
product code changed between that full run and the fault-fixture rerun.

The initial browser invocation could not find its default Chromium executable;
the successful run uses explicit installed Chromium/Firefox paths without
downloading browsers. An initial Python invocation lacked the setup module path;
the corrected invocation supplies `PYTHONPATH=deploy`. These failed harness runs
are retained separately.

## Still held

Calls, imports, reports/search/query/dashboard paths, backup/updater recovery,
complete runtime activation, production installation and original-MX data
conversion still need migration/integration and verification. Mixed-workspace,
separate-process, real browser/OS delivery, restart and backup/restore gates remain.
Lost allocation acknowledgements and crashed persistent reader pins retain
conservative reconciliation boundaries. SFTP and WebDAV are not implemented.

Normal server startup and release remain held. The compiler/push gate allows a
verified development checkpoint; it does not mark the migration complete or
authorize a release, deployment, visibility change or production data conversion.

The subsequent [shared call-control checkpoint](origin-calls-verification.md)
ports the call-state/signaling boundary separately. The held list above records
the scope of this earlier native-files checkpoint.
