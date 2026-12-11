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

The current release is [EMX 1.0.0-rc.1](https://github.com/Litiaina/EMX/releases/tag/v1.0.0-rc.1).
The signed Linux x86-64 package is available for controlled single-server
deployments with PostgreSQL and N1 LINK. See the
[deployment guide](docs/deployment.md) and [release notes](docs/releases/emx-1.0.0-rc.1.md).

## Workspace capabilities

- Configure modules, fields, relationships, forms, approvals and dashboards.
- Organize attachments and Drive files, preview documents, and search records
  and indexed file content across the workspace.
- Share records and files in Collaboration using the workspace's permissions.
- Manage signed updates and paired PostgreSQL and N1 backups.

The [qualification report](docs/origin-qualification.md) describes the tested
100-session workload, hardware and recovery results. The
[implementation status](docs/origin-status.md) tracks individual capabilities
and remaining qualification.

## Architecture and project history

PostgreSQL holds workspace metadata, upload journals and file ownership.
EMX streams file content through the native LINK API of the N1 server that
owns each object. The deployment uses EMX, PostgreSQL and N1. See the
[architecture](docs/platform.md) and [storage guide](docs/n1-storage.md).

EMX was previously called MX Origin. It preserves the ancestry of original
[MX](https://github.com/Litiaina/MX) through commit
`0899dcedaa26ab8990f4c4a228aa574e45181194`. The changelog retains the inherited
MX entries under their own heading. Existing MX data needs a planned migration
to PostgreSQL and N1 LINK. See the [migration guide](docs/migration-and-releases.md).

## Build and inspect

Source lives in this repository. Put all new build/test output on an actually
mounted designated HDD. Do not write into an unmounted mountpoint.

```bash
# Set these to private directories on your mounted build/test drive.
export CARGO_HOME=/mnt/emx-build/cargo-home
export CARGO_TARGET_DIR=/mnt/emx-build/target
export TMPDIR=/mnt/emx-build/tmp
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
- [Deployment](docs/deployment.md) and [managed updates](docs/updates.md)
- [Changelog](CHANGELOG.md), [validation record](TESTING.md) and [contributing](CONTRIBUTING.md)
- [Support](SUPPORT.md) and [security policy](SECURITY.md)

## License

EMX is licensed under the [Apache License 2.0](LICENSE).
