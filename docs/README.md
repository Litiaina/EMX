# MX Origin documentation

[Project overview](../README.md)

**1.0.0 development target — unreleased, private, not production-qualified.**
There is no MX Origin RC.1. Normal server startup is held while direct N1 LINK
workspace integration is incomplete.

## Start here

| Question | Guide |
| --- | --- |
| What is actually implemented? | [Current status](origin-status.md) |
| How is Origin different from original MX? | [Architecture](platform.md) |
| What is the PostgreSQL/federation implementation boundary? | [Backend-only federation](origin-federation.md) |
| Does it need M1? | [Direct N1 storage](n1-storage.md) — no |
| What has to pass before release? | [Qualification gates](origin-qualification.md) |
| What has actually been verified so far? | [Operational books](origin-books-verification.md), [workflow decisions/queues](origin-workflows-verification.md), [record lifecycle](origin-lifecycle-verification.md), [relationship UI APIs](origin-relationships-verification.md), [module/field configuration](origin-configuration-verification.md), [record-data PostgreSQL subset](origin-records-verification.md), [workspace identity/configuration](origin-workspace-verification.md), [PostgreSQL/setup](origin-postgres-verification.md), [earlier foundation](origin-foundation-verification.md) — limited scope, retained failures |
| Can an existing MX deployment be converted? | [Migration boundaries](migration-and-releases.md) — not yet |
| Can this be deployed or installed as an update? | [Deployment](deployment.md), [updates](updates.md) — currently held |
| Will first installation configure PostgreSQL and N1 automatically? | [All-three-component setup](origin-first-deployment.md) — contract and development preparation |
| How do I build/test without filling the source disk? | [Development](development.md) |
| Which settings work now? | [Configuration](configuration.md) |

## Inherited workspace guides

These describe the MX workspace source inherited by Origin. They are provisional
until the affected Origin paths pass qualification; they are not deployment
instructions or claims that file operations already use LINK.

- [First modules](getting-started.md), [fields](modules-and-fields.md),
  [relationships](relationships.md), [conditional forms](conditional-forms.md).
- [Views/layouts](module-workspaces.md), [processes](module-processes.md),
  [operational books](operational-books.md).
- [Records/search](records-and-search.md), [spreadsheet imports](importing-records.md),
  [calculations/privacy](calculations-and-privacy.md), [reports](dashboards-and-reports.md).
- [Drive](drive.md), [Collaboration](collaboration.md), [Office](office.md).
- [Appearance](appearance.md), [desktop notifications](desktop-notifications.md),
  [administration/security](administration-and-security.md), [HTTP API](http-api.md).

The `/mx/v1` workspace API namespace remains inherited for client compatibility.
It is not the N1 API and does not imply use of the old storage backend.

## Historical evidence

[TESTING.md](../TESTING.md), [the inherited concurrency report](concurrency-qualification.md)
and all pages under `docs/releases/` retain original MX outcomes, hashes,
failures and limitations. Their versions and tags are **not Origin releases**.
Origin results must identify their exact source, binary, pinned N1, configuration,
hardware and retained evidence independently.
