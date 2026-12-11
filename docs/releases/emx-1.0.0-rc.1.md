# EMX 1.0.0-rc.1

EMX is the Extended Modular eXchange workspace. This first candidate is for
fresh, controlled single-server deployments with PostgreSQL and native N1 LINK.
PostgreSQL holds workspace metadata and N1 stores the file objects.

- Configurable modules, records, approvals, operational books and dashboards.
- Workspace-wide search, Files, Drive, Office documents and Collaboration.
- Search across fields and linked records, with whole numeric IDs ranked first,
  accent-insensitive name matching, OCR excerpts and partial results when a
  category times out.
- Signed binary and frontend updates through an independent maintenance worker.
- Paired PostgreSQL and N1 backup, with verified recovery after an interrupted
  activation or restore.

The single-server qualification held 100 authenticated sessions on two EMX
processes, with PostgreSQL and N1 on separate HDDs. It exercised record edits,
search, uploads, downloads, chat, an Office editing session and a concurrent
CSV import. See the [qualification results](../origin-qualification.md).

The targeted search benchmark returned the expected record first for all 100
simultaneous requests against 100,000 records. Request p95 was 106 ms on that
fixture. Chromium and Firefox checks covered file preview, OCR and search
navigation.

The Linux x86-64 package contains the EMX binary and matching frontend. Use
the [deployment guide](../origin-first-deployment.md) and
[managed updates guide](../updates.md) to provision PostgreSQL, N1 and the
independent maintenance worker. Use the EMX release public key to verify a
package before installing it.

First-time pilot installations bootstrap the signed `.mxupdate` package.
Managed installations can discover future candidates on the `rc` channel.
Private GitHub feeds require a read-only repository token in the updater
worker environment.
Use the same signed package for an offline installation or update.

The pilot requires separate recovery targets. Existing original-MX deployments
require a planned migration of their SQLite records and retained file content.
Cross-host recovery and physical power-loss durability still require
qualification.
