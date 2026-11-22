# MX Origin seminars

A conversation owner or administrator can open a group or channel in
**Collaboration** and select **Start seminar**. The organizer is the presenter.
The presenter can enable their microphone, camera or screen share after joining.
Other members select **Join seminar** to watch and listen. The seminar dock can
be minimized while audio continues. A full seminar has 100 seats, including the
presenter. Audience permissions are enforced by the media server.

## Deployment

Run a dedicated LiveKit media service and set these environment variables on
each MX Origin application instance.

| Variable | Value |
| --- | --- |
| `MX_ORIGIN_SFU_URL` | Private LiveKit signaling origin such as `ws://127.0.0.1:7880` for a local service or a private `wss://` origin. |
| `MX_ORIGIN_SFU_KEY` | The dedicated LiveKit API key. |
| `MX_ORIGIN_SFU_SECRET` | The corresponding secret, at least 32 characters. |

Use the same private signaling origin and credentials on application instances
that share a PostgreSQL workspace. Keep the SFU API and signaling port private
to the MX Origin servers. Browsers use the authenticated gateway on the MX
Origin HTTPS origin. Forward WebSocket upgrades for `/mx/v1/seminar/rtc`,
`/mx/v1/seminar/rtc/v1` and `/mx/v1/live`. Preserve the query in transit and
omit it from access logs.
Seminar signaling uses restricted, short-lived credentials.

Expose the configured ICE media ports from LiveKit to the client network. Set
its advertised addresses and configure TURN where firewalls require a relay.
For independent media hosts, use a private TLS signaling endpoint.
[LiveKit deployment](https://docs.livekit.io/transport/self-hosting/deployment/),
[ports and firewall](https://docs.livekit.io/transport/self-hosting/ports-firewall/).

PostgreSQL owns admission, the presenter role and participant leases. A unique
seat per room enforces capacity across concurrent joins. Room roster reads
run after seat admission commits.
MX Origin checks membership at the WebSocket gateway on every connection and
periodically rechecks active connections. A durable removal queue retires the
exact old media identity after a leave, removal or replacement. The private
signaling boundary matters because self-hosted LiveKit accepts valid cached
tokens until expiry.
[LiveKit access tokens and grants](https://docs.livekit.io/frontends/reference/tokens-grants/#self-hosted-deployments).

Each seminar is hosted by one media node. In a multi-node LiveKit deployment,
rooms can be distributed across nodes through Redis. Size the busiest expected
room for the bandwidth and CPU of its media node. N1 LINK continues to serve
workspace files independently.
[LiveKit distributed deployment](https://docs.livekit.io/transport/self-hosting/distributed/).

The seat limit is an admission rule. Qualify actual publisher resolution,
screen sharing, attendee networks, TURN and concurrent rooms on deployment
hardware before relying on them in an event.

## Local verification

The opt-in `origin::postgres::seminar_tests::` test uses a disposable PostgreSQL
fixture, a private loopback LiveKit service, Node and the Node RTC SDK. It opens
native workspace WebSockets and publishes synthetic audio and video through
the actual seminar gateway. The test is designed for an isolated workstation.
See [development testing](development.md) for the PostgreSQL fixture setup.

Point `MX_ORIGIN_RTC_NODE` at the installed test driver's JavaScript entry
point, and set `MX_ORIGIN_SEMINAR_TEST_CONFIRM=isolated-loopback-media`.
Use synthetic SFU keys and a loopback media server. The default workload is a
100-seat room with a synthetic video and audio source. Set
`MX_ORIGIN_SEMINAR_TEST_SEATS` to run a smaller diagnostic and
`MX_ORIGIN_SEMINAR_TEST_VIDEO_HEIGHT` to choose 180, 360 or 720 lines.
Set `MX_ORIGIN_SEMINAR_TEST_HOLD_SECONDS` for the time to hold the full room.

The local qualification used LiveKit 1.13.11, PostgreSQL and two Origin
HTTP routers with separate connection pools in one application process.
Both the 320×180 and 1280×720 source runs held 100 seminar seats and 100
workspace WebSockets. All 99 receivers decoded audio and video in each run.
A second 1280×720 source run held all 100 seats and all 100 WebSockets for
100 seconds after the room filled, crossing the initial 90-second seat lease.
The 101st account was refused a seat. The tests also exercised receive-only
audience grants, media reconnect through the other router, session replacement,
and removal of a viewer with rejection of their old credentials.

A smaller Chromium run exercised the seminar dock against the same gateway
and displayed received media. The workspace-only WebSocket run checked privacy,
one-time tickets, revocation and durable replay for 100 accounts, including
24 simultaneous reconnects. These are loopback component tests. WAN/TURN,
long-duration events and separate application-host qualification remain open.
