# Offline EMX recovery

EMX keeps records, history, permissions, storage routes and LINK references in
PostgreSQL. N1 stores the file bytes. A recovery point consists of the private
PostgreSQL archive, its manifest and the named point in each enrolled N1
recovery repository. Retain all of them together.

The operator tool runs against local PostgreSQL over a Unix socket and uses
the installed N1 LINK backup helper. Run it during an outage window with **all
EMX instances and background workers stopped**, plus every enrolled N1 service
stopped. For owners on separate machines, first rehearse with their data and
configuration available to this offline operator workflow. Each N1 capture
requires exclusive access to its enrolled roots. The tool checks for other
PostgreSQL clients and holds locks against workspace and storage-catalogue
writes until it finishes capturing the pair.

## Create a recovery point

Create the N1 recovery repositories with `litiaina-n1-backup init` and their
separate keys with `litiaina-n1-backup keygen`. Keep recovery repositories
outside the live member roots and protect the selected recovery points from
pruning. The database archive contains private workspace data. Use protected
storage and transfer it through the same trusted recovery process.
If the PostgreSQL binaries came from a standalone bundle, set its library
environment on the worker unit as well as in the operator shell.

Create a mode-600 settings JSON file. Supply the trusted PostgreSQL client
binaries and N1 backup helper, an explicit local connection with peer
authentication as the database owner or backup operator, and one entry for
every node UUID registered in EMX. Use N1's effective JSON service
configuration for each owner.

```json
{
  "pg_bin": "/usr/lib/postgresql/17/bin",
  "n1_backup": "/opt/litiaina/bin/litiaina-n1-backup",
  "timeout_seconds": 3600,
  "postgres": {
    "socket": "/run/postgresql",
    "port": 5432,
    "user": "emx_owner",
    "database": "mx_origin"
  },
  "nodes": [
    {
      "uid": "489269be-f29d-46a2-8045-a30cc9973905",
      "config": "/srv/n1/service.json",
      "repository": "/recovery/n1-owner",
      "key": "/secure/n1-recovery.key"
    }
  ]
}
```

Run this from the EMX installation source distribution with a new bundle
directory under the designated recovery storage.

```sh
python3 deploy/origin_recovery.py capture \
  --settings /secure/emx-capture.json --bundle /recovery/emx/point-01
```

The command checks the registered pool identities and verifies each encrypted
N1 recovery point. It writes `recovery.json` only after every check succeeds.
A directory containing just an archive is incomplete. An interrupted capture
can be retried into a new directory. Keep the N1 recovery keys, EMX environment
and TLS secrets, private PostgreSQL role configuration, and exact EMX and N1
builds available through separate protected recovery storage.

On a managed installation, **Administration → Backups** queues this capture
through the independent maintenance worker. EMX announces the pause, checks
for active calls, drains requests and restarts the application and N1 after
capture. History reports the recovery point only after PostgreSQL and all N1
snapshots were verified. Bundles are stored in `UPDATE_ROOT/backups`; N1
snapshots remain in their configured repositories.

Set optional `backup_utc_hour` to 0–23 for one scheduled capture in that UTC
hour. The systemd timer checks for an idle maintenance slot. It leaves active
calls alone and records scheduled failures for operator review. Omit the
setting for administrator-requested capture only.

Recheck a retained bundle and its encrypted snapshots without contacting a
live database or stopping EMX:

```sh
python3 deploy/origin_recovery.py verify \
  --settings /secure/emx-capture.json --bundle /recovery/emx/point-01
```

## Restore on an independent target

1. Provision a dedicated, empty PostgreSQL database on the recovery cluster.
   Keep EMX and the source N1 owners stopped. Set up empty N1 member directories
   in the saved root order. Use distinct paths outside the original members.
2. Use the same settings structure, with the recovery database connection
   and the recovery repositories available to the operator. For each N1 node
   UUID, replace the `config` field with `output_config` and `members`.

   ```json
   {
     "uid": "489269be-f29d-46a2-8045-a30cc9973905",
     "repository": "/recovery/n1-owner",
     "key": "/secure/n1-recovery.key",
     "output_config": "/srv/recovered-n1/service.json",
     "members": ["/mnt/member-a/n1", "/mnt/member-b/n1"]
   }
   ```

3. Restore the bundle. The command verifies the database archive and N1
   points before restoring. It requires an empty database and empty members
   before the first write. It records the exact targets in the private
   recovery bundle. If interrupted, rerun the same command with the same
   bundle and settings. EMX resumes fenced N1 members through N1's recovery
   helper and reuses the committed PostgreSQL restore only when its receipt
   matches the recovery journal. Keep both the journal and the database and
   member paths available during recovery.

   ```sh
   python3 deploy/origin_recovery.py restore \
     --settings /secure/emx-restore.json --bundle /recovery/emx/point-01
   ```

   If N1 removed every restore fence before publishing its service
   configuration, keep the partially recovered members isolated and use fresh
   targets. Unknown occupants, changed physical targets and mismatched
   database receipts require operator attention.

4. Restore the runtime credentials on the recovery host. Run
   `--origin-database-prepare` with the matching EMX binary and private database
   setup file to grant the DML-only role. Restore and start the recovered N1
   services. If an owner moved, put its existing EMX node in `draining`,
   reconfigure it using the recovered endpoint and credentials, and reactivate
   it if it was an active write owner. Each operation uses the current reported
   node revision. Preserve the node UUID and pool identity.
   See [storage configuration](origin-storage-configuration.md).
5. Keep EMX stopped while you run native readback against the recovery
   database. Supply the operator's private N1 credential environment used by
   the recovered node registry.

   ```sh
   litiaina-mx-origin --origin-recovery-verify /secure/emx-runtime.json
   ```

   The verifier checks each enrolled pool and reads every ready object.
   It compares a whole-object SHA-256 when available and validates saved
   per-part hashes for resumable uploads. A missing owner or digest mismatch
   fails verification. Only enable access after the verifier succeeds and
   test users can sign in, read records, and open both current and historical
   files.

## Verification checkpoint

The local rehearsal restored a fresh PostgreSQL 17 cluster and two N1 RC.2
owners on new roots and ports. After reconnecting both owners, the readback
verified all 517,507 bytes across a record attachment and two Drive versions.
An authenticated HTTPS session opened both Drive versions and the attachment.
The test also refused capture while EMX or N1 was running, refused a changed
database archive and an occupied target, and detected an incorrect catalogue
hash. Both test owners used 1+0 pools on the designated HDD. Restore across
separate machines and physical failure domains still needs qualification.

Managed capture and rollback share this offline procedure. See the
[RC.1 qualification](origin-qualification.md) for verified environments and
remaining recovery gates.
