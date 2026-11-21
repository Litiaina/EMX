-- Small workspace assets use the same immutable native object authority as
-- record files. Empty slots retain their revision, preventing delete/recreate
-- (ABA) from allowing an older upload to replace a newer choice.
CREATE TABLE mx_workspace.asset_slots (
    kind TEXT NOT NULL CHECK(kind IN ('profile_photo','notification_sound','deployment_logo')),
    owner_uid TEXT NOT NULL,
    account_uid TEXT REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL DEFAULT 0 CHECK(revision>=0),
    object_uid UUID REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    file_name TEXT,
    mime_type TEXT,
    total_bytes BIGINT,
    updated_at BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY(kind,owner_uid),
    CHECK((kind='deployment_logo' AND owner_uid='deployment' AND account_uid IS NULL)
       OR (kind<>'deployment_logo' AND account_uid IS NOT NULL AND account_uid=owner_uid)),
    CHECK((object_uid IS NULL AND file_name IS NULL AND mime_type IS NULL AND total_bytes IS NULL)
       OR (object_uid IS NOT NULL AND file_name IS NOT NULL AND mime_type IS NOT NULL AND total_bytes IS NOT NULL
           AND length(file_name) BETWEEN 1 AND 255 AND length(mime_type) BETWEEN 1 AND 200 AND total_bytes BETWEEN 1 AND 5242880))
);
CREATE TABLE mx_workspace.asset_uploads (
    operation_uid UUID PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('profile_photo','notification_sound','deployment_logo')),
    owner_uid TEXT NOT NULL,
    actor_uid TEXT NOT NULL,
    auth_version BIGINT NOT NULL,
    base_revision BIGINT NOT NULL CHECK(base_revision>=0),
    file_name TEXT NOT NULL CHECK(length(file_name) BETWEEN 1 AND 255),
    mime_type TEXT NOT NULL CHECK(length(mime_type) BETWEEN 1 AND 200),
    total_bytes BIGINT NOT NULL CHECK(total_bytes BETWEEN 1 AND 5242880),
    sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$'),
    published_revision BIGINT,
    created_at BIGINT NOT NULL
);
-- Explicitly released asset ownership is discoverable without scanning all
-- live objects. A candidate does NOT authorize deletion: the object catalogue
-- still enforces current references, backup/reader pins and purge fencing.
CREATE TABLE mx_origin.retirement_candidates (
    object_uid UUID PRIMARY KEY REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE FUNCTION mx_workspace.retain_asset() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP<>'INSERT' AND OLD.object_uid IS NOT NULL
       AND (TG_OP='DELETE' OR OLD.object_uid IS DISTINCT FROM NEW.object_uid) THEN
        DELETE FROM mx_origin.object_references
        WHERE object_uid=OLD.object_uid AND owner_kind='workspace_asset'
          AND owner_uid=OLD.kind||':'||OLD.owner_uid;
        INSERT INTO mx_origin.retirement_candidates(object_uid) VALUES(OLD.object_uid)
        ON CONFLICT DO NOTHING;
    END IF;
    IF TG_OP<>'DELETE' AND NEW.object_uid IS NOT NULL THEN
        INSERT INTO mx_origin.object_references VALUES(NEW.object_uid,'workspace_asset',NEW.kind||':'||NEW.owner_uid)
        ON CONFLICT DO NOTHING;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER origin_asset_retention AFTER INSERT OR UPDATE OR DELETE ON mx_workspace.asset_slots
FOR EACH ROW EXECUTE FUNCTION mx_workspace.retain_asset();

-- Preserve any development-era native photo identities; never initialize a
-- replacement object or reinterpret the old named-object MX database.
INSERT INTO mx_workspace.asset_slots(kind,owner_uid,account_uid,revision,object_uid,file_name,mime_type,total_bytes,updated_at)
SELECT 'profile_photo',user_uid,user_uid,1,object_uid,file_name,mime_type,size,updated_at
FROM mx_workspace.user_profile_photos;
DROP TABLE mx_workspace.user_profile_photos;
