# PostgreSQL and independent N1 storage federation

[Documentation](README.md) · [Status](origin-status.md) · [First deployment](origin-first-deployment.md)

**Backend replacement only; no workspace feature changes.** Original MX remains
separate. Origin targets PostgreSQL for all application/metadata authority and
direct N1 LINK for immutable file bytes. No M1 or N2 cluster is introduced.

## Ownership

Origin instances authorize requests and query PostgreSQL for the exact immutable
LINK and its owning N1 installation. They connect directly to that owner and
stream bytes; PostgreSQL never forwards object bytes. The same logical pool ID
and generation cannot be registered under two different node owners.

| PostgreSQL authority | N1 authority |
| --- | --- |
| Business records, permissions and file/version metadata (port pending) | Immutable object bytes and LINK validation |
| Stable node owner and exact pool identity/geometry | Physical member enrollment, EC and persistence |
| Reservation, allocation key, part receipts and publication state | Allocation, part acceptance and durable finalization |
| Retained workspace/history/shared references, read/backup pins | Reads, object state, reference-authorized purge requests |
| Fenced workers and durable pending purge decisions | Per-installation admission and authenticated native operations |

Adding another independent N1 owner permits new placements there. Old objects
retain their recorded owner. Draining stops new allocation while existing data
stays routed to that same server. Offline/read-only state never authorizes
silently sending a request to a different server. It is capacity expansion, not
cross-server mirroring, failover or automatic rebalancing.

Explicit endpoint changes must preserve stable owner, fragment and every enrolled
pool identity/geometry. Authenticate and inspect the new endpoint before recording
it; quiesce the old endpoint. Matching pool IDs cannot prove that a writable clone
is not still active. A route lookup is internal metadata, not user authorization.

## Upload and reclamation

1. PostgreSQL reserves one operation fingerprint and one verified active owner/pool
   before calling N1. Per-pool row locks account for concurrent reservations; no
   global application writer serializes unrelated operations.
2. A fenced worker marks allocation started, invokes native `upload.init`, then
   persists the returned LINK/geometry **before any payload**. It cannot accept a
   different owner, pool, size, geometry or existing operation's payload.
3. Durable parts have immutable digest receipts. An expired claim cannot report
   new success. Reconciliation of a known allocated object retains its exact LINK.
4. Only confirmed N1 finalization can precede the PostgreSQL publication step;
   receipt completeness and the first retained reference commit atomically.
5. Removing one business reference does not purge shared/history content. Atomic
   reference and read/backup pin guards prevent retirement while content is held.
6. Retirement creates a durable purge job. A fenced worker purges only that exact
   key on its recorded owner. Release committed allocation budget only after the
   correct purge acknowledgement; a lost reply retains pending work for replay.

There is no distributed transaction between PostgreSQL and N1. Unknown outcomes
must remain visible for reconciliation. In particular, a lost `upload.init` reply
may hide an allocation whose key is unknown to Origin. Expiring its worker lease
does not make it safe to free the reservation or initialize elsewhere. The current
foundation preserves that held state and journals late replies. Full handling of
that boundary, cancellation and background recovery is still incomplete.

Pool `capacity_bytes` is an **operator logical allocation budget**, not a physical
free-space measurement or promise that N1 cannot return ENOSPC. Retained history,
EC overhead, unfinished allocations, metadata/inodes and other writers require
independent headroom and capacity checks. Health observations expire; they are not
continuous monitoring. Current durable pins are conservative, with no automatic
expiry; crashed readers can leave pins requiring recovery, not unsafe deletion.

## PostgreSQL foundation

The PostgreSQL-only asynchronous driver uses bounded pools and connection/session
timeouts, synchronous commits, verified remote TLS or explicitly local transport.
It does not resolve an SQLx SQLite driver or fall back to SQLite. Migration checks
the Origin product marker and exact schema checksum before enabling repository
operations. Unknown populated databases are refused. Errors retain bounded
categories/SQLSTATE without exposing SQL, passwords or application values.

The first-deployment tool generates database/role configuration automatically;
operators should not manually create those. See [deployment preparation](origin-first-deployment.md)
for the implemented subset and the all-three-component installation contract.

## Work not yet complete

Authentication, accounts/security, audit, module creation/listing and account
grants, preferences and deployment/upload policy have native PostgreSQL
implementations tested through the existing HTTP contracts. Field creation/schema
reads/order and core record data, history reads, calculations, search/summaries
and navigation are also ported. Module/field settings, non-file archive dependency
checks and layout/process configuration are ported with transactional revisions
and evidence. Recoverable record Trash and value-version restoration now have
native transactions and current authorization checks. Workflow decisions, history
and bounded queues have native revision-checked transactions and pending delivery
intents. Native inbox delivery/read receipts are also implemented and separately
verified; shared live delivery is under active migration/verification.
Operational books also have native exact-integer posting/compensation, source
snapshot and reservation transactions with immutable evidence.
[Record files](origin-files-verification.md) now include native transfer,
current/history retention, restoration and configured storage layouts.
Full file-bearing administration, Collaboration, Drive, reports, imports,
shared live/browser delivery, backups, updates and
their transaction/authorization semantics still need PostgreSQL parity and file
integration. Unported routes are refused, not redirected to SQLite. The historical
SQLite catalogue is not runtime authority, but SQLite dependencies remain compiled
while the inherited business code is ported.

Multiple connection pools in a test do not establish stateless application
instances. Shared live events, notification replay, sessions/presence, per-operation
ownership, worker recovery, distributed maintenance and schema coordination all
need integration and failure tests. Filesystem-local assumptions must be removed
or explicitly owned before horizontal application deployment can be claimed.

Web/API compatibility stays in scope. WebDAV/SFTP, new ERP/CRM behavior or new
end-user features are not implied by the architecture diagram. Capacity is
hardware-qualified: 100 concurrent **metadata** operations are not 100 workspace
users, 100 editors or an unlimited-user commitment. The normal server remains held.
