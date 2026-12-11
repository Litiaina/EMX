# EMX first deployment

[Documentation](README.md) · [Deployment](deployment.md) · [Qualification](origin-qualification.md)

**Required operator experience: one setup workflow provisions EMX,
PostgreSQL and N1.** An operator should not have to create database roles, write
SQL, invent passwords or assemble connection URLs. This is Origin-only; original
MX keeps its existing deployment and database behavior.

**RC.1 scope: a controlled, managed single-server pilot.** The preparation tool
creates application-owned data and configuration in the selected directory.
The operator installs the trusted component binaries and activates the managed
service with the [signed release package and systemd units](updates.md).

## Production installation contract

The qualified installer must:

1. Inspect the OS, available ports, disk/mount identities, capacity, existing
   installations and the exact trusted component versions before making changes.
2. Install a matching Origin/frontend, a supported PostgreSQL distribution and
   pinned N1 executable from verified packages. An offline bundle must contain
   everything needed; first boot must not depend on public internet services.
3. Create separate service identities and private data/configuration paths.
   Never take over original MX, a host PostgreSQL cluster or an existing N1 pool.
4. Initialize a dedicated PostgreSQL cluster. Create a migration/owner role and
   a non-superuser runtime role, generate private credentials, create the EMX
   database, run transactional migrations and write the runtime connection file.
   Keep PostgreSQL private by default; use verified TLS when deployed remotely.
5. Enroll only explicitly selected empty N1 members. Select K+P according to the
   actual independent mounted members. Never format a disk or claim redundancy
   from multiple directories on one filesystem. Generate separate operational
   credentials, inspect the native endpoint and register its exact pool identities.
6. Install mount-aware systemd units. Start PostgreSQL and N1, check authenticated
   readiness, then start EMX. Keep all three restart-safe and ordered without
   relying only on a delay or `After=`. Failures must be inspectable locally.
7. Record installation identity and durable progress. A repeat run verifies or
   resumes its own completed work; it must not reset data, silently rotate keys,
   adopt foreign files or reenroll an incompletely initialized N1 member.
8. Retain recovery instructions and a matching database/N1/configuration backup.
   Upgrading an existing deployment is a separate workflow, never first setup.

For advanced deployments an explicit external PostgreSQL/N1 mode can be added;
it must not undermine the simple, all-three-on-one-server default. Federation
registration remains an explicit owner-preserving expansion, not a cluster or
automatic redundancy between independent N1 servers.

## Prepare a deployment from trusted components

[`deploy/origin_setup.py`](../deploy/origin_setup.py) is an unprivileged, offline
preparation tool. It requires the supplied PostgreSQL tools/shared resources,
EMX executable and N1 executable to already exist in a trusted tool bundle.
It does **not** download/install these prerequisites or create host services yet.
Its `plan` command is read-only. Its explicit `prepare` command:

- Claims an empty owner-only directory with an installation UUID, durable private
  journal and exclusive setup lock; pins the supplied executable paths/hashes.
- Creates a private Unix-socket-only PostgreSQL cluster using peer access for
  the local bootstrap account and SCRAM passwords for generated runtime roles.
  Network authentication is rejected. No default/host cluster is contacted.
- Creates `mx_origin`, `mx_origin_migrate` and `mx_origin_app`, prepares the
  federation/workspace schemas and grants runtime DML without schema ownership, superuser,
  role/database creation or mutation of product/migration identity tables.
- Writes private connection settings automatically and runs the application's
  read-only schema check with those runtime credentials. Passwords are not
  command arguments, console output or committed example values.
- Creates and validates an independent **1+0 development** N1 pool and writes its
  generated connection settings. Use the [N1 pool configuration procedure](n1-storage.md)
  when preparing independent members for a redundant deployment.
- With `--n1-logical-budget-bytes`, starts the setup-owned loopback N1
  process briefly, authenticates to its exact pool and activates that owner in
  PostgreSQL. The installation UUID stays the owner ID on retry. The private
  `config/n1-runtime.env` file supplies the registered secret to EMX and its
  updater through the systemd service environment.
- Renders review-only `.service.in` files and stops the private PostgreSQL process
  it started. The preparation tool leaves the supplied components stopped.
  The [managed install procedure](updates.md) sets up the signed runtime,
  paired recovery and application/worker units.

For a rehearsal, use a fresh directory on the designated mounted test drive.
Example paths below stand for
executables already staged in the offline tool bundle; they are not downloads.

```bash
python3 deploy/origin_setup.py plan \
  --root /mnt/HDD1TB001/mx-origin-tests/first-setup \
  --origin /path/to/bundle/litiaina-mx-origin \
  --n1 /path/to/bundle/litiaina-n1 \
  --pg-bin /path/to/bundle/postgresql/bin \
  --pg-share /path/to/bundle/postgresql/share
```

After checking the plan, replace `plan` with `prepare`. If the PostgreSQL bundle
needs its own shared libraries, pass `--pg-library-dir` explicitly. Run as the
unprivileged test user. Choose a short installation path for Unix sockets.

To put PostgreSQL and N1 objects on separate drives, keep `--root` on the
PostgreSQL drive and add `--n1-storage-root /mnt/HDD1TB002/mx-origin-tests/n1-members`
to both commands. Create that dedicated owner-only directory on the mounted
drive before running setup. It must be empty on first preparation. The plan
lists the resulting member path, setup records it in the private journal, and
the generated N1 unit template requires its mount. Use the same path when
resuming setup. The pool still has one data member and zero parity members.

`litiaina-mx-origin --origin-database-prepare PRIVATE_SETTINGS_JSON` is the
internal schema-preparation step invoked by the tool. It requires a small,
owner-only regular file, refuses symlinks and unrelated populated databases,
and never starts the application. It is not an SQLite migration or automatic
database fallback.

`litiaina-mx-origin --origin-database-check PRIVATE_RUNTIME_SETTINGS_JSON` uses
the generated runtime role to verify product identity and all installed migration
checksums. It never runs DDL/migrations or starts the workspace server. Missing or
tampered schemas are refused; the runtime role cannot repair them by itself.

After an interrupted N1 initialization, inspect the retained journal/configuration
and members; setup deliberately does not blindly repeat enrollment. Keep the
private setup journal and migration credential out of the future application
service account's reach. Generated development directories are not production
account-separation proof.

## Pilot acceptance

Trusted offline packaging and component installation, dedicated OS identities,
complete runtime configuration/integration, authenticated N1 registration,
production EC/mount selection, ordered systemd activation, reboot/crash recovery,
least-privilege N1 credentials, and paired backup/restore and updates on the
intended topology still need production qualification. The explicit managed
runtime and worker are available for rehearsal. `first_deployment_qualified`
remains `false`.
