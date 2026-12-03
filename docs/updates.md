# EMX updates and publication

[Documentation](README.md) · [Release policy](migration-and-releases.md)

EMX uses independently signed release packages with product identifier
`litiaina-mx-origin`. The worker verifies the trusted Ed25519 signature,
platform, package contents, executable version, and matching frontend before
activation. Use a separate EMX signing identity. Only its public key belongs
on the installed server.

The repository is private and EMX 1.0.0 is unreleased. Ordinary production
startup, the deployed update worker and publication are held. The explicit
local rehearsal below exercises the worker with disposable databases and
user systemd services.

The default release source is `Litiaina/EMX`. The GitHub feed requires
release assets available to the worker. While the repository is private,
use the signed offline package path for this rehearsal.

## Managed rehearsal

First prepare an isolated source workspace and a clean recovery target using
the [offline recovery guide](origin-recovery.md). The two databases use
different local PostgreSQL sockets and database names of the form
`origin_preview_<32 hex characters>`. Give each its private setup and
unprivileged runtime settings. Keep the rehearsal configuration, logs, release
slots, database clusters and all N1 roots on the test HDD.

In the rehearsal directory create sibling deployment and update directories.
Use the deployment directory as the application unit's working directory.
Set `static_site_path` to the update root's `current/frontend/dist`. Provide
a trusted current release slot, with a relative `current` symlink pointing to
`slots/SLOT_NAME`. Create `database-runtime.json` at the update root as a
symlink to the primary runtime settings. The application unit runs
`UPDATE_ROOT/current/litiaina-mx-origin --origin-managed-preview` and sets
`MX_ORIGIN_UPDATE_CONFIG` to the private worker configuration.

Add a `recovery` object to that configuration. Use an absolute physical path
to the operator-owned recovery script and private settings files. Provide
distinct source and recovery units for each N1 owner UUID. The units run the
N1 binary with `serve --config` followed by that owner's configured source or
restored service path. Use local native listeners. The source and restored
owners can reuse the same ports because the worker stops source owners before
starting the restored services.

```json
{
  "script": "/opt/emx/deploy/origin_recovery.py",
  "capture_settings": "/test/emx/source/capture.json",
  "restore_settings": "/test/emx/recovered/restore.json",
  "primary_runtime": "/test/emx/source/runtime.json",
  "primary_setup": "/test/emx/source/setup.json",
  "restored_runtime": "/test/emx/recovered/runtime.json",
  "restored_setup": "/test/emx/recovered/setup.json",
  "primary_n1": {"489269be-f29d-46a2-8045-a30cc9973905": "emx-source-n1.service"},
  "restored_n1": {"489269be-f29d-46a2-8045-a30cc9973905": "emx-recovered-n1.service"},
  "timeout_seconds": 3600
}
```

Use `scope: "user"` and run the worker explicitly with the mode-600 config.

```sh
litiaina-mx-origin --origin-update-rehearsal /test/emx/deployment/updates.json
```

For an offline package, place it in `incoming/OPERATION_UUID.mxupdate` under
the private update root and submit a `request.json` with that UUID as `uid`,
`action: "import"`, `version: null`, a non-scheduler `actor_uid`, and the
current Unix milliseconds as `created_at`. Once staging reports completion,
submit an `install` request with a fresh UUID and the exact staged version.
Run the worker after submitting each request. These operator files are for the
isolated rehearsal. The administrative update UI remains held.

## Activation and rollback

The worker pauses business requests, drains activity and stops EMX and the
source N1 units. It writes a verified recovery point in
`backups/OPERATION_UUID.recovery`, then records the manifest checksum and
recovery configuration identity in `activation.json` before switching the
release. It runs the candidate's PostgreSQL schema preparation, starts N1, and
validates LINK data. During maintenance the managed candidate keeps business
requests and background writers paused. Readiness requires the expected
systemd PID, authenticated update identity, exact database settings, and
matching frontend version and signed index.

If activation fails after capture, the worker restores the PostgreSQL archive
and N1 points to the clean recovery target. It verifies the restored LINK
objects, switches to the restored database and previous release, and tests
the previous process while maintenance remains enabled. The failed candidate's
source state is retained for diagnosis. Once the old process is healthy, the
worker reopens access on the recovered pair. Prepare a fresh recovery plan
before performing another update on that pair.

If interruption leaves recovery incomplete, restart the worker with the
original settings and private files. A changed recovery plan or invalid
archive keeps maintenance enabled. A restore interrupted while writing target
files can require operator recovery with the recorded N1 snapshots and
PostgreSQL archive. Retain the journal, bundle and targets for that procedure.

## Verification checkpoint

The HDD rehearsal used PostgreSQL 17, N1 RC.2, isolated user systemd units,
and a test Ed25519 key. A signed version 1.0.1 rehearsal build passed activation
and served its signed frontend. A separate signed fixture changed its source
PostgreSQL schema and then exited during startup. Rollback recovered the prior
record values and all 67,017 attachment bytes from the restored N1 root.
A worker interruption during candidate validation preserved maintenance.
Restarting with a changed recovery plan was refused. Replaying with the
original plan completed the verified rollback. A modified package was rejected
while the old app remained available.

The database clusters and N1 roots were independent test directories on one HDD.
Production unattended activation, restore interruption while writing member
files, and operation across separate machines remain open qualification.
