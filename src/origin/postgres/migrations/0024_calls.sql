-- WebRTC media remains peer-to-peer. PostgreSQL owns room membership/session
-- fencing across application instances; short-lived signaling is never an N1 object.
CREATE TABLE mx_workspace.call_rooms (
    channel_uid TEXT PRIMARY KEY REFERENCES mx_workspace.channels(uid) ON DELETE CASCADE,
    uid UUID NOT NULL UNIQUE,
    mode TEXT NOT NULL CHECK(mode IN ('voice','video')),
    started_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.call_participants (
    channel_uid TEXT NOT NULL REFERENCES mx_workspace.call_rooms(channel_uid) ON DELETE CASCADE,
    user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    session_uid UUID NOT NULL,
    auth_version BIGINT NOT NULL,
    audio_enabled BOOLEAN NOT NULL,
    video_enabled BOOLEAN NOT NULL,
    screen_sharing BOOLEAN NOT NULL,
    joined_at BIGINT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY(channel_uid,user_uid)
);
CREATE INDEX origin_call_expiry ON mx_workspace.call_participants(expires_at,channel_uid);
CREATE TABLE mx_workspace.call_signals (
    uid UUID PRIMARY KEY,
    room_uid UUID NOT NULL REFERENCES mx_workspace.call_rooms(uid) ON DELETE CASCADE,
    channel_uid TEXT NOT NULL,
    sender_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    recipient_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    sender_session_uid UUID NOT NULL,
    recipient_session_uid UUID NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('offer','answer','ice')),
    data JSONB NOT NULL CHECK(jsonb_typeof(data)='object'),
    expires_at TIMESTAMPTZ NOT NULL,
    CHECK(sender_uid<>recipient_uid)
);
CREATE INDEX origin_call_signal_expiry ON mx_workspace.call_signals(expires_at,uid);
