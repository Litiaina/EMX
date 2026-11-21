# Shared call control verification

[Implementation status](origin-status.md) · [Qualification gates](origin-qualification.md)

Private development component verification, 22 November 2026. This ports existing
call control to PostgreSQL; it does not certify WebRTC media quality, a complete
workspace migration or an Origin release. Original MX and N1 source are unchanged.

## Preserved API and shared authority

The existing call directory, join/state/update/leave and signaling endpoints now
use PostgreSQL. The process-local room registry and SQLite membership lookups are
removed. Voice/video modes, ICE configuration, configured participant limit,
15-second client heartbeat and 90-second participant lease remain.

Room changes use current account authority and channel membership, with a short
channel-row lock shared by membership mutations. Separate application database
pools therefore cannot independently admit beyond the same room's configured
limit. Rejoining replaces only that account's session; an older session cannot
update, signal or leave on behalf of its replacement. Heartbeats refresh leases
without publishing unchanged media state. Database time defines expiry.

Membership removal evicts participation and records its departure in the same
transaction. Current account authority also filters active counts, state and
replay. The removed account may receive its own departure, without seeing later
channel state or signaling. The administrator does not bypass call membership.

Media remains peer-to-peer. Signaling accepts only offer/answer/ICE objects within
the existing 96 KiB encoded limit and 128 KiB HTTP body bound. PostgreSQL stores
the short-lived signal separately, with a 60-second delivery expiry. Durable
replay events contain an opaque signal reference, not SDP/ICE bodies. Delivery
rechecks both current sessions, memberships, account authority and expiry.
Replayed room-ending events cannot end a newer active room.

Bounded maintenance selects at most 32 expired/revoked rooms and 256 expired
signals per transaction. Multiple workers skip claimed channel rows. Physical
signal deletion can lag its delivery expiry; stale bodies cannot be delivered.
No native object allocation or N1 source change is needed for call control.

The still-held updater health handler now obtains its participant count from
shared PostgreSQL state and refuses a permissive zero on count failure. The
rest of updater health/recovery remains unported and its route remains gated.

## Real PostgreSQL evidence

`real_postgres_calls_cross_router_sessions_signals_revocation_and_capacity`
passes in **9.28 seconds** (`logs/calls-final-native-01.log`). It uses two HTTP routers
and independently connected DML-only PostgreSQL pools in one Rust process:

- Cross-router joins/state, unchanged room mode, media changes and quiet heartbeats.
- Exact-session private signaling; no signal delivery to the sender, another
  member or an outsider; no SDP body in durable replay events.
- Rejoin protection against old updates, signals, leaves and delayed replay.
- Injected event-publication failure rolls back the signal row too.
- Expired signaling, oversized bodies, membership revocation and stale account
  credentials are refused or hidden according to the existing API contract.
- Sixteen simultaneous joins across the two routers admit exactly the configured
  number of participants. A reopened database pool observes the same state.
- Concurrent reapers emit one room ending per recipient; a newly joined room is
  protected from old ending-event replay.

Evidence remains on the designated HDD under
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf`.
The retained final database is `origin_calls_05a69600481648f58c9d587a648b4cc2`.
The earlier successful run remains in `logs/calls-native-02.log` (8.61 seconds).
The first run (`calls-native-01.log`) reached accepted signaling but its fixture
tried to decode the existing empty HTTP 202 response as JSON. The local fixture
now asserts that empty response explicitly; the API contract is unchanged.

Three existing PostgreSQL scenarios also pass in one sequential regression run
(`logs/calls-regression-01.log`, **108.80 seconds**): conversation metadata,
shared live delivery and the original-schema upgrade/read-only startup checks.
The conversation scenario includes 100 authenticated concurrent message senders
in **8.461202343 seconds**. The live scenario includes 100 real WebSockets through
the two routers/pools in **18,474 milliseconds**. These remain component phases
in one Rust process, not a whole-workspace or browser/OS capacity certificate.

The ordinary backend suite passes **267 tests**, with **27 opt-in/external tests
ignored**, in 119.90 seconds (`logs/calls-final-ordinary-01.log`). Tests for the
removed process-local/SQLite call registry are replaced by the native scenario
above and an encoded signaling-size boundary unit test. Other inherited SQLite
regression oracles remain; this count is not 267 PostgreSQL runtime scenarios.

The locked all-target compiler gate passes with **zero warnings and errors**
(`logs/calls-final-quality-02.json`). Its first run found three now-unused
SQLite schema initializers after the last runtime call consumer was removed.
Those initializers remain only in their exercised regression-test build; no
native component was hidden and no warning suppression was added. The failed
gate result remains in `logs/calls-final-quality-01.json`. Runtime activation,
updater and release gates remain closed independently of the compiler result.

## Remaining boundaries

This is call-control evidence, not sixteen simultaneous media streams, a hundred
call participants, a media relay, separate OS-process replacement or actual
browser/network WebRTC qualification. All application instances must use the same
deployment call configuration. Full runtime, mixed-workspace, backup/updater,
installation and original-MX conversion gates remain held. This does not open
normal Origin startup or authorize release.
