CREATE TABLE mx_workspace.storage_layouts (
    module_uid TEXT PRIMARY KEY REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    revision BIGINT NOT NULL CHECK(revision>0),
    folder_fields JSONB NOT NULL CHECK(jsonb_typeof(folder_fields)='array'),
    prefix_field TEXT REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT
);
CREATE TABLE mx_workspace.record_storage (
    record_uid TEXT PRIMARY KEY REFERENCES mx_workspace.records(uid) ON DELETE RESTRICT,
    directory_path TEXT NOT NULL,
    file_prefix TEXT,
    layout_revision BIGINT NOT NULL CHECK(layout_revision>=0)
);
CREATE TRIGGER origin_record_storage_immutable BEFORE UPDATE OR DELETE ON mx_workspace.record_storage
FOR EACH ROW EXECUTE FUNCTION mx_origin.immutable_payload();
ALTER TABLE mx_workspace.record_file_uploads ADD COLUMN logical_key TEXT;
UPDATE mx_workspace.record_file_uploads u SET logical_key=coalesce(
    (SELECT logical_key FROM mx_origin.objects o WHERE o.operation_uid=u.operation_uid),
    'records/'||record_uid||'/'||field_uid||'/'||attachment_uid||'/'||file_name);
ALTER TABLE mx_workspace.record_file_uploads ALTER COLUMN logical_key SET NOT NULL;
CREATE OR REPLACE FUNCTION mx_workspace.queue_notification_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind IN ('notification.queued','record.created','record.updated','record.restored','record.deleted','attachment.created') THEN
        INSERT INTO mx_workspace.notification_jobs(event_uid,created_at) VALUES(NEW.event_uid,NEW.created_at);
    END IF;
    RETURN NEW;
END $$;
INSERT INTO mx_workspace.notification_jobs(event_uid,created_at)
SELECT event_uid,created_at FROM mx_workspace.events WHERE kind='attachment.created'
ON CONFLICT DO NOTHING;
