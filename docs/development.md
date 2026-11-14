# MX Origin development

[Documentation](README.md) · [Status](origin-status.md)

Canonical source: the separate `mx-origin` checkout. Original MX and N1 source
remain untouched. Preserve original MX ancestry and tags; use the new private
`Litiaina/MX-Origin` remote for Origin work. Do not push back to original MX.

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

- `src/origin/`: new identity, direct native client and provisional SQLite catalogue.
- `vendor/n1-client/`: unchanged public N1 client/contracts at the recorded commit.
- `src/api/`: inherited workspace behavior; file consumers still need integration.
- `src/updates/`: independent product/feed identities; operational qualification held.
- `frontend/`: inherited workspace UI with Origin identity/version preparation.

The working read-only CLI is documented in [configuration](configuration.md).
The regular server is deliberately disabled before runtime initialization.

## Verification

Run focused Origin unit checks, then inherited workspace regressions, followed by
real isolated N1 contract, streaming, restart/fault and 100-user mixed tests.
Inherited HTTP storage mocks are not direct LINK verification. Add actual native
protocol/recovery tests and retain evidence for every gate.

Use `cargo test --locked origin::` for focused foundation checks after setting
the HDD paths. Build from the same locked dependency graph used for tests.
Frontend/backend package identities and versions must match; new bundles must
not overwrite the original MX frontend or claim inherited hashes as Origin output.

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

