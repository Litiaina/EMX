use super::*;
use crate::origin::postgres::file_browser::PinnedFile;
use sha2::{Digest, Sha256};
async fn selected(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
    version: Option<&str>,
) -> Result<(Value, PgRow)> {
    let item = accessible(tx, uid, &claims.uid, false).await?;
    if item["kind"] != "file" {
        return Err(Error::Validation("Select a file, not a folder.".into()));
    }
    let row=query("SELECT v.*,o.state FROM mx_workspace.drive_versions v JOIN mx_origin.objects o ON o.uid=v.object_uid WHERE v.item_uid=$1 AND v.uid=coalesce($2,(SELECT current_version_uid FROM mx_workspace.drive_items WHERE uid=$1)) AND o.state='ready'").bind(uid).bind(version).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    Ok((item, row))
}
pub(super) async fn pin(
    tx: &mut Transaction<'_, Postgres>,
    item: Value,
    row: PgRow,
) -> Result<PinnedFile> {
    let version: String = row.try_get("uid")?;
    let object = row.try_get("object_uid")?;
    let pin = Uuid::new_v4();
    query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,'reader')")
        .bind(pin)
        .bind(object)
        .execute(&mut **tx)
        .await?;
    Ok(PinnedFile {
        metadata: json!({"uid":version,"file_name":row.try_get::<String,_>("file_name")?,"download_name":item["name"],"mime_type":row.try_get::<String,_>("mime_type")?,"size":row.try_get::<i64,_>("total_bytes")?,"object_key":format!("drive-version/{version}")}),
        object,
        pin,
    })
}
impl Database {
    pub(crate) async fn pin_drive_file(
        &self,
        claims: &Claims,
        uid: &str,
        version: Option<&str>,
    ) -> Result<PinnedFile> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let owner: String = raw(&mut tx, uid).await?.try_get("owner_uid")?;
        lock_owner(&mut tx, &owner).await?;
        let (item, row) = selected(&mut tx, claims, uid, version).await?;
        let file = pin(&mut tx, item, row).await?;
        tx.commit().await?;
        Ok(file)
    }
    pub(crate) async fn drive_file_ticket(
        &self,
        claims: &Claims,
        uid: &str,
        version: Option<&str>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let (_, row) = selected(&mut tx, claims, uid, version).await?;
        let version: String = row.try_get("uid")?;
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let hash = crate::origin::storage::hex(&Sha256::digest(token.as_bytes()));
        query("DELETE FROM mx_workspace.drive_tickets WHERE expires_at<=$1")
            .bind(now())
            .execute(&mut *tx)
            .await?;
        query("INSERT INTO mx_workspace.drive_tickets VALUES($1,$2,$3,$4,$5,$6)")
            .bind(hash)
            .bind(uid)
            .bind(&claims.uid)
            .bind(claims.auth_version)
            .bind(version)
            .bind(now() + 1800000)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(
            json!({"url":format!("/mx/v1/drive/media/{token}"),"expires_in":1800,"mime_type":row.try_get::<String,_>("mime_type")?,"original_file_name":row.try_get::<String,_>("file_name")?}),
        )
    }
    pub(crate) async fn drive_ticket_identity(
        &self,
        token: &str,
    ) -> Result<(Claims, String, String)> {
        self.require_ready()?;
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::NotFound);
        }
        let hash = crate::origin::storage::hex(&Sha256::digest(token.as_bytes()));
        let r=query("SELECT t.*,u.email,u.access_level FROM mx_workspace.drive_tickets t JOIN mx_workspace.users u ON u.uid=t.actor_uid AND u.auth_version=t.auth_version WHERE t.token_hash=$1 AND t.expires_at>$2").bind(hash).bind(now()).fetch_optional(&self.pool).await?.ok_or(Error::NotFound)?;
        Ok((
            Claims {
                uid: r.try_get("actor_uid")?,
                email: r.try_get("email")?,
                access_level: r.try_get("access_level")?,
                auth_version: r.try_get("auth_version")?,
                token_kind: "access".into(),
                exp: (chrono::Utc::now().timestamp() + 60) as usize,
            },
            r.try_get("item_uid")?,
            r.try_get("version_uid")?,
        ))
    }
}
