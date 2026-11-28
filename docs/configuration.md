# EMX configuration

[Documentation](README.md) · [Status](origin-status.md)

**Development-only; normal runtime startup is held.**
Do not copy original MX configuration and expect a storage-engine conversion.

## Working CLI

- `--version`: built-in product/version; no configuration, database or N1 access.
- `--origin-status`: machine-readable implementation/release status; no writes.
- `--origin-storage-check NATIVE_URL FRAGMENT [CA_PEM]`: authenticated read-only
  N1 LINK ping and pool discovery.
- `--origin-database-check PRIVATE_RUNTIME_SETTINGS_JSON`: connect with the
  generated runtime role and verify the complete installed migration registry
  without running migrations or starting the server.
- `--help`: supported commands and the development hold.

Explicit **mutating preparation** is separate:
`--origin-database-prepare PRIVATE_SETTINGS_JSON` checks an owner-only regular
file, prepares only the EMX schema and grants runtime DML. The generated
file contains a migration-role URL, explicit transport choice and runtime role.
It does not create roles/databases on normal startup. The
[three-component setup tool](origin-first-deployment.md) generates these privately;
operators are not expected to write SQL or connection settings manually.

The native check obtains its secret from `N1_MX_ORIGIN_SECRET` in the process
environment. Provision it privately; never include it in command arguments,
screenshots, logs, Git or a public support report. The check does not load
`mx.env` or import the original MX secret.

Use verified `n1s://hostname:port` for network connections. The optional CA PEM
is process-local trust for that peer; it is not a key file. Wrong certificates
fail without insecure fallback. `n1://127.0.0.1:port` and `n1://[::1]:port`
are limited to isolated loopback testing.

## Runtime configuration still being integrated

EMX uses independent `mx-origin.config`, `mx-origin.env` and
`mx-origin-updates.json` names. Its database must be separate from original MX.
The target database is PostgreSQL only. SQLite remains inherited source pending
the business-layer port; it is not a selectable EMX runtime fallback.
The inherited INI parser/template remains provisional while the direct native
transport/catalogue is connected. Its legacy HTTP settings are not a supported
EMX storage configuration.

Uploads, permissions, Office and business settings retain their inherited source
until tested through EMX. Final configuration documentation must name the
actual runtime keys and include startup validation/invalid-config tests before
the deployment gate opens. No runtime setting may silently select M1, HTTP NOA v1,
N1 Lite or insecure TLS as fallback.

## PostgreSQL runtime contract (startup still held)

The intended server path reads `MX_ORIGIN_DATABASE_CONFIG`, or
`config/database-runtime.json` when the environment override is absent. Normal
startup remains refused before this happens. The deployment tool generates the
private file; do not copy the migration-role file into a runtime service.

The runtime JSON contains `url`, explicit `local_plaintext`, optional `ca_file`,
`max_connections`, optional `min_connections` (default 0), and optional
`acquire_timeout_seconds` (default 10). Unknown properties, contradictory transport
settings, nonregular files, symlinks, public permissions and files owned by another
user are refused. URLs may contain credentials; never paste the file into logs,
Git, a support ticket or a CLI argument. Only its path is a CLI argument.

The runtime role verifies the EMX product marker and the entire ordered
migration/checksum registry read-only. It cannot run migrations or adopt another
application database. The installer/migrator applies upgrades explicitly.

Workspace search uses PostgreSQL's bundled `pg_trgm` extension to index
partial matches in record values and attachment names. Install the matching
PostgreSQL package that provides `pg_trgm` on the database host before schema
preparation. The migration role creates the extension and indexes.

`src/origin/postgres` accepts an explicit private PostgreSQL URL, transport policy,
minimum/maximum pool size and acquisition deadline. It does not discover a URL
from original MX, create a database, run migrations or connect as a side effect of
`--version`, `--origin-status`, or a refused server startup.

Verified TLS forces `verify-full` even when a URL requests weaker TLS. Explicit
local plaintext is restricted to numeric loopback or Unix sockets. Pool bounds
are validated; SQL text logging is disabled. Runtime errors retain SQLSTATE or a
bounded category, never the DSN, SQL detail or upstream field values.

The provisional sessions use synchronous commits, 10-second statement and
5-second lock timeouts and a 15-second idle-transaction timeout. These are
foundation defaults, not a final sizing policy for all reports/imports.
Migrations are explicit, serialized ONLY at migration scope and transactional.
No automatic retry surrounds N1 mutations.

The node registry stores `env:SECRET_NAME` references, not fragment secrets.
Actual secrets remain deployment configuration. Endpoint trust, fragment scope,
pool geometry, placement budgets and fleet health still need complete operator
configuration and validation; no new UI configuration is being advertised.

