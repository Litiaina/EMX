# EMX updates and publication

[Documentation](README.md) · [Release policy](migration-and-releases.md)

EMX uses independently signed release packages with product identifier
`litiaina-mx-origin`. The worker verifies the trusted Ed25519 signature,
platform, package contents, executable version, and matching frontend before
activation. Use a separate EMX signing identity. Only its public key belongs
on the installed server.

EMX 1.0.0-rc.1 uses the `rc` channel on the private release feed. A managed
installation selects its release slot and PostgreSQL recovery plan. Run the
service and worker under the dedicated EMX account. User systemd works for
same-account installations. System scope also requires an explicit
authorization rule for the exact application and N1 service units.

The default release source is `Litiaina/EMX`. For private GitHub releases,
provide a read-only repository token as `MX_UPDATE_GITHUB_TOKEN` in the
worker environment. The worker uses the GitHub API for the signed metadata and
package assets. Offline deployments can upload the same signed package.
Set `channel` to `"rc"` to receive release candidates. Keep the token in a
private `EnvironmentFile` referenced by the updater service so renewals
take effect on the next check. Keep the EMX signing key on the release machine.

## Prepare a managed installation

1. Prepare the PostgreSQL runtime and migration roles and the N1 owner.
   Configure a second local PostgreSQL cluster and separate, empty N1
   recovery targets as shown below. The worker needs the source and
   recovery service configurations on the same machine.
2. Save the updater settings in an owner-only `mx-origin-updates.json`.
   Set `managed_deployment` to `true` and provide a complete `recovery` plan.
   Put the update root and application working directory side by side.
   Set `static_site_path` to `UPDATE_ROOT/current/frontend/dist`. The worker
   and server need access to the provisioning files and N1 credential
   environment.
3. Provision the first signed release as the EMX service account while the
   primary PostgreSQL cluster is up. Use an independent trusted binary for
   the worker and initial provisioning.

   ```sh
   litiaina-mx-origin --update-bootstrap /srv/mx-origin/mx-origin-updates.json /media/releases/emx.mxupdate
   ```

   This validates the package, installed schema and restricted database role.
   It writes the initial binary/frontend and database pointers without
   starting services. It refuses a root with an existing installation.
4. Adapt the systemd templates to the configured paths and units. Both the
   application and worker load the generated `config/n1-runtime.env` from the
   deployment directory by default. Point both units at its private path if
   the setup tool used a different root. For system units, set `User=` and
   `Group=` to the dedicated EMX account on both services and apply the
   authorization rule for the configured unit names. Start
   PostgreSQL and the source N1 service before starting EMX with
   `--origin-managed`. Enable the independent worker's path and timer.
   Open **Administration → Updates** to check, stage, import or install
   a release. Automatic installation uses the configured maintenance hours.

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
Run the worker after submitting each request. The same operations are available
in **Administration → Updates** once the managed preview is running.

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
original settings and private files. The worker can resume a fenced N1 restore
and recognize a PostgreSQL restore that committed before the worker received
its result. A changed recovery plan, invalid archive or ambiguous target keeps
maintenance enabled. Retain the journal, bundle and targets for that procedure.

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
The rollback was repeated with recovered PostgreSQL data and N1 members on a
second physical HDD. The updater listed a signed loopback feed's offer
outside the configured window. Inside the window the actual systemd path unit
drove download, paired capture and activation, then the new release returned
the original attachment bytes. A separate authenticated check reached the
private GitHub release list. The managed rollback also survived interruptions
during the N1 writes and immediately after PostgreSQL committed. Live delivery
of a private release asset and rollout on the intended host remain open.
