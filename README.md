<div align="center">

  <img
    src="./assets/litiaina_icon.png"
    alt="Litiaina"
    width="150"
    height="150"
  />

  <h1>Litiaina EMX</h1>

</div>

**EMX** stands for **Extended Modular eXchange**. It is a free, self-hosted
workspace for configurable records, files, and workflows.
**Development target: 1.0.0.**

**Development status: unreleased and not production-qualified.** The version above
is the new product's development target, not a published stable release.
There is no EMX RC.1, release tag or downloadable release. This repository
remains private until a separately authorized release.

## A separate system, with preserved history

EMX was previously called MX Origin. It starts from original [MX](https://github.com/Litiaina/MX) commit
`0899dcedaa26ab8990f4c4a228aa574e45181194`. Its complete Git ancestry is
preserved. Original release tags are retained locally and in the original MX
repository as provenance; the initial MX Origin push contained `main` only, with no
EMX release tags. Inherited release notes belong to **original MX**, not
EMX. The original repository and production deployments are unchanged.

- **MX** uses the N1 Lite / NCX-NDX storage lineage.
- **EMX** targets **direct N1 LINK**, native NOA v2 (`n1/1`).
- EMX's target is **PostgreSQL** for workspace metadata, file ownership,
  upload journals and exact LINK identities across independent N1 servers.
- **M1 is not required.** EMX neither embeds N1's object engine nor accesses
  pool-member roots to locate files.

EMX retains the configurable records, module layouts, relationships, business
processes, operational books, permissions, Collaboration, calls, Drive and Office
source. The storage change crosses all file-bearing workflows and must be
qualified before any of them is presented as working against LINK.

## What works at this checkpoint

The independent product identity, pinned native client, read-only N1 inspection,
async PostgreSQL pool/migrations and initial federated object-lifecycle catalogue
are implemented. Authentication, accounts/security, audit, module creation/listing
and account grants, deployment/upload policy and personal preferences now have
native PostgreSQL API implementations verified in isolated HTTP tests.
Field creation/schema reads/ordering and record data creation, reads, updates,
history reads, paging, calculations and viewer restrictions also have native
PostgreSQL implementations; file-bearing lifecycle workflows are not complete.
Module/field settings, non-file archive dependencies, workspace layouts and process
configuration also use PostgreSQL with revision checks and transactional history.
Relationship pickers, previews and reverse links use the same native authority.
The earlier SQLite catalogue remains a prototype, and unported business code
still compiles with SQLite dependencies. It is not a runtime fallback.
Recoverable record Trash and version restoration also use native PostgreSQL.
The [record-file port](docs/origin-files-verification.md) adds native attachment
transfer, range/ticket access, retained historical references/restoration and
configured folder/filename layouts, verified with 100 distinct file users.
Workflow decisions, history and bounded queues also have native transactions,
with exact snapshot/revision checks, retry receipts and pending notification intents.
Operational books now have native exact-integer accounting/inventory transactions,
immutable posting evidence, source snapshots, reversals and reservation handling.
The notification inbox, read receipts and bounded durable delivery jobs also use
PostgreSQL. [Shared live delivery](docs/origin-live-verification.md) also has native
ticket/replay/presence component tests with 100 real sockets in one process;
separate-process and browser/desktop alert qualification remain required.
Branding, profile photos and personalized sounds use native objects and
[revision-bound asset metadata](docs/origin-assets-verification.md).
The [compiler/push quality gate](docs/origin-compiler-quality.md) rejects warnings;
it remains closed on the still-unconnected runtime components.
**Imports, shared live multi-process/browser qualification,
Collaboration, Drive, Office and other business/file workflows are not yet ported
end-to-end. Multi-instance operation is not qualified.**
Normal server startup and update execution are therefore held **before**
configuration or database access. This is an intentional safety boundary, not
a ready deployment or an automatic migration tool.

Read [implementation status](docs/origin-status.md),
[architecture](docs/platform.md) and
[qualification requirements](docs/origin-qualification.md) before building.
The backend-only scope and staged implementation are described in
[PostgreSQL and storage federation](docs/origin-federation.md).
First deployment must automatically provision EMX, PostgreSQL and N1;
[isolated setup preparation](docs/origin-first-deployment.md) is available for
development verification, with production activation still held.
See the [workspace port verification](docs/origin-workspace-verification.md) for
the tested subset and explicit remaining boundaries, not a full swap claim.
The subsequent [record](docs/origin-records-verification.md) and
[configuration](docs/origin-configuration-verification.md) reports record
additional verified ports without implying complete application qualification.

## Build and inspect

Source lives in this repository. Put all new build/test output on an actually
mounted designated HDD. Do not write into an unmounted mountpoint.

```bash
# Set these to fresh private directories on your mounted build/test HDD:
export CARGO_HOME=/mnt/HDD1TB001/mx-origin-tests/cargo-home
export CARGO_TARGET_DIR=/mnt/HDD1TB001/mx-origin-tests/target
export TMPDIR=/mnt/HDD1TB001/mx-origin-tests/tmp
cargo build --locked
"$CARGO_TARGET_DIR/debug/litiaina-mx-origin" --version
"$CARGO_TARGET_DIR/debug/litiaina-mx-origin" --origin-status
```

Provision the directories and Cargo dependency cache first. The native-client
source is vendored at a reviewed checkpoint; no M1 or N1 server dependency is
compiled into EMX.

A read-only authenticated N1 inspection uses an independently configured N1
native listener and the `N1_MX_ORIGIN_SECRET` environment variable. Never put
the literal secret on the command line or in Git.

```bash
"$CARGO_TARGET_DIR/debug/litiaina-mx-origin" --origin-storage-check \
  n1s://storage.example.internal:19002 origin-fragment /private/n1-ca.pem
```

This checks N1 identity/protocol and pool inventory; it creates, uploads,
repairs and deletes **nothing**. A successful check is not storage integration
or production qualification. Plaintext is accepted only for explicit numeric
loopback addresses used in isolated testing. TLS has no insecure fallback.

## Documentation

- [Documentation index](docs/README.md)
- [Current implementation and open work](docs/origin-status.md)
- [Direct LINK architecture](docs/platform.md)
- [N1 compatibility and key ownership](docs/n1-storage.md)
- [Testing and release gates](docs/origin-qualification.md)
- [Migration boundaries](docs/migration-and-releases.md)
- [Deployment hold](docs/deployment.md) and [independent updates](docs/updates.md)
- [Changelog](CHANGELOG.md), [validation record](TESTING.md) and [contributing](CONTRIBUTING.md)

Every inherited workspace guide is marked provisional. Original MX test counts
and N1's own qualification are retained as evidence for their original systems,
not as EMX results. Availability without internet is a product requirement;
initial provisioning and backup recovery must also be tested offline.

## License

Apache-2.0; see [LICENSE](LICENSE). EMX remains free. Private preparation
does not change the inherited license, constitute publication or authorize
pushing production data, credentials or signing keys.
