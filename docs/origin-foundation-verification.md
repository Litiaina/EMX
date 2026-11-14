# MX Origin foundation verification — 15 November 2026

[Documentation](README.md) · [Implementation status](origin-status.md) ·
[Release gates](origin-qualification.md)

**Development checkpoint only. Not release qualification. No Origin RC.1.**
This report records pre-commit verification of the Origin foundation on the
preserved original-MX baseline. At verification time, the GitHub repository was
private and empty and the source had not been pushed. A subsequent development
commit/push does not change these test results into release qualification.
No Origin release or production deployment is authorized by this report.

## Scope and isolation

- Original MX baseline: `0899dcedaa26ab8990f4c4a228aa574e45181194`.
  All 50 original commits and historical tags remain in the independent checkout.
- Original MX and N1 working trees remained clean and their HEADs unchanged.
- All 31 exported public N1 client/contract/license files were byte-compared
  against `81a6cf6e93b7cd8f973b8dfa073260bc43be057a`. Packaging glue is separate.
- No M1 process, database or API was used. N1 source was not modified.
- Build tools: Rust/Cargo 1.98.0; Node.js 24.21.0. Rust development/test profile,
  not a release-build capacity test.
- Build outputs, dependency caches, temporary files, databases and logs were
  confined to private directories on the mounted HDDs. Source remained in the
  independent `mx-origin` checkout.
- The disposable N1 fixture used 1 data + 1 parity member across two separate
  XFS filesystems: `/dev/sda1` and `/dev/sdb1`. This run did not test disk failure.
- N1 listened only on `127.0.0.1:49181`, with a fresh private CA, an IP-only
  server certificate and a disposable fragment. No production credentials,
  fragments, member roots, services or databases were reused.

The N1 server was the retained `litiaina-n1-staged02` executable, SHA-256
`b08686c7e392ae2fabe30632f56faaac306caddd4ac505fda2551952341eddc5`.
It was **not freshly rebuilt for this run**. The client pin above must not be
misrepresented as proof of that executable's source commit or latest-build status.

## Outcomes

| Check | Result and boundary |
| --- | --- |
| Backend regressions and Origin unit tests | 267 passed, 0 failed, 3 explicitly opt-in tests skipped; final run 50.96 seconds |
| Frontend unit tests | 409 passed across 66 files |
| Frontend build | Metadata/Office checksum verification, Svelte checks (0 errors, 0 warnings), Vite build and 14-asset verification passed; output on HDD |
| Native fixture | One explicitly invoked live test passed; not counted as passing merely because it was ignored in the ordinary suite |
| Payloads | 0, 7, 65,539 and 2,097,159 bytes: allocation, persisted catalogue key, durable parts, exact finalization, full hash-verified download and applicable range reads |
| Retry behavior | Reconnect and repeat exact part/finalize; changed part rejected with 409; no automatic replay as a new object |
| Lifecycle | Two retained references prevented retirement; removing both allowed journaled purge; same-key purge replay and final 404 verified |
| TLS | Trusted private CA succeeded; unknown issuer and wrong hostname were explicitly rejected as certificate failures |
| Catalogue callers | 100 simultaneous callers completed through the existing FIFO SQLite writer admission, retaining 100 distinct ready objects/owner references and an intact database |
| Native read probes | 100 concurrent tasks through an 8-connection bound; no file editing or uploads in this phase |
| CLI safety | Version/help/status and refused server/update/unknown commands left six sentinel MX/Origin config, environment and database files unchanged; read-only inspection also made no deployment writes |
| Update identity | A genuinely signed original-MX product fixture was rejected; Origin feed/service/binary identity is separate |
| History and branding | Complete non-shallow ancestry and unchanged original logo bytes verified |
| Documentation | The 13 current entry-point guides had no missing local Markdown-link targets |

The built Origin development executable had SHA-256
`191b3330594a135eeab64518148d293d1efe325d24f86e8f9b90d2636a111893`.
Unused-foundation warnings remain because the native catalogue/transport are not
yet integrated into workspace routes. They are not evidence of integration.

## Failed attempts retained

- The first backend run lacked the renamed regression configuration; 14 inherited
  Drive tests failed through a poisoned configuration initializer. The final
  suite ran from the isolated HDD fixture with explicit parser defaults, not
  from an original production configuration.
- The first catalogue stress test raced 100 independent SQLite writers and
  returned `DatabaseBusy`. It was replaced with an explicit test of the existing
  application FIFO admission. No blanket claim that unconstrained SQLite writers
  succeed is made; catalogue integration must use that admission too.
- The first native probe burst returned 429 under the fixture's default limiter.
  Only this disposable fixture's rate limiter was then disabled. Admission stayed
  bounded at eight Origin connections. This is a configuration-conditioned pass,
  not evidence that every production limiter setting supports that burst.
- A TLS negative test initially expected an enum-style error label while the
  client returned the correct human-readable hostname rejection. The assertion
  was corrected; certificate verification was never disabled.
- Four frontend assertions initially referred to original-MX session/version
  fixtures. They were updated to assert the independent Origin identity; all
  behavior/security assertions remain active.

## Dependency review still required

Adding the native client with offline resolution also selected cached compatible
versions for existing lockfile entries: `fastrand` 2.5.0 → 2.4.1, `schannel`
0.1.29 → 0.1.28, `js-sys`/`web-sys` 0.3.103 → 0.3.90, the `wasm-bindgen`
0.2.126 family → 0.2.113, `wasm-bindgen-futures` 0.4.76 → 0.4.63,
`wasip2` 1.0.4+wasi-0.2.12 → 1.0.2+wasi-0.2.9 and `wit-bindgen`
0.57.1 → 0.51.0. These are recorded, not silently treated as unchanged MX
dependencies. Review/reconcile the lockfile and rerun applicable gates before
release; this Linux run does not qualify Windows, WASI or Rust/WASM targets.

## Evidence and open gates

Private local evidence is retained at:

`/mnt/HDD1TB001/mx-origin-tests/foundation-20261115.e2S3zf/`

Key files: `native-unit-final.log`, `frontend-unit-retest.log`,
`frontend-build.log`, `native-live-final.log`, `foundation-audit.json`,
`foundation-audit.log` and `verify-origin.mjs`. Earlier failed logs are retained.
Fixture secrets/signing material must never be committed or attached to support
reports. The isolated N1 service is stopped after verification.

**This does not prove 100 concurrent workspace users.** No complete Origin
business/file API, browser session, Office save, migration, restart reconciliation,
disk-full/corruption response, power-loss durability or paired backup/restore
acceptance was exercised. Those remain required in the
[qualification gates](origin-qualification.md). Normal server/update startup
remains intentionally held before configuration/database access.
