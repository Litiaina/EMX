//! Shared-file authority and immutable native ownership. No N1 I/O in a SQL
//! transaction; only a confirmed original object can acquire a published ref.
use super::{
    Database, Error, Result,
    accounts::actor,
    conversation_messages::{selected_message, selected_message_for_file},
    modules::event,
    query,
};
use crate::middleware::auth::Claims;
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use uuid::Uuid;

pub(crate) struct NewMessageFile {
    pub operation: Uuid,
    pub message: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub sha256: String,
}
fn validate(f: &NewMessageFile) -> Result<()> {
    if f.name.is_empty()
        || f.name.len() > 1024
        || f.name.chars().any(char::is_control)
        || f.mime.is_empty()
        || f.mime.len() > 255
        || !f.mime.is_ascii()
        || f.mime.chars().any(char::is_control)
        || f.size < 0
        || f.sha256.len() != 64
        || !f
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::Validation("Invalid shared-file metadata.".into()));
    }
    Ok(())
}
fn metadata(r: &PgRow) -> Result<Value> {
    Ok(
        json!({"uid":r.try_get::<String,_>("uid")?,"file_name":r.try_get::<String,_>("file_name")?,"mime_type":r.try_get::<String,_>("mime_type")?,"size":r.try_get::<i64,_>("total_bytes")?,"created_at":r.try_get::<i64,_>("created_at")?}),
    )
}
async fn selected(tx: &mut Transaction<'_, Postgres>, claims: &Claims, uid: &str) -> Result<PgRow> {
    let message: String = query(
        "SELECT message_uid FROM mx_workspace.message_files WHERE uid=$1 AND deleted_at IS NULL",
    )
    .bind(uid)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::NotFound)?
    .try_get(0)?;
    // Serialize pin admission with membership removal and message deletion.
    selected_message_for_file(tx, claims, &message).await?;
    query("SELECT f.* FROM mx_workspace.message_files f JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready' WHERE f.uid=$1 AND f.message_uid=$2 AND f.deleted_at IS NULL")
        .bind(uid).bind(message).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)
}
impl Database {
    pub(crate) async fn authorize_message_upload(
        &self,
        claims: &Claims,
        message: &str,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        selected_message(&mut tx, claims, message, false).await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn begin_message_file(
        &self,
        claims: &Claims,
        f: &NewMessageFile,
    ) -> Result<String> {
        self.require_ready()?;
        validate(f)?;
        let mut tx = self.pool.begin().await?;
        selected_message_for_file(&mut tx, claims, &f.message).await?;
        query("INSERT INTO mx_workspace.message_file_uploads(operation_uid,actor_uid,message_uid,file_name,mime_type,total_bytes,sha256,file_uid,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING")
            .bind(f.operation).bind(&claims.uid).bind(&f.message).bind(&f.name).bind(&f.mime).bind(f.size).bind(&f.sha256).bind(Uuid::new_v4().to_string()).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        let r = query("SELECT * FROM mx_workspace.message_file_uploads WHERE operation_uid=$1")
            .bind(f.operation)
            .fetch_one(&mut *tx)
            .await?;
        if r.try_get::<String, _>("actor_uid")? != claims.uid
            || r.try_get::<String, _>("message_uid")? != f.message
            || r.try_get::<String, _>("file_name")? != f.name
            || r.try_get::<String, _>("mime_type")? != f.mime
            || r.try_get::<i64, _>("total_bytes")? != f.size
            || r.try_get::<String, _>("sha256")? != f.sha256
        {
            return Err(Error::Conflict(
                "This upload operation belongs to different content or a different conversation.",
            ));
        }
        let uid = r.try_get("file_uid")?;
        tx.commit().await?;
        Ok(uid)
    }
    pub(crate) async fn publish_message_file(
        &self,
        claims: &Claims,
        f: &NewMessageFile,
        object: Uuid,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let (channel, _) = selected_message(&mut tx, claims, &f.message, true).await?;
        let r=query("SELECT * FROM mx_workspace.message_file_uploads WHERE operation_uid=$1 AND actor_uid=$2 AND message_uid=$3 AND file_name=$4 AND mime_type=$5 AND total_bytes=$6 AND sha256=$7 FOR UPDATE")
            .bind(f.operation).bind(&claims.uid).bind(&f.message).bind(&f.name).bind(&f.mime).bind(f.size).bind(&f.sha256).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let uid: String = r.try_get("file_uid")?;
        if r.try_get::<bool, _>("published")? {
            let row=query("SELECT * FROM mx_workspace.message_files WHERE uid=$1 AND object_uid=$2 AND deleted_at IS NULL").bind(uid).bind(object).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
            let meta = metadata(&row)?;
            tx.commit().await?;
            return Ok(meta);
        }
        if query("SELECT o.uid FROM mx_origin.objects o JOIN mx_origin.object_payloads p ON p.object_uid=o.uid WHERE o.uid=$1 AND o.operation_uid=$2 AND o.state='ready' AND o.total_bytes=$3 AND o.content_type=$4 AND p.sha256=$5 FOR UPDATE OF o")
            .bind(object).bind(f.operation).bind(f.size).bind(&f.mime).bind(&f.sha256).fetch_optional(&mut *tx).await?.is_none() {
            return Err(Error::Conflict("The original shared-file payload is not durably ready."));
        }
        let now = chrono::Utc::now().timestamp_millis();
        // Keep the channel sequence, attachment, and notifications in the same
        // transaction. PostgreSQL can do the writes without returning the
        // sequence and entire membership list to the application first.
        let row = query(
            "WITH ordered AS (
                UPDATE mx_workspace.channels SET sequence=sequence+1 WHERE uid=$1 RETURNING sequence
             ), attached AS (
                INSERT INTO mx_workspace.message_files
                    (uid,message_uid,file_name,mime_type,total_bytes,object_uid,created_at,activity_sequence)
                SELECT $2,$3,$4,$5,$6,$7,$8,sequence FROM ordered RETURNING *
             ), confirmed AS (
                UPDATE mx_workspace.message_file_uploads SET published=TRUE
                WHERE operation_uid=$9 AND EXISTS (SELECT FROM attached)
             ), released AS (
                DELETE FROM mx_origin.object_references
                WHERE object_uid=$7 AND owner_kind='workspace_upload' AND owner_uid=$9::uuid::text
                  AND EXISTS (SELECT FROM attached)
             )
             SELECT * FROM attached",
        )
        .bind(&channel)
        .bind(&uid)
        .bind(&f.message)
        .bind(&f.name)
        .bind(&f.mime)
        .bind(f.size)
        .bind(object)
        .bind(now)
        .bind(f.operation)
        .fetch_one(&mut *tx)
        .await?;
        query(
            "INSERT INTO mx_workspace.events(event_uid,recipient_uid,actor_uid,kind,payload,created_at)
             SELECT gen_random_uuid(),cm.user_uid,$2,'file.shared',$3,$4
             FROM mx_workspace.channel_members cm JOIN mx_workspace.users u ON u.uid=cm.user_uid
             WHERE cm.channel_uid=$1",
        )
        .bind(&channel)
        .bind(&claims.uid)
        .bind(Json(json!({"channel_uid":channel,"uid":f.message})))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        event(&mut tx,claims,None,"file.notice",json!({"channel_uid":channel,"message_uid":f.message,"file_uid":uid,"file_name":f.name})).await?;
        let meta = metadata(&row)?;
        tx.commit().await?;
        Ok(meta)
    }
    pub(crate) async fn pin_message_file(
        &self,
        claims: &Claims,
        uid: &str,
    ) -> Result<(Value, Uuid, Uuid)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let row = selected(&mut tx, claims, uid).await?;
        let object = row.try_get("object_uid")?;
        let pin = Uuid::new_v4();
        query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,'reader')")
            .bind(pin)
            .bind(object)
            .execute(&mut *tx)
            .await?;
        let mut meta = metadata(&row)?;
        // Application-only preview identity. A LINK capability is NEVER exposed.
        meta["object_key"] = json!(format!("__origin/collaboration/{uid}"));
        tx.commit().await?;
        Ok((meta, object, pin))
    }
    pub(crate) async fn message_file_ticket(
        &self,
        claims: &Claims,
        uid: &str,
    ) -> Result<(Uuid, Value)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let row = selected(&mut tx, claims, uid).await?;
        let meta = metadata(&row)?;
        let ticket = Uuid::new_v4();
        query("DELETE FROM mx_workspace.message_media_tickets WHERE expires_at<=clock_timestamp()")
            .execute(&mut *tx)
            .await?;
        query("INSERT INTO mx_workspace.message_media_tickets VALUES($1,$2,$3,$4,clock_timestamp()+interval '5 minutes')")
            .bind(ticket).bind(&claims.uid).bind(claims.auth_version).bind(uid).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok((ticket, meta))
    }
    pub(crate) async fn message_ticket_identity(&self, ticket: Uuid) -> Result<(Claims, String)> {
        self.require_ready()?;
        let r=query("UPDATE mx_workspace.message_media_tickets t SET expires_at=clock_timestamp()+interval '5 minutes' FROM mx_workspace.users u WHERE u.uid=t.actor_uid AND u.auth_version=t.auth_version AND t.uid=$1 AND t.expires_at>clock_timestamp() RETURNING t.file_uid,t.auth_version AS ticket_auth,u.*")
            .bind(ticket).fetch_optional(&self.pool).await?.ok_or(Error::NotFound)?;
        let claims = Claims {
            uid: r.try_get("uid")?,
            email: r.try_get("email")?,
            access_level: r.try_get("access_level")?,
            auth_version: r.try_get("ticket_auth")?,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 60) as usize,
        };
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, &claims, false).await?;
        tx.commit().await?;
        Ok((claims, r.try_get("file_uid")?))
    }
}
