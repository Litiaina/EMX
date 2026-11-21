-- Read-only workspace file discovery is not a second storage catalogue.
-- Every entry resolves an existing business reference; native keys stay private.
CREATE TABLE mx_workspace.file_browser_policy (
 singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK(singleton),
 revision BIGINT NOT NULL DEFAULT 1 CHECK(revision>0),
 enabled BOOLEAN NOT NULL DEFAULT FALSE,
 scope TEXT NOT NULL DEFAULT 'own' CHECK(scope IN ('own','accessible')),
 browse_levels BIGINT[] NOT NULL DEFAULT '{}',
 export_levels BIGINT[] NOT NULL DEFAULT '{}'
);
INSERT INTO mx_workspace.file_browser_policy(singleton) VALUES(TRUE);
CREATE TABLE mx_workspace.file_browser_grants (
 user_uid TEXT PRIMARY KEY REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
 can_browse BOOLEAN NOT NULL DEFAULT FALSE,
 can_export BOOLEAN NOT NULL DEFAULT FALSE CHECK(NOT can_export OR can_browse),
 scope TEXT NOT NULL DEFAULT 'own' CHECK(scope IN ('own','accessible'))
);
CREATE VIEW mx_workspace.browser_files AS
 SELECT 'record:'||f.uid AS id,'records'::text AS source,f.uid AS resource_uid,
 f.file_name,f.object_uid,o.content_type AS mime_type,o.total_bytes AS size,f.created_at,
 r.creator_uid AS owner_uid,r.module_uid,r.uid AS record_uid,f.field_uid,
 NULL::text AS channel_uid,NULL::text AS drive_uid,NULL::text AS asset_kind,
 'Records/'||translate(m.name,'/\\','__')||'/'||r.uid||'/'||translate(field.label,'/\\','__')||'/' AS folder,
 TRUE AS current_version
 FROM mx_workspace.record_files f JOIN mx_workspace.records r ON r.uid=f.record_uid AND r.deleted_at IS NULL
 JOIN mx_workspace.modules m ON m.uid=r.module_uid AND m.active
 JOIN mx_workspace.fields field ON field.uid=f.field_uid AND field.field_type='attachments'
 JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready'
 WHERE f.deleted_at IS NULL
 UNION ALL
 SELECT 'message:'||f.uid,'collaboration',f.uid,f.file_name,f.object_uid,f.mime_type,f.total_bytes,f.created_at,
 m.sender_uid,NULL,NULL,NULL,m.channel_uid,NULL,NULL,
 'Collaboration/'||translate(c.name,'/\\','__')||' ['||c.uid||']/',TRUE
 FROM mx_workspace.message_files f JOIN mx_workspace.messages m ON m.uid=f.message_uid AND m.deleted_at IS NULL
 JOIN mx_workspace.channels c ON c.uid=m.channel_uid
 JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready' WHERE f.deleted_at IS NULL
 UNION ALL
 SELECT 'drive:'||v.uid,'drive',v.uid,v.file_name,v.object_uid,v.mime_type,v.total_bytes,v.created_at,
 i.owner_uid,NULL,NULL,NULL,NULL,i.uid,NULL,
 'Drive/'||i.owner_uid||'/'||coalesce((WITH RECURSIVE parents AS (
  SELECT p.uid,p.parent_uid,p.name,1 AS depth,ARRAY[p.uid] AS path FROM mx_workspace.drive_items p WHERE p.uid=i.parent_uid
  UNION ALL SELECT p.uid,p.parent_uid,p.name,c.depth+1,c.path||p.uid FROM mx_workspace.drive_items p JOIN parents c ON p.uid=c.parent_uid
   WHERE c.depth<64 AND NOT p.uid=ANY(c.path)
 ) SELECT string_agg(name,'/' ORDER BY depth DESC)||'/' FROM parents),'') ,v.uid=i.current_version_uid
 FROM mx_workspace.drive_versions v JOIN mx_workspace.drive_items i ON i.uid=v.item_uid
 JOIN mx_origin.objects o ON o.uid=v.object_uid AND o.state='ready'
 UNION ALL
 SELECT 'asset:'||a.kind||':'||a.owner_uid||':'||a.revision::text,'assets',a.kind||':'||a.owner_uid,a.file_name,a.object_uid,a.mime_type,a.total_bytes,a.updated_at,
 a.owner_uid,NULL,NULL,NULL,NULL,NULL,a.kind,
 'Workspace assets/'||a.kind||'/',TRUE
 FROM mx_workspace.asset_slots a JOIN mx_origin.objects o ON o.uid=a.object_uid AND o.state='ready';
