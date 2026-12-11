# EMX documentation

[Project overview](../README.md)

EMX stands for **Extended Modular eXchange**. Existing EMX deployments use the
`litiaina-mx-origin` executable, `mx-origin` service and configuration names,
and `/mx/v1` API paths.

**EMX 1.0.0-rc.1** is available for managed single-server pilots with
PostgreSQL and N1 LINK. See the [RC.1 release notes](releases/emx-1.0.0-rc.1.md)
and [deployment guide](deployment.md).

## Start here

| Question | Guide |
| --- | --- |
| What is actually implemented? | [Current status](origin-status.md) |
| How is EMX different from original MX? | [Architecture](platform.md) |
| What is the PostgreSQL/federation implementation boundary? | [Backend-only federation](origin-federation.md) |
| Does it need M1? | [Direct N1 storage](n1-storage.md) — no |
| What has to pass before release? | [Qualification gates](origin-qualification.md) |
| What is the latest native regression result? | [Native workspace checkpoint](origin-native-workspace-verification.md) — clean compiler, scoped 100-user phases and retained fault-fixture failures/rerun |
| What has actually been verified so far? | [Operational books](origin-books-verification.md), [workflow decisions/queues](origin-workflows-verification.md), [record lifecycle](origin-lifecycle-verification.md), [relationship UI APIs](origin-relationships-verification.md), [module/field configuration](origin-configuration-verification.md), [record-data PostgreSQL subset](origin-records-verification.md), [workspace identity/configuration](origin-workspace-verification.md), [PostgreSQL/setup](origin-postgres-verification.md), [earlier foundation](origin-foundation-verification.md) — limited scope, retained failures |
| Can an existing MX deployment be converted? | [Migration boundaries](migration-and-releases.md) — not yet |
| How do I install or update EMX? | [Deployment](deployment.md) and [managed updates](updates.md) |
| How do I prepare PostgreSQL and N1? | [First deployment](origin-first-deployment.md) |
| How are prepared native owners registered? | [Native storage configuration](origin-storage-configuration.md) — explicit private-file enrollment, activation and verified endpoint changes |
| How do I build/test without filling the source disk? | [Development](development.md) |
| How do I review features in a test environment? | [Isolated local preview](origin-local-preview.md) |
| Where do I get help or report a vulnerability? | [Support](../SUPPORT.md) and [security policy](../SECURITY.md) |
| How are warning-heavy pushes prevented? | [Compiler and push quality gate](origin-compiler-quality.md) |
| What is verified for notification delivery? | [Native inbox verification](origin-notifications-verification.md) and [shared live verification](origin-live-verification.md) — browser/OS and separate-process qualification still held |
| Is call state shared across instances? | [Shared call control](origin-calls-verification.md) — PostgreSQL sessions and private expiring signaling; media qualification remains separate |
| Are branding, photos and custom sounds native? | [Workspace asset verification](origin-assets-verification.md) — native metadata/transfer component checks, not complete migration |
| What native file paths have been verified? | [Record file migration](origin-files-verification.md) — scoped evidence, not full migration |
| Is Drive using PostgreSQL and native LINK? | [Drive verification](origin-drive-verification.md) — resumed uploads, Office versions, transfers and sharing; full-workspace capacity still held |
| Can users find and export files without a storage console? | [Files workspace](origin-files-workspace.md) and [verification](origin-files-workspace-verification.md) — read-only, administrator-controlled; not SFTP/WebDAV |
| Which settings work now? | [Configuration](configuration.md) |

## Inherited workspace guides

These describe the MX workspace source inherited by EMX. They are provisional
until the affected EMX paths pass qualification; they are not deployment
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
failures and limitations. Their versions and tags are **not EMX releases**.
EMX results must identify their exact source, binary, pinned N1, configuration,
hardware and retained evidence independently.
