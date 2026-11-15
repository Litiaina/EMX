# MX Origin updates and publication

[Documentation](README.md) · [Release policy](migration-and-releases.md)

**No Origin release is available.** The source target is 1.0.0 development;
normal server startup, updater execution and package-signing commands are held
before runtime configuration or DB access. Do not install inherited original MX
packages into Origin or offer Origin as an automatic original-MX upgrade.

Origin's updater identity is `litiaina-mx-origin`; its intended executable is
`litiaina-mx-origin`, service `mx-origin.service`, configuration
`mx-origin-updates.json`, override `MX_ORIGIN_UPDATE_CONFIG`, and repository
`Litiaina/MX-Origin`. A signed original-MX product manifest must be rejected
even if someone provisioned its public key accidentally.

Origin release trust is independently provisioned. The historical MX publisher
public key is provenance, not Origin release authorization. No private signing
key has been generated or published for Origin by this foundation work.

Signed-package, frontend, activation, maintenance, final backup and paired
rollback behavior is inherited code that requires renewed qualification against
Origin's identity/storage before use. A rollback after users have accepted new
LINK-backed work is a recovery decision, not permission to restore an older
database blindly.

The inherited SQLite snapshot/restore commands are not an Origin PostgreSQL
backup implementation. Before activation opens, updates must coordinate a
verified PostgreSQL recovery point with N1 retained-object/recovery ownership and
private configuration. First setup must not run during an upgrade or reinitialize
any of those components. See [automated deployment](origin-first-deployment.md).

The repository remains private until the maintainer explicitly authorizes
publication. Committing or pushing development source must not create a release,
RC.1, stable tag or public visibility.
