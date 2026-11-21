# Native storage registry configuration

[First deployment](origin-first-deployment.md) · [Implementation status](origin-status.md)

MX Origin's independent N1 owners are registered in PostgreSQL. These commands
prepare that registry using authenticated native inspection. They do not install
services, create native roots, move objects, import an original MX database or
remove the normal Origin startup/release hold.

Prepare the database and its private runtime settings using the existing
deployment workflow. Run the explicit operator command as the account owning
those settings:

```sh
litiaina-mx-origin --origin-storage-configure /private/runtime.json /private/storage.json
```

Both files must be small regular files owned by the current OS account and
readable/writable only by that account, such as mode `600`. Symlinks are refused.
The runtime PostgreSQL pool needs at least two connections: one temporary
session serializes operator changes for this node, while the other performs
metadata work. That dedicated session closes on every exit, including failures.
Runtime file transfers do not acquire this operator lock.

## Enroll a prepared owner

Use a new stable UUID for the owner. Get its pool identity/generation from an
authenticated `--origin-storage-check` inspection. This example is a template:

```json
{
  "action": "enroll",
  "node": {
    "uid": "11111111-1111-4111-8111-111111111111",
    "endpoint": "n1s://storage.example.internal:50001",
    "fragment": "workspace",
    "credential_ref": "env:MX_ORIGIN_N1_A_SECRET",
    "ca_ref": "/etc/mx-origin/n1-ca.pem"
  },
  "pools": [
    {
      "pool_id": "00000000000000000000000000000001",
      "generation": 1,
      "logical_budget_bytes": 107374182400
    }
  ]
}
```

Provide the referenced fragment secret through the operator's environment;
it is not a JSON value or a PostgreSQL catalogue field. Verified TLS is required
for remote endpoints. Explicit loopback `n1://127.0.0.1:PORT` is supported for
an owner on the same host. A custom CA path is optional when the system trust
store already validates the server certificate.

Pool budgets are operator-selected **logical byte ceilings**, not physical
free-space discovery. Account for erasure coding, retained versions, temporary
uploads and filesystem byte/inode headroom when choosing them. Origin does not
change N1's layout or automatically enroll unexpected pools.

The command inspects the native owner before registering its selected pools.
New registry nodes remain **draining** until separately activated. Interrupted
enrollment can be rerun against the same identities; it never activates a
partially prepared node. An active node must be drained before budget/enrollment
changes. Existing object placements remain on their owning node and pool.

## Activate or change admission state

Put the returned current revision in a separate storage action:

```json
{
  "action": "state",
  "node_uid": "11111111-1111-4111-8111-111111111111",
  "base_revision": 1,
  "state": "active"
}
```

Activation authenticates the current endpoint and verifies every enrolled pool's
identity/geometry, refreshing observations without inventing new budgets. Other
states are `draining`, `read_only` and `offline`. These transitions use exact
configuration revisions; a stale or competing operation fails instead of
silently overwriting another operator's change. Taking a failed owner offline
does not require reaching it over the network.

## Explicit endpoint reconfiguration

Quiesce the old owner and set its registry state non-active first. Restore or
relocate N1 through its own verified operational procedure. Then supply:

```json
{
  "action": "reconfigure",
  "node": {
    "uid": "11111111-1111-4111-8111-111111111111",
    "endpoint": "n1s://replacement.example.internal:50001",
    "fragment": "workspace",
    "credential_ref": "env:MX_ORIGIN_N1_A_SECRET",
    "ca_ref": "/etc/mx-origin/n1-ca.pem"
  },
  "base_revision": 3,
  "old_owner_quiesced": true
}
```

The acknowledgement is an operator responsibility: matching pool identities do
not prove that a writable clone is absent. Origin checks the new authenticated
owner against all established pool identities and geometry, retains the fragment
scope and object ownership, invalidates old health observations and leaves
activation explicit. It never rebalances or forwards bytes through PostgreSQL.

The result contains the node UUID, revision, action and verified pool count.
Credentials and LINK keys are omitted. Successful registry preparation is not
production installation or concurrency qualification.
