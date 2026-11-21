-- A file attached to an already-read message is NEW channel activity. Reusing
-- the old message sequence would suppress the new notice; wall-clock ordering
-- alone cannot settle a concurrent context-read or a clock correction.
ALTER TABLE mx_workspace.message_files ADD COLUMN activity_sequence BIGINT NOT NULL DEFAULT 0 CHECK(activity_sequence>=0);
ALTER TABLE mx_workspace.message_files ALTER COLUMN activity_sequence DROP DEFAULT;
CREATE OR REPLACE FUNCTION mx_workspace.retain_message_file() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' AND ROW(NEW.uid,NEW.message_uid,NEW.file_name,NEW.mime_type,NEW.total_bytes,NEW.object_uid,NEW.created_at,NEW.activity_sequence)
       IS DISTINCT FROM ROW(OLD.uid,OLD.message_uid,OLD.file_name,OLD.mime_type,OLD.total_bytes,OLD.object_uid,OLD.created_at,OLD.activity_sequence) THEN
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
CREATE OR REPLACE FUNCTION mx_workspace.queue_notification_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind IN ('notification.queued','record.created','record.updated','record.restored','record.deleted','attachment.created','message.notice','file.notice') THEN
        INSERT INTO mx_workspace.notification_jobs(event_uid,created_at) VALUES(NEW.event_uid,NEW.created_at);
    END IF;
    RETURN NEW;
END $$;
