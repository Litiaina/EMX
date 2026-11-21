-- The existing personal Drive model, backed by PostgreSQL and native immutable
-- objects. Virtual folder/name changes never rename or copy native bytes.
CREATE TABLE mx_workspace.drive_items (
 uid TEXT PRIMARY KEY, owner_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE RESTRICT,
 parent_uid TEXT REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 name TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('file','folder')),
 revision BIGINT NOT NULL DEFAULT 1 CHECK(revision>0), current_version_uid TEXT,
 created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, trashed_at BIGINT
);
CREATE UNIQUE INDEX origin_drive_names ON mx_workspace.drive_items(owner_uid,coalesce(parent_uid,''),lower(name COLLATE "C")) WHERE trashed_at IS NULL;
CREATE INDEX origin_drive_parent ON mx_workspace.drive_items(parent_uid,trashed_at,kind,lower(name COLLATE "C"),uid);
CREATE INDEX origin_drive_owner ON mx_workspace.drive_items(owner_uid,trashed_at,updated_at DESC,uid);
CREATE TABLE mx_workspace.drive_versions (
 uid TEXT PRIMARY KEY, item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
 file_name TEXT NOT NULL,mime_type TEXT NOT NULL,total_bytes BIGINT NOT NULL CHECK(total_bytes>=0),
 sha256 TEXT NOT NULL DEFAULT '',actor_uid TEXT NOT NULL,created_at BIGINT NOT NULL,
 UNIQUE(item_uid,uid)
);
ALTER TABLE mx_workspace.drive_items ADD CONSTRAINT origin_drive_current FOREIGN KEY(uid,current_version_uid)
 REFERENCES mx_workspace.drive_versions(item_uid,uid) DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX origin_drive_versions ON mx_workspace.drive_versions(item_uid,created_at DESC,uid);
