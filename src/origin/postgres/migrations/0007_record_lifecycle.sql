CREATE INDEX origin_records_trash ON mx_workspace.records(deleted_at DESC,uid) WHERE deleted_at IS NOT NULL;
-- Native constraints supplement the API's row-locked admission checks. No
-- object/reference rows are removed when a record enters or leaves Trash.
CREATE FUNCTION mx_workspace.guard_record_lifecycle() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL THEN
        IF EXISTS(SELECT 1 FROM mx_workspace.record_links l
            JOIN mx_workspace.records r ON r.uid=l.source_uid
            WHERE l.target_uid=OLD.uid AND r.deleted_at IS NULL AND r.uid<>OLD.uid) THEN
            RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='Remove active record relationships before deleting this record.';
        END IF;
    ELSIF OLD.deleted_at IS NOT NULL AND NEW.deleted_at IS NULL THEN
        IF EXISTS(SELECT 1 FROM mx_workspace.record_links l
            JOIN mx_workspace.records r ON r.uid=l.target_uid
            WHERE l.source_uid=OLD.uid AND r.deleted_at IS NOT NULL AND r.uid<>OLD.uid) THEN
            RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='Restore the linked records before restoring this record.';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER origin_record_lifecycle_guard BEFORE UPDATE OF deleted_at ON mx_workspace.records
FOR EACH ROW EXECUTE FUNCTION mx_workspace.guard_record_lifecycle();
