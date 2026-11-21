use super::{
    Database, Error, Result,
    accounts::actor,
    modules::event,
    query, records,
    schema::{self, STRUCTURE_LOCK},
};
use crate::{
    api::{
        modules::DEFAULT_MODULE_UID,
        mx::{
            schema::FieldDefinition,
            storage::{
                StorageLayoutField, StorageLayoutResponse, UpdateStorageLayoutRequest,
                sanitize_component,
            },
        },
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;

fn descriptor(f: &FieldDefinition) -> StorageLayoutField {
    StorageLayoutField {
        uid: f.uid.clone(),
        key: f.key.clone(),
        label: f.label.clone(),
        field_type: f.field_type.clone(),
    }
}
fn selected<'a>(fields: &'a [FieldDefinition], uid: &str) -> Result<&'a FieldDefinition> {
    fields
        .iter()
        .find(|f| {
            f.uid == uid
                && f.active
                && !matches!(
                    f.field_type.as_str(),
                    "attachments" | "relationship" | "lookup" | "rollup"
                )
        })
        .ok_or_else(|| {
            Error::Validation(
                "Storage layout fields must be active scalar fields in this module.".into(),
            )
        })
}
async fn read(tx: &mut Transaction<'_, Postgres>, module: &str) -> Result<StorageLayoutResponse> {
    let r = query("SELECT name,slug FROM mx_workspace.modules WHERE uid=$1 AND active")
        .bind(module)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::NotFound)?;
    let slug: String = r.try_get("slug")?;
    let name: String = r.try_get("name")?;
    let root = if module == DEFAULT_MODULE_UID {
        "records".to_owned()
    } else {
        format!("records/{}", sanitize_component(&slug, "module"))
    };
    let cfg = query("SELECT * FROM mx_workspace.storage_layouts WHERE module_uid=$1")
        .bind(module)
        .fetch_optional(&mut **tx)
        .await?;
    let (revision, uids, prefix) = if let Some(r) = cfg {
        (
            r.try_get::<i64, _>("revision")?,
            r.try_get::<Json<Vec<String>>, _>("folder_fields")?.0,
            r.try_get::<Option<String>, _>("prefix_field")?,
        )
    } else {
        (0, Vec::new(), None)
    };
    let fields = schema::fields(tx, module, false).await?;
    let folders = uids
        .iter()
        .map(|u| selected(&fields, u).map(descriptor))
        .collect::<Result<Vec<_>>>()?;
    let prefix = prefix
        .map(|u| selected(&fields, &u).map(descriptor))
        .transpose()?;
    let count:i64=query("SELECT count(*) n FROM mx_workspace.record_storage s JOIN mx_workspace.records r ON r.uid=s.record_uid WHERE r.module_uid=$1").bind(module).fetch_one(&mut **tx).await?.try_get("n")?;
    let mut parts = vec![root.clone()];
    for f in &folders {
        parts.push(format!("<{}>", f.label));
    }
    parts.push("<File Attachment field>".into());
    parts.push(prefix.as_ref().map_or("filename.ext".into(), |f| {
        format!("<{}>__filename.ext", f.label)
    }));
    Ok(StorageLayoutResponse {
        module_uid: module.into(),
        module_name: name,
        module_slug: slug,
        configured: revision > 0,
        revision: revision as u64,
        root,
        folder_fields: folders,
        file_prefix_field: prefix,
        frozen_records: count as u64,
        preview: parts.join("/"),
    })
}
fn rendered(f: &FieldDefinition, value: &Value) -> Result<String> {
    let text = if f.field_type == "auto_number" {
        let n = value.as_i64().ok_or_else(|| {
            Error::Validation(format!("Set {} before uploading attachments.", f.label))
        })?;
        let prefix = f.config["prefix"].as_str().unwrap_or("");
        let width = f.config["padding"].as_u64().unwrap_or(0).min(12) as usize;
        format!("{prefix}{n:0width$}")
    } else if let Some(b) = value.as_bool() {
        if b { "Yes".into() } else { "No".into() }
    } else if let Some(t) = value.as_str() {
        t.trim().to_owned()
    } else if value.is_number() {
        value.to_string()
    } else {
        String::new()
    };
    if text.is_empty() {
        return Err(Error::Validation(format!(
            "Set {} before uploading attachments; it is used by the storage layout.",
            f.label
        )));
    }
    Ok(sanitize_component(&text, "record"))
}
pub(super) async fn file_path(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    record: &str,
    field: &FieldDefinition,
    uid: &str,
    name: &str,
) -> Result<String> {
    let existing = query(
        "SELECT directory_path,file_prefix FROM mx_workspace.record_storage WHERE record_uid=$1",
    )
    .bind(record)
    .fetch_optional(&mut **tx)
    .await?;
    let (directory, prefix) = if let Some(r) = existing {
        (
            r.try_get::<String, _>("directory_path")?,
            r.try_get::<Option<String>, _>("file_prefix")?,
        )
    } else {
        let layout = read(tx, module).await?;
        let fields = schema::fields(tx, module, false).await?;
        let values = records::values(tx, record).await?;
        let mut directory = layout.root.clone();
        for f in &layout.folder_fields {
            let field = selected(&fields, &f.uid)?;
            directory.push('/');
            directory.push_str(&rendered(
                field,
                values.get(&field.key).unwrap_or(&Value::Null),
            )?);
        }
        let prefix = layout
            .file_prefix_field
            .as_ref()
            .map(|f| {
                let field = selected(&fields, &f.uid)?;
                rendered(field, values.get(&field.key).unwrap_or(&Value::Null))
            })
            .transpose()?;
        if layout.folder_fields.is_empty() && prefix.is_none() {
            directory.push('/');
            directory.push_str(&sanitize_component(record, "record"));
        }
        query("INSERT INTO mx_workspace.record_storage VALUES($1,$2,$3,$4)")
            .bind(record)
            .bind(&directory)
            .bind(&prefix)
            .bind(layout.revision as i64)
            .execute(&mut **tx)
            .await?;
        (directory, prefix)
    };
    let storage = sanitize_component(
        field.config["storage_name"]
            .as_str()
            .unwrap_or(&field.label),
        "Attachments",
    );
    let filename = prefix.map_or_else(|| name.to_owned(), |p| format!("{p}__{name}"));
    // Virtual human-readable path is metadata only. Unique upload identity
    // prevents collisions; native LINK ownership is never derived from a path.
    Ok(format!("{directory}/{storage}/{uid}/{filename}"))
}
impl Database {
    pub(crate) async fn record_storage_layout(
        &self,
        claims: &Claims,
        module: &str,
    ) -> Result<StorageLayoutResponse> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        let result = read(&mut tx, module).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn save_record_storage_layout(
        &self,
        claims: &Claims,
        module: &str,
        request: UpdateStorageLayoutRequest,
    ) -> Result<StorageLayoutResponse> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        if request.folder_field_uids.len() > 8 {
            return Err(Error::Validation(
                "Storage layouts support at most eight folder fields.".into(),
            ));
        }
        let fields = schema::fields(&mut tx, module, false).await?;
        let mut uids = Vec::new();
        for uid in request.folder_field_uids {
            let uid = uid.trim().to_owned();
            if uid.is_empty() {
                continue;
            }
            if uids.contains(&uid) {
                return Err(Error::Validation(
                    "A folder field cannot appear twice.".into(),
                ));
            }
            selected(&fields, &uid)?;
            uids.push(uid);
        }
        let prefix = request
            .file_prefix_field_uid
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if let Some(p) = &prefix {
            selected(&fields, p)?;
        }
        read(&mut tx, module).await?;
        query("INSERT INTO mx_workspace.storage_layouts VALUES($1,1,$2,$3) ON CONFLICT(module_uid) DO UPDATE SET revision=storage_layouts.revision+1,folder_fields=excluded.folder_fields,prefix_field=excluded.prefix_field").bind(module).bind(Json(uids)).bind(prefix).execute(&mut *tx).await?;
        let result = read(&mut tx, module).await?;
        event(
            &mut tx,
            claims,
            None,
            "schema.changed",
            json!({"module_uid":module,"storage_layout":true}),
        )
        .await?;
        tx.commit().await?;
        Ok(result)
    }
}
