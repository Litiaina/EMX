# MX Origin architecture

[Documentation](README.md) · [Current status](origin-status.md)

MX Origin is a separate free, self-hosted workspace derived from MX. Target
version 1.0.0 is unreleased. Its storage boundary is **Origin SQLite + direct
N1 LINK**, not N1 Lite and not M1.

## Ownership

| Component | Authority |
| --- | --- |
| Origin workspace | Business modules/values, accounts, grants, records, revisions, approvals, books, collaboration and UI |
| Origin SQLite storage catalogue | Logical file/version ownership, immutable LINK identity, upload receipts, retained references, trash policy and pending purge intent |
| N1 LINK | Immutable object bytes, EC placement, verified reads, durability barriers, repair, purge and object recovery |
| M1 | Not a dependency of Origin |

Human filenames and configured module folder layouts are Origin metadata, not
physical N1 directories. A LINK key is returned by N1; Origin never constructs
one from a filename or walks pool members to rediscover missing keys.

## Publication boundary

Reserve the application operation; obtain and persist its LINK allocation before
payload; send bounded aligned parts; record only confirmed durable receipts;
finalize the same identity; confirm exact identity/size; then publish the
business reference transactionally. Network I/O stays outside SQLite write turns.
A lost response is an unknown outcome to reconcile, never permission to create
another object blindly.

The initial catalogue implements these state transitions and reference fences;
application integration and complete cancellation/failure ownership remain open.
The low-level native client is pinned and uses public NOA v2, with TLS peer
verification and no plaintext fallback.

## Reference and recovery boundary

Drive copies, retained versions, historical attachments and active readers can
share bytes. Purge requires an explicit no-longer-referenced decision, persisted
before the request. Keep the key and retry authority until N1 acknowledges purge.
Business reference changes and lifecycle decisions must share the appropriate
SQLite transaction; the provisional standalone catalogue is not yet wired there.

Recover Origin with its verified SQLite state, N1 state, service signing/fragment
credentials and configuration. Object shards alone cannot rebuild Origin's
names, permissions or LINK-key catalogue. SQLite backups alone contain no bytes.

## Development safety

Normal server/update startup is held before configuration or DB access until the
inherited named-object integration is replaced. Inherited source/routes and
tests are retained to preserve workspace behavior, not advertised as LINK support.
No automatic conversion of an original MX database or pool is implemented.

