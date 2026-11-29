CREATE TABLE mx_workspace.file_search_jobs (
    object_uid UUID PRIMARY KEY REFERENCES mx_origin.objects(uid) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending','indexed','empty','unsupported','failed')),
    next_attempt TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    lease UUID,
    attempts INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX workspace_file_search_due
    ON mx_workspace.file_search_jobs(next_attempt, object_uid) WHERE state='pending';

CREATE TABLE mx_workspace.file_search_sections (
    object_uid UUID NOT NULL REFERENCES mx_workspace.file_search_jobs(object_uid) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    label TEXT NOT NULL,
    body TEXT NOT NULL,
    tokens tsvector GENERATED ALWAYS AS (to_tsvector('simple', body)) STORED,
    PRIMARY KEY(object_uid, position)
);
CREATE INDEX workspace_file_search_tokens ON mx_workspace.file_search_sections USING gin(tokens);
CREATE INDEX workspace_message_search_body ON mx_workspace.messages USING gin(body gin_trgm_ops)
    WHERE deleted_at IS NULL AND event_kind IS NULL;
CREATE INDEX workspace_record_file_search_object ON mx_workspace.record_files(object_uid);
CREATE INDEX workspace_message_file_search_object ON mx_workspace.message_files(object_uid);
CREATE INDEX workspace_drive_file_search_object ON mx_workspace.drive_versions(object_uid);
CREATE INDEX workspace_message_file_search_name ON mx_workspace.message_files USING gin(file_name gin_trgm_ops)
    WHERE deleted_at IS NULL;
CREATE INDEX workspace_drive_file_search_name ON mx_workspace.drive_items USING gin(name gin_trgm_ops);

CREATE FUNCTION mx_workspace.queue_file_search() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF NOT EXISTS (
            SELECT FROM mx_origin.object_references
            WHERE object_uid=OLD.object_uid AND owner_kind IN ('record_attachment','drive_version','message_file')
        ) THEN
            DELETE FROM mx_workspace.file_search_jobs WHERE object_uid=OLD.object_uid;
        END IF;
        RETURN OLD;
    END IF;
    INSERT INTO mx_workspace.file_search_jobs(object_uid,file_name)
    SELECT NEW.object_uid, refs.file_name FROM (
        SELECT file_name FROM mx_workspace.record_files WHERE NEW.owner_kind='record_attachment' AND uid=NEW.owner_uid
        UNION ALL SELECT file_name FROM mx_workspace.drive_versions WHERE NEW.owner_kind='drive_version' AND uid=NEW.owner_uid
        UNION ALL SELECT file_name FROM mx_workspace.message_files WHERE NEW.owner_kind='message_file' AND uid=NEW.owner_uid
    ) refs
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END $$;

CREATE TRIGGER workspace_queue_file_search_insert AFTER INSERT ON mx_origin.object_references
FOR EACH ROW WHEN (NEW.owner_kind IN ('record_attachment','drive_version','message_file'))
EXECUTE FUNCTION mx_workspace.queue_file_search();
CREATE TRIGGER workspace_queue_file_search_delete AFTER DELETE ON mx_origin.object_references
FOR EACH ROW WHEN (OLD.owner_kind IN ('record_attachment','drive_version','message_file'))
EXECUTE FUNCTION mx_workspace.queue_file_search();

INSERT INTO mx_workspace.file_search_jobs(object_uid,file_name)
SELECT object_uid,file_name FROM mx_workspace.browser_files
WHERE source IN ('records','drive','collaboration') AND current_version
ON CONFLICT DO NOTHING;
