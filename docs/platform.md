# EMX architecture

[Documentation](README.md) · [Current status](origin-status.md)

EMX is a separate free, self-hosted workspace derived from MX. The RC.1 managed
pilot uses **PostgreSQL and direct N1 LINK**. EMX owns the workspace catalogue
and connects to the N1 server that owns each file.

## Ownership

| Component | Authority |
| --- | --- |
| EMX workspace | Business modules/values, accounts, grants, records, revisions, approvals, books, collaboration and UI |
| EMX PostgreSQL catalogue | Logical file/version ownership, stable storage-node identity, immutable LINK key, upload receipts, retained references, trash policy and pending purge intent |
| N1 LINK | Immutable object bytes, EC placement, verified reads, durability barriers, repair, purge and object recovery |
| M1 | Not a dependency of EMX |

Human filenames and configured module folder layouts are EMX metadata, not
physical N1 directories. A LINK key is returned by N1; EMX never constructs
one from a filename or walks pool members to rediscover missing keys.

## Publication boundary

Reserve the application operation; obtain and persist its LINK allocation before
payload; send bounded aligned parts; record only confirmed durable receipts;
finalize the same identity; confirm exact identity/size; then publish the
business reference transactionally. Network I/O stays outside the database
transaction that publishes the reference.
A lost response is an unknown outcome to reconcile, never permission to create
another object blindly.

The PostgreSQL catalogue implements these state transitions and reference fences
for the native workspace upload paths.
The low-level native client is pinned and uses public NOA v2, with TLS peer
verification and no plaintext fallback.

## Reference and recovery boundary

Drive copies, retained versions, historical attachments and active readers can
share bytes. Purge requires an explicit no-longer-referenced decision, persisted
before the request. Keep the key and retry authority until N1 acknowledges purge.
Business reference changes and lifecycle decisions share the appropriate
PostgreSQL transaction.

Recover EMX with its verified PostgreSQL state, every owning N1's state, service signing/fragment
credentials and configuration. Object shards alone cannot rebuild EMX's
names, permissions or LINK-key catalogue. PostgreSQL backups alone contain no file bytes.

## Federation and replaceable application instances

Each object retains an explicit node, fragment scope, pool identity and exact
LINK key. PostgreSQL answers routing questions; EMX streams bytes directly
from the owner. Registering another independent N1 adds placement choices for
new objects without changing old ownership. No cross-server redundancy or
automatic rebalancing is implied.

The candidate was exercised with two EMX processes sharing PostgreSQL on one
host. See [qualification](origin-qualification.md) and the
[federation boundaries](origin-federation.md).

## Managed startup

Provision the signed release and recovery configuration, then start
`litiaina-mx-origin --origin-managed`. Existing MX installations require a
planned migration of their SQLite data and retained file content. See the
[deployment procedure](origin-first-deployment.md).

