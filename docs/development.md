# EMX development

[Documentation](README.md) · [Status](origin-status.md)

Canonical source: the separate `mx-origin` checkout. Original MX and N1 source
remain untouched. Preserve original MX ancestry and tags; use the new private
`Litiaina/MX-Origin` remote for EMX work. Do not push back to original MX.

## Disk safety

Use only a verified mounted designated HDD for new Cargo/npm caches, build output,
temporary directories, browser profiles, synthetic data and reports. Source edits
belong in the canonical checkout. A directory named after a disk is not proof
that the disk is mounted; verify it with `findmnt`.

Set explicit `CARGO_HOME`, `CARGO_TARGET_DIR`, `TMPDIR`, npm cache and frontend
build/cache destinations under a fresh private HDD directory. Keep caches and
node_modules out of Git. No production fixture or private credentials belong
in source control. Builds must not start production services or alter N1 source.

## Code map

- `src/origin/`: new identity and direct native client; historical SQLite prototype.
- `src/origin/postgres/`: async PostgreSQL driver, federation schema/repository,
  account/module/settings/field/record/configuration repositories, explicit schema preparation/read-only
  runtime verification and opt-in real PostgreSQL/two-N1/HTTP tests.
- `src/origin/workspace/`: ported HTTP contracts and the mandatory unported-route
  gate. Do not bind a legacy SQLite handler as a temporary fallback.
- `deploy/origin_setup.py`: isolated three-component preparation, not host activation.
- `vendor/n1-client/`: unchanged public N1 client/contracts at the recorded commit.
- `src/api/`: inherited workspace behavior; file consumers still need integration.
- `src/updates/`: independent product/feed identities; operational qualification held.
- `frontend/`: inherited workspace UI with EMX identity/version preparation.

The working read-only CLI is documented in [configuration](configuration.md).
The explicit mutating deployment-preparation command is separately documented in
[first setup](origin-first-deployment.md); it is never invoked by ordinary startup.
The regular server is deliberately disabled before runtime initialization.

## Verification

Run focused EMX unit checks, then inherited workspace regressions, followed by
real isolated N1 contract, streaming, restart/fault and 100-user mixed tests.
Inherited HTTP storage mocks are not direct LINK verification. Add actual native
protocol/recovery tests and retain evidence for every gate.

Real PostgreSQL tests require `MX_ORIGIN_PG_TEST_CONFIRM=isolated-disposable-cluster`
and `MX_ORIGIN_PG_TEST_ROOT` pointing at the isolated cluster fixture on the test HDD.
The two-native-owner test additionally requires
`MX_ORIGIN_PG_N1_TEST_CONFIRM=two-disposable-native-owners`. Invoke them explicitly
with `cargo test --locked origin::postgres::tests:: -- --ignored --nocapture`.
These environment gates are test-only, not runtime configuration.

The real HTTP subset additionally requires
`MX_ORIGIN_WORKSPACE_TEST_CONFIRM=isolated-http-identities`, a synthetic
`AUTH_KEYS` bootstrap value and synthetic `JWT_SECRET` (32+ characters). Compile
first and run the test executable from the private HDD configuration fixture with
`origin::postgres::workspace_tests:: --ignored --nocapture`. Never use production
credentials. Tests create their own disposable PostgreSQL databases/runtime role,
launch two loopback routers and assert the configured SQLite file remains absent.
The 100-account identity/settings scenario is not 100 full workspace users.
`origin::postgres::schema_tests::`, `origin::postgres::record_tests::`,
`origin::postgres::configuration_tests::`, `origin::postgres::lifecycle_tests::`,
`origin::postgres::workflow_tests::` and `origin::postgres::books::tests::` use the
same explicit disposable-cluster/authentication gates for native field and record
data. Run real database creation separately from disk-intensive legacy regressions;
retain timeouts rather than increasing runtime deadlines to force a pass.

Run `origin::postgres::import_tests:: --ignored --nocapture` from that same fixture
to exercise row correction, duplicate protection and transaction recovery.
Set `EMX_IMPORT_TEST_SCALE=10500` to include a 10,500-row CSV import with
overlapping interactive record saves.

Run setup guards with `PYTHONDONTWRITEBYTECODE=1`, HDD `TMPDIR`, and
`python3 -m unittest discover -s deploy -p test_origin_setup.py -v`.
Use a short temporary-directory path: PostgreSQL's Unix-socket path limit also
applies to the generated fixture. Do not bypass that guard or move tests to NVMe.
The real setup case is separately opt-in and requires explicit staged tool paths
and a disposable HDD root; see the test source. An ordinary skipped invocation
does not count as real setup verification.

Use `cargo test --locked origin::` for focused foundation checks after setting
the HDD paths. Build from the same locked dependency graph used for tests.
Frontend/backend package identities and versions must match; new bundles must
not overwrite the original MX frontend or claim inherited hashes as EMX output.

Inherited Drive unit tests still read the provisional INI defaults. For the full
regression suite, compile with `cargo test --locked --no-run`, then execute the
resulting test binary from an isolated HDD fixture containing its own
`mx-origin.config`. Never copy a production config/database or create one in the
source checkout merely to satisfy tests. Focused `origin::` tests do not need that
legacy configuration. The real N1 test is opt-in, explicitly guarded and requires
an independently enrolled disposable fragment; see the
[foundation report](origin-foundation-verification.md) for the retained run.

See [qualification requirements](origin-qualification.md) and
[historical evidence](../TESTING.md). Do not publish a release or change repository
visibility while preparing or verifying development source.

