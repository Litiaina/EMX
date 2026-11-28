-- Allow filename edits while preserving attachment identity and payload retention.
CREATE OR REPLACE FUNCTION mx_workspace.retain_record_file() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE o UUID;
BEGIN
    IF TG_TABLE_NAME='record_version_files' THEN
        SELECT object_uid INTO STRICT o FROM mx_workspace.record_files WHERE uid=NEW.attachment_uid;
        INSERT INTO mx_origin.object_references VALUES(o,'record_version',NEW.version_uid||':'||NEW.attachment_uid);
    ELSE
        IF TG_OP='UPDATE' AND ROW(NEW.uid,NEW.record_uid,NEW.field_uid,NEW.field_label,NEW.storage_name,NEW.object_uid,NEW.created_at)
            IS DISTINCT FROM ROW(OLD.uid,OLD.record_uid,OLD.field_uid,OLD.field_label,OLD.storage_name,OLD.object_uid,OLD.created_at) THEN
            RAISE EXCEPTION 'Origin attachment identity is immutable' USING ERRCODE='23514';
        END IF;
        IF NEW.deleted_at IS NULL THEN
            INSERT INTO mx_origin.object_references VALUES(NEW.object_uid,'record_attachment',NEW.uid) ON CONFLICT DO NOTHING;
        ELSE
            DELETE FROM mx_origin.object_references WHERE object_uid=NEW.object_uid AND owner_kind='record_attachment' AND owner_uid=NEW.uid;
        END IF;
    END IF;
    RETURN NEW;
END $$;
