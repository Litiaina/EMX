# MX Origin direct N1 storage

[Documentation](README.md) · [Architecture](platform.md) · [Status](origin-status.md)

**Target: N1 LINK via native NOA v2, wire `n1/1`. M1 is not required.**
This replaces original MX's named NOA v1 / N1 Lite integration; it is not a
drop-in endpoint, credential or on-disk format change.

Origin vendors the public N1 client from commit
`81a6cf6e93b7cd8f973b8dfa073260bc43be057a`. Origin's version and N1's product,
protocol and storage identifiers are independent.

## Current support

The local PostgreSQL preview was verified with the published N1 1.0.0-RC.2
Linux x86-64 binary. Origin authenticated to the existing LINK pools and read back
an existing record attachment. A two-part Drive upload of 9,438,715 bytes was
downloaded and compared byte-for-byte, including a separate range read across
the part boundary. The test file was then trashed and purged through Origin.
[N1 1.0.0-RC.2 release](https://github.com/Litiaina/N1/releases/tag/v1.0.0-RC.2)

The PostgreSQL catalogue retains allocation, receipt, reference and purge state
for native file operations. See [implementation status](origin-status.md)
and [qualification gates](origin-qualification.md) for release readiness.

## Keys and names

Origin stores N1's returned immutable LINK keys AND explicit owning-node identity privately. Browser record/Drive
IDs, labels, filenames and folder layouts remain application metadata; raw LINK
keys, service credentials and native tokens must not be exposed to clients.
Original MX's `records/<module>/<configured fields>/...` layout can remain a
logical hierarchy without becoming N1's physical shard paths.

Pool/member identities, signing material and immutable EC geometry belong to N1.
Use public native discovery and operations; never enroll original N1 Lite roots
in LINK or infer missing LINK keys from physical files.

## Parts, retries and deletion

Align parts to `data_shards × block_bytes` within the native request bound and
persist the returned identity/geometry before payload. Empty native objects have
zero parts. Preserve exact part identities and digest checks on retry.
Transport loss is not success and not proof of failure. Confirm the original
object before repeating publication.

N1's direct delete is physical purge, unlike original MX's N1 soft-delete
contract. Origin must retain trash/history/reference policy and durable purge
jobs itself. No old soft-delete API can simply be renamed to direct purge.

## Operations and migration

TLS verifies the configured peer, including private CA/name checks. No insecure
TLS toggle is provided by the native client. Local plaintext is testing-only.
Origin data and N1 recovery state need coordinated backups plus independent
configuration/credential protection.
Independent N1 nodes are not mutual replicas. Ownership must survive outages,
draining and endpoint changes; adding a node does not relocate existing objects.

There is no original-MX-to-Origin migrator yet. Keep existing MX and its old N1
service unchanged. Copy to independent LINK roots, verify every retained source
version by complete readback/hash, then perform an explicit controlled cutover.
See [migration boundaries](migration-and-releases.md).

