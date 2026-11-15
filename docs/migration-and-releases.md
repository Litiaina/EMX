# MX Origin versions, migration and release policy

[Documentation](README.md) · [Qualification](origin-qualification.md)

## Product identity and history

MX Origin is a separate system derived from original MX commit
`0899dcedaa26ab8990f4c4a228aa574e45181194`. All prior Git commits/tags and original
release notes remain preserved as original-MX history, not Origin releases.
The initial Origin push transfers `main` and its complete ancestry only;
original release tags remain local and in the original MX repository. No Origin
release tag is created by that push.

The new product targets `1.0.0` in development. That number does not announce a
stable release, reset original MX's versions, or authorize RC.1. No Origin release
tag, release assets or public visibility may be created without explicit approval.
Original MX continues with N1 Lite independently.

## No automatic migration

Origin targets federated direct N1 LINK and owns metadata in PostgreSQL; it does not require
M1. Original NCX/NDX storage is not LINK-compatible. Replacing an old engine
binary, changing a URL or opening the old database is not migration.
Normal startup is held and the provisional catalogue refuses existing databases
without Origin product identity.
The provisional PostgreSQL migration also refuses unrelated populated databases;
it creates a fresh federation schema, not a SQLite-to-PostgreSQL business migrator.

An eventual migrator must inventory every retained byte reference, including
history, copies, trash, Collaboration, branding, photos, sounds and backups.
Use an independent destination, preserve immutable source versions, save the LINK
identity before payload, verify complete readback length/SHA-256, and retain a
restart-safe per-object journal. Missing source files must remain named failures.

Initial copying can be online only with source retention/deletion coordination.
Final cutover requires a controlled write pause, drained/resolved uploads,
delta verification and atomic reference activation without changing business IDs.
Retain the original engine/data and coordinated verified recovery copies.

After users save new LINK-backed work, an old snapshot is not a lossless rollback.
Stop writes and choose verified forward recovery or reverse migration. Do not
silently discard acknowledged work or clear source storage to reclaim space.
No migrator is implemented or authorized for production at this checkpoint.

## Release hold

Before any candidate, close the [Origin gates](origin-qualification.md), retain
actual failures and obtain maintainer review. Publishing original MX or N1 test
counts as Origin qualification is forbidden. Repository privacy and explicit
candidate-publication approval remain independent of successful builds/tests.

