# Isolated local development preview

[Implementation status](origin-status.md) · [Native storage setup](origin-storage-configuration.md)

An explicit development command can serve implemented Origin features for local
browser review while ordinary server startup, updates and release remain held:

```sh
litiaina-mx-origin --origin-preview /private/test/config/database-runtime.json
```

Run from the designated test-disk working directory containing the complete
`mx-origin.env` and `mx-origin.config`. Keep builds, frontend assets, logs,
temporary files, PostgreSQL data and native N1 members on the test disk. This
command does not prepare or migrate a database, enroll storage, copy production
data, initialize SQLite or qualify a release.

The prepared PostgreSQL database must be named `origin_preview_` followed by
32 UUID hex characters. It must use a local Unix socket and an unprivileged
runtime role without superuser, database/role creation or RLS bypass authority.
The private runtime file and installed Origin migration checksums undergo the
same checks as other runtime commands. An ordinary database name or a superuser
connection is refused before serving requests. Prepare the schema and native
registry explicitly using the existing operator commands first.

Set `[server] host=0.0.0.0` in that preview's INI file to inspect it from another
PC. Use distinct HTTP/HTTPS ports and a certificate covering the workstation's
LAN address. The HTTP port redirects to HTTPS. Do not alter another deployment's
INI file, certificates, bootstrap key or storage owners.

The registration key comes from `AUTH_KEYS` in the preview's private environment
file. With a fresh empty database, use the first-login setup form to create the
super-administrator account and choose its password. The bootstrap key is not an
N1 credential or an existing administrator password.

Unported APIs continue to return HTTP 503. The public
`/mx/v1/system/update-health` endpoint returns HTTP 200 when PostgreSQL can
serve the live call-participant query, and 503 when that query fails or times
out. It reports the running version and updater availability separately.
Updater activation is unavailable in the preview. Native file, notification and
live workers use only the prepared database and enrolled storage owners.

## Local verification

The 22 November 2026 preview uses a fresh PostgreSQL database and a dedicated
release-built native N1 1+0 test owner. All generated files remain under
`/mnt/HDD1TB001/mx-origin-tests/local-preview-20261122.t70o4z_o`;
the short browser scratch directory is also on that HDD.

The opt-in `real_postgres_isolated_preview_database_boundary` scenario passes
(2.67 seconds): an ordinary database name and a superuser connection are refused,
while a prepared preview database with the DML-only role is accepted. Ordinary
server startup still refuses to activate.

The HTTPS preview listens on all interfaces with the certificate configured
for the workstation. The bootstrap status reflects whether the preview
database already has a super-administrator. PostgreSQL and native storage
access remain scoped to this test deployment.
