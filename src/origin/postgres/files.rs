//! Authorized record files; current metadata, history references and events
//! commit together. Native byte transfer happens outside these transactions.
use super::{
    Database, Error, Result,
    accounts::actor,
    modules::{can, event},
    query, records, schema,
};
use crate::{
    api::mx::{form_rules, privacy, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::Postgres;
use uuid::Uuid;

pub(crate) struct NewFile {
    pub operation: Uuid,
    pub record: String,
    pub field: String,
    pub base: i64,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub sha256: String,
    pub profile_photo: bool,
}
fn validate(file: &NewFile) -> Result<()> {
    if file.base < 1
        || file.size <= 0
        || file.name.trim().is_empty()
        || file.name.len() > 255
        || file
            .name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        || file.mime.is_empty()
        || file.mime.len() > 200
        || file.mime.chars().any(char::is_control)
    {
        return Err(Error::Validation(
            "Invalid attachment filename, type, size or record revision.".into(),
        ));
    }
    Ok(())
}
async fn admission(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    record: &str,
    field: &str,
    capability: &str,
) -> Result<(String, FieldDefinition, i64)> {
    let module: String = query("SELECT module_uid FROM mx_workspace.records WHERE uid=$1")
        .bind(record)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::NotFound)?
        .try_get("module_uid")?;
    let write = capability != "read";
    if capability == "delete" && !claims.can_delete_records() {
        return Err(Error::Forbidden);
    }
    records::admission(tx, claims, &module, capability).await?;
    if !can(tx, claims, &module, "read").await? || !can(tx, claims, &module, "attachments").await? {
        return Err(Error::Forbidden);
    }
    let (creator, revision) = records::visible(tx, claims, &module, record, write).await?;
    let fields = schema::fields(tx, &module, true).await?;
    let f = fields
        .into_iter()
        .find(|f| f.uid == field && f.field_type == "attachments" && (!write || f.active))
        .ok_or(Error::NotFound)?;
    if !privacy::field_allowed(&f, creator == claims.uid, claims.access_level) {
        return Err(Error::NotFound);
    }
    if write && !form_rules::state(&f, &records::values(tx, record).await?).visible {
        return Err(Error::Validation(format!(
            "{} is not applicable to the current record selections.",
            f.label
        )));
    }
    Ok((module, f, revision))
}
fn metadata(row: &sqlx_postgres::PgRow) -> Result<Value> {
    // Configured folders can include restricted field values. The public
    // compatibility locator exposes neither those values nor a native LINK.
    let uid: String = row.try_get("uid")?;
    let name: String = row.try_get("file_name")?;
    let locator = format!("record-attachments/{uid}/{name}");
    Ok(
        json!({"uid":uid,"file_name":name,"mime_type":row.try_get::<String,_>("content_type")?,"size":row.try_get::<i64,_>("total_bytes")?,"object_key":locator,"version_id":null,"attachment_field_uid":row.try_get::<String,_>("field_uid")?,"attachment_field_label":row.try_get::<String,_>("field_label")?,"attachment_field_storage_name":row.try_get::<String,_>("storage_name")?}),
    )
}
async fn quota(
    tx: &mut Transaction<'_, Postgres>,
    file: &NewFile,
    field: &FieldDefinition,
) -> Result<Option<String>> {
    if file.profile_photo != field.is_profile_photo() {
        return Err(Error::Conflict(
            "This attachment field changed while the upload was pending. Reload the record before uploading.",
        ));
    }
    if file.profile_photo {
        let current = query(
            "SELECT f.uid,o.content_type FROM mx_workspace.record_files f JOIN mx_origin.objects o ON o.uid=f.object_uid
             WHERE f.record_uid=$1 AND f.field_uid=$2 AND f.deleted_at IS NULL LIMIT 2"
        ).bind(&file.record).bind(&file.field).fetch_all(&mut **tx).await?;
        return match current.as_slice() {
            [] => Ok(None),
            [photo] if matches!(photo.try_get::<&str,_>("content_type")?, "image/png" | "image/jpeg" | "image/webp" | "image/gif") => Ok(Some(photo.try_get("uid")?)),
            _ => Err(Error::Validation("This field contains other saved attachments. Move them before replacing the profile photo.".into())),
        };
    }
    let count:i64=query("SELECT count(*) n FROM mx_workspace.record_files WHERE record_uid=$1 AND field_uid=$2 AND deleted_at IS NULL").bind(&file.record).bind(&file.field).fetch_one(&mut **tx).await?.try_get("n")?;
    let max = if field.config["multiple"] == false {
        Some(1)
    } else {
        field.config["max_files"].as_u64().filter(|n| *n > 0)
    };
    if max.is_some_and(|m| count as u64 >= m) {
        return Err(Error::Validation(format!(
            "{} already contains its maximum number of files.",
            field.label
        )));
    }
    if query("SELECT uid FROM mx_workspace.record_files WHERE record_uid=$1 AND field_uid=$2 AND lower(file_name COLLATE \"C\")=lower($3 COLLATE \"C\") AND deleted_at IS NULL").bind(&file.record).bind(&file.field).bind(&file.name).fetch_optional(&mut **tx).await?.is_some(){return Err(Error::Conflict("This attachment field already has a file with that name."));}
    Ok(None)
}
pub(super) async fn snapshot(
    tx: &mut Transaction<'_, Postgres>,
    record: &str,
) -> Result<Vec<Value>> {
    query("SELECT f.*,o.content_type,o.total_bytes,o.logical_key FROM mx_workspace.record_files f JOIN mx_origin.objects o ON o.uid=f.object_uid WHERE f.record_uid=$1 AND f.deleted_at IS NULL ORDER BY f.created_at,f.uid").bind(record).fetch_all(&mut **tx).await?.iter().map(metadata).collect()
}
pub(super) async fn visible_files(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    record: &str,
    creator: &str,
) -> Result<Vec<Value>> {
    if !can(tx, claims, module, "attachments").await? {
        return Ok(Vec::new());
    }
    let fields = schema::fields(tx, module, true).await?;
    let files = snapshot(tx, record).await?;
    Ok(files
        .into_iter()
        .filter(|v| {
            fields.iter().any(|f| {
                v["attachment_field_uid"] == f.uid
                    && privacy::field_allowed(f, creator == claims.uid, claims.access_level)
            })
        })
        .collect())
}
pub(super) async fn restore_version_files(
    tx: &mut Transaction<'_, Postgres>,
    record: &str,
    version: &str,
    expected: usize,
) -> Result<()> {
    let n:i64 = query("SELECT count(*) n FROM mx_workspace.record_version_files v JOIN mx_workspace.record_files f ON f.uid=v.attachment_uid JOIN mx_origin.objects o ON o.uid=f.object_uid WHERE v.version_uid=$1 AND f.record_uid=$2 AND o.state='ready'").bind(version).bind(record).fetch_one(&mut **tx).await?.try_get("n")?;
    if n as usize != expected {
        return Err(Error::Conflict(
            "This version does not have all retained native file references. Nothing was restored.",
        ));
    }
    query("UPDATE mx_workspace.record_files SET deleted_at=$2 WHERE record_uid=$1 AND deleted_at IS NULL").bind(record).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
    let restored = query("UPDATE mx_workspace.record_files f SET deleted_at=NULL, file_name=saved.file_name
        FROM mx_workspace.record_version_files v
        JOIN mx_workspace.record_versions history ON history.uid=v.version_uid
        CROSS JOIN LATERAL jsonb_to_recordset(history.snapshot->'attachments') AS saved(uid text, file_name text)
        WHERE v.version_uid=$1 AND v.attachment_uid=f.uid AND f.record_uid=$2 AND saved.uid=f.uid")
        .bind(version).bind(record).execute(&mut **tx).await?;
    if restored.rows_affected() != n as u64 {
        return Err(Error::Identity);
    }
    Ok(())
}
pub(super) async fn retain_version(
    tx: &mut Transaction<'_, Postgres>,
    version: &str,
    record: &str,
) -> Result<()> {
    query("INSERT INTO mx_workspace.record_version_files(version_uid,attachment_uid) SELECT $1,uid FROM mx_workspace.record_files WHERE record_uid=$2 AND deleted_at IS NULL").bind(version).bind(record).execute(&mut **tx).await?;
    Ok(())
}
pub(super) async fn rename(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    record: &str,
    uid: &str,
    name: &str,
    base: i64,
) -> Result<(Value, i64)> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(Error::Validation(
            "Enter a filename of up to 255 bytes without slashes or control characters.".into(),
        ));
    }
    let field_uid: String = query("SELECT field_uid FROM mx_workspace.record_files WHERE uid=$1 AND record_uid=$2 AND deleted_at IS NULL")
        .bind(uid).bind(record).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?.try_get("field_uid")?;
    let (module, _, revision) = admission(tx, claims, record, &field_uid, "update").await?;
    if revision != base {
        return Err(Error::Conflict(
            "This record changed. Refresh it before renaming the attachment.",
        ));
    }

    let row = query(
        "SELECT f.*,o.content_type,o.total_bytes FROM mx_workspace.record_files f
        JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready'
        WHERE f.uid=$1 AND f.record_uid=$2 AND f.deleted_at IS NULL",
    )
    .bind(uid)
    .bind(record)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::NotFound)?;
    let mut file = metadata(&row)?;
    if file["file_name"] == name {
        return Ok((file, revision));
    }
    let duplicate: bool = query(
        "SELECT EXISTS (SELECT 1 FROM mx_workspace.record_files
        WHERE record_uid=$1 AND field_uid=$2 AND uid<>$3 AND deleted_at IS NULL
        AND lower(file_name COLLATE \"C\")=lower($4 COLLATE \"C\")) AS duplicate",
    )
    .bind(record)
    .bind(&field_uid)
    .bind(uid)
    .bind(name)
    .fetch_one(&mut **tx)
    .await?
    .try_get("duplicate")?;
    if duplicate {
        return Err(Error::Conflict(
            "This attachment field already has a file with that name.",
        ));
    }
    query("UPDATE mx_workspace.record_files SET file_name=$2 WHERE uid=$1")
        .bind(uid)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    let next = revision.checked_add(1).ok_or(Error::Identity)?;
    query("UPDATE mx_workspace.records SET revision=$2,updated_at=$3 WHERE uid=$1")
        .bind(record)
        .bind(next)
        .bind(chrono::Utc::now().timestamp_millis())
        .execute(&mut **tx)
        .await?;
    records::version(tx, record, claims, "attachment_renamed").await?;
    event(tx, claims, None, "attachment.renamed",
        json!({"module_uid":module,"record_uid":record,"attachment_uid":uid,"attachment_field_uid":field_uid})).await?;
    file["file_name"] = json!(name);
    file["object_key"] = json!(format!("record-attachments/{uid}/{name}"));
    Ok((file, next))
}
impl Database {
    pub(crate) async fn authorize_record_upload(
        &self,
        claims: &Claims,
        record: &str,
        field: &str,
    ) -> Result<bool> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let (_, field, _) = admission(&mut tx, claims, record, field, "update").await?;
        tx.commit().await?;
        Ok(field.is_profile_photo())
    }
    /// Bind intent to authenticated owner and whole-source digest before N1 is
    /// allocated. Replays cannot move it to another record/field or payload.
    pub(crate) async fn begin_record_file(
        &self,
        claims: &Claims,
        file: &NewFile,
    ) -> Result<(String, String)> {
        self.require_ready()?;
        validate(file)?;
        let mut tx = self.pool.begin().await?;
        let (module, field, revision) =
            admission(&mut tx, claims, &file.record, &file.field, "update").await?;
        let uid = Uuid::new_v4().to_string();
        let logical = if let Some(r) =
            query("SELECT logical_key FROM mx_workspace.record_file_uploads WHERE operation_uid=$1")
                .bind(file.operation)
                .fetch_optional(&mut *tx)
                .await?
        {
            r.try_get::<String, _>("logical_key")?
        } else {
            super::storage_layout::file_path(
                &mut tx,
                &module,
                &file.record,
                &field,
                &uid,
                &file.name,
            )
            .await?
        };
        query("INSERT INTO mx_workspace.record_file_uploads(operation_uid,actor_uid,record_uid,field_uid,base_revision,file_name,mime_type,total_bytes,sha256,attachment_uid,created_at,logical_key) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT DO NOTHING")
            .bind(file.operation).bind(&claims.uid).bind(&file.record).bind(&file.field).bind(file.base).bind(&file.name).bind(&file.mime).bind(file.size).bind(&file.sha256).bind(uid).bind(chrono::Utc::now().timestamp_millis()).bind(logical).execute(&mut *tx).await?;
        let r = query("SELECT * FROM mx_workspace.record_file_uploads WHERE operation_uid=$1")
            .bind(file.operation)
            .fetch_one(&mut *tx)
            .await?;
        if r.try_get::<String, _>("actor_uid")? != claims.uid
            || r.try_get::<String, _>("record_uid")? != file.record
            || r.try_get::<String, _>("field_uid")? != file.field
            || r.try_get::<i64, _>("base_revision")? != file.base
            || r.try_get::<String, _>("file_name")? != file.name
            || r.try_get::<String, _>("mime_type")? != file.mime
            || r.try_get::<i64, _>("total_bytes")? != file.size
            || r.try_get::<String, _>("sha256")? != file.sha256
        {
            return Err(Error::Conflict(
                "Upload operation identity belongs to different content or scope.",
            ));
        }
        if r.try_get::<Option<i64>, _>("published_revision")?.is_none() && revision != file.base {
            return Err(Error::Conflict(
                "This record changed while the attachment was pending. Reload before uploading.",
            ));
        }
        if r.try_get::<Option<i64>, _>("published_revision")?.is_none() {
            quota(&mut tx, file, &field).await?;
        }
        let uid = r.try_get("attachment_uid")?;
        let logical = r.try_get("logical_key")?;
        tx.commit().await?;
        Ok((uid, logical))
    }
    pub(crate) async fn publish_record_file(
        &self,
        claims: &Claims,
        file: &NewFile,
        object: Uuid,
    ) -> Result<(Value, i64)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let (module, field, revision) =
            admission(&mut tx, claims, &file.record, &file.field, "update").await?;
        let pending = query("SELECT * FROM mx_workspace.record_file_uploads WHERE operation_uid=$1 AND actor_uid=$2 AND record_uid=$3 AND field_uid=$4 AND base_revision=$5 AND file_name=$6 AND mime_type=$7 AND total_bytes=$8 AND sha256=$9 FOR UPDATE").bind(file.operation).bind(&claims.uid).bind(&file.record).bind(&file.field).bind(file.base).bind(&file.name).bind(&file.mime).bind(file.size).bind(&file.sha256).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let uid: String = pending.try_get("attachment_uid")?;
        if let Some(previous) = pending.try_get::<Option<i64>, _>("published_revision")? {
            let row = query("SELECT f.*,o.content_type,o.total_bytes,o.logical_key FROM mx_workspace.record_files f JOIN mx_origin.objects o ON o.uid=f.object_uid WHERE f.uid=$1 AND f.object_uid=$2 AND f.deleted_at IS NULL").bind(&uid).bind(object).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict("This uploaded attachment was subsequently removed."))?;
            let result = metadata(&row)?;
            tx.commit().await?;
            return Ok((result, previous));
        }
        if revision != file.base {
            return Err(Error::Conflict(
                "This record changed while the attachment was pending. Uploaded bytes are retained, not attached to a newer record.",
            ));
        }
        let stored=query("SELECT o.uid FROM mx_origin.objects o JOIN mx_origin.object_payloads p ON p.object_uid=o.uid WHERE o.uid=$1 AND o.operation_uid=$2 AND o.state='ready' AND o.total_bytes=$3 AND o.content_type=$4 AND p.sha256=$5 FOR UPDATE OF o").bind(object).bind(file.operation).bind(file.size).bind(&file.mime).bind(&file.sha256).fetch_optional(&mut *tx).await?;
        if stored.is_none() {
            return Err(Error::Conflict(
                "The original native payload is not durably ready.",
            ));
        }
        if let Some(previous) = quota(&mut tx, file, &field).await? {
            // The previous image remains in record history. Retire it only in
            // the same transaction that publishes the verified new image.
            query("UPDATE mx_workspace.record_files SET deleted_at=$2 WHERE uid=$1")
                .bind(previous)
                .bind(chrono::Utc::now().timestamp_millis())
                .execute(&mut *tx)
                .await?;
        }
        query("INSERT INTO mx_workspace.record_files(uid,record_uid,field_uid,file_name,field_label,storage_name,object_uid,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(&uid).bind(&file.record).bind(&file.field).bind(&file.name).bind(&field.label).bind(field.config["storage_name"].as_str().unwrap_or(&field.label)).bind(object).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        let next = revision.checked_add(1).ok_or(Error::Identity)?;
        query("UPDATE mx_workspace.records SET revision=$2 WHERE uid=$1")
            .bind(&file.record)
            .bind(next)
            .execute(&mut *tx)
            .await?;
        records::version(&mut tx, &file.record, claims, "attachments_added").await?;
        event(&mut tx,claims,None,"attachment.created",json!({"module_uid":module,"record_uid":file.record,"attachment_uid":uid,"attachment_field_uid":file.field})).await?;
        query("UPDATE mx_workspace.record_file_uploads SET published_revision=$2 WHERE operation_uid=$1").bind(file.operation).bind(next).execute(&mut *tx).await?;
        query("DELETE FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind='workspace_upload' AND owner_uid=$2").bind(object).bind(file.operation.to_string()).execute(&mut *tx).await?;
        let row=query("SELECT f.*,o.content_type,o.total_bytes,o.logical_key FROM mx_workspace.record_files f JOIN mx_origin.objects o ON o.uid=f.object_uid WHERE f.uid=$1").bind(uid).fetch_one(&mut *tx).await?;
        let result = metadata(&row)?;
        tx.commit().await?;
        Ok((result, next))
    }
    pub(crate) async fn rename_record_file(
        &self,
        claims: &Claims,
        record: &str,
        uid: &str,
        name: &str,
        base: i64,
    ) -> Result<(Value, i64)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let result = rename(&mut tx, claims, record, uid, name, base).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn delete_record_file(
        &self,
        claims: &Claims,
        record: &str,
        uid: &str,
        base: i64,
    ) -> Result<i64> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let f=query("SELECT field_uid FROM mx_workspace.record_files WHERE uid=$1 AND record_uid=$2 AND deleted_at IS NULL").bind(uid).bind(record).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?.try_get::<String,_>("field_uid")?;
        let (module, _, revision) = admission(&mut tx, claims, record, &f, "delete").await?;
        if revision != base {
            return Err(Error::Conflict(
                "This record changed. Reload before removing attachments.",
            ));
        }
        query("UPDATE mx_workspace.record_files SET deleted_at=$2 WHERE uid=$1")
            .bind(uid)
            .bind(chrono::Utc::now().timestamp_millis())
            .execute(&mut *tx)
            .await?;
        let next = revision.checked_add(1).ok_or(Error::Identity)?;
        query("UPDATE mx_workspace.records SET revision=$2 WHERE uid=$1")
            .bind(record)
            .bind(next)
            .execute(&mut *tx)
            .await?;
        records::version(&mut tx, record, claims, "attachment_deleted").await?;
        event(
            &mut tx,
            claims,
            None,
            "attachment.deleted",
            json!({"module_uid":module,"record_uid":record,"attachment_uid":uid}),
        )
        .await?;
        tx.commit().await?;
        Ok(next)
    }
    /// Authorization and a durable reader pin share one transaction. Deletion
    /// cannot win the gap between access validation and retention admission.
    pub(crate) async fn pin_record_file(
        &self,
        claims: &Claims,
        record: &str,
        uid: &str,
    ) -> Result<(Value, Uuid, Uuid)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let row=query("SELECT f.*,o.content_type,o.total_bytes,o.logical_key FROM mx_workspace.record_files f JOIN mx_origin.objects o ON o.uid=f.object_uid WHERE f.uid=$1 AND f.record_uid=$2 AND f.deleted_at IS NULL").bind(uid).bind(record).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let field: String = row.try_get("field_uid")?;
        admission(&mut tx, claims, record, &field, "read").await?;
        let object = row.try_get("object_uid")?;
        let pin = Uuid::new_v4();
        query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,'reader')")
            .bind(pin)
            .bind(object)
            .execute(&mut *tx)
            .await?;
        let metadata = metadata(&row)?;
        tx.commit().await?;
        Ok((metadata, object, pin))
    }
    pub(crate) async fn record_file_ticket(
        &self,
        claims: &Claims,
        record: &str,
        uid: &str,
    ) -> Result<(Uuid, Value)> {
        let (meta, _, pin) = self.pin_record_file(claims, record, uid).await?;
        self.unpin(pin).await?;
        let ticket = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        query("DELETE FROM mx_workspace.record_media_tickets WHERE expires_at<clock_timestamp()")
            .execute(&mut *tx)
            .await?;
        query("INSERT INTO mx_workspace.record_media_tickets VALUES($1,$2,$3,$4,$5,clock_timestamp()+interval '15 minutes')").bind(ticket).bind(&claims.uid).bind(claims.auth_version).bind(record).bind(uid).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok((ticket, meta))
    }
    pub(crate) async fn ticket_identity(&self, ticket: Uuid) -> Result<(Claims, String, String)> {
        self.require_ready()?;
        let row=query("SELECT t.record_uid,t.attachment_uid,u.uid,u.email,u.access_level,u.auth_version FROM mx_workspace.record_media_tickets t JOIN mx_workspace.users u ON u.uid=t.actor_uid AND u.auth_version=t.auth_version WHERE t.uid=$1 AND t.expires_at>clock_timestamp()").bind(ticket).fetch_optional(&self.pool).await?.ok_or(Error::NotFound)?;
        Ok((
            Claims {
                uid: row.try_get("uid")?,
                email: row.try_get("email")?,
                access_level: row.try_get("access_level")?,
                auth_version: row.try_get("auth_version")?,
                token_kind: "access".into(),
                exp: (chrono::Utc::now().timestamp() + 60) as usize,
            },
            row.try_get("record_uid")?,
            row.try_get("attachment_uid")?,
        ))
    }
}
