# MX Origin deployment

[Documentation](README.md) · [Status](origin-status.md)

**Do not deploy this development checkpoint into production.** Version 1.0.0 is
the new product target, not a published stable release or RC.1. The repository
is private and ordinary service/update startup is intentionally held before
configuration/database access.

The executable is `litiaina-mx-origin`. Intended deployment identities are
`mx-origin.config`, `mx-origin.env`, an independent `mx-origin.db`, independent
TLS/credentials, `mx-origin.service` and `mx-origin-updates.json`.
Do not use the original MX deployment directory, service, database, updater root
or N1 Lite member roots.

## Safe work now

Build and run `--version`, `--help`, `--origin-status` or the read-only
`--origin-storage-check` against an isolated configured N1 native endpoint.
Keep all generated build/test/runtime data on designated mounted HDD storage.

The checked-in service/package machinery is inherited preparation. It does not
make this checkpoint installable. Normal startup and update/package commands
remain blocked until direct LINK integration and qualification are complete.
No production service is installed/restarted by cloning or building this repo.

Before deployment can open, close the [qualification gates](origin-qualification.md),
provide a tested clean-install procedure, independently provision Origin signing
trust and retain verified full recovery copies. Migration is a separate operator
workflow, not an application update.
