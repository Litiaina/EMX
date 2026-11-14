# MX Origin implementation status

[Documentation](README.md) · [Qualification gates](origin-qualification.md)

**Status: private development, unreleased. Target version: 1.0.0.**
No RC.1 or stable Origin release has been approved or published.
See the [foundation verification report](origin-foundation-verification.md) for
actual results and failures; it does not close the workspace qualification gates.

## Implemented foundation

- Independent source checkout and origin remote: `Litiaina/MX-Origin`.
- Full original MX ancestry from `0899dcedaa26ab8990f4c4a228aa574e45181194`.
  Original release tags/notes are historical provenance.
- Executable/package `litiaina-mx-origin`, independent configuration/secrets names,
  Origin branding defaults, authentication-storage keys and update product/feed.
- Pinned N1 public native client/contract at
  `81a6cf6e93b7cd8f973b8dfa073260bc43be057a`.
  No N1 engine internals or M1 dependency; see
  [client provenance](../vendor/n1-client/PROVENANCE.md).
- Verified-TLS native connection, bounded connection admission, scoped cached
  access tokens and explicit transport/upstream errors without secret echoing.
- Read-only CLI protocol/pool inspection; low-level direct allocation, aligned
  multipart writes, finalization, streamed download and purge primitives.
- Initial SQLite catalogue for immutable allocations, part receipts, publication,
  retained owner references and durable purge intent. Legacy databases without
  Origin identity are refused rather than modified.

These primitives are not yet the business API integration. The existing named
NOA v1 adapter and its unit tests remain inherited source, not an Origin backend.

## Held or incomplete

- Wiring all workspace uploads/downloads, range/preview responses, Drive resume,
  batches, Office saves and file-bearing administration to the native catalogue.
- Atomic registration/removal of every business/history/shared-file reference.
- Cancellation ownership, read/backup pins and restart reconciliation throughout
  the complete application, including the unused-allocation-loss boundary.
- Operational native connection-pool/reuse tuning and complete bounded-memory
  streaming under real clients. A connection limit alone is not such a proof.
- Fully specified Origin runtime configuration, service deployment and updater
  activation against the new storage identity.
- Original-MX inventory/copy/hash verification, staged cutover and recovery.
- Full browser, mixed 100-user, fault, backup/restore and package qualification.

Normal server/update startup is currently refused before configuration, SQLite
or N1 access. The working CLI commands are `--version`, `--help`,
`--origin-status` and `--origin-storage-check`. No production DB is imported,
no production service is restarted and no original N1 roots are enrolled.

## Version, privacy and release

`1.0.0` identifies development of a new product; it is not stable certification.
Do not create `v1.0.0`, `v1.0.0-rc.1`, GitHub Releases, signed packages or
public visibility as a side effect of implementation or tests. Release approval
and repository-publication approval are explicit separate gates.
The original MX signing trust must not be treated as Origin release authority.