CREATE TABLE mx_workspace.drive_grants (
 item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
 role TEXT NOT NULL CHECK(role IN ('viewer','editor')),PRIMARY KEY(item_uid,user_uid)
);
CREATE INDEX origin_drive_user_grants ON mx_workspace.drive_grants(user_uid,item_uid);
CREATE TABLE mx_workspace.drive_space_grants (
 item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 space_uid TEXT NOT NULL REFERENCES mx_workspace.channels(uid) ON DELETE CASCADE,
 role TEXT NOT NULL CHECK(role IN ('viewer','editor')),PRIMARY KEY(item_uid,space_uid)
);
CREATE TABLE mx_workspace.drive_stars (
 item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,PRIMARY KEY(item_uid,user_uid)
);
CREATE TABLE mx_workspace.drive_links (
 uid TEXT PRIMARY KEY,item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 token_hash TEXT NOT NULL UNIQUE,expires_at BIGINT,revoked_at BIGINT,created_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.drive_tickets (
 token_hash TEXT PRIMARY KEY,item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 actor_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,auth_version BIGINT NOT NULL,
 version_uid TEXT NOT NULL REFERENCES mx_workspace.drive_versions(uid) ON DELETE CASCADE,expires_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.drive_activity (
 uid TEXT PRIMARY KEY,item_uid TEXT NOT NULL REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE,
 actor_uid TEXT NOT NULL,action TEXT NOT NULL,created_at BIGINT NOT NULL,data JSONB NOT NULL DEFAULT '{}'
);
CREATE TABLE mx_workspace.drive_tombstones(uid TEXT PRIMARY KEY,owner_uid TEXT NOT NULL,deleted_at BIGINT NOT NULL);
CREATE TABLE mx_workspace.drive_quotas (
 user_uid TEXT PRIMARY KEY REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
 quota_bytes BIGINT CHECK(quota_bytes IS NULL OR quota_bytes>=0),revision BIGINT NOT NULL DEFAULT 0
);
CREATE TABLE mx_workspace.drive_quota_activity (
 uid TEXT PRIMARY KEY,user_uid TEXT NOT NULL,actor_uid TEXT NOT NULL,previous_bytes BIGINT,quota_bytes BIGINT,created_at BIGINT NOT NULL
);
CREATE TABLE mx_workspace.drive_uploads (
 actor_uid TEXT NOT NULL,operation_uid UUID NOT NULL, fingerprint TEXT NOT NULL,owner_uid TEXT NOT NULL,
 native_operation UUID NOT NULL UNIQUE,item_uid TEXT NOT NULL,version_uid TEXT NOT NULL UNIQUE,
 parent_uid TEXT,name TEXT NOT NULL,mime_type TEXT NOT NULL,total_bytes BIGINT NOT NULL CHECK(total_bytes>=0),
 sha256 TEXT NOT NULL DEFAULT '',base_revision BIGINT,completed BOOLEAN NOT NULL DEFAULT FALSE,
 cancelled BOOLEAN NOT NULL DEFAULT FALSE,attempted_at BIGINT NOT NULL,
 PRIMARY KEY(actor_uid,operation_uid)
);
CREATE INDEX origin_drive_resume ON mx_workspace.drive_uploads(actor_uid,fingerprint,attempted_at DESC) WHERE NOT completed AND NOT cancelled;
CREATE TABLE mx_workspace.drive_part_sources (
 native_operation UUID NOT NULL REFERENCES mx_workspace.drive_uploads(native_operation) ON DELETE RESTRICT,
 part_index BIGINT NOT NULL CHECK(part_index>=0),sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(native_operation,part_index)
);
CREATE TABLE mx_workspace.drive_transfers (
 actor_uid TEXT NOT NULL,operation_uid UUID NOT NULL,fingerprint TEXT NOT NULL,result JSONB NOT NULL,
 PRIMARY KEY(actor_uid,operation_uid)
);
ALTER TABLE mx_workspace.message_drive_links ADD CONSTRAINT origin_message_drive_item FOREIGN KEY(item_uid)
 REFERENCES mx_workspace.drive_items(uid) ON DELETE CASCADE;
CREATE FUNCTION mx_workspace.retain_drive_version() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP='UPDATE' THEN RAISE EXCEPTION 'Drive versions are immutable' USING ERRCODE='23514'; END IF;
 IF TG_OP='INSERT' THEN
  INSERT INTO mx_origin.object_references VALUES(NEW.object_uid,'drive_version',NEW.uid);
 ELSE
  DELETE FROM mx_origin.object_references WHERE object_uid=OLD.object_uid AND owner_kind='drive_version' AND owner_uid=OLD.uid;
  INSERT INTO mx_origin.retirement_candidates(object_uid) VALUES(OLD.object_uid) ON CONFLICT DO NOTHING;
 END IF;
 RETURN NULL;
END $$;
CREATE TRIGGER origin_drive_version_retention AFTER INSERT OR UPDATE OR DELETE ON mx_workspace.drive_versions
 FOR EACH ROW EXECUTE FUNCTION mx_workspace.retain_drive_version();
-- Reuse the same current inherited ACL in scoped inbox queries BEFORE paging.
-- Invoker rights only; this function grants no access outside the runtime role.
CREATE FUNCTION mx_workspace.drive_role(item TEXT,actor TEXT) RETURNS TEXT LANGUAGE SQL STABLE AS $$
 WITH RECURSIVE chain AS (
  SELECT i.*,ARRAY[i.uid] AS path,1 AS depth FROM mx_workspace.drive_items i WHERE i.uid=item
  UNION ALL SELECT i.*,c.path||i.uid,c.depth+1 FROM mx_workspace.drive_items i JOIN chain c ON i.uid=c.parent_uid
   WHERE c.depth<=64 AND NOT i.uid=ANY(c.path)
 ),valid AS (
  SELECT count(*)>0 AND count(*)<=64 AND count(DISTINCT owner_uid)=1 AND bool_and(trashed_at IS NULL)
    AND bool_or(parent_uid IS NULL) AS ok FROM chain
 ),roles AS (
  SELECT 'owner'::text AS role WHERE EXISTS(SELECT FROM chain WHERE uid=item AND owner_uid=actor)
  UNION ALL SELECT g.role FROM mx_workspace.drive_grants g JOIN chain c ON c.uid=g.item_uid WHERE g.user_uid=actor
  UNION ALL SELECT g.role FROM mx_workspace.drive_space_grants g JOIN chain c ON c.uid=g.item_uid
   JOIN mx_workspace.channels s ON s.uid=g.space_uid AND s.kind<>'direct' AND s.archived_at IS NULL
   JOIN mx_workspace.channel_members m ON m.channel_uid=s.uid AND m.user_uid=actor
 ) SELECT role FROM roles,valid WHERE valid.ok ORDER BY role='owner' DESC,role='editor' DESC LIMIT 1
$$;
