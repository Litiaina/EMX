-- Publishing a layout retains an immutable Drive version as a module asset.
-- It has its own lifecycle even if the administrator later removes the Drive file.
CREATE TABLE mx_workspace.plan_images (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    version_uid TEXT NOT NULL,
    item_uid TEXT NOT NULL,
    object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    file_name TEXT NOT NULL,
    mime_type TEXT NOT NULL CHECK(mime_type IN ('image/png','image/jpeg','image/webp')),
    total_bytes BIGINT NOT NULL CHECK(total_bytes BETWEEN 1 AND 20971520),
    PRIMARY KEY(module_uid,version_uid)
);

CREATE FUNCTION mx_workspace.retain_plan_image() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        INSERT INTO mx_origin.object_references VALUES(NEW.object_uid,'module_plan_image',NEW.module_uid||':'||NEW.version_uid);
    ELSE
        DELETE FROM mx_origin.object_references WHERE object_uid=OLD.object_uid AND owner_kind='module_plan_image'
          AND owner_uid=OLD.module_uid||':'||OLD.version_uid;
        INSERT INTO mx_origin.retirement_candidates(object_uid) VALUES(OLD.object_uid) ON CONFLICT DO NOTHING;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER origin_plan_image_retention AFTER INSERT OR DELETE ON mx_workspace.plan_images
FOR EACH ROW EXECUTE FUNCTION mx_workspace.retain_plan_image();
