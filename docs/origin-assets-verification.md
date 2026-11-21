# Native workspace asset verification

Development evidence, 2026-11-15. This is a component port, not a completed
Origin migration or production/release qualification.

Profile photos, deployment logos and personalized notification sounds now use
PostgreSQL metadata and immutable native N1 objects. Existing HTTP paths and
response fields are preserved. Logos remain readable before login; account
photos require a current authenticated session; custom sounds are owner-only.
No LINK capability or credential is returned to a browser.

Uploads are bounded to 5 MiB and use private disk spools. Image decoding runs
outside async workers with bounded admission, dimensions and pixel allocation.
Accepted complete bodies retain their worker after a client disconnect. Native
transfer is outside the metadata transaction. A transactional publication checks
current authority, original payload fingerprint and the asset-slot revision.
The optional UUID `Idempotency-Key` binds an exact retry to its original intent.

Empty/deleted slots keep their revision. An older upload cannot replace a newer
choice or resurrect a removed photo. Current object references change atomically
with asset metadata and events; failed publication leaves the original confirmed
upload retained for retry. Read pins remain owned until the native read joins,
and whole-file SHA-256 is checked when available. Account deletion releases only
that account's current asset references into an explicit retirement queue.

## Retained component evidence

HDD root:

`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf`

`logs/assets-native-03.log` passed in **9.71 seconds** using two HTTP routers,
independent DML-only PostgreSQL pools and two real native N1 owners. The reviewed
test executable is `artifacts/assets-reviewed.GU65Sb/mx-origin-tests`, SHA-256:

`ac26c649c39e6d44c031a8b7e0654ccace57b88b0468fb9651eb44d4934c648a`

Checks include cross-router exact-byte reads, public/private boundaries, current
session photo metadata, non-administrator branding denial, image/type/size
validation before allocation, exact replay without duplicate objects/events,
changed-operation rejection, injected event-publication failure and retry,
delete/replacement revision conflicts, reader-pin protection, and account-deletion
ownership release. The first run caught a valid non-administrator being reported
as unauthenticated rather than forbidden; it was fixed. A parallel run failed
during disposable database creation under HDD load; its log is retained rather
than counted as a pass.

## Broader retained verification

The later frozen executable
`artifacts/native-assets-frozen.TKCmZH/mx-origin-tests`, SHA-256
`6d8d6bf59ed613382e3cdcb01510e9202eb080a2e4d6d6ae2726b4f74225bc9b`,
passed **all 15 PostgreSQL/native integration suites in 461.00 seconds**
(`logs/native-assets-full-postgres-01.log`). The asset scenario now also verifies
bounded retirement processing, owning-server outage backoff, unchanged committed
budget before an acknowledgement, and exact/idempotent native deletion. Explicit
released-ownership candidates, current references and read/backup pins determine
eligibility; this is not a catalogue scan for supposedly ownerless files.

The same executable passed **274 ordinary backend tests**, with 18 explicitly
opt-in tests ignored (`logs/native-assets-ordinary-01.log`). The frontend passed
**411 tests in 67 files**, including the new attachment operation-identity
contract, and Svelte checking reported **zero errors and zero warnings**. Four
compiler-gate tests passed. The all-target warning gate still rejects the tree;
unconnected operator/storage and legacy Drive cleanup work must not be suppressed
or deleted to force a pass. No commit, push or release was performed.

## Still required

This report does not qualify Drive, Collaboration,
Office, imports/reports, backups/updater recovery, original-MX conversion, the
production installer, separate application OS processes or full mixed-user load.
Normal startup and the warning-free push gate remain closed.
