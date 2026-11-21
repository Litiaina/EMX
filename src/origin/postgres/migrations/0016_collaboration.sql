-- Shared conversation authority. No process-local membership, read receipt,
-- sequence, attachment ticket or request receipt is authoritative.
CREATE TABLE mx_workspace.channels (
    uid TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('channel','group','direct')),
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    direct_key TEXT UNIQUE,
    created_by TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE RESTRICT,
    created_at BIGINT NOT NULL,
    archived_at BIGINT,
    invite_policy TEXT NOT NULL DEFAULT 'admins' CHECK(invite_policy IN ('owner','admins','members')),
    sequence BIGINT NOT NULL DEFAULT 0 CHECK(sequence>=0),
    CHECK((kind='direct')=(direct_key IS NOT NULL))
);
CREATE TABLE mx_workspace.channel_members (
    channel_uid TEXT NOT NULL REFERENCES mx_workspace.channels(uid) ON DELETE CASCADE,
    user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    role TEXT NOT NULL DEFAULT 'member' CHECK(role IN ('owner','admin','member')),
    notification_level TEXT NOT NULL DEFAULT 'all' CHECK(notification_level IN ('all','mentions','muted')),
    joined_at BIGINT NOT NULL,
    last_read_at BIGINT NOT NULL DEFAULT 0,
    last_read_message_id BIGINT NOT NULL DEFAULT 0 CHECK(last_read_message_id>=0),
    PRIMARY KEY(channel_uid,user_uid)
);
CREATE UNIQUE INDEX origin_channel_owner ON mx_workspace.channel_members(channel_uid) WHERE role='owner';
CREATE INDEX origin_channel_user ON mx_workspace.channel_members(user_uid,channel_uid);
CREATE TABLE mx_workspace.messages (
    uid TEXT PRIMARY KEY,
    channel_uid TEXT NOT NULL REFERENCES mx_workspace.channels(uid) ON DELETE CASCADE,
    sender_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE RESTRICT,
    body TEXT NOT NULL DEFAULT '',
    reply_to_uid TEXT REFERENCES mx_workspace.messages(uid) ON DELETE SET NULL,
    created_at BIGINT NOT NULL,
    edited_at BIGINT,
    deleted_at BIGINT,
    event_kind TEXT,
    sequence BIGINT NOT NULL CHECK(sequence>0),
    UNIQUE(channel_uid,sequence)
);
CREATE TABLE mx_workspace.message_mentions (
    message_uid TEXT NOT NULL REFERENCES mx_workspace.messages(uid) ON DELETE CASCADE,
    user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    PRIMARY KEY(message_uid,user_uid)
);
CREATE TABLE mx_workspace.message_pins (
    message_uid TEXT PRIMARY KEY REFERENCES mx_workspace.messages(uid) ON DELETE CASCADE,
    channel_uid TEXT NOT NULL REFERENCES mx_workspace.channels(uid) ON DELETE CASCADE,
    pinned_by TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE RESTRICT,
    pinned_at BIGINT NOT NULL
);
CREATE INDEX origin_message_pins ON mx_workspace.message_pins(channel_uid,pinned_at DESC,message_uid);
CREATE TABLE mx_workspace.message_record_links (
    message_uid TEXT NOT NULL REFERENCES mx_workspace.messages(uid) ON DELETE CASCADE,
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE CASCADE,
    PRIMARY KEY(message_uid,record_uid)
);
CREATE TABLE mx_workspace.message_reactions (
    message_uid TEXT NOT NULL REFERENCES mx_workspace.messages(uid) ON DELETE CASCADE,
    user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    emoji TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(message_uid,user_uid,emoji)
);
-- Drive supplies current ACL-checked cards when its native port is connected.
-- Keeping application IDs here never conveys an N1 capability.
CREATE TABLE mx_workspace.message_drive_links (
    message_uid TEXT NOT NULL REFERENCES mx_workspace.messages(uid) ON DELETE CASCADE,
    item_uid TEXT NOT NULL,
    PRIMARY KEY(message_uid,item_uid)
);
CREATE TABLE mx_workspace.message_files (
    uid TEXT PRIMARY KEY,
    message_uid TEXT NOT NULL REFERENCES mx_workspace.messages(uid) ON DELETE RESTRICT,
    file_name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    total_bytes BIGINT NOT NULL CHECK(total_bytes>=0),
    object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    created_at BIGINT NOT NULL,
    deleted_at BIGINT
);
CREATE INDEX origin_message_files ON mx_workspace.message_files(message_uid,created_at,uid) WHERE deleted_at IS NULL;
CREATE TABLE mx_workspace.message_file_uploads (
    operation_uid UUID PRIMARY KEY,
    actor_uid TEXT NOT NULL,
    message_uid TEXT NOT NULL REFERENCES mx_workspace.messages(uid) ON DELETE RESTRICT,
    file_name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    total_bytes BIGINT NOT NULL CHECK(total_bytes>=0),
    sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$'),
    file_uid TEXT NOT NULL UNIQUE,
    published BOOLEAN NOT NULL DEFAULT FALSE,
    created_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.message_media_tickets (
    uid UUID PRIMARY KEY,
    actor_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    auth_version BIGINT NOT NULL,
    file_uid TEXT NOT NULL REFERENCES mx_workspace.message_files(uid) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX origin_message_ticket_expiry ON mx_workspace.message_media_tickets(expires_at);
CREATE FUNCTION mx_workspace.retain_message_file() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' AND ROW(NEW.uid,NEW.message_uid,NEW.file_name,NEW.mime_type,NEW.total_bytes,NEW.object_uid,NEW.created_at)
       IS DISTINCT FROM ROW(OLD.uid,OLD.message_uid,OLD.file_name,OLD.mime_type,OLD.total_bytes,OLD.object_uid,OLD.created_at) THEN
        RAISE EXCEPTION 'Origin message file identity is immutable' USING ERRCODE='23514';
    END IF;
    IF NEW.deleted_at IS NULL THEN
        INSERT INTO mx_origin.object_references VALUES(NEW.object_uid,'message_file',NEW.uid) ON CONFLICT DO NOTHING;
    ELSE
        DELETE FROM mx_origin.object_references WHERE object_uid=NEW.object_uid AND owner_kind='message_file' AND owner_uid=NEW.uid;
        INSERT INTO mx_origin.retirement_candidates(object_uid) VALUES(NEW.object_uid) ON CONFLICT DO NOTHING;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER origin_message_file_retention AFTER INSERT OR UPDATE ON mx_workspace.message_files
FOR EACH ROW EXECUTE FUNCTION mx_workspace.retain_message_file();
CREATE OR REPLACE FUNCTION mx_workspace.queue_notification_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind IN ('notification.queued','record.created','record.updated','record.restored','record.deleted','attachment.created','message.notice') THEN
        INSERT INTO mx_workspace.notification_jobs(event_uid,created_at) VALUES(NEW.event_uid,NEW.created_at);
    END IF;
    RETURN NEW;
END $$;
