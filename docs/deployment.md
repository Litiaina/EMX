# Deploy EMX

[Documentation](README.md) · [RC.1 release notes](releases/emx-1.0.0-rc.1.md)

EMX 1.0.0-rc.1 supports fresh, managed single-server pilot deployments.
On Linux x86-64, prepare EMX, PostgreSQL and N1 with a native LINK listener.
Prepare separate PostgreSQL and N1 recovery targets.

1. Download the signed `.mxupdate` package and verification assets from
   [EMX releases](https://github.com/Litiaina/EMX/releases). Provision the EMX
   release public key through a trusted channel.
2. Follow [first deployment](origin-first-deployment.md) to prepare PostgreSQL,
   enroll N1 and generate the workspace configuration in a new deployment
   directory. Configure HTTPS using the deployment's own certificate and
   private key.
3. Follow [managed updates](updates.md) to configure recovery, bootstrap the
   package and install the EMX service and maintenance worker units. Run EMX
   under its dedicated service account.
4. Verify sign-in, a record save, an attachment upload and readback, and a
   paired backup before onboarding users. Use the
   [recovery guide](origin-recovery.md) to rehearse restoration.

The executable is `litiaina-mx-origin`. Existing automation can use
`mx-origin.config`, `mx-origin.env`, `mx-origin.service` and
`mx-origin-updates.json`. Use dedicated EMX storage, database and update
directories. Set up an [isolated preview](origin-local-preview.md) for local
testing with synthetic data.

Existing original MX deployments need a planned
[migration](migration-and-releases.md) of records and retained file content.
Review the [qualification report](origin-qualification.md) for the hardware,
workload and recovery scenarios tested with this candidate.
