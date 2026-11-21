-- Native immutable payload fingerprints and workspace-owned file references.
-- No filesystem paths, secrets or storage-root access belong in these tables.
CREATE TABLE mx_origin.object_payloads (
    object_uid UUID PRIMARY KEY REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$')
);
CREATE FUNCTION mx_origin.immutable_payload() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'Origin payload identity is immutable' USING ERRCODE='23514';
END $$;
CREATE TRIGGER origin_payload_immutable BEFORE UPDATE OR DELETE ON mx_origin.object_payloads
FOR EACH ROW EXECUTE FUNCTION mx_origin.immutable_payload();

CREATE TABLE mx_workspace.record_file_uploads (
    operation_uid UUID PRIMARY KEY,
    actor_uid TEXT NOT NULL,
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE RESTRICT,
    field_uid TEXT NOT NULL REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT,
    base_revision BIGINT NOT NULL CHECK(base_revision>0),
    file_name TEXT NOT NULL CHECK(length(file_name) BETWEEN 1 AND 255),
    mime_type TEXT NOT NULL CHECK(length(mime_type) BETWEEN 1 AND 200),
    total_bytes BIGINT NOT NULL CHECK(total_bytes>=0),
    sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$'),
    attachment_uid TEXT NOT NULL UNIQUE,
    published_revision BIGINT,
    created_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.record_files (
    uid TEXT PRIMARY KEY,
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE RESTRICT,
    field_uid TEXT NOT NULL REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT,
    file_name TEXT NOT NULL,
    field_label TEXT NOT NULL,
    storage_name TEXT NOT NULL,
    object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    created_at BIGINT NOT NULL,
    deleted_at BIGINT
);
CREATE UNIQUE INDEX origin_record_file_name ON mx_workspace.record_files(record_uid,field_uid,lower(file_name COLLATE "C")) WHERE deleted_at IS NULL;
CREATE INDEX origin_record_files_record ON mx_workspace.record_files(record_uid,created_at,uid) WHERE deleted_at IS NULL;
CREATE TABLE mx_workspace.record_version_files (
    version_uid TEXT NOT NULL REFERENCES mx_workspace.record_versions(uid) ON DELETE RESTRICT,
    attachment_uid TEXT NOT NULL REFERENCES mx_workspace.record_files(uid) ON DELETE RESTRICT,
    PRIMARY KEY(version_uid,attachment_uid)
);
CREATE FUNCTION mx_workspace.retain_record_file() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE o UUID;
BEGIN
    IF TG_TABLE_NAME='record_version_files' THEN
        SELECT object_uid INTO STRICT o FROM mx_workspace.record_files WHERE uid=NEW.attachment_uid;
        INSERT INTO mx_origin.object_references VALUES(o,'record_version',NEW.version_uid||':'||NEW.attachment_uid);
    ELSE
        IF TG_OP='UPDATE' AND ROW(NEW.uid,NEW.record_uid,NEW.field_uid,NEW.file_name,NEW.field_label,NEW.storage_name,NEW.object_uid,NEW.created_at)
            IS DISTINCT FROM ROW(OLD.uid,OLD.record_uid,OLD.field_uid,OLD.file_name,OLD.field_label,OLD.storage_name,OLD.object_uid,OLD.created_at) THEN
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
CREATE TRIGGER origin_record_file_retention AFTER INSERT OR UPDATE ON mx_workspace.record_files
FOR EACH ROW EXECUTE FUNCTION mx_workspace.retain_record_file();
CREATE TRIGGER origin_record_version_file_retention AFTER INSERT ON mx_workspace.record_version_files
FOR EACH ROW EXECUTE FUNCTION mx_workspace.retain_record_file();

-- Shared short-lived browser media tickets carry identity, never a LINK key.
-- Every use reauthorizes against current account/module/field state.
CREATE TABLE mx_workspace.record_media_tickets (
    uid UUID PRIMARY KEY, actor_uid TEXT NOT NULL,
    auth_version BIGINT NOT NULL,
    record_uid TEXT NOT NULL, attachment_uid TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX origin_record_media_ticket_expiry ON mx_workspace.record_media_tickets(expires_at);
